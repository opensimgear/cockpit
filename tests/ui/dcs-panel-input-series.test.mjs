import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {createBehaviorState,reduceBehavior} from '../../packages/widget-runtime/src/behavior.ts';
import {runPanelInputSeries,withPanelInputSeries} from './dcs-panel-input-series.mjs';

const original=()=>readFile(new URL('../../scripts/fixtures/compiled-flight-timing-publication.json',import.meta.url));

test('test-only panel publication alternates activate output with verifiable hashes',async()=>{
  const publication=await withPanelInputSeries(await original());
  assert.match(publication.publicationHash,/^sha256:[0-9a-f]{64}$/);
  const document=JSON.parse(publication.canonicalDocument);
  const widget=document.presentation.widgets.find(row=>row.id==='probe');
  const artifact=document.presentation.artifacts.find(row=>row.hash===widget.artifactHash).artifact;
  assert.deepEqual(artifact.behavior.regions[0].states,['ready','pressed']);
  assert.deepEqual(artifact.behavior.regions[0].transitions.map(row=>row.id),['press','release']);
  assert.deepEqual(artifact.behavior.regions[0].transitions.map(row=>row.to),['pressed','ready']);
  assert.equal(artifact.resources.frameCount,4);
  let state=createBehaviorState(artifact.behavior,0);
  const first=reduceBehavior(artifact.behavior,state,{type:'event',event:'activate',nowMs:1});
  state=first.state;
  const second=reduceBehavior(artifact.behavior,state,{type:'event',event:'activate',nowMs:2});
  assert.deepEqual([first.state.regions.interaction,second.state.regions.interaction],['pressed','ready']);
  assert.deepEqual([first.effects.find(row=>row.type==='emit'&&row.port==='button')?.value,
    second.effects.find(row=>row.type==='emit'&&row.port==='button')?.value],[true,false]);
});

test('bounded panel series awaits exact alternating MCP receipts',async()=>{
  let revision=10n;
  const clicked=[];
  const result=await runPanelInputSeries({pairs:11,initialSample:{generation:7,revision:'9'},
    click:async()=>clicked.push(true),
    sample:async(value,topic)=>({generation:7,revision:String(++revision),value,topic})});
  assert.equal(clicked.length,22);
  assert.deepEqual(result.transitions,[...Array.from({length:11},()=>[false,true]).flat()]);
  assert.equal(result.receipts.length,22);
  assert.equal(result.lastRevision,'32');
});

test('panel series rejects stale or cross-generation MCP receipts',async()=>{
  await assert.rejects(runPanelInputSeries({pairs:1,initialSample:{generation:7,revision:'9'},
    click:async()=>{},sample:async value=>({generation:8,revision:'10',value})}),/generation/);
  await assert.rejects(runPanelInputSeries({pairs:1,initialSample:{generation:7,revision:'9'},
    click:async()=>{},sample:async value=>({generation:7,revision:'9',value})}),/revision/);
});

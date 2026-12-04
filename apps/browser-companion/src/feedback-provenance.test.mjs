import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import { compile } from 'svelte/compiler';
import { render } from 'svelte/server';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import * as provenanceApi from './feedback-provenance.ts';
const channels=[{id:'status',label:'Status',channelId:'status',kind:'indicator'}];
const sample=(provenance,sourceKind='host',patch={})=>({channelId:'status',outputId:'status',status:'fresh',value:true,provenance,sourceKind,sourceAgeMs:0,unit:'boolean',receivedAtMs:100,...patch});

function load(source){
 const{js}=compile(source,{generate:'server'}),exports={};
 vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,structuredClone,require(name){if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(name==='./feedback-provenance')return provenanceApi;throw Error(name);}});
 return exports.default;
}

test('provenance diagnostics preserve all five reported stages and require fresh simulator evidence',()=>{
 const cases=[
  ['requested','host','Requested',false],['local','host','Local',false],
  ['host-accepted','host','Host accepted',false],['host-submitted','host','Host submitted',false],
  ['game-confirmed','simulator','Simulator confirmed',true],
 ];
 for(const [provenance,sourceKind,stage,confirmed] of cases){
  const [row]=provenanceApi.feedbackProvenanceRows(channels,{status:sample(provenance,sourceKind)},100);
  assert.equal(row.stage,stage);assert.equal(row.source,sourceKind);assert.equal(row.freshness,'Fresh · 0 ms');assert.equal(row.simulatorConfirmed,confirmed);
 }
 const held={status:sample('game-confirmed','simulator',{status:'fresh',receivedAtMs:100})};
 assert.equal(provenanceApi.feedbackProvenanceRows(channels,held,1100)[0].stage,'Historical simulator confirmation');
 assert.equal(provenanceApi.feedbackProvenanceRows(channels,held,1100)[0].simulatorConfirmed,false);
 assert.equal(provenanceApi.feedbackProvenanceRows(channels,{status:sample('game-confirmed','simulator',{status:'stale'})},100)[0].freshness,'Stale · 0 ms');
 assert.equal(provenanceApi.feedbackProvenanceRows(channels,{status:sample('game-confirmed','simulator',{status:'disconnected'})},100)[0].freshness,'Disconnected');
 assert.equal(provenanceApi.feedbackProvenanceRows(channels,{},100)[0].freshness,'No sample received');
 assert.equal(provenanceApi.feedbackProvenanceRows(channels,{status:sample('game-confirmed','host')},100)[0].stage,'Unverified');
 const duplicate=[...channels,{id:'status-copy',label:'Status copy',channelId:'status',kind:'indicator'}];
 assert.deepEqual(provenanceApi.feedbackProvenanceRows(duplicate,{},100).map(row=>row.label),['Status']);
 assert.deepEqual(provenanceApi.feedbackProvenanceRows(duplicate,{status:{...sample('local'),outputId:'status-copy'}},100).map(row=>row.label),['Status copy']);
});

test('feedback provenance disclosure is closed by default and mounts rows only when opened',async()=>{
 const source=await readFile(new URL('./FeedbackProvenance.svelte',import.meta.url),'utf8'),Component=load(source);
 const closed=render(Component,{props:{channels,samples:{status:sample('requested')},now:100}}).body;
 assert.match(closed,/<summary[^>]*>Feedback provenance<\/summary>/);assert.doesNotMatch(closed,/data-feedback-channel=/);
 const hidden=render(Component,{props:{channels,samples:{status:sample('requested')},now:100,open:true,visible:false}}).body;
 assert.doesNotMatch(hidden,/data-feedback-channel=/);
 const opened=render(Component,{props:{channels,samples:{status:sample('host-submitted')},now:100,open:true}}).body;
 assert.match(opened,/data-feedback-channel="status"/);assert.match(opened,/Stage: Host submitted/);assert.match(opened,/Source: host/);assert.match(opened,/Freshness: Fresh · 0 ms/);
 assert.match(opened,/Only fresh simulator feedback marked game-confirmed is shown as current confirmation/);
});

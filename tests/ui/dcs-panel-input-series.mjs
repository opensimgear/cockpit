import assert from 'node:assert/strict';
import {canonicalWidget,widgetDigest} from '../../packages/widget-runtime/src/artifact.ts';
import {compiledPanelCapabilityProjection,verifyCompiledPanelPublication} from '../../packages/widget-runtime/src/panel.ts';

const hash=async value=>widgetDigest(new TextEncoder().encode(canonicalWidget(value)));

function addStateFrames(artifact){
  const ready=artifact.frames.filter(frame=>frame.selector?.regions?.interaction==='ready');
  artifact.frames.push(...ready.map(frame=>({...structuredClone(frame),id:frame.id+'-pressed',
    selector:{...frame.selector,regions:{...frame.selector.regions,interaction:'pressed'}}})));
}

function updateResources(artifact){
  artifact.resources.frameCount=artifact.frames.length;
  artifact.resources.frameMapBytes=artifact.frames.length*16;
  artifact.resources.rawFrameBytes=artifact.frames.length*artifact.width*artifact.height*3;
  artifact.behaviorHash='0'.repeat(64);
  for(let attempt=0;attempt<8;attempt++){
    artifact.resources.manifestBytes=Buffer.byteLength(canonicalWidget(artifact));
    artifact.resources.residentBytes=artifact.resources.transferBytes*3+artifact.resources.dictionaryBytes
      +artifact.resources.manifestBytes*4+artifact.resources.frameMapBytes*2
      +artifact.width*artifact.height*8+768+artifact.resources.audioWorkingBytes;
    artifact.resources.activeCandidateBytes=artifact.resources.residentBytes*2;
    if(Buffer.byteLength(canonicalWidget(artifact))===artifact.resources.manifestBytes)break;
  }
}

/** Prepare a test-only panel whose activate event alternates a button output. */
export async function withPanelInputSeries(original){
  const source=typeof original==='string'||Buffer.isBuffer(original)?JSON.parse(String(original)):structuredClone(original);
  const document=JSON.parse(source.canonicalDocument);
  const widget=document.presentation.widgets.find(row=>row.id==='probe');
  assert.ok(widget,'The compiled timing widget is missing');
  const entry=document.presentation.artifacts.find(row=>row.hash===widget.artifactHash);
  assert.ok(entry,'The compiled timing artifact is missing');
  const artifact=structuredClone(entry.artifact);
  const region=artifact.behavior.regions.find(row=>row.id==='interaction');
  assert.ok(region,'The panel interaction region is missing');
  region.states=['ready','pressed'];
  const press=region.transitions.find(row=>row.id==='press');
  assert.ok(press,'The panel press transition is missing');
  press.from='ready'; press.to='pressed';
  region.transitions.push({id:'release',from:'pressed',to:'ready',event:'activate',actions:[
    {type:'emit',port:'button',value:{literal:false}},
    {type:'emit',port:'axis',value:{literal:0}},
  ]});
  addStateFrames(artifact);
  updateResources(artifact);
  artifact.behaviorHash=await hash(artifact.behavior);
  const artifactHash=await hash(artifact);
  const index=document.presentation.artifacts.findIndex(row=>row.hash===entry.hash);
  document.presentation.artifacts[index]={hash:artifactHash,artifact};
  widget.artifactHash=artifactHash;
  const publication={canonicalDocument:canonicalWidget(document),assets:source.assets};
  publication.publicationHash='sha256:'+await hash(document);
  publication.capabilityFingerprint='sha256:'+await hash(compiledPanelCapabilityProjection(document));
  const verified=await verifyCompiledPanelPublication({document,assets:source.assets,
    publicationHash:publication.publicationHash,capabilityFingerprint:publication.capabilityFingerprint});
  return {...publication,canonicalDocument:canonicalWidget(verified.document),assets:verified.assets};
}

/** Drive exact alternating panel transitions and collect production observer receipts. */
export async function runPanelInputSeries({click,sample,pairs=11,initialSample}){
  assert.ok(Number.isInteger(pairs)&&pairs>=1&&pairs<=24,'Panel series pair count is outside its bound');
  let previous=initialSample;
  const receipts=[];
  for(const expected of Array.from({length:pairs},()=>[false,true]).flat()){
    await click();
    const receipt=await sample(expected,'button-2');
    if(previous){
      assert.equal(receipt.generation,previous.generation,'Panel MCP receipt changed generation');
      assert.ok(BigInt(receipt.revision)>BigInt(previous.revision),'Panel MCP receipt revision did not advance');
    }
    receipts.push(receipt);
    previous=receipt;
  }
  return {receipts,transitions:receipts.map(row=>row.value),lastRevision:previous?.revision};
}

export async function nativeMcpPanelBurst({owner,setAirborne,setPaused,observation,sendNativeBurst,
  paintOffsets,litCanvases,page,probeStart,runPanelInputSeries,panelSeriesEnabled,samples,waitLamp}){
  const offsets=await paintOffsets();
  setAirborne(true);
  const [debug,observed]=await Promise.allSettled([
    sendNativeBurst(owner),
    (async()=>{
      const debugSample=await observation.sample(true,'button-1');
      const canvases=await litCanvases(offsets);
      await page.getByRole('button',{name:'probe: press',exact:true}).click();
      const panelSample=await observation.sample(true,'button-2');
      assert.equal(panelSample.generation,debugSample.generation);
      assert.ok(BigInt(panelSample.revision)>BigInt(debugSample.revision));
      return {debugSample,panelSample,canvases,panelSampleAtMs:Number(process.hrtime.bigint()-probeStart)/1e6};
    })(),
  ]);
  if(debug.status==='rejected')throw debug.reason;
  if(observed.status==='rejected')throw observed.reason;
  const submissions=debug.value;
  const overlapStart=submissions[0].at,overlapEnd=submissions.at(-1).at;
  const actualHz=(submissions.length-1)*1000/(overlapEnd-overlapStart);
  assert.ok(Math.abs(actualHz/125-1)<=.05,`Native debug sustained ${actualHz.toFixed(2)} Hz against 125 Hz`);
  assert.ok(observed.value.panelSampleAtMs>=overlapStart&&observed.value.panelSampleAtMs<=overlapEnd,
    'MCP must see the panel press during the native debug burst');
  for(const panel of observed.value.canvases)
    assert.ok(panel.earliestMs>=overlapStart&&panel.latestMs<=overlapEnd,
      `Panel ${panel.panel} must update during the native debug burst`);
  const panelSeries=panelSeriesEnabled?await runPanelInputSeries({pairs:11,initialSample:observed.value.panelSample,
    click:()=>page.getByRole('button',{name:'probe: press',exact:true}).click(),
    sample:(value,topic)=>observation.sample(value,topic)}):undefined;
  const mark=(await samples()).length;
  setPaused(true);
  const paused=await waitLamp(mark,sample=>sample.status!=='fresh');
  const afterPause=(await samples()).length;
  setPaused(false);
  const resumed=await waitLamp(afterPause,sample=>sample.status==='fresh'&&sample.value===true);
  const after=(await samples()).length;
  setAirborne(false);
  const inactive=await waitLamp(after,sample=>sample.status==='fresh'&&sample.value===false);
  return {...observed.value,paused,resumed,inactive,overlapStart,overlapEnd,submissions,panelSeries,
    authoredTransitions:submissions.length,actualHz};
}

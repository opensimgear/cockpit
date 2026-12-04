import assert from 'node:assert/strict';
import test from 'node:test';
import {summarizeVjoyStageTiming} from './dcs-vjoy-stage-timing.mjs';
import {attachReducerTiming} from './dcs-panel-presentation-timing.mjs';
import {combinedTimingMisses} from './vjoy-rate-transport.mjs';

const ns=1_000_000_000n;
function trace(rows){
  const data=Buffer.alloc(8+rows.length*18);
  data.write('OSGVJAC1');
  rows.forEach(([slot,mask,entry,returned],index)=>{
    const offset=8+index*18;
    data[offset]=slot;data[offset+1]=mask;
    data.writeBigUInt64LE(entry,offset+2);data.writeBigUInt64LE(returned,offset+10);
  });
  return data;
}
function raw(events){
  return {receiverTickHz:1_000_000_000,receiverStartedTicks:String(ns),buttonEvents:events.map(([pressed,peerPressed,receivedTicks])=>({
    report:1,status:0x00110000,pressed,peerPressed,receivedTicks:String(receivedTicks),
  }))};
}

test('joins successful vJoy API edges to independent QPC Raw Input receipts by slot, mask, and order',()=>{
  const start=ns+10_000_000n;
  const masks=Array.from({length:24},(_,index)=>index%2===0?1:0);
  const report=raw([[false,false,5_000_000n],...masks.map((mask,index)=>[
    Boolean(mask&1),Boolean(mask&2),BigInt(13+3*index)*1_000_000n,
  ])]);
  const accepted=trace(masks.map((mask,index)=>[1,mask,start+BigInt(1+3*index)*1_000_000n,
    start+BigInt(2+3*index)*1_000_000n]));
  const result=summarizeVjoyStageTiming(report,accepted,1,start);
  assert.equal(result.edgeCount,24);
  assert.equal(result.independentReceipt,true);
  assert.deepEqual(result.edges.map(edge=>edge.mask),masks);
  assert.equal(result.edges[0].button1,true);
  assert.equal(result.metrics.updateVjdCallMs.p50,1);
  assert.equal(result.metrics.apiToRawInputUpperMs.p50,2);
  assert.equal(result.metrics.apiToRawInputLowerMs.p50,1);
  assert.equal(result.p99BudgetEligible,true);
  assert.equal(result.byButton.button1.sampleCount,24);
  assert.equal(result.byButton.button1.p99BudgetEligible,true);
  assert.deepEqual(result.byButton.button2,{sampleCount:0,p99BudgetEligible:false,metrics:null});
});

test('rejects mismatched acceptance and independent receipt order',()=>{
  const start=ns+10_000_000n;
  const report=raw([[false,false,5_000_000n],[false,true,12_000_000n],[false,false,20_000_000n]]);
  const accepted=trace([[1,1,start+1_000_000n,start+2_000_000n],[1,0,start+10_000_000n,start+11_000_000n]]);
  assert.throws(()=>summarizeVjoyStageTiming(report,accepted,1,start),/mask differs/);
});

test('keeps a two-edge panel result below p99 budget sample size',()=>{
  const start=ns+10_000_000n;
  const report=raw([[false,false,5_000_000n],[false,true,13_000_000n],[false,false,22_000_000n]]);
  const accepted=trace([[1,2,start+1_000_000n,start+2_000_000n],[1,0,start+10_000_000n,start+11_000_000n]]);
  const result=summarizeVjoyStageTiming(report,accepted,1,start);
  assert.equal(result.byButton.button2.sampleCount,2);
  assert.equal(result.byButton.button2.p99BudgetEligible,false);
  assert.equal(result.byButton.button2.metrics,null);
});

test('rejects a truncated or wrong-format acceptance trace',()=>{
  const report=raw([]),start=ns;
  const wrong=Buffer.alloc(8);wrong.write('BADTRACE');
  assert.throws(()=>summarizeVjoyStageTiming(report,wrong,1,start),/Unexpected/);
  assert.throws(()=>summarizeVjoyStageTiming(report,trace([[1,1,ns+1n,ns+2n]]).subarray(0,20),1,start),/Truncated/);
});

test('joins panel presentation samples to exact native reducer markers without a cross-clock subtraction',()=>{
  const presentation={samples:[{marker:220,packetSequence:8},{marker:221,packetSequence:9}],
    udpToCanvasMs:{count:2,p50:10,p95:10,p99:10,max:10}};
  const timing={source:'telemetry',port:'flight.airspeed.true',rows:[
    {producer:'dcs-ownship',generation:'2',sequence:'44',capturedUs:'1000',appliedUs:'1240',clockId:'clock-a',value:220},
    {producer:'dcs-ownship',generation:'2',sequence:'45',capturedUs:'2000',appliedUs:'2500',clockId:'clock-a',value:221},
    {producer:'dcs-ownship',generation:'2',sequence:'46',capturedUs:'3000',appliedUs:'3500',clockId:'clock-a',value:221},
  ]};
  const result=attachReducerTiming(presentation,timing);
  assert.deepEqual(result.nativeReducerTiming.captureToReducerBatchMs,
    {count:2,p50:0.24,p95:0.5,p99:0.5,max:0.5});
  assert.deepEqual(result.samples.map(sample=>sample.reducer.sequence),['44','45']);
  assert.equal(result.udpToCanvasMs.p95,10);
});

test('does not apply the panel UI budget to the cumulative UDP-to-canvas upper bound',()=>{
  const timing={udpToCanvasMs:{p95:220},browserToCanvasMs:{p95:72}};
  assert.deepEqual(combinedTimingMisses(timing,null),[]);
  timing.browserToCanvasMs.p95=151;
  assert.match(combinedTimingMisses(timing,null)[0],/feedback-to-canvas p95/);
});

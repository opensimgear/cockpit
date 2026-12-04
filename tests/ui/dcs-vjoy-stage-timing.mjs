import assert from 'node:assert/strict';
import {readFile,readdir} from 'node:fs/promises';
import {isAbsolute,join} from 'node:path';

const header=Buffer.from('OSGVJAC1');
const rowBytes=18;
const nsPerSecond=1_000_000_000n;
const nsPerMs=1_000_000n;

function distribution(values){
  assert.ok(values.length,'Timing distribution is empty');
  const sorted=[...values].sort((a,b)=>a-b);
  const percentile=p=>sorted[Math.ceil(p*sorted.length)-1];
  return {count:sorted.length,p50:percentile(.5),p95:percentile(.95),p99:percentile(.99),max:sorted.at(-1)};
}

export function summarizeVjoyStageTiming(raw,trace,slot,probeStartNs){
  assert.ok(Buffer.isBuffer(trace)&&trace.length>=header.length,'vJoy acceptance trace is missing');
  assert.equal(trace.subarray(0,header.length).toString('ascii'),header.toString('ascii'),'Unexpected vJoy acceptance trace format');
  assert.equal((trace.length-header.length)%rowBytes,0,'Truncated vJoy acceptance trace');
  const frequency=BigInt(raw.receiverTickHz);
  const receiverOrigin=BigInt(raw.receiverStartedTicks);
  assert.ok(frequency>0n&&receiverOrigin>0n,'Raw Input receiver clock is unavailable');
  assert.ok(raw.buttonEvents?.length,'Raw Input receiver has no button events for the target slot');
  assert.ok(raw.buttonEvents.every(event=>event.report===slot),'Raw Input events include a different vJoy slot');
  const tickNs=ticks=>ticks*nsPerSecond/frequency;
  const receiverOriginNs=tickNs(receiverOrigin);
  const start=BigInt(probeStartNs);

  const accepted=[];
  let acceptedMask=0,previousReturn=0n;
  for(let offset=header.length;offset<trace.length;offset+=rowBytes){
    const row=trace.subarray(offset,offset+rowBytes);
    if(row[0]!==slot)continue;
    const mask=row[1],entry=row.readBigUInt64LE(2),returned=row.readBigUInt64LE(10);
    assert.ok(mask<=3,'Unsupported vJoy button mask in acceptance trace');
    assert.ok(entry<=returned,'vJoy API call timestamps must be ordered');
    assert.ok(entry>=previousReturn,'vJoy API calls must be sequential and monotonic');
    assert.notEqual(mask,acceptedMask,'Acceptance trace contains a repeated slot mask');
    if(entry>=start)accepted.push({mask,entry,returned});
    acceptedMask=mask;
    previousReturn=returned;
  }

  const received=[];
  let receivedMask=0;
  for(const event of raw.buttonEvents??[]){
    assert.equal(event.status,0x00110000,'Raw Input event did not contain a valid button report');
    const mask=(event.pressed?1:0)|(event.peerPressed?2:0);
    const at=receiverOriginNs+tickNs(BigInt(event.receivedTicks));
    if(mask!==receivedMask&&at>=start)received.push({mask,at});
    receivedMask=mask;
  }
  assert.ok(accepted.length,'No successful vJoy API transitions were recorded for the target slot');
  assert.equal(received.length,accepted.length,'Accepted vJoy edges and independent Raw Input edges differ in count');

  let priorMask=0;
  const edges=accepted.map((call,index)=>{
    const input=received[index];
    assert.equal(input.mask,call.mask,`Raw Input mask differs at vJoy edge ${index+1}`);
    assert.ok(input.at>=call.entry,'Raw Input receipt must follow the vJoy API call entry');
    const changed=priorMask^call.mask;
    priorMask=call.mask;
    const callMs=Number(call.returned-call.entry)/1e6;
    const lowerMs=Number(input.at>call.returned?input.at-call.returned:0n)/1e6;
    const upperMs=Number(input.at-call.entry)/1e6;
    return {slot,mask:call.mask,button1:Boolean(call.mask&1),button2:Boolean(call.mask&2),
      changedButtons:[...(changed&1?['button1']:[]),...(changed&2?['button2']:[])],
      apiEntryFromProbeMs:Number(call.entry-start)/1e6,
      apiReturnFromProbeMs:Number(call.returned-start)/1e6,
      rawReceiptFromProbeMs:Number(input.at-start)/1e6,
      updateVjdCallMs:callMs,apiToRawInputLowerMs:lowerMs,apiToRawInputUpperMs:upperMs};
  });
  const statistics=rows=>rows.length>=20?{
    updateVjdCallMs:distribution(rows.map(edge=>edge.updateVjdCallMs)),
    apiToRawInputLowerMs:distribution(rows.map(edge=>edge.apiToRawInputLowerMs)),
    apiToRawInputUpperMs:distribution(rows.map(edge=>edge.apiToRawInputUpperMs)),
  }:null;
  const byButton=Object.fromEntries(['button1','button2'].map(button=>{
    const rows=edges.filter(edge=>edge.changedButtons.includes(button));
    return [button,{sampleCount:rows.length,p99BudgetEligible:rows.length>=20,metrics:statistics(rows)}];
  }));
  return {slot,edgeCount:edges.length,independentReceipt:true,p99BudgetEligible:edges.length>=20,
    metrics:statistics(edges),byButton,edges};
}

export function createVjoyStageTraceReader(){
  const directory=process.env.OSG_VJOY_ACCEPTANCE_TRACE_DIR;
  let filesBefore;
  return {
    async prepare(){
      if(!directory)return;
      assert.ok(isAbsolute(directory),'Set OSG_VJOY_ACCEPTANCE_TRACE_DIR to an absolute, existing directory.');
      filesBefore=new Set(await readdir(directory));
    },
    async read(raw,buttonEvents,slot,probeStartNs,sourceByButton){
      if(!directory)return undefined;
      const candidates=(await readdir(directory)).filter(name=>
        /^vjoy-acceptance-\d+\.bin$/.test(name)&&!filesBefore?.has(name));
      assert.equal(candidates.length,1,'Expected one new vJoy API acceptance trace for this profile run');
      const result=summarizeVjoyStageTiming({...raw,buttonEvents},
        await readFile(join(directory,candidates[0])),slot,probeStartNs);
      return {...result,sourceByButton};
    },
  };
}

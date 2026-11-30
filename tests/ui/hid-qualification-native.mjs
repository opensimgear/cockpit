// Opt-in physical workload. This does not inject the H9 synthetic workload.
import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import {nativePage,until} from '../../scripts/reactive/cdp.mjs';
import {hidMcpSession} from './hid-mcp-session.mjs';

const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const stats=values=>{
  const sorted=[...values].sort((a,b)=>a-b);
  const at=p=>sorted[Math.min(sorted.length-1,Math.ceil(sorted.length*p)-1)];
  return {count:sorted.length,min:sorted[0],p50:at(.5),p95:at(.95),p99:at(.99),max:sorted.at(-1)};
};
const page=await nativePage(),session=await hidMcpSession(page);
let identity;
const evidence={kind:'physical Windows HID plus authenticated HTTP MCP',started:new Date().toISOString(),
  limitations:['One real interface; no synthetic injection.',
    'MCP round-trip is not receive-to-native-reader latency; native and Node clocks lack calibrated origin.',
    'Retained history bounds are observable; allocator/queue byte high-water and upstream device loss are not exposed.',
    'UI duration measures browser click through rendered completion; no physical actuation was requested.'],phases:[]};
async function call(name,args={}){
  const start=performance.now();
  const reply=await session[name.includes('_open')||name.includes('_close')||name.includes('_record_start')||name.includes('_record_stop')?'writer':'reader'].callTool({name,arguments:args});
  const ms=performance.now()-start;
  const body=reply.structuredContent??JSON.parse(reply.content.find(part=>part.type==='text').text);
  assert.equal(body.ok,true,JSON.stringify(body));
  assert.ok(Buffer.byteLength(JSON.stringify(reply))<=1024*1024);
  return {data:body.data,ms,bytes:Buffer.byteLength(JSON.stringify(reply))};
}
const mutation=(name,args={})=>call(name,{...identity,...args,operationId:crypto.randomUUID()});
const click=label=>page.evaluate(`(() => {const button=[...document.querySelectorAll('button')].find(b=>(b.textContent.trim()===${JSON.stringify(label)}||b.getAttribute('aria-label')===${JSON.stringify(label)})&&!b.disabled&&b.getClientRects().length);if(button)button.click();return !!button;})()`);
async function uiRead(){
  return page.evaluate(`(async()=>{
    const root=document.querySelector('[aria-label="HID service inspection"]');
    const button=[...root.querySelectorAll('button')].find(b=>b.textContent.trim()==='Read capture');
    if(!button||button.disabled)throw Error('Read unavailable');
    const start=performance.now();button.click();
    for(let i=0;i<4000;i++){
      await new Promise(r=>setTimeout(r,1));
      const summaries=[...root.querySelectorAll('details > summary')];
      const text=summaries.find(s=>s.textContent==='Captured reports · current page')?.parentElement.querySelector('pre')?.textContent;
      if(!button.disabled&&text){await new Promise(requestAnimationFrame);return {ms:performance.now()-start,reports:JSON.parse(text).result.reports.length};}
    }throw Error('UI read timed out');
  })()`);
}
try{
  const inventory=(await call('controller_hid_list')).data.interfaces;
  const selected=inventory.find(r=>r.interfaceId===process.env.OSG_HID_INTERFACE_ID);
  assert.ok(selected,'Set exact OSG_HID_INTERFACE_ID to an authorized controller');
  assert.ok(!selected.captureGeneration,'Interface already captured');
  evidence.device=selected;
  const detail=(await call('controller_hid_inspect',{interfaceId:selected.interfaceId})).data;
  evidence.contract=detail;
  const opened=await mutation('controller_hid_open',{interfaceId:selected.interfaceId,contractFingerprint:detail.contractFingerprint});
  identity={interfaceId:selected.interfaceId,generation:opened.data.generation};
  await until(()=>click('Debug'));await until(()=>click('HID interfaces'));await until(()=>click('Refresh'));
  await until(()=>page.evaluate(`(() => {const s=document.querySelector('select[aria-label="HID interface"]');if(!s||s.disabled)return false;s.value=${JSON.stringify('live:'+identity.interfaceId)};s.dispatchEvent(new Event('change',{bubbles:true}));return true;})()`));
  await until(()=>page.evaluate(`(() => {const b=[...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Read capture');return b&&!b.disabled;})()`));
  for(const phase of ['recording','full-recorder']){
    await mutation('controller_hid_record_start',{maxBytes:64*1024*1024,maxRecords:phase==='recording'?1000000:32});
    const result={phase,startSequence:null,endSequence:null,received:0,pages:0,gaps:0,maxPageRecords:0,maxReplyBytes:0,mcpRoundTripMs:[],uiReadMs:[],recordingSamples:[]};
    let cursor='0',last=null;const start=performance.now(),duration=phase==='recording'?60000:45000;
    const initial=(await call('controller_hid_capture_status',identity)).data.result;
    cursor=initial.latest;result.startSequence=cursor;
    while(performance.now()-start<duration){
      const response=await call('controller_hid_reports',{...identity,after:cursor});
      const current=response.data.result;result.pages++;result.mcpRoundTripMs.push(response.ms);
      assert.ok(current.reports.length<=128,'Bounded MCP page');
      result.maxReplyBytes=Math.max(result.maxReplyBytes,response.bytes);result.maxPageRecords=Math.max(result.maxPageRecords,current.reports.length);
      if(current.gap)result.gaps++;
      assert.equal(current.gap,false,'Fast physical reader lost retained reports');
      for(const row of current.reports){assert.equal(BigInt(row.sequence),BigInt(cursor)+1n);cursor=row.sequence;result.received++;}
      last=current;
      if(result.pages%10===0){result.uiReadMs.push((await uiRead()).ms);result.recordingSamples.push((await call('controller_hid_record_status',identity)).data.result);}
      if(!current.hasMore)await delay(15);
    }
    result.durationMs=performance.now()-start;result.endSequence=cursor;
    result.latest=last.latest;result.oldest=last.oldest;
    result.stalledReader=(await call('controller_hid_reports',{...identity,after:result.startSequence})).data.result;
    result.stalledReader={...result.stalledReader,reports:result.stalledReader.reports.map(r=>({sequence:r.sequence,receivedUs:r.receivedUs,bytes:r.wireHex.length/2}))};
    const stop=await mutation('controller_hid_record_stop');result.stopMs=stop.ms;
    assert.ok(result.stopMs<=1000,'Independent recording Stop exceeded one second');
    result.finalRecording=(await call('controller_hid_record_status',identity)).data.result;
    assert.ok(result.finalRecording.bytes<=64*1024*1024);
    assert.ok(result.finalRecording.recordCount<=(phase==='recording'?1000000:32));
    result.mcpRoundTripMs=stats(result.mcpRoundTripMs);result.uiReadMs=stats(result.uiReadMs);
    evidence.phases.push(result);
    const discardRequest={command:'controller_hid_record_discard',clientId:'hid-physical-desktop-cleanup',...identity};
    const discarded=await page.evaluate(`window.__TAURI_INTERNALS__.invoke('gateway_request', ${JSON.stringify({request:discardRequest})})`);
    assert.equal(discarded.ok,true,JSON.stringify(discarded));
    assert.equal(discarded.state.controllers.result.discarded,true);
    writeFileSync(process.env.OSG_HID_QUALIFICATION_OUTPUT??'.tmp/h187-physical.json',JSON.stringify(evidence,null,2)+'\n');
  }
  evidence.completed=new Date().toISOString();
}catch(error){evidence.error=error.stack;process.exitCode=1;}
finally{
  if(identity)await mutation('controller_hid_close').catch(error=>{evidence.closeError=String(error);});
  await session.close();page.close();
  writeFileSync(process.env.OSG_HID_QUALIFICATION_OUTPUT??'.tmp/h187-physical.json',JSON.stringify(evidence,null,2)+'\n');
  console.log(JSON.stringify({error:evidence.error,phases:evidence.phases.map(p=>({...p,recordingSamples:undefined,stalledReader:{...p.stalledReader,reports:undefined}}))},null,2));
}

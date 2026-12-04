import assert from 'node:assert/strict';
import {until} from '../../../scripts/reactive/cdp.mjs';

// The main fixture counts control frames at the page -> SharedWorker boundary;
// credentials and acknowledgement/heartbeat traffic never enter this receipt.
export async function assertProvenanceDisclosure(page,start,t,assertLive){
 const summary=page.getByText('Feedback provenance',{exact:true});
 const details=summary.locator('..');
 const rows=page.locator('[data-feedback-channel]');
 await summary.waitFor();
 assert.equal(await details.evaluate(node=>node.open),false,'Disclosure must default closed');
 assert.equal(await rows.count(),0,'Closed disclosure must omit row content');
 await summary.click();
 const row=page.locator('[data-feedback-channel="flight-channel-1"]');
 await until(()=>row.innerText(),text=>/Stage: Local/.test(text)&&/Source: host/.test(text)
  &&/Freshness: (Fresh|Aging) · \d+ ms/.test(text),7000);
 const text=await row.innerText();
 assert.ok((await row.locator('strong').innerText()).trim(),'Channel label must be visible');
 assert.doesNotMatch(text,/Current simulator confirmation: Yes|Simulator confirmed/);
 const evidence=await page.evaluate(()=>{
  const latest=window.__feedbackTrace.findLast(item=>item.frame.values.some(value=>value.channelId==='flight-channel-1'));
  const sample=latest?.frame.values.find(value=>value.channelId==='flight-channel-1');
  return {sample,ageMs:sample&&sample.sourceAgeMs+performance.now()-latest.receivedAt,
   inputCount:window.__provenanceInputCount};
 });
 assert.equal(evidence.sample?.provenance,'local');
 assert.equal(evidence.sample?.sourceKind,'host');
 assert.equal(evidence.sample?.value,'local');
 assert.equal(evidence.sample?.status,'fresh');
 assert.ok(evidence.ageMs<1000,'Disclosure must reflect a current received local sample');
 const ageThresholdMs=1000;
 let held,stale,released;
 await page.evaluate(()=>{const stall=window.__feedbackStall;stall.channelId='flight-channel-1';stall.enabled=true;});
 try{
  held=await until(()=>page.evaluate(()=>{
   const stall=window.__feedbackStall;if(stall.held.length!==1)return null;
   const receipt=stall.held[0],entry=window.__feedbackTrace.findLast(item=>item.deliveryId===receipt.id);
   const sample=entry?.frame.values.find(value=>value.channelId==='flight-channel-1');
   return entry&&sample?{id:receipt.id,received:stall.received,frame:entry.frame,sample,
    ageMs:sample.sourceAgeMs+performance.now()-entry.receivedAt,receivedAt:entry.receivedAt}:null;
  }),Boolean,2500);
  assert.equal(held.sample.status,'fresh');assert.equal(held.sample.provenance,'local');assert.equal(held.sample.sourceKind,'host');
  assert.ok(held.ageMs<ageThresholdMs,'Held receipt must belong to an already-delivered current sample');
  await until(()=>row.innerText(),value=>/Freshness: (Fresh|Aging) · \d+ ms/.test(value),1000);
  await until(()=>row.innerText(),value=>/Stage: Local/.test(value)&&/Source: host/.test(value)
   &&/Freshness: Stale · \d+ ms/.test(value),3000);
  stale=await page.evaluate(receivedAt=>{
   const stall=window.__feedbackStall;
   return {held:stall.held.length,received:stall.received,inputCount:window.__provenanceInputCount,
    heldMs:performance.now()-receivedAt};
  },held.receivedAt);
  assert.ok(held.sample.sourceAgeMs+stale.heldMs>=ageThresholdMs,'Stale must follow the exact effective-age threshold');
  assert.equal(stale.held,1);assert.equal(stale.received,held.received,'One held receipt must bound page feedback delivery');
  assert.equal(stale.inputCount,start.inputCount,'Ageing a delivered feedback sample must emit zero inputs');
  await assertLive();
 }finally{
  released=await page.evaluate(receivedAt=>{
   const stall=window.__feedbackStall,result={ids:stall.held.map(receipt=>receipt.id),received:stall.received,
    inputCount:window.__provenanceInputCount,heldMs:performance.now()-receivedAt};stall.release();return result;
  },held?.receivedAt);
 }
 assert.deepEqual(released.ids,[held.id],'Release exactly the held receipt through the existing worker path');
 assert.equal(released.received,held.received,'The live-peer checks must not grow page delivery while its receipt is held');
 assert.equal(released.inputCount,start.inputCount,'The full receipt hold must emit zero inputs');
 const recovered=await until(()=>page.evaluate(({receivedAt,receipt})=>{
  const entry=window.__feedbackTrace.findLast(item=>item.receivedAt>receivedAt
   &&item.deliveryId!==receipt&&item.frame.values.some(value=>value.channelId==='flight-channel-1'));
  const sample=entry?.frame.values.find(value=>value.channelId==='flight-channel-1');
  const ageMs=sample&&sample.sourceAgeMs+performance.now()-entry.receivedAt;
  return sample?.status==='fresh'&&sample.provenance==='local'&&sample.sourceKind==='host'&&ageMs<1000
   ?{frame:entry.frame,ageMs}:null;
 },{receivedAt:held.receivedAt,receipt:held.id}),Boolean,3000);
 assert.ok(BigInt(recovered.frame.sequence)>=BigInt(held.frame.sequence),'Recovery must not regress its publisher sequence');
 for(const key of ['clientId','sessionId','generation','controllerInstanceId','publicationHash','bindingGeneration']){
  assert.equal(recovered.frame[key],held.frame[key],`Receipt recovery must preserve its pinned ${key}`);
 }
 await until(()=>row.innerText(),value=>/Stage: Local/.test(value)&&/Source: host/.test(value)
  &&/Freshness: (Fresh|Aging) · \d+ ms/.test(value),3000);
 await summary.click();
 await until(()=>rows.count(),count=>count===0,3000);
 const inputs=await page.evaluate(()=>window.__provenanceInputCount);
 assert.equal(inputs,start.inputCount,'Feedback-only quiet/open/close must emit zero input frames');
 t.diagnostic(JSON.stringify({qualification:'companion-feedback-provenance-ui',row:text,
  sample:evidence.sample,effectiveAgeMs:evidence.ageMs,outboundInputFrames:inputs-start.inputCount,
  inputObservation:'page-to-shared-worker',closedContentAbsent:true,ageThresholdMs,
  staleAfterHeldMs:stale.heldMs,totalHeldMs:released.heldMs,recoveredAgeMs:recovered.ageMs,heldReceiptsReleased:released.ids.length,
  actualGame:false,hardware:false}));
}

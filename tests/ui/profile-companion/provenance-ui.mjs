import assert from 'node:assert/strict';
import {until} from '../../../scripts/reactive/cdp.mjs';

// The main fixture counts control frames at the page -> SharedWorker boundary;
// credentials and acknowledgement/heartbeat traffic never enter this receipt.
export async function assertProvenanceDisclosure(page,start,t){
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
 await summary.click();
 await until(()=>rows.count(),count=>count===0,3000);
 const inputs=await page.evaluate(()=>window.__provenanceInputCount);
 assert.equal(inputs,start.inputCount,'Feedback-only quiet/open/close must emit zero input frames');
 t.diagnostic(JSON.stringify({qualification:'companion-feedback-provenance-ui',row:text,
  sample:evidence.sample,effectiveAgeMs:evidence.ageMs,outboundInputFrames:inputs-start.inputCount,
  inputObservation:'page-to-shared-worker',closedContentAbsent:true,actualGame:false,hardware:false}));
}

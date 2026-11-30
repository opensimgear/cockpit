import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {createServer} from 'node:net';
import {redactDiagnostic, verifiedServerKey} from './native/browser-trust.mjs';

export async function pairingApprovalScenario({page,reader,writer,ok,call,mutation,until,mode='pairing'}) {
 const native = async (command, companion={}) => (await page.native({command,companion})).companions;
 const initial = await native('companion_inventory');
 assert.equal(initial.listener.configuredEnabled,false);
 assert.deepEqual(initial.host.clients,[]);
 const reservation=createServer();
 await new Promise(resolve=>reservation.listen(0,'127.0.0.1',resolve));
 const port=reservation.address().port;
 await new Promise(resolve=>reservation.close(resolve));
 let browser, enabled=false, pairedId;
 try {
  const state=await native('companion_enable',{address:'127.0.0.1',advertisedHost:'127.0.0.1',port,
   discovery:false,expectedSettingsRevision:initial.listener.settingsRevision});
  enabled=true;
  assert.equal(state.listener.enabled,true);
  let browserUrl;
  if(mode==='pairing'){
   const args=mutation({kind:'browser'});
   const intent=await ok(writer,'companion_pair_offer',args);
   assert.equal(intent.pairingRequest.state,'awaiting-desktop');
   assert.equal(intent.pairing,undefined);
   assert.deepEqual(await ok(writer,'companion_pair_offer',args),intent);
   assert.equal((await ok(reader,'companion_inventory')).pairingRequest,undefined);
   assert.equal((await ok(writer,'companion_inventory')).pairingRequest.id,intent.pairingRequest.id);
   await page.evaluate(()=>document.querySelector('nav[aria-label="Main navigation"] button[title="Companions"]').click());
   await until(()=>page.evaluate(()=>Array.from(document.querySelectorAll('button')).some(button=>button.textContent.trim()==='Review pairing')),'Cockpit did not show the pairing request without exposing its link');
   assert.equal(await page.evaluate(()=>document.querySelector('input[aria-label="Browser pairing link"]')?.value),undefined);
   await page.evaluate(()=>Array.from(document.querySelectorAll('button')).find(button=>button.textContent.trim()==='Review pairing').click());
   browserUrl=await until(()=>page.evaluate(()=>document.querySelector('input[aria-label="Browser pairing link"]')?.value),'Cockpit did not render the locally reviewed pairing link');
   assert.equal((await ok(writer,'companion_inventory')).pairingRequest.state,'presented');
  }else{
   browserUrl=(await native('companion_pair_offer',{kind:'browser'})).pairing.browserUrl;
  }
  const certificate=(await native('companion_browser_certificate')).certificatePem;
  const serverKey=await verifiedServerKey(browserUrl,certificate);
  const {chromium}=createRequire(import.meta.url)(process.env.OSG_PLAYWRIGHT_MODULE??
   'C:/Users/ivang/.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright');
  browser=await chromium.launch({headless:true,channel:'msedge',args:['--ignore-certificate-errors-spki-list='+serverKey]});
  const context=await browser.newContext(), companion=await context.newPage();
  await companion.goto(browserUrl);
  const inventory=()=>ok(reader,'companion_inventory');
  if(mode!=='pairing'){
   const observed=await until(async()=>{
    const {host}=await inventory();
    const paired=host.clients.find(client=>client.connected);
    return paired&&{paired,token:host.snapshotToken};
   },'A trusted desktop offer did not pair the browser');
   pairedId=observed.paired.companionId;
   if(mode==='assignment'){
    const publication=JSON.parse(await readFile(new URL('../../crates/companion-service/tests/fixtures/compiled-toggle-publication.json',import.meta.url),'utf8'));
    const bytes=Buffer.from(JSON.stringify(publication));
    const {uploadId}=await ok(writer,'companion_publish_begin',mutation({size:bytes.length}));
    for(let offset=0;offset<bytes.length;offset+=8192){
     await ok(writer,'companion_publish_chunk',mutation({uploadId,offset,base64:bytes.subarray(offset,offset+8192).toString('base64')}));
    }
    await ok(writer,'companion_publish_commit',mutation({uploadId,saveAsLatest:false}));
    const instanceId='mcp-approval-panel';
    await native('companion_assign',{instanceId,companionId:pairedId,publicationHash:publication.publicationHash});
    const {host}=await inventory();
    const assigned=host.instances.find(instance=>instance.instanceId===instanceId);
    assert.equal(assigned?.companionId,pairedId);
    const args=mutation({instanceId,expectedHostToken:host.snapshotToken});
    const pending=await ok(writer,'companion_unassign',args);
    assert.equal(pending.state,'awaiting-approval');
    assert.deepEqual(await ok(writer,'companion_unassign',args),pending);
    assert.equal((await ok(writer,'operation_cancel',{operationId:args.operationId})).state,'cancelled');
    const after=await inventory();
    assert.equal(after.host.snapshotToken,host.snapshotToken);
    assert.equal(after.host.instances.find(instance=>instance.instanceId===instanceId)?.companionId,pairedId);
    assert.equal(after.host.clients.find(client=>client.companionId===pairedId)?.connected,true);
    await native('companion_unassign',{instanceId});
    assert.equal((await inventory()).host.instances.some(instance=>instance.instanceId===instanceId),false);
    return {requestedDesktopApproval:true,cancellationPreservedAssignment:true,desktopUnassignRemovedAssignment:true};
   }
   const args=mutation({companionId:pairedId,expectedHostToken:observed.token});
   const pending=await ok(writer,'companion_revoke',args);
   assert.equal(pending.state,'awaiting-approval');
   assert.deepEqual(await ok(writer,'companion_revoke',args),pending);
   assert.equal((await call(writer,'companion_revoke',{...args,confirmed:true})).error.code,'invalid_arguments');
   assert.equal((await ok(writer,'operation_cancel',{operationId:args.operationId})).state,'cancelled');
   const after=await inventory();
   assert.equal(after.host.snapshotToken,observed.token);
   assert.equal(after.host.clients.find(client=>client.companionId===pairedId)?.connected,true);
   await native('companion_revoke',{companionId:pairedId});
   assert.equal((await inventory()).host.clients.some(client=>client.companionId===pairedId),false);
   pairedId=undefined;
   return {requestedDesktopApproval:true,cancellationPreservedConnectedBrowser:true,desktopRevocationRemovedBrowser:true};
  }
  const request=await until(async()=>{
   const status=await inventory();
   assert.deepEqual(status.host.clients,[]);
   return status.host.pending.find(item=>item.approved===false);
  },'The MCP offer did not leave a pending browser pairing request');
  const responder=(await ok(writer,'companion_inventory')).pairingRequest.responder;
  assert.deepEqual(responder,{requestId:request.requestId,companionId:request.companionId,state:'awaiting-approval'});
  const args=mutation({requestId:request.requestId,companionId:request.companionId});
  const pending=await ok(writer,'companion_approve',args);
  assert.equal(pending.state,'awaiting-approval');
  assert.deepEqual(await ok(writer,'companion_approve',args),pending);
  const forged=await call(writer,'companion_approve',{...args,confirmed:true});
  assert.equal(forged.error.code,'invalid_arguments');
  assert.equal((await ok(writer,'operation_cancel',{operationId:args.operationId})).state,'cancelled');
  assert.deepEqual((await inventory()).host.clients,[]);
  await native('companion_approve',{requestId:request.requestId,companionId:request.companionId});
  pairedId=request.companionId;
  await until(async()=>(await inventory()).host.clients.some(client=>client.companionId===pairedId),
   'The trusted desktop approval did not pair the waiting browser');
  const next=await ok(writer,'companion_pair_offer',mutation({kind:'browser'}));
  await until(()=>page.evaluate(()=>Array.from(document.querySelectorAll('button')).some(button=>button.textContent.trim()==='Review pairing')),'Cockpit did not show a new request after pairing');
  await page.evaluate(()=>Array.from(document.querySelectorAll('button')).find(button=>button.textContent.trim()==='Review pairing').click());
  await until(()=>page.evaluate(()=>document.querySelector('input[aria-label="Browser pairing link"]')?.value),'Cockpit did not present the second pairing offer');
  const cancelled=await ok(writer,'companion_pair_cancel',mutation({pairingId:next.pairingRequest.id}));
  assert.equal(cancelled.pairingRequest.state,'cancelled');
  await until(()=>page.evaluate(()=>document.querySelector('input[aria-label="Browser pairing link"]')===null),'Cockpit kept displaying a cancelled pairing link');
  return {offerLinkStayedInCockpit:true,externalOfferWaitedForApproval:true,cancellationPreservedUnpairedState:true,desktopApprovalPairedBrowser:true,cancelledOfferClosedInCockpit:true};
 } catch (error) {
  throw new Error(redactDiagnostic(error.message));
 } finally {
  await browser?.close();
  if(pairedId)await native('companion_revoke',{companionId:pairedId});
  if(enabled)await native('companion_disable');
 }
}

export async function companionScenarios({page,reader,connect,endpoint,ok,call,mutation,evidence}){
 const credential=await page.invokeMcp('mcp_credential_create',{name:'Live companion acceptance',scope:'write'});
 let client,uploadId,retained=[];
 const publication=JSON.parse(await readFile(new URL('../../crates/companion-service/tests/fixtures/compiled-toggle-publication.json',import.meta.url),'utf8'));
 const bytes=Buffer.from(JSON.stringify(publication));
 try{
  client=await connect(endpoint,credential.token);
  const before=await ok(client,'companion_inventory');retained=before.host.publications.filter(p=>p.uiId==='toggle-native-fixture').map(p=>p.publicationHash);
  assert.ok((await client.listTools()).tools.some(t=>t.name==='companion_publish_commit'));
  assert.ok(!(await reader.listTools()).tools.some(t=>t.name==='companion_publish_commit'));
  await assert.rejects(()=>reader.callTool({name:'companion_pair_offer',arguments:mutation({kind:'browser'})}));
  const offer=await ok(client,'companion_pair_offer',mutation({kind:'browser'}));
  assert.equal(offer.pairingRequest.state,'awaiting-desktop');
  assert.equal(offer.pairing,undefined);
  assert.equal((await ok(client,'companion_pair_cancel',mutation({pairingId:offer.pairingRequest.id}))).pairingRequest.state,'cancelled');
  const begin=await ok(client,'companion_publish_begin',mutation({size:bytes.length}));uploadId=begin.uploadId;
  const wrong=await call(client,'companion_publish_chunk',mutation({uploadId,offset:1,base64:bytes.subarray(0,10).toString('base64')}));assert.equal(wrong.ok,false);
  for(let offset=0;offset<bytes.length;offset+=8192)await ok(client,'companion_publish_chunk',mutation({uploadId,offset,base64:bytes.subarray(offset,offset+8192).toString('base64')}));
  const state=await ok(client,'companion_inventory');const args=mutation({uploadId,saveAsLatest:true,selection:{expectedHostToken:state.host.snapshotToken,companionIds:[]}});
  const committed=await ok(client,'companion_publish_commit',args);uploadId=undefined;assert.equal(committed.selectionCommitted,true);assert.equal(committed.panelSaved.publicationHash,publication.publicationHash);
  assert.deepEqual(await ok(client,'companion_publish_commit',args),committed);
  const native=(await page.native({command:'companion_inventory'})).companions;assert.deepEqual(native.host.instances,committed.host.instances);assert.equal(native.host.snapshotToken,committed.host.snapshotToken);
  const stale=await call(client,'companion_prune',mutation({expectedHostToken:state.host.snapshotToken,hashes:[],panelIds:['toggle-native-fixture']}));assert.equal(stale.error.code,'revision_conflict');
  evidence.companionControls={readerScope:true,oneTimePairing:true,ownedChunkUpload:true,exactOffsets:true,guardedBulkSave:true,operationReplay:true,nativeUiAgrees:true,stalePruneRejected:true};
 }finally{
  try{
   if(uploadId)await call(client,'companion_publish_abort',mutation({uploadId})).catch(()=>{});
   if(client){const state=await ok(client,'companion_inventory');await page.native({command:'companion_prune',companion:{expectedHostToken:state.host.snapshotToken,hashes:retained,panelIds:['toggle-native-fixture']}});}
  }finally{await client?.close();await page.invokeMcp('mcp_credential_revoke',{id:credential.credential.id});}
 }
}

export async function companionPruneScenario({page,reader,writer,ok,call,mutation}) {
 const publication=JSON.parse(await readFile(new URL('../../crates/companion-service/tests/fixtures/compiled-toggle-publication.json',import.meta.url),'utf8'));
 const panelIds=['toggle-native-fixture'],hash=publication.publicationHash;
 const inventory=async()=> (await ok(reader,'companion_inventory')).host;
 const retained=state=>state.publications.some(row=>row.publicationHash===hash);
 assert.equal(retained(await inventory()),false,'The prune fixture requires isolated storage.');
 const bytes=Buffer.from(JSON.stringify(publication));
 const {uploadId}=await ok(writer,'companion_publish_begin',mutation({size:bytes.length}));
 for(let offset=0;offset<bytes.length;offset+=8192){
  await ok(writer,'companion_publish_chunk',mutation({uploadId,offset,base64:bytes.subarray(offset,offset+8192).toString('base64')}));
 }
 await ok(writer,'companion_publish_commit',mutation({uploadId,saveAsLatest:false}));
 const before=await inventory();
 assert.equal(retained(before),true);
 const args=mutation({panelIds,hashes:[],expectedHostToken:before.snapshotToken});
 const pending=await ok(writer,'companion_prune',args);
 assert.equal(pending.state,'awaiting-approval');
 assert.deepEqual(await ok(writer,'companion_prune',args),pending);
 assert.equal((await call(writer,'companion_prune',{...args,confirmed:true})).error.code,'invalid_arguments');
 assert.equal((await ok(writer,'operation_cancel',{operationId:args.operationId})).state,'cancelled');
 assert.deepEqual(await inventory(),before);
 await page.native({command:'companion_prune',companion:{panelIds,hashes:[],expectedHostToken:before.snapshotToken}});
 assert.equal(retained(await inventory()),false);
 return {requestedDesktopApproval:true,cancellationPreservedPublication:true,desktopPruneRemovedPublication:true};
}

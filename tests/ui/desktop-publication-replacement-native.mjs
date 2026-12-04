// Explicit test-only WSS -> active profile -> private Windows receiver boundary.
// Uses the profile-aware Compiled Designer Save sequence without moving OS
// focus to the portal while keys are held. Same-panel Save replaces the entire
// profile run: B's old holds retire too. This is not independent reassignment.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createHash,randomUUID} from 'node:crypto';
import {createServer} from 'node:net';
import {mkdir,readFile,writeFile,realpath} from 'node:fs/promises';
import {isAbsolute,relative,resolve,sep} from 'node:path';
import {nativePage,until} from '../../scripts/reactive/cdp.mjs';
import {nativeWorkers,receiverTarget,wssPeers} from './native/desktop-replacement-fixture.mjs';
import {synchronizePanel} from '../../src/lib/panel-actions.ts';
import {recoveryRecord} from './sqlite-recovery-record.mjs';

const enabled=process.env.OSG_DESKTOP_REPLACEMENT_NATIVE==='1'&&process.env.OSG_DESKTOP_NATIVE_INJECT==='1';
const canonical=value=>JSON.stringify(Array.isArray(value)?value.map(item=>JSON.parse(canonical(item))):value&&typeof value==='object'?Object.fromEntries(Object.keys(value).sort().map(key=>[key,JSON.parse(canonical(value[key]))])):value);
const port=(id,direction,contract)=>({id,name:id,direction,contract});
const keys=snapshot=>snapshot.observations.filter(event=>event.injectedMarker&&[256,257].includes(event.message)&&[30,48].includes(event.scanCode));
const edges=(snapshot,scan)=>keys(snapshot).filter(event=>event.scanCode===scan).map(event=>event.message);
async function freePort(){const server=createServer();await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));const port=server.address().port;await new Promise(resolve=>server.close(resolve));return port;}
function contains(parent,path){const child=relative(parent,path);return child&&child!=='..'&&!child.startsWith('..'+sep)&&!isAbsolute(child);}

test('saving a required-source Companion panel retires old holds before fresh input',{
 skip:!enabled,timeout:120000,
},async()=>{
 assert.equal(process.platform,'win32');
 assert.ok(process.env.OSG_PYTHON,'Select the verified Python executable for the real WSS helper');
 assert.ok(process.env.OSG_TEST_PYTHON,'Select the verified Python executable for independent SQLite receipts');
 assert.ok(isAbsolute(process.env.OSG_DESKTOP_REPLACEMENT_ARTIFACTS??''),'Use an absolute private artifact directory');
 const directory=resolve(process.env.OSG_DESKTOP_REPLACEMENT_ARTIFACTS);await mkdir(directory,{recursive:true});
 const database=await realpath(process.env.OSG_SQLITE_DATABASE??'');assert.ok(contains(await realpath(directory),database),'Database must belong to this isolated artifact directory');
 const page=await nativePage(),id=randomUUID(),names=[`replacement-a-${id}`,`replacement-b-${id}`];
 const evidence={scenario:'required-source same-panel Save replaces exactly one complete profile generation',requiredCompanionSources:true,independentOwnerRetentionClaimed:false,actualNativeCockpit:true,authoredWssInput:true,peerImplementation:'CA-verified manual-kind WSS protocol surrogate',actualBrowserRuntime:false,physicalHardware:false,gameObserved:false,cleanupProven:false,inputs:[],commands:[],checkpoints:{},cleanupErrors:[]};
 let receiver,peers,saved,preferences,applied=false,admitted=false,initial,primaryError,savePromise;
 const request=async(value,timeout)=>{
  const receipt={command:value.command,started:Date.now()};evidence.commands.push(receipt);
  try{
   const result=await page.evaluate(`window.__TAURI_INTERNALS__.invoke('gateway_request',{request:${JSON.stringify({...value,clientId:'desktop-publication-replacement-fixture'})}})`,timeout??(value.command==='companion_publish_commit'?45000:15000));
   receipt.finished=Date.now();assert.equal(result.ok,true,`${value.command}: ${result.error}`);return result.state;
  }catch(error){receipt.finished=Date.now();receipt.error=String(error);throw error;}
 };
 const companion=async(command,fields={})=>(await request({command,companion:fields})).companions;
 const profile=async()=>(await request({command:'profile_status'})).profiles.profileSession;
 const desktop=async()=>(await request({command:'profile_desktop_status'})).desktop;
 const activationTelemetry=async value=>{try{return(await request(value,1000)).profileActivation;}catch(error){(evidence.activationTelemetryErrors??=[]).push(String(error));return null;}};
 const record=async()=>writeFile(resolve(directory,'evidence.json'),JSON.stringify(evidence,null,2)+'\n');
 const publish=async publication=>{
  const data=Buffer.from(JSON.stringify({canonicalDocument:publication.canonicalDocument,publicationHash:publication.publicationHash,assets:publication.assets}));
  const {uploadId}=await companion('companion_publish_begin',{size:data.length});
  for(let offset=0;offset<data.length;offset+=8192)await companion('companion_publish_chunk',{uploadId,offset,bytes:[...data.subarray(offset,offset+8192)]});
  return companion('companion_publish_commit',{uploadId});
 };
 const selectedResource=async instance=>{
  let total=1;for(let offset=0;offset<total;offset+=128){
   const page=(await request({command:'profile_resources_list',offset,limit:128})).profileResources;total=page.total;assert.ok(total<=4096);
   for(const resource of page.resources.filter(row=>row.resourceType==='companion')){
    const detail=(await request({command:'profile_resources_inspect',resourceId:resource.id,offset:0,limit:128})).profileResources;
    if(detail.evidence.some(row=>row.kind==='companion-instance'&&row.value===instance)){
     assert.ok(detail.total<=128);return detail.ports.every(row=>row.current)?detail:null;
    }
   }
   assert.ok(page.resources.length||offset>=total,'Resource paging must advance');
  }return null;
 };
 const focused=async()=>{
  const snapshot=await until(()=>receiver.snapshot(),value=>value!==null&&value!==undefined,1000);
  assert.equal(snapshot.foregroundWindow,receiver.window,'Foreground changed: do not submit another authored input');
  assert.deepEqual(snapshot.identity,receiver.identity);assert.equal(snapshot.pointerTarget?.exactReceiver,true);assert.equal(snapshot.pointerTarget?.pid,receiver.identity.pid);
  assert.equal(snapshot.mouseButtonState?.available,true);return snapshot;
 };
 const sendInput=async(index,value)=>{
  await focused();const session=await peers.call({kind:'identity',name:names[index]});
  evidence.inputs.push({companion:names[index],session,value,at:Date.now()});
  await peers.call({kind:'input',name:names[index],changes:[{controlId:'flight-input-0',value}]});
 };
 try{
  const storage=await page.evaluate("window.__TAURI_INTERNALS__.invoke('persistence_status')");assert.equal((await realpath(storage.path)).toLowerCase(),database.toLowerCase());
  const before=await profile();assert.equal(before.state,'stopped');assert.equal(before.owner,null);assert.deepEqual(await nativeWorkers(),[]);
  preferences=await desktop();assert.equal(preferences.qualified,true);
  if(preferences.runtime){const backend=preferences.runtime.backend;assert.equal(backend.cleanupComplete,true);assert.equal(backend.uncertain,false);assert.equal(backend.inFlight,null);for(const field of ['held','possibleHeld','owners','runs'])assert.deepEqual(backend[field],[]);}
  initial=await companion('companion_status');assert.equal(initial.listener.configuredEnabled,false);assert.equal(initial.listener.enabled,false);
  assert.deepEqual(initial.host.clients,[]);assert.deepEqual(initial.host.instances,[]);
  admitted=true;
  await companion('companion_enable',{address:'127.0.0.1',advertisedHost:'127.0.0.1',port:await freePort(),discovery:false,expectedSettingsRevision:initial.listener.settingsRevision});
  peers=await wssPeers(request,process.env.OSG_PYTHON);
  // A-next retains A's stable panel ID, but must not advance its head yet.
  const fixture=JSON.parse(await readFile('scripts/fixtures/compiled-flight-publication.json','utf8'));
  const publications=['a','b','a-next'].map(suffix=>{
   const document=JSON.parse(fixture.canonicalDocument);document.ui.id=`desktop-replacement-${suffix==='a-next'?'a':suffix}-${id}`;document.ui.title=suffix;
   const canonicalDocument=canonical(document);return{canonicalDocument,publicationHash:'sha256:'+createHash('sha256').update(canonicalDocument).digest('hex'),assets:fixture.assets};
  });
  for(const publication of publications.slice(0,2))await publish(publication);
  for(let index=0;index<2;index++){
   await peers.call({kind:'pair',name:names[index]});
   await companion('companion_assign',{companionId:names[index],instanceId:names[index],publicationHash:publications[index].publicationHash});
   await peers.call({kind:'open',name:names[index],publication:publications[index]});
  }
  const paired=await companion('companion_status');evidence.peerKinds=names.map(name=>({companionId:name,kind:paired.host.clients.find(client=>client.companionId===name)?.kind}));
  assert.ok(evidence.peerKinds.every(row=>row.kind&&row.kind!=='browser'),'Manual pairing must not be recorded as actual browser runtime');
  receiver=await receiverTarget(process.env.OSG_DESKTOP_RECEIVER??resolve('crates/desktop-output/target/debug/examples/native_receiver.exe'),resolve(directory,'receiver.json'));
  const focus=await receiver.focus();assert.equal(focus.mouseButtonState?.swapButtons,false);assert.equal(focus.mouseButtonState?.leftButtonDown,false);
  await until(desktop,value=>value.recentApplication?.pid===receiver.identity.pid&&value.recentApplication.created===receiver.identity.created,10000);
  const captured=(await request({command:'profile_desktop_capture_application'})).desktop;
  assert.deepEqual(captured.recentApplication,receiver.identity);assert.ok(captured.capturedApplicationReference);
  await request({command:'profile_desktop_configure',enabled:true,scope:{kind:'application'}});
  saved=(await request({command:'profile_create',name:`Publication replacement ${id}`})).profiles.document;
  const resources=[],assignments=[],companionAssignments=[],bindings=[];
  for(let index=0;index<2;index++){
   const detail=await until(()=>selectedResource(names[index]),Boolean,10000),observed=detail.ports.find(row=>row.descriptor.id==='flight-input-0');
   assert.ok(observed?.current);const nodeId=`panel-${index}`,contract=observed.descriptor.contract;
   resources.push({id:nodeId,name:nodeId,kind:'companion',required:true,ports:[port('button','output',contract)]});
   assignments.push({resourceId:nodeId,sourceId:detail.resource.id,ports:[{profilePortId:'button',observedPortId:observed.descriptor.id,expectedContractHash:observed.contractHash}]});
   companionAssignments.push({resourceId:nodeId,panelId:JSON.parse(publications[index].canonicalDocument).ui.id,publicationHash:publications[index].publicationHash});
   bindings.push({id:`key-${index}`,from:{nodeId,portId:'button'},to:{nodeId:'desktop',portId:index?'key-b':'key-a'}});
   if(!index)bindings.push({id:'drag',from:{nodeId,portId:'button'},to:{nodeId:'desktop',portId:'drag'}});
  }
  const state={delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:false};
  const document={...saved,resources,bindings,companionAssignments,desktopOutputs:[{id:'desktop',name:'Private receiver',required:true,scope:{kind:'application',applicationReference:captured.capturedApplicationReference},
   ports:['key-a','key-b','drag'].map(id=>port(id,'input',state)),actions:[{portId:'key-a',action:{kind:'key-hold',key:4}},{portId:'key-b',action:{kind:'key-hold',key:5}},{portId:'drag',action:{kind:'mouse-hold',button:'left'}}]}]};
  saved=(await request({command:'profile_editor_save',document,assignments,expectedRevision:saved.revision})).profiles.document;
  evidence.profile={id:saved.id,revision:saved.revision};evidence.receiver={identity:receiver.identity,window:receiver.window};evidence.assignments=assignments;
  await focused();applied=true;
  const owner=(await request({command:'profile_apply',id:saved.id,expectedRevision:saved.revision,expectedActiveOwner:null})).profiles.profileSession.owner;assert.equal(owner.profileId,saved.id);
  evidence.owner=owner;evidence.journalKey=`profile-desktop-${owner.session}-${owner.generation}.json`;evidence.journalKeys=[evidence.journalKey];
  await until(async()=>{
   const status=await companion('companion_status'),sessions=await Promise.all(names.map(name=>peers.call({kind:'identity',name})));
   return names.every((name,index)=>{
    const row=status.host.instances.find(row=>row.instanceId===name),session=sessions[index];
    return row?.profileOwned===true&&row.connected&&row.armed&&session&&session.sessionId===row.sessionId&&session.generation===row.generation;
   });
  },Boolean,10000);
  await sendInput(0,true);await sendInput(1,true);
  const held=await until(()=>receiver.snapshot(),value=>value&&edges(value,30).at(-1)===256&&edges(value,48).at(-1)===256&&value.mouseButtonState?.leftButtonDown===true,10000);
  assert.equal(held.observations.filter(event=>event.injectedMarker&&event.message===513).length,1);
  const heldStatus=await until(desktop,value=>value.runtime?.backend.held.some(row=>row.kind==='mouse-button'&&row.button==='left')&&value.runtime.backend.held.filter(row=>row.kind==='key').length===2,10000);
  const oldA=await peers.call({kind:'identity',name:names[0]}),oldB=await peers.call({kind:'identity',name:names[1]});
  const actionIds=bindings.map(binding=>binding.id);
  const acknowledgements=heldStatus.runtime.outcomes.filter(row=>actionIds.includes(row.delivery?.actionId)&&row.acknowledgement?.confirmed>0);
  for(const action of actionIds)assert.ok(acknowledgements.some(row=>row.delivery.actionId===action&&row.acknowledgement.ok&&!row.acknowledgement.uncertain),`Missing successful native ${action} receipt`);
  const heldJournal=await recoveryRecord(database,'recovery-desktop',evidence.journalKey);assert.equal(heldJournal.payload.held.length,3);
  evidence.checkpoints.held={receiver:held,desktop:heldStatus,sessions:[oldA,oldB],journal:heldJournal};await record();
  await focused();
  // Ordinary Compiled Designer Save's exact profile-aware publication sequence.
  // No standalone companion_assign or portal focus change is used under holds.
  const commitsBefore=evidence.commands.filter(row=>row.command==='companion_publish_commit').length;
  evidence.activationBeforeSave=await activationTelemetry({command:'profile_activation_current'});
  evidence.saveState='pending';
  savePromise=synchronizePanel({document:JSON.parse(publications[2].canonicalDocument),publicationHash:publications[2].publicationHash,assets:publications[2].assets},[publications[0].publicationHash],companion,undefined,{reportApplication:true}).then(result=>{
   evidence.saveState='fulfilled';evidence.saveSettledAt=Date.now();evidence.saveReceipt={selectionCommitted:result.selectionCommitted,panelSaveApplication:result.panelSaveApplication,panelSaved:result.panelSaved};return result;
  },error=>{evidence.saveState='rejected';evidence.saveSettledAt=Date.now();evidence.saveError=String(error);throw error;});
  // Observe rejection while the one issued Save awaits current WSS baselines.
  // There is no retry of this mutation and no authored input before its receipt.
  void savePromise.catch(()=>{});
  const released=await until(async()=>{
   if(evidence.saveState==='rejected')throw Error(evidence.saveError);
   if(evidence.saveState==='fulfilled')assert.equal(evidence.saveReceipt.panelSaveApplication?.state,'applied',JSON.stringify(evidence.saveReceipt));
   return receiver.snapshot();
  },value=>value&&edges(value,30).at(-1)===257&&edges(value,48).at(-1)===257&&value.mouseButtonState?.leftButtonDown===false,10000);
  await focused();assert.deepEqual(edges(released,30),[256,257]);assert.deepEqual(edges(released,48),[256,257]);
  assert.deepEqual(released.observations.filter(event=>event.injectedMarker&&[513,514].includes(event.message)).map(event=>event.message),[513,514]);
  // Progress can transiently be absent. One quick diagnostic read must never
  // gate the required neutral baselines or the actual Save receipt.
  evidence.activationDuringSave=await activationTelemetry({command:'profile_activation_current'});
  const activationId=evidence.activationDuringSave?.activationId;
  // Reopen against the intended current publications while takeover can still
  // be awaiting their neutral baselines. Only transient assignment readiness
  // rejects may be retried; each attempt uses the ordinary authenticated wire.
  const reopened=[];for(let index=0;index<2;index++){
   reopened.push(await until(async()=>{await focused();try{return await peers.call({kind:'open',name:names[index],publication:publications[index?1:2]});}
    catch(error){if(!/Unknown controller instance|Assigned publication revision mismatch|Assigned publication is unavailable|Session is obsolete/.test(String(error)))throw error;return null;}},Boolean,10000));
  }
  assert.notEqual(reopened[0].sessionId,oldA.sessionId);assert.notEqual(reopened[1].sessionId,oldB.sessionId);
  evidence.checkpoints.neutralReopen={sessions:reopened,baselineAcknowledged:true};
  const replacement=await savePromise;
  if(activationId)evidence.activationAfterSave=await activationTelemetry({command:'profile_activation_status',activationId});
  assert.equal(evidence.commands.filter(row=>row.command==='companion_publish_commit').length,commitsBefore+1,'Save must issue exactly one commit');
  assert.equal(replacement.selectionCommitted,true);assert.equal(replacement.panelSaveApplication?.state,'applied',JSON.stringify(replacement.panelSaveApplication));
  const next=await until(profile,value=>value.owner?.profileId===owner.profileId&&value.owner.generation>owner.generation,10000),newOwner=next.owner;
  evidence.newOwner=newOwner;evidence.journalKeys.push(`profile-desktop-${newOwner.session}-${newOwner.generation}.json`);
  assert.equal(newOwner.session,owner.session);assert.equal(newOwner.generation,owner.generation+1,'Controlled required-source Save must create exactly one new run');assert.ok(newOwner.profileRevision>owner.profileRevision);
  const current=await companion('companion_status'),a=current.host.instances.find(row=>row.instanceId===names[0]),b=current.host.instances.find(row=>row.instanceId===names[1]);
  assert.equal(a.publicationHash,publications[2].publicationHash);assert.equal(b.publicationHash,publications[1].publicationHash);assert.equal(a.profileOwned,true);assert.equal(b.profileOwned,true);
  const stale=await peers.call({kind:'stale',name:names[0],session:oldA});assert.equal(stale.ok,false);
  const remaining=await desktop();assert.deepEqual(remaining.runtime.backend.held,[]);assert.equal(remaining.runtime.backend.uncertain,false);
  const replacedJournal=await recoveryRecord(database,'recovery-desktop',evidence.journalKey);assert.equal(replacedJournal.payload.cleanupComplete,true);for(const field of ['held','possibleHeld','owners','runs'])assert.deepEqual(replacedJournal.payload[field],[]);assert.equal(replacedJournal.payload.inFlight,null);
  evidence.checkpoints.replaced={receiver:released,instances:[a,b],desktop:remaining,journal:replacedJournal,staleReply:{ok:stale.ok,error:stale.error}};
  const neutral=await receiver.snapshot();assert.deepEqual(edges(neutral,30),[256,257]);assert.deepEqual(edges(neutral,48),[256,257]);assert.deepEqual((await desktop()).runtime.backend.held,[]);
  await sendInput(1,false);
  evidence.activationBeforeInspection=await activationTelemetry({command:'profile_activation_current'});
  evidence.checkpoints.neutralReopen.inspection=await until(async()=>(await request({command:'profile_runtime_inspect',owner:newOwner,nodeId:'panel-1',offset:0,limit:64})).profileInspection,
   value=>value?.ports.some(port=>port.endpoint.nodeId==='panel-1'&&port.endpoint.portId==='button'&&port.sample.status==='known'&&port.sample.value?.kind==='scalar'&&port.sample.value.value===false),10000);
  await sendInput(1,true);await until(()=>receiver.snapshot(),value=>value&&edges(value,48).filter(code=>code===256).length===2,10000);
  await sendInput(1,false);
  const final=await until(()=>receiver.snapshot(),value=>value&&edges(value,48).filter(code=>code===257).length===2,10000);
  assert.deepEqual(edges(final,30),[256,257]);assert.deepEqual(edges(final,48),[256,257,256,257]);
  assert.ok(keys(final).every(event=>event.foregroundWindow===receiver.window));assert.deepEqual((await profile()).owner,newOwner);evidence.checkpoints.freshIncomingInput=final;
  evidence.activationAfterFreshInput=await activationTelemetry({command:'profile_activation_current'});
 }catch(error){primaryError=error;evidence.failure=String(error);}
 finally{
  try{if(admitted){
   // This verified private database had no owner before our sole Apply. Stop
   // it directly on failure; a blocked status read must never delay cleanup.
   if(applied){evidence.safetyStop=(await request({command:'profile_stop'})).profiles.profileSession;assert.equal(evidence.safetyStop.owner,null);}
   assert.equal((await profile()).owner,null);
   const final=await desktop(),backend=final.runtime?.backend;
   if(applied){assert.ok(backend);assert.equal(backend.cleanupComplete,true);assert.equal(backend.uncertain,false);assert.equal(backend.inFlight,null);for(const field of ['held','possibleHeld','owners','runs'])assert.deepEqual(backend[field],[]);}
   assert.deepEqual(await nativeWorkers(),[]);
   evidence.finalDesktop=final;
   if(backend?.journalOwner){const key=`profile-desktop-${backend.journalOwner.session}-${backend.journalOwner.generation}.json`;evidence.journalKeys??=[];if(!evidence.journalKeys.includes(key))evidence.journalKeys.push(key);}
   evidence.finalJournals=[];for(const key of evidence.journalKeys??[]){const journal=await recoveryRecord(database,'recovery-desktop',key);assert.ok(journal?.payload);assert.equal(journal.payload.cleanupComplete,true);assert.equal(journal.payload.uncertain,false);assert.equal(journal.payload.inFlight,null);for(const field of ['held','possibleHeld','owners','runs'])assert.deepEqual(journal.payload[field],[]);evidence.finalJournals.push({key,...journal});}
   for(const name of names)if(peers){try{await peers.call({kind:'close',name});}catch{}const state=await companion('companion_status');if(state.host.clients.some(row=>row.companionId===name))await companion('companion_revoke',{companionId:name});}
   if(saved){const latest=(await request({command:'profile_get',id:saved.id})).profiles.document;await request({command:'profile_delete',id:saved.id,expectedRevision:latest.revision});}
   if(initial){const state=await companion('companion_status');if(state.listener.enabled)await companion('companion_disable',{expectedSettingsRevision:state.listener.settingsRevision});}
   if(preferences)await request({command:'profile_desktop_configure',enabled:preferences.enabled,scope:preferences.scope});
   evidence.cleanupProven=true;
  }}catch(error){evidence.cleanupErrors.push(String(error));}
  if(peers)await peers.close().catch(error=>evidence.cleanupErrors.push(String(error)));
  evidence.receiverRetainedForRootCleanup=Boolean(receiver&&!evidence.cleanupProven);
  if(receiver){if(evidence.cleanupProven)await receiver.close().catch(error=>{evidence.cleanupErrors.push(String(error));evidence.receiverRetainedForRootCleanup=true;receiver.retain();});else receiver.retain();}
  await record();page.close();
 }
 if(primaryError)throw primaryError;
 assert.equal(evidence.cleanupProven,true,JSON.stringify(evidence.cleanupErrors));assert.deepEqual(evidence.cleanupErrors,[]);
});

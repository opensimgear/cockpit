import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import * as runtime from 'svelte/internal/client';
import {loadModules} from '../test-module-loader.mjs';
import {createCompanionSettingsAutosave} from '../companion-settings.ts';
import {newPairingConnected} from '../companion-pairing.ts';
import * as screen from '../companion-screen.ts';
import * as firmware from '../companion-firmware.ts';
const modules=await loadModules(['./companion-presence/model','./companion-presence/pairing']);
const {CompanionPresenceModel}=modules.get('./companion-presence/model');
const file=new URL('../CompanionConnections.svelte',import.meta.url),turn=()=>new Promise(setImmediate),plain=value=>JSON.parse(JSON.stringify(value));
const payload=(patch={})=>({ready:true,error:null,renderProfiles:[],host:{clients:[{companionId:'browser-a',name:'Browser',kind:'browser',connected:true,sessionConnected:true,transports:['network']}],pending:[],instances:[]},firmware:{},usb:{connected:false,devices:[]},pairingReviewable:false,pairingRevision:'0',...patch});
function deferred(){let resolve;const promise=new Promise(yes=>resolve=yes);return{promise,resolve};}
async function harness({send}={}){
 const source=(await readFile(file,'utf8')).split('</script>')[0]+`capture({send,openPair,offer,cancel,reviewPairingRequest,showCompanion,showMain,edit,scheduleSettings,flush:()=>settingsAutosave.flush(),setName(value){editedName=value;},get state(){return{hostState,rosterCurrent,selectedId,editedName,pairingOpen,stagedPairingId,pairingRequest,pairing,kind,busy};}});</script>`;
 const {js}=compile(source,{filename:file.pathname,generate:'client'}),exports={},entries=[],cached=new Map(),requests=[],notices=[],mounts=[],timers=new Map();let handlers,clock=1000,nextTimer=0;
 let current=payload(),intent={id:'private-intent',kind:'mobile',state:'awaiting-desktop',ttlMs:60000};
 const document=new EventTarget();document.hidden=false;const active=runtime.state(true);
 const observations={subscribe(topic,listener){const entry={topic,listener,closed:false};entries.push(entry);listener(cached.get(topic)??{status:'connecting'});return()=>entry.closed=true;}};
 const model=new CompanionPresenceModel(observations),background=model.subscribe(()=>{});
 const visible={};vm.runInNewContext(ts.transpileModule(await readFile(new URL('../visible-observation.ts',import.meta.url),'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports:visible,document});
 function publish(topic,state){cached.set(topic,state);for(const entry of entries)if(entry.topic===topic&&!entry.closed)entry.listener(state);runtime.flush();}
 vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{
  exports,document,Set,Map,structuredClone,Date:class extends Date{static now(){return clock;}},clearTimeout:id=>timers.delete(id),
  window:{setTimeout(callback,delay){const id=++nextTimer;timers.set(id,{callback,delay});return id;},confirm:()=>true},capture:value=>handlers=value,
  require(name){
   if(name==='svelte/internal/client')return runtime;
   if(name==='svelte/internal/disclose-version')return{};
   if(name==='svelte')return{onMount(callback){mounts.push(callback());},untrack:runtime.untrack};
   if(name.endsWith('.svelte'))return{default(){}};
   if(name==='./visible-observation')return visible;
   if(name==='./companion-observations')return{companionObservations:()=>observations};
   if(name==='./companion-presence/shared')return{observeCompanionPresence:listener=>model.subscribe(listener)};
   if(name==='./companion-presence/pairing')return modules.get('./companion-presence/pairing');
   if(name==='./companion-settings')return{createCompanionSettingsAutosave};
   if(name==='./companion-pairing')return{newPairingConnected};
   if(name==='./companion-screen')return screen;
   if(name==='./companion-firmware')return firmware;
   if(name==='./companion-messages')return{companionMessages:()=>[]};
   if(name==='./notifications')return{notify:(...args)=>notices.push(args)};
   if(name==='@tauri-apps/api/core')return{invoke:async()=>{}};
   if(name==='./gateway')return{gatewayRequest:async request=>{
    requests.push(plain(request));if(send)return{companions:await send(request)};
    if(request.command==='companion_pairing_intent')return{companions:{pairingRequest:plain(intent)}};
    if(request.command==='companion_pair_offer')return{companions:{pairing:{browserUrl:'https://private/#offer',manualPayload:'private',qrMatrix:['1'],ttlMs:60000}}};
    if(request.command==='companion_pair_cancel')return{companions:{pairingRequest:null}};
    if(request.command==='companion_status')return{companions:{...plain(current),host:{...plain(current.host),snapshotToken:'private-guard'}}};
    return{companions:{host:{clients:[]}}};
   }};
   throw Error(name);
  },
 });
 let stop;runtime.flush(()=>{stop=runtime.effect_root(()=>runtime.render_effect(()=>exports.default({}, {get active(){return runtime.get(active);},openSettings(){}})));});await turn();
 return{handlers,requests,notices,entries,
  async presence(value=payload()){current=value;publish('companion.presence',{status:'ready',frame:{topic:'companion.presence',source:'companion-host',kind:'snapshot',payload:value}});await turn();runtime.flush();},
  async listener(enabled=true){publish('companion.listener',{status:'ready',frame:{topic:'companion.listener',source:'companion-listener',kind:'snapshot',payload:{listener:{enabled,settingsRevision:1}}}});await turn();runtime.flush();},
  async lose(){publish('companion.presence',{status:'lost',error:'Disconnected'});await turn();},
  async hide(value){document.hidden=value;document.dispatchEvent(new Event('visibilitychange'));runtime.flush();await turn();runtime.flush();},
  async active(value){runtime.set(active,value);runtime.flush();await turn();},
  intent(value){intent=value;},advance(ms){clock+=ms;},
  close(){mounts.forEach(stop=>stop?.());stop();background();},
 };
}
test('visible, hidden and reopened roster uses shared public state while preserving unsaved edits and explicit autosave preflight',async()=>{
 const h=await harness();try{
  await h.presence();await h.listener();assert.equal(h.handlers.state.rosterCurrent,true);assert.equal(h.requests.length,0);
  h.handlers.edit(h.handlers.state.hostState.host.clients[0]);h.handlers.setName('Unsaved name');h.handlers.scheduleSettings('name',60000);
  await h.hide(true);assert.equal(h.handlers.state.rosterCurrent,false);
  const changed=payload();changed.host.clients[0].connected=false;changed.host.clients[0].name='Remote name';await h.presence(changed);
  assert.equal(h.requests.length,0);await h.hide(false);assert.equal(h.handlers.state.hostState.host.clients[0].name,'Remote name');assert.equal(h.handlers.state.editedName,'Unsaved name');
  await h.handlers.flush();assert.deepEqual(h.requests.map(r=>r.command),['companion_status','companion_update']);
  await h.lose();assert.equal(h.handlers.state.hostState.host,undefined);await h.presence(changed);assert.equal(h.handlers.state.rosterCurrent,true);
 }finally{h.close();}
});
test('late explicit command replies cannot overwrite a fresher retained roster',async()=>{
 const gate=deferred(),h=await harness({send:()=>gate.promise});try{
  await h.presence();const reading=h.handlers.send('companion_status');const next=payload();next.host.clients[0].name='Current source';await h.presence(next);
  gate.resolve({host:{clients:[{companionId:'browser-a',name:'Old command'}],snapshotToken:'guard'}});const result=await reading;
  assert.equal(result.host.snapshotToken,'guard');assert.equal(h.handlers.state.hostState.host.clients[0].name,'Current source');
 }finally{h.close();}
});
test('private pairing is read only after Review and relevant active intent revision changes',async()=>{
 const h=await harness();try{
  await h.presence(payload({pairingReviewable:true,pairingRevision:'1'}));await h.listener();assert.equal(h.requests.length,0);
  h.handlers.reviewPairingRequest();await turn();runtime.flush();assert.equal(h.requests.length,1);assert.equal(h.requests[0].command,'companion_pairing_intent');assert.deepEqual(h.requests[0].companion,{});
  assert.equal(h.handlers.state.stagedPairingId,'private-intent');assert.equal(h.handlers.state.pairingOpen,true);
  const unrelated=payload({pairingReviewable:true,pairingRevision:'1'});unrelated.host.clients[0].name='Changed roster';await h.presence(unrelated);assert.equal(h.requests.length,1);
  h.intent({id:'private-intent',kind:'mobile',state:'presented',ttlMs:50000,responder:{name:'Private responder'}});await h.presence(payload({pairingRevision:'2'}));
  assert.equal(h.requests.length,2);assert.equal(h.handlers.state.pairingRequest.responder.name,'Private responder');assert.equal(h.handlers.state.pairingOpen,true);
  h.intent({id:'replacement',kind:'mobile',state:'awaiting-desktop',ttlMs:50000});await h.presence(payload({pairingReviewable:true,pairingRevision:'3'}));
  assert.equal(h.handlers.state.pairingOpen,false);assert.equal(h.requests.length,3);await h.presence(payload({pairingReviewable:true,pairingRevision:'4'}));assert.equal(h.requests.length,3);
 }finally{h.close();}
});
test('a private Review reply after retirement cannot reopen or authorize the old dialog',async()=>{
 const gate=deferred(),h=await harness({send:()=>gate.promise});try{
  await h.presence(payload({pairingReviewable:true,pairingRevision:'1'}));h.handlers.reviewPairingRequest();await turn();await h.hide(true);
  gate.resolve({pairingRequest:{id:'old-private',kind:'mobile',state:'awaiting-desktop',ttlMs:5000}});await turn();await h.hide(false);
  assert.equal(h.handlers.state.pairingOpen,false);assert.equal(h.handlers.state.stagedPairingId,'');assert.equal(h.requests.length,1);
 }finally{h.close();}
});
test('ordinary browser pairing retains local expiry behavior without hidden or passive roster reads',async()=>{
 const h=await harness();try{
  await h.presence();await h.listener();h.handlers.openPair('browser');runtime.flush();await turn();runtime.flush();assert.equal(h.requests.filter(r=>r.command==='companion_pair_offer').length,1);
  await h.hide(true);h.advance(60001);await h.presence();assert.equal(h.requests.length,1);
  await h.hide(false);await turn();runtime.flush();assert.equal(h.requests.filter(r=>r.command==='companion_pair_offer').length,2);
  assert.equal(h.requests.some(r=>['companion_status','companion_inventory','companion_pairing_intent'].includes(r.command)),false);
 }finally{h.close();}
});

test('a staged private reread retired while hidden is reissued on identical reveal revision',async()=>{
 const old=deferred();let count=0;
 const h=await harness({send:request=>request.command==='companion_pairing_intent'
  ? (++count===1?{pairingRequest:{id:'staged',kind:'mobile',state:'awaiting-desktop',ttlMs:60000}}:count===2?old.promise:{pairingRequest:null}):{}});
 try{
  await h.presence(payload({pairingReviewable:true,pairingRevision:'1'}));h.handlers.reviewPairingRequest();await turn();runtime.flush();
  assert.equal(h.handlers.state.stagedPairingId,'staged');
  await h.presence(payload({pairingRevision:'2'}));assert.equal(count,2);await h.hide(true);await h.hide(false);await turn();runtime.flush();
  assert.equal(count,3);assert.equal(h.handlers.state.pairingOpen,false);
  old.resolve({pairingRequest:{id:'staged',kind:'mobile',state:'presented',ttlMs:50000}});await turn();runtime.flush();
  assert.equal(h.handlers.state.pairingOpen,false);assert.equal(h.handlers.state.stagedPairingId,'');
 }finally{h.close();}
});
test('an initial explicit Review reply is fenced when its public pairing revision changes',async()=>{
 const old=deferred();let count=0;
 const h=await harness({send:()=>++count===1?old.promise:{pairingRequest:{id:'new-intent',kind:'mobile',state:'awaiting-desktop',ttlMs:60000}}});
 try{
  await h.presence(payload({pairingReviewable:true,pairingRevision:'1'}));h.handlers.reviewPairingRequest();await turn();
  await h.presence(payload({pairingReviewable:true,pairingRevision:'2'}));old.resolve({pairingRequest:{id:'old-intent',kind:'mobile',state:'awaiting-desktop',ttlMs:60000}});await turn();runtime.flush();
  assert.equal(h.handlers.state.pairingOpen,false);assert.equal(h.handlers.state.stagedPairingId,'');assert.equal(count,1);
  h.handlers.reviewPairingRequest();await turn();runtime.flush();assert.equal(h.handlers.state.stagedPairingId,'new-intent');assert.equal(count,2);
 }finally{h.close();}
});
test('a staged browser offer accepted across hide is privately revalidated and recovered without another offer',async()=>{
 const offer=deferred();let intent={id:'staged-browser',kind:'browser',state:'awaiting-desktop',ttlMs:60000},offers=0,intentReads=0,cancels=0;
 const h=await harness({send:request=>{
  if(request.command==='companion_pairing_intent'){intentReads++;return{pairingRequest:plain(intent)};}
  if(request.command==='companion_pair_offer'){offers++;assert.equal(request.companion.pairingId,'staged-browser');intent={...intent,state:'presented',ttlMs:30000};return offer.promise;}
  if(request.command==='companion_pair_cancel'){cancels++;assert.equal(request.companion.pairingId,'staged-browser');return{pairingRequest:null};}
  throw Error(request.command);
 }});
 try{
  await h.presence(payload({pairingReviewable:true,pairingRevision:'1'}));await h.listener();h.handlers.reviewPairingRequest();await turn();runtime.flush();await turn();
  assert.equal(offers,1);await h.hide(true);await h.presence(payload({pairingRevision:'2'}));
  offer.resolve({pairingRequest:plain(intent),pairing:{browserUrl:'https://private/#retained-offer',manualPayload:'private',qrMatrix:['1'],ttlMs:60000}});await turn();runtime.flush();
  assert.equal(h.handlers.state.pairing,undefined);assert.equal(intentReads,1);assert.equal(offers,1,'Hidden view cannot generate another offer');
  await h.hide(false);await turn();runtime.flush();assert.equal(intentReads,2);assert.equal(offers,1);assert.equal(h.handlers.state.pairing.browserUrl,'https://private/#retained-offer');
  await h.handlers.cancel();assert.equal(cancels,1);assert.equal(h.handlers.state.pairingOpen,false);assert.equal(h.handlers.state.pairing,undefined);
 }finally{h.close();}
});

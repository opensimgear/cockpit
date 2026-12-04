import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {loadModules} from '../test-module-loader.mjs';
const modules=await loadModules(['./companion-presence/model','./companion-presence/pairing']);
const {CompanionPresenceModel,captureCompanionPresence}=modules.get('./companion-presence/model');
const {capturePairingIntent}=modules.get('./companion-presence/pairing');
const client=(patch={})=>({companionId:'browser-a',name:'Browser',kind:'browser',connected:true,sessionConnected:true,transports:['network'],...patch});
const payload=(patch={})=>({ready:true,error:null,renderProfiles:[],host:{clients:[client()],pending:[],instances:[]},firmware:{},usb:{connected:false,devices:[]},pairingReviewable:false,pairingRevision:'0',...patch});
const state=value=>({status:'ready',frame:{topic:'companion.presence',source:'companion-host',kind:'snapshot',payload:value}});
const profile=JSON.parse(await readFile(new URL('../../../apps/companion-esp32/test/render-profiles.json',import.meta.url),'utf8')).valid[0];

test('indexed renderer profiles expand across clients, firmware and USB without changing the public roster shape',()=>{
 const source=payload({renderProfiles:[profile],host:{clients:[client({renderProfile:0})],pending:[],instances:[]},firmware:{screen:{version:'1',renderProfile:0}},usb:{connected:true,devices:[{connected:true,device:{renderProfile:0}}]}});
 const result=captureCompanionPresence(state(source)).value;
 assert.deepEqual(JSON.parse(JSON.stringify(result.host.clients[0].renderProfile)),profile);
 assert.equal(result.host.clients[0].renderProfile,result.firmware.screen.renderProfile);
 assert.equal(result.host.clients[0].renderProfile,result.usb.devices[0].device.renderProfile);
 assert.ok(Object.isFrozen(result.host.clients[0].renderProfile));assert.equal(result.renderProfiles,undefined);
 for(const index of [-1,1,1.2,'0',{},true]){
  for(const mutate of [value=>value.host.clients[0].renderProfile=index,value=>value.firmware.screen.renderProfile=index,value=>value.usb.devices[0].device.renderProfile=index]){
   const bad=structuredClone(source);mutate(bad);assert.throws(()=>captureCompanionPresence(state(bad)));
  }
 }
 for(const renderProfiles of [undefined,null,{},[{}],[profile,profile],Array(97).fill(profile)])assert.throws(()=>captureCompanionPresence(state({...source,renderProfiles})));
 const reordered=Object.fromEntries(Object.entries(profile).reverse());assert.throws(()=>captureCompanionPresence(state({...source,renderProfiles:[profile,reordered]})));
 assert.throws(()=>captureCompanionPresence(state({...source,renderProfiles:[]})));
});

test('public roster captures connected, offline, renderer diagnostics and physical USB/wifi capabilities without action data',()=>{
 const usb={connected:true,ready:true,port:'COM7',stage:'Connected',device:{companionId:'screen',name:'Screen',boardProfile:'existing-board',firmwareVersion:'1.2.3',connectionMode:'serial',wifiPasswordSaved:true,status:'ready',setupSaved:true},recovery:{phase:'recovered',attempt:1,message:'Ready'}};
 const source=payload({host:{clients:[client(),client({companionId:'screen',kind:'esp32',connected:false,sessionConnected:false,transports:[],screen:{width:800,height:480},renderProfileError:'Profile unavailable',panelError:'Panel failed',connectionStatus:'Reconnect',operation:{phase:'opening',instanceId:'instance',publicationHash:'hash'}})],
  pending:[{key:'sha256:'+'a'.repeat(64),name:'Pairing responder',approved:false}],instances:[{instanceId:'instance',sourceId:'instance',companionId:'screen',name:'Radio',publicationHash:'hash',connected:true,armed:true,transport:'usb',sessionId:'public-session',generation:'1',profileOwned:false}]},
  firmware:{screen:{version:'1.2.3',profile:'existing-board',connectionMode:'wifi',width:800,height:480}},usb:{connected:true,devices:[usb]}});
 const result=captureCompanionPresence(state(source));assert.equal(result.status,'ready');assert.equal(result.value.usb.devices[0].device.wifiPasswordSaved,true);
 assert.equal(result.value.host.clients[1].screen.width,800);assert.equal(result.value.firmware.screen.connectionMode,'wifi');assert.ok(Object.isFrozen(result.value.host.clients));
 source.host.clients[0].name='Changed';assert.equal(result.value.host.clients[0].name,'Browser');
});
test('one decoded exact topic is shared, loss withdraws all consumers and final retirement requires a fresh baseline',()=>{
 let listener,opens=0,closes=0;const observations={subscribe(topic,receive){assert.equal(topic,'companion.presence');opens++;listener=receive;receive({status:'connecting'});return()=>closes++;}};
 const model=new CompanionPresenceModel(observations),first=[],second=[];const a=model.subscribe(value=>first.push(value));listener(state(payload()));
 const b=model.subscribe(value=>second.push(value));assert.equal(opens,1);assert.equal(second[0],first.at(-1));assert.ok(Object.isFrozen(second[0]));
 listener({status:'lost',error:'Disconnected'});assert.equal(first.at(-1).value,undefined);assert.equal(second.at(-1).status,'lost');
 a();assert.equal(closes,0);b();assert.equal(closes,1);const c=model.subscribe(value=>first.push(value));assert.equal(opens,2);assert.equal(first.at(-1).status,'connecting');c();
});
test('malformed public snapshots and private fields cannot authorize a roster or leak caller intent',()=>{
 const source=payload();
 for(const value of [null,{},[],{...source,ready:1},{...source,error:'Unexpected'},{...source,pairingRevision:'01'},{...source,pairingRevision:'-1'},
  {...source,pairingReviewable:1},{...source,host:{}},{...source,host:{...source.host,publications:[]}},{...source,firmware:[]},{...source,usb:{connected:false,devices:null}},
  {...source,host:{...source.host,clients:[client({token:'secret'})]}},
  {...source,host:{...source.host,clients:[client({operation:{token:'nested-secret'}})]}},
  {...source,host:{...source.host,clients:[client({connected:1})]}},
  {...source,host:{...source.host,clients:[client(),client()]}},
  {...source,host:{...source.host,pending:[{requestId:'private-id',name:'Request',approved:false}]}},
  {...source,usb:{connected:true,devices:[{connected:true,device:{ssid:'Private network'}}]}},
  {...source,host:{...source.host,clients:[client({name:'x'.repeat(61*1024)})]}}])assert.throws(()=>captureCompanionPresence(state(value)));
 for(const patch of [{topic:'other'},{source:'other'},{kind:'loss'}])assert.throws(()=>captureCompanionPresence({...state(source),frame:{...state(source).frame,...patch}}));
 const pending=payload({ready:false,host:{clients:[],pending:[],instances:[]}});assert.equal(captureCompanionPresence(state(pending)).status,'connecting');
 assert.equal(captureCompanionPresence(state({...pending,error:'Storage unavailable'})).status,'error');assert.throws(()=>captureCompanionPresence(state({...pending,host:source.host})));
});
test('a broken public callback cannot prevent independent consumers or recovery from a malformed delivery',()=>{
 let emit;const model=new CompanionPresenceModel({subscribe(_topic,listener){emit=listener;listener({status:'connecting'});return()=>{};}}),received=[];
 const stop=model.subscribe(()=>{throw Error('Renderer failed');}),other=model.subscribe(value=>received.push(value));emit(state({}));assert.equal(received.at(-1).status,'error');emit(state(payload()));assert.equal(received.at(-1).status,'ready');stop();other();
});
test('private pairing receipts are explicit, bounded and never treated as public pending-row credentials',()=>{
 const request={id:'private-intent',kind:'browser',state:'awaiting-desktop',ttlMs:1000,responder:{name:'Private responder'}};
 assert.deepEqual(capturePairingIntent({pairingRequest:request}),request);assert.equal(capturePairingIntent({pairingRequest:null}),null);
 for(const pairingRequest of [undefined,{}, {...request,id:''},{...request,id:'x'.repeat(129)},{...request,kind:'other'},{...request,state:'other'},{...request,ttlMs:-1},{...request,ttlMs:1.2}])assert.throws(()=>capturePairingIntent({pairingRequest}));
});

test('the public singleton shares its decoder while error recovery opens a fresh subscription',async()=>{
 let opens=0,closes=0,emit;const provided=new Map([['./companion-observations',{companionObservations:()=>({subscribe(_topic,listener){opens++;emit=listener;listener({status:'connecting'});return()=>closes++;}})}]]);
 const shared=(await loadModules(['./companion-presence/shared'],provided)).get('./companion-presence/shared'),received=[];
 const first=shared.observeCompanionPresence(value=>received.push(value));emit(state(payload()));
 const second=shared.observeCompanionPresence(()=>{});assert.equal(opens,1);
 emit(state({}));const third=shared.observeCompanionPresence(()=>{});assert.equal(opens,2);assert.equal(closes,1);
 emit(state(payload()));assert.equal(received.at(-1).status,'ready');first();second();third();assert.equal(closes,2);
});

test('a held staged offer requires the same current receipt and cannot extend either expiry',()=>{
 const {StagedPairingOffer}=modules.get('./companion-presence/pairing'),held=new StagedPairingOffer();
 const request={id:'a',kind:'browser',state:'presented',ttlMs:100},pairing={manualPayload:'private',qrMatrix:[],ttlMs:100};
 assert.equal(held.accept('a',request,0),undefined);
 assert.equal(held.capture('a',{pairingRequest:{...request,id:'b'},pairing},0),false);
 assert.equal(held.capture('a',{pairingRequest:request,pairing:{...pairing,ttlMs:0}},0),false);
 assert.equal(held.capture('a',{pairingRequest:request,pairing},0),true);
 assert.equal(held.accept('a',{...request,state:'awaiting-desktop'},1),undefined);assert.equal(held.has('a'),true);
 assert.equal(held.accept('a',{...request,ttlMs:5},10).expires,15);
 held.capture('a',{pairingRequest:request,pairing},0);assert.equal(held.accept('a',request,101),undefined);
 held.capture('a',{pairingRequest:request,pairing},0);assert.equal(held.accept('a',{...request,id:'b'},1),undefined);assert.equal(held.has('a'),false);
 held.capture('a',{pairingRequest:request,pairing},0);assert.equal(held.accept('a',request,10).expires,100);
});

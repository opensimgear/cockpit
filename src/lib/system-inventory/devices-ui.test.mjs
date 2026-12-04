import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import * as client from 'svelte/internal/client';
import {loadModules} from '../test-module-loader.mjs';
const helpers=(await loadModules(['./system-inventory'])).get('./system-inventory');
const file=new URL('../SystemDevices.svelte',import.meta.url),turn=()=>new Promise(setImmediate);
const transpile=source=>ts.transpileModule(source,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;
function deferred(){let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return{promise,resolve,reject};}
async function harness({active=false,send=async()=>({systemInventory:{}})}={}){
 const source=(await readFile(file,'utf8')).split('</script>')[0]+`capture({refresh,restoreNavigation,getNavigation,showInventory,get error(){return error;},get busy(){return busy;}});</script>`;
 const {js}=compile(source,{filename:file.pathname,generate:'client'}),exports={},entries=[],requests=[],changes=[],mounts=[],models=[];
 const document=new EventTarget();document.hidden=false;
 const visible={};vm.runInNewContext(transpile(await readFile(new URL('../visible-observation.ts',import.meta.url),'utf8')),{exports:visible,document});
 const activeState=client.state(active);let handlers;
 class Observations{owned=[];subscribe(topic,listener){const entry={topic,listener,closed:false};entries.push(entry);this.owned.push(entry);listener({status:'connecting'});return()=>entry.closed=true;}close(){this.owned.forEach(entry=>entry.closed=true);}}
 class Controller{
  snapshot={components:[],diagnostics:[],observedAt:0};native=[];refreshes=0;
  constructor(options){this.options=options;models.push(this);}
  async refresh(){this.refreshes++;return this.snapshot;}
  async workspaceChanged(){}async rememberedChanged(){}async observeResources(){}async refreshCompanions(){}loseCompanions(){}async refreshUsb(){}loseUsb(){}
  async observeCompanions(){}async observeCompanionListener(){}
  async observeNative(state){this.native.push(state);this.options.onChange(this.snapshot);}
  dispose(){this.closed=true;}
 }
 vm.runInNewContext(transpile(js.code),{exports,document,window:{matchMedia:()=>({matches:false,addEventListener(){},removeEventListener(){}})},capture:value=>handlers=value,require(name){
  if(name==='svelte/internal/client')return{...client,props_id:()=> 'device-filter'};
  if(name==='svelte/internal/disclose-version')return{};
  if(name==='svelte')return{onMount(callback){mounts.push(callback());},untrack:client.untrack};
  if(name==='./persistence/inventory-storage')return{inventoryStorage:{}};
  if(name==='./persistence/ui-preferences')return{uiPreference:()=>({get:()=>({revision:0}),subscribe(callback){callback({revision:0,ready:true,value:'list'});return()=>{};}})};
  if(name==='./system-inventory-providers')return{SystemInventoryController:Controller,integrationGameId:()=>undefined};
  if(name==='./system-inventory')return helpers;
  if(name==='./system-device-icons')return{};
  if(name==='./visible-observation')return visible;
  if(name==='./companion-observations')return{companionObservations:()=>new Observations()};
  if(name==='./companion-presence/shared')return{observeCompanionPresence:listener=>new Observations().subscribe('companion.presence',listener)};
  if(name==='./streams/shared')return{SharedObservations:Observations};
  if(name==='./profile-resources-shared')return{observeProfileResources:()=>()=>{}};
  if(name==='./gateway')return{gatewayRequest:async request=>{requests.push(request);return send(request);}};
  if(name==='svelte/transition'||name.endsWith('.svelte'))return{default(){}};
  throw Error(name);
 }});
 let stop;client.flush(()=>{stop=client.effect_root(()=>client.render_effect(()=>exports.default({}, {
  get active(){return client.get(activeState);},entries:[],openModule(){},openCompanions(){},openIntegration(){},gatewayDetails(){},oninventory:value=>changes.push(value),
 })));});await turn();
 return{handlers,requests,models,entries,changes,
  async active(value){client.set(activeState,value);client.flush();await turn();},
  async hide(value){document.hidden=value;document.dispatchEvent(new Event('visibilitychange'));client.flush();await turn();},
  async emit(state){entries.find(entry=>entry.topic==='system.inventory').listener(state);client.flush();await turn();},
  close(){mounts.forEach(stop=>stop?.());stop();},
 };
}
test('SystemDevices keeps native topology attached off-screen and forwards source states without inventory getters',async()=>{
 const h=await harness();try{
  assert.ok(h.entries.some(entry=>entry.topic==='system.inventory'&&!entry.closed));assert.equal(h.requests.length,0);
  await h.emit({status:'ready'});assert.equal(h.models[0].native.length,2);assert.equal(h.changes.length,2);
  await h.active(true);await h.active(false);await h.hide(true);
  await h.emit({status:'lost',error:'Disconnected'});
  assert.equal(h.models[0].native.at(-1).status,'lost');assert.equal(h.entries.find(entry=>entry.topic==='system.inventory').closed,false);
  assert.equal(h.requests.length,0);assert.equal(h.changes.length,3,'Sidebar inventory remains current on hidden main views');
  h.handlers.restoreNavigation('virtual:vjoy:1');assert.equal(h.handlers.getNavigation(),'virtual:vjoy:1');h.handlers.showInventory();assert.equal(h.handlers.getNavigation(),null);
 }finally{h.close();}
});
test('explicit Devices Refresh requests native inspection while source commits fence delayed command errors',async()=>{
 const gate=deferred(),h=await harness({active:true,send:()=>gate.promise});try{
  const refreshing=h.handlers.refresh(true);assert.deepEqual(JSON.parse(JSON.stringify(h.requests[0])),{command:'system_inventory',refresh:true,limit:1});
  await h.emit({status:'ready'});gate.reject(Error('Obsolete inspection failure'));await refreshing;
  assert.equal(h.handlers.error,'');assert.equal(h.handlers.busy,false);assert.equal(h.models[0].refreshes,1,'Failed explicit command cannot inject its rows into controller');
 }finally{h.close();}
});
test('a Devices refresh retired by navigation or background cannot affect reopened controls',async()=>{
 for(const hide of [true,false]){
  const gate=deferred(),h=await harness({active:true,send:()=>gate.promise});try{
   const refreshing=h.handlers.refresh(true);
   if(hide){await h.hide(true);await h.hide(false);}else{await h.active(false);await h.active(true);}
   gate.reject(Error('Retired failure'));await refreshing;assert.equal(h.handlers.error,'');assert.equal(h.handlers.busy,false);
  }finally{h.close();}
 }
});

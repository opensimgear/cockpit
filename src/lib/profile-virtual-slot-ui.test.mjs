import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import * as client from 'svelte/internal/client';
import {loadModules} from './test-module-loader.mjs';
const helpers=(await loadModules(['./profile-virtual-slots'])).get('./profile-virtual-slots');
const file=new URL('./ProfileVirtualSlot.svelte',import.meta.url),plain=value=>JSON.parse(JSON.stringify(value));
const settle=()=>new Promise(resolve=>setImmediate(resolve));
function deferred(){let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return{promise,resolve,reject};}
const row=(patch={})=>({backend:'vjoy',slot:2,status:'free',configured:true,buttons:2,axes:[],continuousHats:0,discreteHats:0,forceFeedback:false,...patch});
const state=(patch={})=>({status:'ready',frame:{topic:'system.inventory.vjoy',source:'system-inventory',kind:'snapshot',payload:{ready:true,observedAt:1,virtualDevices:[row()]}},...patch});
const pins=(slot=2)=>({profiles:{profileId:'profile',profileRevision:1,readOnly:false,virtualOutputIds:['virtual'],virtualSlots:[{nodeId:'virtual',slot}]}});
const library=version=>({status:'ready',clockId:'profiles',session:'session',generation:'1',value:{versions:{profile:String(version)},readOnly:false}});
async function harness({hidden=false,send,changeLayout=()=>true}={}){
 const source=(await readFile(file,'utf8')).split('</script>')[0]+`capture({refresh,select,useLayout,get state(){return{slots,selected,loaded,inventoryReady,inventoryBusy,pinBusy,saving,inventoryError,pinError,busy};}});</script>`;
 const {js}=compile(source,{filename:file.pathname,generate:'client'}),exports={},entries=[],libraries=[],requests=[],mounts=[];
 const document=new EventTarget();document.hidden=hidden;let handlers;
 vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{
  exports,document,capture:value=>handlers=value,require(name){
   if(name==='svelte/internal/client')return{...client,props_id:()=> 'test-slot'};
   if(name==='svelte/internal/disclose-version')return{};
   if(name==='svelte')return{onMount(callback){mounts.push(callback());},untrack:client.untrack};
   if(name.endsWith('.svelte'))return{default(){}};
   if(name==='./profile-virtual-slots')return helpers;
   if(name==='./profile-read-models/shared')return{observeProfileLibrary(listener){const entry={listener,closed:false};libraries.push(entry);listener({status:'connecting'});return()=>entry.closed=true;}};
   if(name==='./gateway')return{gatewayRequest:async request=>{requests.push(plain(request));if(send)return send(request);return request.command==='system_inventory'?{systemInventory:{}}:pins(request.command==='profile_virtual_slot_set'?request.slot:2);}};
   if(name==='./streams/shared')return{SharedObservations:class{
    owned=[];subscribe(topic,listener){const entry={topic,listener,closed:false};entries.push(entry);this.owned.push(entry);listener({status:'connecting'});return()=>entry.closed=true;}
    close(){this.owned.forEach(entry=>entry.closed=true);}
   }};
   throw Error(name);
  },
 });
 let stop;client.flush(()=>{stop=client.effect_root(()=>client.render_effect(()=>exports.default({}, {
  output:{id:'virtual',layout:{buttons:['button'],axes:[],hats:[]}},profileId:'profile',revision:1,changeLayout,
 })));});await settle();
 return{handlers,requests,entries,libraries,
  async emit(value){entries.findLast(entry=>!entry.closed).listener(value);client.flush();await settle();},
  async library(value){libraries.findLast(entry=>!entry.closed).listener(value);client.flush();await settle();},
  async hide(value){document.hidden=value;document.dispatchEvent(new Event('visibilitychange'));client.flush();await settle();},
  close(){mounts.forEach(stop=>stop?.());stop();},
 };
}
test('slot capability baselines and ownership changes never request broad inventory or unrelated pins',async()=>{
 const h=await harness();try{
  assert.deepEqual(h.entries.map(entry=>entry.topic),['system.inventory.vjoy']);assert.deepEqual(h.requests,[]);
  await h.library(library(1));assert.deepEqual(h.requests.map(r=>r.command),['profile_virtual_slots_get']);
  await h.emit(state());assert.equal(h.handlers.state.slots[0].status,'free');assert.equal(h.handlers.state.inventoryReady,true);
  await h.emit(state({frame:{...state().frame,kind:'change',payload:{ready:true,observedAt:2,virtualDevices:[row({status:'busy'})]}}}));
  assert.equal(h.handlers.state.slots[0].status,'busy');assert.equal(h.requests.length,1);
  await h.library(library(2));assert.equal(h.requests.length,2,'Exact committed pin revisions keep their existing read');
  await h.handlers.select('');assert.deepEqual(h.requests.at(-1),{command:'profile_virtual_slot_set',id:'profile',expectedRevision:1,nodeId:'virtual',slot:null});
  assert.equal(h.handlers.state.selected,null);
 }finally{h.close();}
});
test('hidden and lost slot readers withdraw layouts and require fresh baselines on reconnect',async()=>{
 const h=await harness({hidden:true});try{
  assert.equal(h.entries.length,0);assert.equal(h.handlers.state.inventoryReady,false);
  await h.hide(false);await h.library(library(1));await h.emit(state());assert.equal(h.handlers.state.slots.length,1);
  await h.emit({status:'lost',error:'overflow'});assert.equal(h.handlers.state.slots.length,0);assert.equal(h.handlers.state.inventoryReady,false);assert.equal(h.handlers.state.inventoryError,'overflow');
  await h.emit(state({frame:{...state().frame,payload:{}}}));assert.equal(h.handlers.state.inventoryReady,false);
  await h.emit(state());await h.hide(true);assert.ok(h.entries.every(entry=>entry.closed));assert.equal(h.handlers.state.slots.length,0);assert.equal(h.handlers.state.inventoryBusy,false);
  await h.hide(false);assert.equal(h.handlers.state.inventoryReady,false);assert.equal(h.handlers.state.slots.length,0);
  await h.library(library(1));await h.emit(state());assert.equal(h.handlers.state.inventoryReady,true);
  assert.equal(h.requests.filter(r=>r.command==='system_inventory').length,0);
 }finally{h.close();}
});
test('Refresh requests fresh inspection but retained capabilities own success and fence older errors',async()=>{
 for(const reject of [false,true]){
  const reply=deferred(),h=await harness({send:request=>request.command==='system_inventory'?reply.promise:pins()});
  try{
   await h.library(library(1));await h.emit(state());h.handlers.refresh();
   assert.deepEqual(h.requests.at(-1),{command:'system_inventory',refresh:true});assert.equal(h.handlers.state.inventoryBusy,true);
   await h.emit(state({frame:{...state().frame,payload:{ready:true,observedAt:2,virtualDevices:[row({status:'busy',buttons:3})]}}}));
   if(reject)reply.reject(Error('Retired inspection failed'));else reply.resolve({systemInventory:{virtualDevices:[row({buttons:99})]}});await settle();
   assert.equal(h.handlers.state.slots[0].buttons,3);assert.equal(h.handlers.state.inventoryError,'');assert.equal(h.handlers.state.inventoryBusy,false);
  }finally{h.close();}
 }
});
test('Refresh rejection after hide and reopen cannot overwrite new status or a newer inspection',async()=>{
 const old=deferred(),current=deferred();let count=0;
 const h=await harness({send:request=>request.command==='system_inventory'?(++count===1?old.promise:current.promise):pins()});
 try{
  await h.library(library(1));await h.emit(state());h.handlers.refresh();await settle();
  await h.hide(true);await h.hide(false);await h.library(library(1));await h.emit(state());h.handlers.refresh();
  old.reject(Error('Old failure'));await settle();assert.equal(h.handlers.state.inventoryError,'');assert.equal(h.handlers.state.inventoryBusy,true);
  current.reject(Error('Current failure'));await settle();assert.match(h.handlers.state.inventoryError,/Current failure/);assert.equal(h.handlers.state.inventoryBusy,false);
  assert.equal(h.handlers.state.slots[0].status,'free','Command failures cannot replace valid retained capability rows');
 }finally{h.close();}
});
test('Use layout keeps the established graph mutation callback and unavailable capability guard',async()=>{
 const changes=[],h=await harness({changeLayout:layout=>changes.push(plain(layout))});try{
  await h.library(library(1));await h.emit(state());h.handlers.useLayout();assert.deepEqual(changes[0],{buttons:['button','button-1'],axes:[],hats:[]});
  await h.emit({status:'lost'});h.handlers.useLayout();assert.equal(changes.length,1);
 }finally{h.close();}
});

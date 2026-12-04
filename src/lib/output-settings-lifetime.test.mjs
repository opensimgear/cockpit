import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import * as client from 'svelte/internal/client';
import {outputInventory,outputDrivers} from './output-inventory.ts';
const file=new URL('./OutputSettings.svelte',import.meta.url);
const transpile=source=>ts.transpileModule(source,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;
const summary=(name='Current')=>({ready:true,observedAt:2,virtualDevices:[{id:'vjoy:1',name,status:'free',owner:null}],diagnostics:[]});
const ready=(topic,payload)=>({status:'ready',frame:{topic,source:'system-inventory',kind:'snapshot',payload}});
const settle=()=>new Promise(resolve=>setImmediate(resolve));
function deferred(){let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return{promise,resolve,reject};}
async function harness({native=true,hidden=false,inventoryReply,send}={}){
  const source=(await readFile(file,'utf8')).split('</script>')[0]+`capture({refresh,get inventory(){return inventory;},get drivers(){return drivers;},get pending(){return inventoryPending;},get driverPending(){return driverPending;},get inventoryError(){return inventoryError;},get error(){return error;},get busy(){return busy;}});</script>`;
  const {js}=compile(source,{filename:file.pathname,generate:'client'});
  const document=new EventTarget();document.hidden=hidden;
  const visible={};vm.runInNewContext(transpile(await readFile(new URL('./visible-observation.ts',import.meta.url),'utf8')),{exports:visible,document});
  const exports={},entries=[],requests=[],mounts=[];let handlers;
  vm.runInNewContext(transpile(js.code),{exports,document,capture:value=>handlers=value,require(name){
    if(name==='svelte/internal/client')return client;
    if(name==='svelte/internal/disclose-version')return{};
    if(name==='svelte')return{onMount(callback){mounts.push(callback());}};
    if(name==='./OptionalDependencies.svelte')return{default(){},driverSetupActive:()=>false};
    if(name.endsWith('.svelte'))return{default(){}};
    if(name==='@tauri-apps/api/core')return{isTauri:()=>native,invoke:async()=>{}};
    if(name==='./output-inventory')return{outputInventory,outputDrivers};
    if(name==='./visible-observation')return visible;
    if(name==='./profile-desktop-runtime')return{desktopStatus:value=>value};
    if(name==='./ui-settings-guard')return{guardUiSettings:value=>value};
    if(name==='./gateway')return{gatewayRequest:async request=>{requests.push(request);if(send)return send(request);return request.command==='system_inventory'?await inventoryReply?.promise??{systemInventory:{}}:{controllers:{visibility:{enabled:false}}};}};
    if(name==='./streams/shared')return{SharedObservations:class{
      owned=[];
      subscribe(topic,listener){const entry={topic,listener,closed:false};entries.push(entry);this.owned.push(entry);listener({status:'connecting'});return()=>{entry.closed=true;};}
      close(){for(const entry of this.owned)entry.closed=true;}
    }};
    throw Error(name);
  }});
  let stop;client.flush(()=>{stop=client.effect_root(()=>client.render_effect(()=>exports.default({},{})));});await settle();
  return{handlers,requests,entries,
    emit(topic,state){entries.findLast(entry=>entry.topic===topic&&!entry.closed).listener(state);client.flush();},
    async hidden(value){document.hidden=value;document.dispatchEvent(new Event('visibilitychange'));client.flush();await settle();},
    close(){mounts.forEach(stop=>stop?.());stop();},
  };
}
for(const native of [true,false])test(`${native?'native':'browser'} output mount, retained commits and reopen avoid inventory getter`,async()=>{
  const h=await harness({native});try{
    assert.deepEqual(h.requests.map(r=>r.command),[],'Visibility getter waits for its own baseline');
    assert.ok(h.entries.some(entry=>entry.topic==='system.inventory.vjoy'),'Retain demand-driven vJoy observation');
    h.emit('controllers.visibility',{status:'ready'});await settle();
    h.emit('system.inventory',ready('system.inventory',summary()));
    assert.equal(h.handlers.inventory.virtualDevices[0].name,'Current');
    h.emit('system.inventory',ready('system.inventory',summary('New')));
    assert.equal(h.handlers.inventory.virtualDevices[0].name,'New');
    assert.deepEqual(h.requests.map(r=>r.command),['controller_visibility_status']);
    await h.hidden(true);assert.equal(h.handlers.inventory,null);assert.ok(h.entries.every(entry=>entry.closed));
    await h.hidden(false);assert.equal(h.handlers.inventory,null);assert.equal(h.handlers.pending,true);
    h.emit('controllers.visibility',{status:'ready'});await settle();
    h.emit('system.inventory',ready('system.inventory',summary('Reopened')));
    assert.equal(h.handlers.inventory.virtualDevices[0].name,'Reopened');
    assert.equal(h.requests.filter(r=>r.command==='system_inventory').length,0);
  }finally{h.close();}
});
test('Refresh requests fresh inventory but delayed replies cannot overwrite source commits or hidden retirement',async()=>{
  const reply=deferred(),h=await harness({inventoryReply:reply});try{
    h.emit('system.inventory',ready('system.inventory',summary()));
    const refreshing=h.handlers.refresh();
    assert.equal(h.requests[0].command,'system_inventory');assert.equal(h.requests[0].refresh,true);
    h.emit('system.inventory',ready('system.inventory',summary('Newer')));
    reply.resolve({systemInventory:{virtualDevices:[{name:'Old command result'}]}});await refreshing;
    assert.equal(h.handlers.inventory.virtualDevices[0].name,'Newer');
    const hiddenReply=deferred(),hidden=await harness({inventoryReply:hiddenReply});try{
      hidden.emit('system.inventory',ready('system.inventory',summary()));const request=hidden.handlers.refresh();await hidden.hidden(true);
      hiddenReply.resolve({systemInventory:{virtualDevices:[{name:'Retired reply'}]}});await request;assert.equal(hidden.handlers.inventory,null);
    }finally{hidden.close();}
  }finally{h.close();}
});
test('lost, malformed and pending output state withdraw rows and never restore driver fallback',async()=>{
  const h=await harness();try{
    const drivers={supported:true,vjoy:{installed:true,version:'2',error:null},hidhide:{installed:false,version:null,error:null}};
    h.emit('system.inventory',ready('system.inventory',{...summary(),drivers}));assert.equal(h.handlers.drivers,undefined);
    h.emit('system.inventory.drivers',ready('system.inventory.drivers',drivers));assert.ok(h.handlers.drivers);
    h.emit('system.inventory.drivers',{status:'lost'});assert.equal(h.handlers.drivers,undefined);
    h.emit('system.inventory',{status:'lost',error:'overflow'});assert.equal(h.handlers.inventory,null);assert.equal(h.handlers.inventoryError,'overflow');
    h.emit('system.inventory',ready('system.inventory',{}));assert.equal(h.handlers.inventory,null);
    h.emit('system.inventory',ready('system.inventory',{ready:false,observedAt:null,virtualDevices:[],diagnostics:[]}));assert.equal(h.handlers.inventory,null);assert.equal(h.handlers.pending,true);
    h.emit('system.inventory',ready('system.inventory',summary()));assert.ok(h.handlers.inventory);assert.equal(h.handlers.inventoryError,'');
  }finally{h.close();}
});

for (const retiredFirst of [true,false]) test(`retired Refresh rejections preserve newer ${retiredFirst?'busy requests':'errors'}`,async()=>{
  const inventory=deferred(),visibility=deferred(),current=deferred();let inventoryReads=0,visibilityReads=0;
  const h=await harness({send:request=>request.command==='system_inventory'
    ? (++inventoryReads===1?inventory.promise:current.promise)
    : (++visibilityReads===1?visibility.promise:{controllers:{visibility:{enabled:false}}})});
  try{
    h.emit('system.inventory',ready('system.inventory',summary()));
    const retired=h.handlers.refresh();
    await h.hidden(true);assert.equal(h.handlers.busy,'');
    await h.hidden(false);h.emit('system.inventory',ready('system.inventory',summary('Reopened')));
    const refreshing=h.handlers.refresh();assert.equal(h.handlers.busy,'refresh');
    if (!retiredFirst) { current.reject(Error('Current refresh failure'));await refreshing; }
    inventory.reject(Error('Retired inventory failure'));visibility.reject(Error('Retired visibility failure'));await retired;
    if (retiredFirst) {
      assert.equal(h.handlers.error,'');assert.equal(h.handlers.busy,'refresh','The old request must not finish the newer refresh');
      current.reject(Error('Current refresh failure'));await refreshing;
    }
    assert.match(h.handlers.error,/^(Error: )?Current refresh failure$/);assert.equal(h.handlers.busy,'');
    assert.equal(h.handlers.inventory.virtualDevices[0].name,'Reopened');
  }finally{h.close();}
});

test('a delayed visibility baseline rejection stays retired after hide and reopen',async()=>{
  const old=deferred();let reads=0;
  const h=await harness({send:()=>++reads===1?old.promise:{controllers:{visibility:{enabled:false}}}});
  try{
    h.emit('controllers.visibility',{status:'ready'});
    await h.hidden(true);await h.hidden(false);
    h.emit('controllers.visibility',{status:'ready'});await settle();
    old.reject(Error('Old visibility baseline failure'));await settle();
    assert.equal(h.handlers.error,'');assert.equal(h.handlers.busy,'');
  }finally{h.close();}
});

test('output pending state follows attached connecting readers and clears on retirement',async()=>{
  const h=await harness({hidden:true});
  const drivers={supported:true,vjoy:{installed:true,version:'2',error:null},hidhide:{installed:false,version:null,error:null}};
  try{
    assert.equal(h.entries.length,0);assert.equal(h.handlers.pending,false);assert.equal(h.handlers.driverPending,false);
    await h.hidden(false);
    assert.equal(h.handlers.pending,true);assert.equal(h.handlers.driverPending,true,'First visible connect waits for actual driver evidence');
    h.emit('system.inventory',ready('system.inventory',summary()));
    h.emit('system.inventory.drivers',ready('system.inventory.drivers',drivers));
    assert.equal(h.handlers.pending,false);assert.equal(h.handlers.driverPending,false);
    await h.hidden(true);
    assert.equal(h.handlers.inventory,null);assert.equal(h.handlers.drivers,undefined);
    assert.equal(h.handlers.pending,false);assert.equal(h.handlers.driverPending,false,'Detached readers must not claim inspection is in progress');
    await h.hidden(false);
    assert.equal(h.handlers.pending,true);assert.equal(h.handlers.driverPending,true,'Reopen becomes pending only when connecting notifications arrive');
    h.emit('system.inventory',ready('system.inventory',summary('Reconnected')));
    h.emit('system.inventory.drivers',ready('system.inventory.drivers',drivers));
    assert.equal(h.handlers.pending,false);assert.equal(h.handlers.driverPending,false);
  }finally{h.close();}
});

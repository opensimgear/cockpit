import assert from 'node:assert/strict';
import test from 'node:test';
import {outputInventory,outputDrivers} from './output-inventory.ts';
const drivers={supported:true,vjoy:{installed:true,version:'2.2',error:null},hidhide:{installed:false,version:null,error:null}};
const summary={ready:true,observedAt:1,virtualDevices:[{id:'vjoy:1',name:'vJoy 1',status:'free',owner:null}],diagnostics:[]};
const ready=payload=>({status:'ready',frame:{topic:'system.inventory',source:'system-inventory',kind:'snapshot',payload}});

test('absolute virtual inventory validates compact rows and keeps driver authority separate',()=>{
  assert.deepEqual(outputInventory(ready(summary)),summary);
  assert.deepEqual(outputInventory(ready({...summary,drivers})),summary);
  assert.deepEqual(outputInventory(ready({ready:false,observedAt:null,virtualDevices:[],diagnostics:[]})),{ready:false,observedAt:null,virtualDevices:[],diagnostics:[]});
  const decoded=outputInventory(ready(summary));decoded.virtualDevices[0].name='Changed';assert.equal(summary.virtualDevices[0].name,'vJoy 1');
  assert.ok(outputInventory(ready({...summary,virtualDevices:[{...summary.virtualDevices[0],owner:'Profile'}],diagnostics:['vJoy inspection failed']})));
});
test('lost, pending and malformed observation data never invent empty inspected inventory',()=>{
  for(const status of ['connecting','lost','error'])assert.equal(outputInventory({...ready(summary),status}),null);
  assert.equal(outputInventory({status:'ready'}),null);
  for(const frame of [{source:'other'},{topic:'other'},{kind:'loss'}])assert.equal(outputInventory({...ready(summary),frame:{...ready(summary).frame,...frame}}),null);
  for(const payload of [null,{},[],{...summary,ready:1},{...summary,virtualDevices:null},{...summary,diagnostics:null},{...summary,diagnostics:[1]},
    {...summary,observedAt:null},{...summary,observedAt:0},{...summary,observedAt:1.2},
    {ready:false,observedAt:1,virtualDevices:[],diagnostics:[]},{ready:false,observedAt:null,virtualDevices:[{}],diagnostics:[]},
    {ready:false,observedAt:null,virtualDevices:[],diagnostics:['Pending']},
    ...[null,{}, {id:'',name:'x',status:'free',owner:null},{...summary.virtualDevices[0],name:1},{...summary.virtualDevices[0],status:1},{...summary.virtualDevices[0],owner:1}].map(slot=>({...summary,virtualDevices:[slot]})),
    {...summary,virtualDevices:[summary.virtualDevices[0],summary.virtualDevices[0]]}])assert.equal(outputInventory(ready(payload)),null);
});
test('driver metadata has its own strict pending and error boundary',()=>{
  assert.equal(outputDrivers(drivers),true);
  assert.equal(outputDrivers({...drivers,observationError:'Watcher unavailable',vjoy:{installed:null,version:null,error:'Unknown'}}),true);
  for(const value of [null,[],{}, {...drivers,supported:1},{...drivers,observationError:1},{...drivers,vjoy:null},
    {...drivers,vjoy:{...drivers.vjoy,installed:1}},{...drivers,vjoy:{...drivers.vjoy,version:1}},{...drivers,vjoy:{...drivers.vjoy,error:1}}])assert.equal(outputDrivers(value),false);
});

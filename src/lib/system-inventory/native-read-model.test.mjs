import test from 'node:test';
import assert from 'node:assert/strict';
import {loadModules} from '../test-module-loader.mjs';
import {preparedNative,nativePage} from '../../../tests/helpers/system-inventory-pages.mjs';
const modules=await loadModules(['./system-inventory/native-read-model']);
const {DevicesInventoryModel,captureDevicesManifest,captureDevicesRoots}=modules.get('./system-inventory/native-read-model');
const empty=()=>({virtualDevices:[],hiddenDevices:[],controllerAssociations:[],diagnostics:[],visibilityInspected:true});
const virtual=(status='free')=>({id:'vjoy:1',name:'vJoy',available:true,status,createdByCockpit:null,owner:null,diagnostics:[]});
const hidden=id=>({id,name:'Physical '+id,instanceId:'HID/'+id,present:true,hidden:true,diagnostics:[],controllerIds:[id],ancestors:['USB\\VID_1234']});
const deferred=()=>{let resolve;const promise=new Promise(yes=>resolve=yes);return{promise,resolve};};
const turn=()=>new Promise(setImmediate);

test('prepared Devices roots resolve all UTF-8 topology chunks and share unchanged page identities',async()=>{
 const pages=new Map(),reads=[],native={...empty(),virtualDevices:[virtual()],hiddenDevices:Array.from({length:35},(_,i)=>({...hidden('wheel-'+i),name:'·'.repeat(300)}))};
 const model=new DevicesInventoryModel(async(id,offset)=>{reads.push([id,offset]);return nativePage(pages,{id,offset});});
 const first=preparedNative(native,pages);
 await model.observe(first);assert.equal(model.value.hiddenDevices.length,35);assert.equal(model.value.virtualDevices[0].status,'free');assert.ok(reads.some(([,offset])=>offset>0));
 const topology=first.frame.payload.devices.topology.$gamePage.id,physicalReads=reads.filter(([id])=>id===topology).length;
 await model.observe(preparedNative({...native,virtualDevices:[virtual('busy')]},pages,2));
 assert.equal(model.value.virtualDevices[0].status,'busy');assert.equal(reads.filter(([id])=>id===topology).length,physicalReads);
 model.close();
});
test('cold topology remains in flight while multiple virtual manifests change',async()=>{
 const pages=new Map(),gate=deferred(),native={...empty(),hiddenDevices:[hidden('wheel')],virtualDevices:[virtual()]},first=preparedNative(native,pages);
 const topology=first.frame.payload.devices.topology.$gamePage.id;let physicalReads=0;
 const model=new DevicesInventoryModel(async(id,offset,signal)=>{if(id===topology){physicalReads++;await gate.promise;assert.equal(signal.aborted,false);}return nativePage(pages,{id,offset});});
 const initial=model.observe(first);await turn();
 const newer=model.observe(preparedNative({...native,virtualDevices:[virtual('busy')]},pages,2));await turn();
 assert.equal(model.value,null);assert.equal(physicalReads,1);
 gate.resolve();await Promise.all([initial,newer]);
 assert.equal(model.value.virtualDevices[0].status,'busy');assert.equal(model.value.hiddenDevices.length,1);assert.equal(physicalReads,1);model.close();
});
test('loss and source replacement fence old roots and discard native associations',async()=>{
 const pages=new Map(),gate=deferred(),native={...empty(),hiddenDevices:[hidden('old')],controllerAssociations:[{controllerId:'old',usbKey:'usb',evidence:['exact']}]},old=preparedNative(native,pages);
 const oldId=old.frame.payload.devices.topology.$gamePage.id;
 const model=new DevicesInventoryModel(async(id,offset)=>{if(id===oldId)await gate.promise;return nativePage(pages,{id,offset});});
 const pending=model.observe(old);await turn();await model.observe({status:'lost',error:'Disconnected'});
 assert.equal(model.value,null);assert.equal(model.error,'Disconnected');
 await model.observe(preparedNative({...empty(),virtualDevices:[virtual('busy')]},pages,2));gate.resolve();await pending;
 assert.equal(model.value.virtualDevices[0].status,'busy');assert.equal(model.value.controllerAssociations.length,0);model.close();
});
test('first source baseline gate waits for preparation; explicit failure and close unblock it',async()=>{
 for(const outcome of ['ready','error','close']){
  const pages=new Map(),model=new DevicesInventoryModel(async(id,offset)=>nativePage(pages,{id,offset}));let settled=false;model.initial.then(()=>settled=true);
  await model.observe({status:'connecting'});
  await model.observe({status:'ready',frame:{topic:'system.inventory',source:'system-inventory',kind:'snapshot',payload:{devices:{ready:false,error:null,observedAt:null,visibilityInspected:false,virtual:null,topology:null}}}});
  await turn();assert.equal(settled,false);
  if(outcome==='ready')await model.observe(preparedNative(empty(),pages));else if(outcome==='error')await model.observe({status:'error',error:'Unavailable'});else model.close();
  await model.initial;assert.equal(settled,true);model.close();
 }
});
test('hash, expiry, malformed roots and untrusted manifests withdraw only the native provider',async()=>{
 const pages=new Map(),source=preparedNative(empty(),pages),model=new DevicesInventoryModel(async(id,offset)=>({...nativePage(pages,{id,offset}),chunk:'corrupt'}));
 await model.observe(source);assert.equal(model.value,null);assert.match(model.error,/immutable/);model.close();
 const fields=source.frame.payload.devices;
 for(const state of [{status:'ready'}, {...source,frame:{...source.frame,source:'other'}},{...source,frame:{...source.frame,topic:'other'}},
  ...[null,{}, {...fields,ready:1},{...fields,error:'Unexpected'},{...fields,observedAt:0},{...fields,visibilityInspected:1},
   {...fields,virtual:{$gamePage:{id:'bad',bytes:1,kind:'object'}}},{...fields,virtual:{$gamePage:{...fields.virtual.$gamePage,kind:'asset'}}},
   {...fields,virtual:{$gamePage:{...fields.virtual.$gamePage,bytes:8*1024*1024+1}}},
   {ready:false,error:null,observedAt:1,visibilityInspected:false,virtual:null,topology:null}].map(devices=>({...source,frame:{...source.frame,payload:{devices}}}))])assert.throws(()=>captureDevicesManifest(state));
 assert.throws(()=>captureDevicesRoots({virtualDevices:Array(17).fill(virtual()),diagnostics:[]},{hiddenDevices:[],controllerAssociations:[]},1,true));
 assert.throws(()=>captureDevicesRoots({virtualDevices:[],diagnostics:[]},{hiddenDevices:Array(4097).fill(hidden('x')),controllerAssociations:[]},1,true));
 assert.throws(()=>captureDevicesRoots({virtualDevices:[virtual(),virtual()],diagnostics:[]},{hiddenDevices:[],controllerAssociations:[]},1,true));
 for(const patch of [{available:1},{createdByCockpit:1},{owner:1},{ownerPid:-1},{diagnostics:[1]}])assert.throws(()=>captureDevicesRoots({virtualDevices:[{...virtual(),...patch}],diagnostics:[]},{hiddenDevices:[],controllerAssociations:[]},1,true));
 for(const patch of [{present:1},{hidden:1},{configured:1},{inverse:1},{scope:1},{controllerId:1},{controllerIds:[1]},{interfacePaths:[1]},{ancestors:[1]},{parentInstanceId:1},{containerId:1}])assert.throws(()=>captureDevicesRoots({virtualDevices:[],diagnostics:[]},{hiddenDevices:[{...hidden('x'),...patch}],controllerAssociations:[]},1,true));
 assert.throws(()=>captureDevicesRoots({virtualDevices:[],diagnostics:[]},{hiddenDevices:[hidden('x'),hidden('x')],controllerAssociations:[]},1,true));
 for(const row of [{controllerId:'x',evidence:[]},{controllerId:'x',usbKey:'usb',evidence:[1]},{controllerId:'x',gatewayId:1,evidence:[]}])assert.throws(()=>captureDevicesRoots({virtualDevices:[],diagnostics:[]},{hiddenDevices:[],controllerAssociations:[row]},1,true));
});

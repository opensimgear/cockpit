import test from 'node:test';
import assert from 'node:assert/strict';
import {loadModules} from './test-module-loader.mjs';
const modules=await loadModules(['./profile-resource-state','./profile-controller-preview','./profile-editor']);
const {profileResourceState:state,profileBrokenResourceError:saveError}=modules.get('./profile-resource-state');
const {profileControllerPreview:preview}=modules.get('./profile-controller-preview');
const {blankProfile}=modules.get('./profile-editor');
const logical={id:'stick',name:'Flight stick',kind:'device',required:false,ports:[]};
const assignment={resourceId:'stick',sourceId:'native-stick',ports:[]};
const summary={id:'native-stick',resourceType:'host-controller',availability:'online'};

test('retained offline identity and removed inventory identity have distinct stable states',()=>{
 assert.equal(state(logical,assignment,summary),'online');
 assert.equal(state(logical,assignment,{...summary,availability:'offline'}),'offline');
 assert.equal(state(logical,assignment,{...summary,availability:'unavailable'}),'unavailable');
 assert.equal(state(logical,assignment),'broken');
 assert.equal(state(logical,assignment,undefined,false),'unknown');
 assert.equal(state(logical),'unassigned');
 assert.equal(state({...logical,kind:'debug-controller'},assignment),'local');
 for(const [kind,resourceType] of [['device','osg-module'],['game','game-integration'],['companion','companion']])assert.equal(state({...logical,kind},assignment,{...summary,resourceType}),'online');
 for(const kind of ['device','game','companion'])assert.equal(state({...logical,kind},assignment,{...summary,resourceType:'wrong-kind'}),'broken');
});

test('broken references block saving while offline, unassigned, removed blocks and unknown initial inventory remain editable',()=>{
 const document=blankProfile('11111111-1111-4111-8111-111111111111');document.resources=[logical];
 assert.match(saveError(document,[assignment],[]),/Remove broken component before saving: Flight stick/);
 assert.equal(saveError(document,[assignment],[],false),'');
 assert.equal(saveError(document,[],[]),'');
 assert.equal(saveError(document,[assignment],[{...summary,availability:'offline'}]),'');
 document.resources.push({...logical,id:'second',name:'Pedals'});
 assert.match(saveError(document,[assignment,{...assignment,resourceId:'second'}],[]),/components.*Flight stick, Pedals/);
 document.resources=[];assert.equal(saveError(document,[assignment],[]),'');
});

test('cached control contracts render axes, hats, button squares and other controls with no invented live values',()=>{
 const port=(id,name,schema,direction='output')=>({id,name,direction,contract:{delivery:'state',schema,freshnessMs:1000,fallback:null}});
 const ports=[port('x','X',{type:'integer',min:-32768,max:32767}),port('hat-1','Hat',{type:'integer',min:-1,max:7}),port('button-1','Button',{type:'boolean'}),port('text','Text',{type:'text',maxBytes:8,encoding:'utf8'}),port('feedback','Output',{type:'boolean'},'input')];
 const pins={...assignment,ports:[{profilePortId:'x',observedPortId:'hid:0001:0030:2:3:4'}]};
 const controls=preview(ports,pins);
 assert.deepEqual(Array.from(controls,item=>item.capability.kind),['axis','hat','button','diagnostic']);
 assert.deepEqual(Array.from(controls,item=>item.value),[null,null,null,null]);
 assert.equal(controls[0].capability.usage,48);assert.equal(controls[0].capability.reportId,2);assert.equal(controls[0].capability.collection,3);assert.equal(controls[0].capability.dataIndex,4);
 assert.equal(controls[2].capability.usage,1);
 assert.equal(preview([port('hid:0009:0007:0:0:0','Button 7',{type:'boolean'})])[0].capability.usage,7);
 assert.equal(preview([]).length,0);
});

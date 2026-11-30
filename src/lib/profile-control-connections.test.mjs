import test from 'node:test';
import assert from 'node:assert/strict';
import {loadModules} from './test-module-loader.mjs';
const modules=await loadModules(['./profile-control-connections']);
const {controlConnectionIndex:index,mergeControlConnections:merge}=modules.get('./profile-control-connections');
const {desktopBlock}=modules.get('./profile-desktop-blocks');
const plain=value=>JSON.parse(JSON.stringify(value));
const port=(id,name=id)=>({id,name});
const resource=(id,ports)=>({id,name:`Label ${id}`,ports});
const processor=(id,inputs=['in'],outputs=['out'])=>({id,name:`Transform ${id}`,inputs:inputs.map(id=>port(id)),outputs:outputs.map(id=>port(id))});
const graph=()=>({resources:[resource('stick',[port('fire','Trigger'),port('idle')]),resource('panel',[port('fire','Panel switch')])],processingNodes:[],virtualOutputs:[resource('virtual',[port('button','Landing gear'),port('axis','Pitch')])],desktopOutputs:[],bindings:[]});
function connect(document,fromNode,fromPort,toNode,toPort){document.bindings.push({from:{nodeId:fromNode,portId:fromPort},to:{nodeId:toNode,portId:toPort}});}

test('direct links describe block and port labels in both directions without mutating configured data',()=>{
 const document=graph();connect(document,'stick','fire','virtual','button');const before=plain(document),links=index(document,[]);
 assert.deepEqual(plain(links.get('stick').get('fire')),{to:[{nodeId:'virtual',portId:'button',nodeLabel:'Label virtual',portLabel:'Landing gear'}],from:[]});
 assert.deepEqual(plain(links.get('virtual').get('button').from),[{nodeId:'stick',portId:'fire',nodeLabel:'Label stick',portLabel:'Trigger'}]);
 assert.equal(links.get('stick').get('idle'),undefined);assert.equal(links.get('panel').size,0);assert.deepEqual(document,before);
});

test('fan-out and N-input transform chains resolve final endpoints and all originating controls',()=>{
 const document=graph();document.processingNodes.push(processor('combine',['a','b','c']),processor('later'));
 connect(document,'stick','fire','combine','a');connect(document,'panel','fire','combine','b');connect(document,'stick','idle','combine','c');
 connect(document,'combine','out','later','in');connect(document,'later','out','virtual','button');connect(document,'stick','fire','virtual','axis');
 const links=index(document,[]);
 assert.deepEqual(plain(links.get('stick').get('fire').to.map(item=>item.portLabel)),['Pitch','Landing gear']);
 assert.deepEqual(plain(links.get('virtual').get('button').from.map(item=>[item.nodeId,item.portId])),[['stick','fire'],['panel','fire'],['stick','idle']]);
 assert.ok(links.get('stick').get('fire').to.every(item=>item.nodeId==='virtual'));
});

test('converging transform paths deduplicate controls while preserving each destination port',()=>{
 const document=graph();document.processingNodes.push(processor('one'),processor('two'));
 for(const id of ['one','two']){connect(document,'stick','fire',id,'in');connect(document,id,'out','virtual','button');}
 const links=index(document,[]);assert.equal(links.get('stick').get('fire').to.length,1);assert.equal(links.get('virtual').get('button').from.length,1);
 const combined=merge([links.get('virtual').get('button'),links.get('virtual').get('button'),undefined]);assert.equal(combined.from.length,1);assert.equal(combined.to.length,0);
});

test('observed control aliases retain configured links while devices are offline',()=>{
 const document=graph();connect(document,'stick','fire','virtual','button');connect(document,'stick','idle','virtual','axis');
 const assignments=[{resourceId:'stick',ports:[{profilePortId:'fire',observedPortId:'hid:0009:0001:0:0:1'},{profilePortId:'idle',observedPortId:'hid:0009:0001:0:0:1'},{profilePortId:'unrouted',observedPortId:'unused'},{profilePortId:'fire',observedPortId:'fire'}]},{resourceId:'absent',ports:[]}];
 const links=index(document,assignments);assert.deepEqual(plain(links.get('stick').get('hid:0009:0001:0:0:1').to.map(item=>item.portLabel)),['Landing gear','Pitch']);assert.equal(links.get('stick').get('unused'),undefined);
});

test('keyboard and mouse labels come from their complete standard control catalogue',()=>{
 const document=graph(),keyboard=desktopBlock('keyboard','keys'),mouse=desktopBlock('mouse','mouse');
 keyboard.actions=keyboard.actions.filter(item=>item.action.key===69);keyboard.ports=[];mouse.ports=[];document.desktopOutputs.push(keyboard,mouse);
 connect(document,'stick','fire','keys','key-4');connect(document,'stick','idle','mouse','pointer-x');
 const links=index(document,[]);assert.equal(links.get('stick').get('fire').to[0].portLabel,'A');assert.equal(links.get('stick').get('idle').to[0].portLabel,'Pointer X');
});

test('incomplete transforms, invalid cycles and missing endpoints remain inspectable without hanging',()=>{
 const document=graph();document.processingNodes.push(processor('one'),processor('two'));
 connect(document,'stick','fire','one','in');let links=index(document,[]);assert.equal(links.get('stick').get('fire').to[0].nodeLabel,'Transform one');
 connect(document,'one','out','two','in');connect(document,'two','out','one','in');links=index(document,[]);assert.equal(links.get('stick').get('fire').to[0].nodeId,'one');
 connect(document,'panel','fire','missing','unknown');links=index(document,[]);assert.deepEqual(plain(links.get('panel').get('fire').to),[{nodeId:'missing',portId:'unknown',nodeLabel:'missing',portLabel:'unknown'}]);
 assert.deepEqual(plain(merge([])),{to:[],from:[]});
});

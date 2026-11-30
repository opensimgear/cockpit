import assert from 'node:assert/strict';
import test from 'node:test';
import {loadModules} from './test-module-loader.mjs';
const modules=await loadModules(['./profile-transform-drafts','./profile-editor','./profile-graph','./profile-desktop-blocks','./profile-canvas']);
const {processingTemplate,processingNodeError,processingSummary,PROCESSING_PRESETS}=modules.get('./profile-processing');
const {blankProfile}=modules.get('./profile-editor');
const {desktopBlock}=modules.get('./profile-desktop-blocks');
const {graphConnect,graphSetProcessing,graphPorts}=modules.get('./profile-graph');
const {createProcessingDraft,resolveProcessingNode}=modules.get('./profile-transform-drafts');
const clone=value=>JSON.parse(JSON.stringify(value));
const state={delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:null};

test('direct keyboard routes need no Hold transform and display only the key name',()=>{
 const document=blankProfile('aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa');
 const keyboard=desktopBlock('keyboard','keyboard');document.desktopOutputs=[keyboard];
 keyboard.ports[0].name='key-hold · A';
 let graph={document,assignments:[]};
 graph=graphSetProcessing(graph,processingTemplate('constant','source',state));
 graph=graphConnect(graph,{nodeId:'source',portId:'out'},{nodeId:'keyboard',portId:'key-4'});
 assert.equal(graph.document.bindings.length,1);
 assert.equal(graph.document.processingNodes.length,1);
 assert.equal(graphPorts(graph.document,'keyboard')[0].name,'A');
 const {canvasNodes}=modules.get('./profile-canvas');
 assert.equal(canvasNodes(graph.document,[],[]).find(node=>node.id==='keyboard').desktop.ports[0].name,'A');
 assert.equal(graph.document.desktopOutputs[0].ports[0].name,'key-hold · A','displaying an existing profile does not change it');
 assert.ok(PROCESSING_PRESETS.every(([kind])=>kind!=='hold'));
 assert.throws(()=>processingTemplate('hold','removed',state),/supported/);
 assert.throws(()=>createProcessingDraft('hold','removed'),/supported/);
});

test('tap and repeat routes connect to the same unchanged keyboard input',()=>{
 for(const preset of ['tap','repeat']){
  const document=blankProfile('aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa');
  const keyboard=desktopBlock('keyboard','keyboard');document.desktopOutputs=[keyboard];
  const source=processingTemplate('constant','source',state);source.operation.value=false;
  const transform=processingTemplate(preset,'behavior',state),before=clone(keyboard);
  let graph={document,assignments:[]};graph=graphSetProcessing(graph,source);graph=graphSetProcessing(graph,transform);
  graph=graphConnect(graph,{nodeId:'source',portId:'out'},{nodeId:'behavior',portId:'in'});
  graph=graphConnect(graph,{nodeId:'behavior',portId:'out'},{nodeId:'keyboard',portId:'key-4'});
  assert.equal(graph.document.bindings.length,2);assert.deepEqual(clone(graph.document.desktopOutputs[0]),before);
  assert.equal(processingNodeError(transform),'');assert.match(processingSummary(transform),new RegExp(preset));
 }
});

test('behavior validation rejects wrong delivery, types, edges and out of range frequencies',()=>{
 for(const preset of ['tap','repeat']){
  assert.throws(()=>processingTemplate(preset,'wrong',{delivery:'event',schema:{type:'boolean'}}),/requires state/);
  assert.throws(()=>processingTemplate(preset,'wrong',{...state,schema:{type:'integer',min:0,max:1,unit:null}}),/boolean/);
 }
 for(const value of [-1,0,0.09,60.1,NaN,Infinity]){
  const node=processingTemplate('repeat','repeat',state);node.operation.rule.frequencyHz=value;assert.ok(processingNodeError(node));
 }
 for(const value of [0.1,7.5,60]){
  const node=processingTemplate('repeat','repeat',state);node.operation.rule.frequencyHz=value;assert.equal(processingNodeError(node),'');
 }
 const tap=processingTemplate('tap','tap',state);tap.operation.rule.edge='change';assert.ok(processingNodeError(tap));
});

test('pending behavior drafts preserve their configured settings when wired',()=>{
 for(const [preset,rule] of [['tap',{kind:'tap',edge:'release'}],['repeat',{kind:'repeat',frequencyHz:12.5}]]){
  const pending=createProcessingDraft(preset,'behavior',{rule});
  assert.equal(pending.draft.preset,preset);
  const resolved=resolveProcessingNode(pending,state);
  assert.deepEqual(clone(resolved.operation.rule),rule);assert.equal(resolved.draft,undefined);assert.equal(processingNodeError(resolved),'');
 }
 const first=processingTemplate('repeat','first',state),second=processingTemplate('repeat','second',state);
 first.operation.rule.frequencyHz=5;assert.equal(second.operation.rule.frequencyHz,10);
});

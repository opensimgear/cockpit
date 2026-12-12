import {readModelFixture} from '../profile-read-models/test-fixture.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import {render} from 'svelte/server';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import {loadModules,libModuleName} from '../test-module-loader.mjs';

const modules=await loadModules(['./hid-inspector/model','./controller-hid','./profile-game-context','./profile-canvas/device-identity','./profile-control-connections','./profile-virtual-slots','./controllers','./controller-inputs','./ui-settings-guard','./profile-runtime','./profile-desktop-runtime','./profile-desktop-preview','./profiles','./runtime-config','./panel-input-metadata','./games','./game-telemetry','./profile-inventory','./profile-game-source','./profile-graph','./profile-companion-authoring','./profile-debug-graph','./profile-graph-history','./profile-processing','./profile-transform-drafts','./profile-canvas-construction','./profile-connection-draft','./profiles/routing/transform-inputs','./profile-chain-edit','./profile-overview-routing','./profile-learning','./profile-learning-controller','./profile-compilation','./profile-editor','./profile-canvas','./profile-palette','./profile-port-browser','./profile-discovery','./profile-wire-layout','./profile-input-availability','./canvas-styling','./canvas-navigation','./profile-canvas-render','./profile-overview-layout','./profile-route-endpoints','./profile-signal-overview','./profile-inspection-controller','./profile-activity-controller','./profile-retired-recovery']);
modules.set('./profile-read-models/shared',readModelFixture());
modules.set('./profile-samples/shared',{observeProfileNodeSamples:()=>()=>{}});
modules.set('./profile-activation-observation',{observeProfileActivation:()=>()=>{}});
modules.set('./streams/shared',{SharedObservations:class {
  constructor(){throw new Error('Server rendering must not open an observation.');}
}});
const plain=value=>JSON.parse(JSON.stringify(value)),hash=`sha256:${'1'.repeat(64)}`;
const contract={delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:false};
const port=id=>({id,name:id,direction:'output',contract});
const observed=id=>({descriptor:port(id),contractHash:hash,current:true,routeIds:[]});
const source=(id='controller',resourceType='host-controller')=>({id,name:id,resourceType,availability:'online',generation:'1',capabilityRevision:hash,portCount:65,cachedPortCount:65,connections:[],attributes:{},diagnostics:[]});
const noRequest=()=>{throw Error('This assignment check must not call a native gateway.');};
function draft(){const document=modules.get('./profile-editor').blankProfile('11111111-1111-4111-8111-111111111111','Assignment');document.resources=[{id:'physical',name:'Physical controller',kind:'device',required:false,ports:[port('first'),port('second')]}];return{document,assignments:[]};}
const detail=(resource,ports,offset=0,total=ports.length)=>({resource,ports,offset,total,session:'inventory',revision:'1',evidence:[]});

async function components(seed={},capture=()=>{}){
  const cache=new Map();
  async function component(name){
    if(cache.has(name))return cache.get(name);
    const file=new URL(`../${name.slice(2)}`,import.meta.url);let source=await readFile(file,'utf8');
    if(name==='./ProfileRoutingEditor.svelte'){
      source=source.replace('  const nodes=$derived',"  const seeded=seedAssignment();assignmentSource=seeded.source??'';assignmentPage=seeded.page??null;selectedMappings=seeded.mappings??{};\n  const nodes=$derived");
      source=source.replace('</script>', 'captureAssignment({chooseMapping,assignResource,browseAssignment,get state(){return{assignmentPage,selectedMappings,assignmentError,message};}});</script>');
    }
    const {js}=compile(source,{filename:file.pathname,generate:'server'}),dependencies=new Map();
    for(const match of js.code.matchAll(/from\s+['"]([^'"]+\.svelte)['"]/g)){const key=libModuleName(match[1],file);dependencies.set(key,{default:await component(key)});}
    const exports={};vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{
      exports,TextEncoder,seedAssignment:()=>seed,captureAssignment:capture,require(name){name=libModuleName(name,file);if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(dependencies.has(name))return dependencies.get(name);const key=name.replace(/\.ts$/,'');if(modules.has(key))return modules.get(key);if(name==='./profile-elk-runtime')return{layoutProfileWithElk:noRequest};if(name==='./gateway')return{gatewayRequest:noRequest};throw Error('Unexpected assignment import '+name);},
    },{filename:file.pathname});cache.set(name,exports.default);return exports.default;
  }
  return component;
}

async function settings(props={}){
  const component=await components(),Settings=await component('./profile-inspector/ProfileResourceSettings.svelte'),value=draft();
  return render(Settings,{props:{node:{id:'physical',resource:value.document.resources[0]},document:value.document,controller:true,source:'controller',resources:[source(),source('module','osg-module'),source('game','game-integration'),source('tablet','companion')],options:[observed('native-button')],policy:noRequest,visibility:noRequest,publication:noRequest,chooseSource:noRequest,chooseMapping:noRequest,...props}}).body;
}
async function routing(value=draft(),seed={},props={}){
  let handlers;const component=await components(seed,value=>handlers=value),Routing=await component('./ProfileRoutingEditor.svelte'),edits=[];
  const body=render(Routing,{props:{...plain(value),selectedId:'physical',inventory:[source(),source('game','game-integration')],inventoryClient:{inspect:noRequest},change:(next,label)=>edits.push({next:plain(next),label}),...props}}).body;
  return{body,handlers,edits};
}

test('physical sources exclude games and companions and assignment rows put the selector before the target',async()=>{
  const body=await settings(),choices=body.match(/<select[^>]*aria-label="Inventory resource"[^>]*>([^]*?)<\/select>/)[1];
  assert.match(choices,/value="controller"/);assert.match(choices,/value="module"/);assert.doesNotMatch(choices,/value="game"|value="tablet"/);
  assert.match(body,/Port assignment/);assert.doesNotMatch(body,/Port mapping|Previous assignment ports|Next assignment ports|>Assign<\/button>/);
  assert.match(body,/class="port-assignment[^]*?<select[^]*?<\/select><span class="assignment-target[^]*?<strong[^>]*>first<\/strong>/);
  const h=await routing(),select=h.body.match(/<select[^>]*aria-label="Inventory resource"[^>]*>([^]*?)<\/select>/)[1];assert.doesNotMatch(select,/value="game"/);
});

test('catalogue loading includes later pages and restores exact saved port pins without applying an edit',async()=>{
  const value=draft(),resource=source(),ports=Array.from({length:65},(_,index)=>observed(`native-${index}`)),calls=[];
  value.assignments=[{resourceId:'physical',sourceId:resource.id,ports:[{profilePortId:'first',observedPortId:'native-64',expectedContractHash:hash},{profilePortId:'second',observedPortId:'native-1',expectedContractHash:hash}]}];
  const h=await routing(value,{source:resource.id},{inventoryClient:{async inspect(id,offset,limit){calls.push([id,offset,limit]);return detail(resource,ports.slice(offset,offset+limit),offset,ports.length);}}});
  await h.handlers.browseAssignment('open');assert.deepEqual(calls.map(call=>call[1]),[0,32,64]);assert.equal(h.handlers.state.assignmentPage.ports.length,65);assert.equal(h.handlers.state.selectedMappings.first.descriptor.id,'native-64');assert.equal(h.handlers.state.selectedMappings.second.descriptor.id,'native-1');assert.deepEqual(h.edits,[]);
});

test('each complete selection applies immediately and preserves all other exact assignments and logical outputs',async()=>{
  const value=draft(),resource=source(),first=observed('native-first'),second=observed('native-second'),replacement=observed('native-replacement');
  value.assignments=[{resourceId:'physical',sourceId:resource.id,ports:[{profilePortId:'first',observedPortId:first.descriptor.id,expectedContractHash:hash},{profilePortId:'second',observedPortId:second.descriptor.id,expectedContractHash:hash}]}];
  const h=await routing(value,{source:resource.id,page:detail(resource,[first,second,replacement]),mappings:{first,second}});
  h.handlers.chooseMapping('first',JSON.stringify([replacement.descriptor.id,hash]));assert.equal(h.edits.length,1);
  assert.equal(h.edits[0].next.assignments[0].ports[0].observedPortId,replacement.descriptor.id);assert.equal(h.edits[0].next.assignments[0].ports[1].observedPortId,second.descriptor.id);assert.deepEqual(h.edits[0].next.document,plain(value.document));assert.equal(h.handlers.state.assignmentError,'');
});

test('new assignments apply automatically when the last required selection is made and reject unavailable selections',async()=>{
  const resource=source(),first=observed('native-first'),second=observed('native-second'),missing={...observed('retired'),current:false};
  const h=await routing(draft(),{source:resource.id,page:detail(resource,[first,second,missing])});
  h.handlers.chooseMapping('first',JSON.stringify([missing.descriptor.id,hash]));assert.deepEqual(h.edits,[]);
  h.handlers.chooseMapping('first',JSON.stringify([first.descriptor.id,hash]));assert.deepEqual(h.edits,[]);
  h.handlers.chooseMapping('second',JSON.stringify([second.descriptor.id,hash]));assert.equal(h.edits.length,1);assert.equal(h.edits[0].next.assignments[0].ports.length,2);
  const readonly=await routing(draft(),{source:resource.id,page:detail(resource,[first,second]),mappings:{first,second}},{readOnly:true});readonly.handlers.chooseMapping('first',JSON.stringify([first.descriptor.id,hash]));readonly.handlers.assignResource();await readonly.handlers.browseAssignment('open');assert.deepEqual(readonly.edits,[]);
});

test('an unassigned controller previews the selected source with the same simple controls as an assigned block',async()=>{
  const resource=source(),button=observed('native-new-button'),axis={...observed('native-new-axis'),descriptor:{...port('native-new-axis'),contract:{delivery:'state',schema:{type:'integer',min:-32768,max:32767,unit:null},freshnessMs:1000,fallback:0}}};
  const h=await routing(draft(),{source:resource.id,page:detail(resource,[button,axis])});
  assert.match(h.body,/class="controller-inputs/);assert.match(h.body,/data-control-id="native-new-button"/);assert.match(h.body,/data-control-id="native-new-axis"/);assert.match(h.body,/class="button-indicator/);assert.match(h.body,/class="axis /);assert.deepEqual(h.edits,[]);
});

test('selecting a source for a block with no logical ports assigns it without creating controls or routes',async()=>{
  const value=draft(),resource=source();value.document.resources[0].ports=[];
  const h=await routing(value,{source:resource.id},{inventoryClient:{async inspect(){return detail(resource,[]);}}});
  await h.handlers.browseAssignment('open');assert.equal(h.edits.length,1);assert.equal(h.edits[0].next.assignments[0].sourceId,resource.id);assert.deepEqual(h.edits[0].next.assignments[0].ports,[]);assert.deepEqual(h.edits[0].next.document,plain(value.document));
});

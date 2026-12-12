import { loadComponent } from './test-component-loader.mjs';
const Button = await loadComponent('./Button.svelte');
import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import {render} from 'svelte/server';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import {loadModules} from './test-module-loader.mjs';

const modules=await loadModules(['./profile-processing','./profile-signal-overview']);
const processing=modules.get('./profile-processing');
const transpile=source=>ts.transpileModule(source,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;
const componentSource=await readFile(new URL('./ProfileSignalLanes.svelte',import.meta.url),'utf8');
const iconSource=await readFile(new URL('./Icon.svelte',import.meta.url),'utf8');
let middleDelete;
const componentCode=transpile(compile(componentSource.replace('</script>','captureMiddle(deleteOnMiddleClick);</script>'),{filename:'ProfileSignalLanes.svelte',generate:'server'}).js.code);
const iconCode=transpile(compile(iconSource,{filename:'Icon.svelte',generate:'server'}).js.code);
const context={captureMiddle:handler=>middleDelete=handler,require(name){
 if(name==='svelte/internal/server')return server;
 if(name==='svelte')return svelte;
 if(name==='svelte/transition')return require('svelte/transition');
 if(name==='./Button.svelte')return {default:Button};
 if(name==='./Icon.svelte')return {default:Icon};
 if(name==='./profile-processing')return processing;
 if(name==='./profile-signal-overview')return modules.get('./profile-signal-overview');
 throw new Error(`Unexpected dependency ${name}`);
}};
const iconExports={};vm.runInNewContext(iconCode,{...context,exports:iconExports},{filename:'Icon.svelte'});
const Icon=iconExports.default,componentExports={};vm.runInNewContext(componentCode,{...context,exports:componentExports},{filename:'ProfileSignalLanes.svelte'});
const Lanes=componentExports.default;
const contract={delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:null};
const port=(id,direction)=>({id,name:id,direction,contract});
const stage={id:'stage',name:'Scale stage',operation:{kind:'identity'},inputs:[port('in','input')],outputs:[port('out','output')]};
const nodes=[{id:'source',name:'Source'},{id:'target',name:'Destination'},{id:'stage',name:'Scale stage',processing:stage}];
const endpoint=(nodeId,portId)=>({nodeId,portId});
const bundle=(lanes=[])=>({id:'bundle',binding:{id:'route',from:endpoint('source','out'),to:endpoint('target','in')},lanes});
const lane={id:'route',destination:endpoint('target','in'),sources:[endpoint('source','out')],transforms:['stage'],bindingIds:['route']};

function renderLanes(props){return render(Lanes,{props:{bundle:bundle(),nodes,close(){},...props}}).body;}

test('inactive routes are muted with an offline icon and a visible reason, while repair actions remain usable',()=>{
 const source={...nodes[0],resource:{kind:'device'},assignment:{sourceId:'native'},observation:{resourceType:'host-controller',availability:'offline',attributes:{}}};
 const props={bundle:bundle([lane]),nodes:[source,...nodes.slice(1)],disconnect(){}};
 const body=renderLanes(props);
 assert.match(body,/class="signal-lane[^"\n]* route-unavailable/);
 assert.match(body,/class="route-offline-icon[^"\n]*"[^>]*title="Route inactive: Source: Offline"/);
 assert.match(body,/class="route-unavailable-message[^>]*>Inactive · Source: Offline/);
 assert.doesNotMatch(body,/route-valid-icon/);
 assert.match(body,/<button(?=[^>]*class="[^"]*\bdisconnect-route\b)[^>]*aria-label="Disconnect in"[^>]*>/);
 assert.doesNotMatch(body,/<button(?=[^>]*class="[^"]*\bdisconnect-route\b)[^>]*disabled/);
 source.observation.availability='online';
 const restored=renderLanes(props);
 assert.match(restored,/route-valid-icon/);
 assert.doesNotMatch(restored,/route-offline-icon|route-unavailable-message/);
});

test('an unavailable destination and vehicle status affect only their own route rows',()=>{
 const target={...nodes[1],resource:{kind:'companion'},assignment:{sourceId:'native'},observation:{resourceType:'companion',availability:'unavailable',attributes:{}}};
 const other={id:'other',name:'Other output'},otherLane={...lane,id:'other-route',destination:endpoint('other','in')};
 const body=renderLanes({bundle:bundle([lane,otherLane]),nodes:[nodes[0],target,nodes[2],other]});
 assert.equal((body.match(/class="route-offline-icon/g)??[]).length,1);
 assert.equal((body.match(/class="route-valid-icon/g)??[]).length,1);
 assert.match(body,/Inactive · Destination: Unavailable/);
 const vehicle=renderLanes({bundle:bundle([lane]),nodeStatus:node=>node.id==='source'?{tone:'muted',label:'Vehicle inactive'}:{tone:'accent',label:'Ready'}});
 assert.match(vehicle,/Inactive · Source: Vehicle inactive/);
});

test('empty connection overview shows endpoints, Add and exact empty hint without editing data',()=>{
 const empty=bundle(),original=JSON.stringify(empty),body=renderLanes({bundle:empty,addConnection(){}});
 assert.match(body,/<h3 class="source-device[^\"]*">Source<\/h3>/);assert.match(body,/<h3 class="destination-device[^\"]*">Destination<\/h3>/);
 assert.match(body,/No connections yet\./);assert.match(body,/<button[^>]*class="[^"]*\badd-connection\b[^"]*"[^>]*>[\s\S]*?<\/svg>(?:<!--.*?-->|\s)*Add(?:<!--.*?-->|\s)*<\/button>/);
 assert.equal(JSON.stringify(empty),original);assert.doesNotMatch(body,/No signals\./);
});

test('route errors occupy only the affected row icon slot and expose their details',()=>{
 const body=renderLanes({bundle:bundle([lane,{...lane,id:'route-2'}]),routeIssue:id=>id==='route-2'?'Types differ. Add a conversion.':''});
 assert.equal((body.match(/class="route-error-icon/g)??[]).length,1);
 assert.equal((body.match(/class="route-valid-icon/g)??[]).length,1);
 assert.match(body,/title="Valid connection" aria-label="Valid connection"/);
 assert.match(body,/title="Types differ\. Add a conversion\." aria-label="Connection error: Types differ\. Add a conversion\."/);
 assert.ok(body.indexOf('data-lane-id="route-2"')<body.indexOf('class="route-error-icon'));
 assert.doesNotMatch(body,/class="chain-error/);
});

test('shared destination behavior is explained by an info icon while route errors take priority',()=>{
 const info='The last source whose value changes controls this axis.';
 const body=renderLanes({bundle:bundle([lane]),routeInfo:()=>info});assert.match(body,/class="route-info-icon/);assert.match(body,/title="The last source whose value changes controls this axis\."/);
 const error=renderLanes({bundle:bundle([lane]),routeInfo:()=>info,routeIssue:()=> 'Invalid route'});assert.match(error,/route-error-icon/);assert.doesNotMatch(error,/route-info-icon/);
});

test('transform chips delete only with middle-click and never expose a hover delete button',()=>{
 const deleted=[],body=renderLanes({bundle:bundle([lane]),removeTransform:(...args)=>deleted.push(args)});
 assert.match(body,/class="transform-chip[^\"]*"/);assert.doesNotMatch(body,/remove-transform|aria-label="Delete Scale stage"/);
 assert.match(body,/Middle-click to delete/);
 const event=button=>({button,preventDefault(){this.prevented=true;},stopPropagation(){this.stopped=true;}});
 const left=event(0);middleDelete(left,'stage','route');assert.equal(deleted.length,0);assert.equal(left.prevented,undefined);
 const middle=event(1);middleDelete(middle,'stage','route');assert.deepEqual(deleted,[['stage','route']]);assert.equal(middle.prevented,true);assert.equal(middle.stopped,true);
 const right=event(2);middleDelete(right,'stage','route');assert.equal(deleted.length,1);
 renderLanes({bundle:bundle([lane]),readOnly:true,removeTransform:(...args)=>deleted.push(args)});middleDelete(event(1),'stage','route');assert.equal(deleted.length,1);
});

test('settings slide below the selected row and preserve the full-width three-column overview',()=>{
 const wrapper=`<script>import Lanes from './ProfileSignalLanes.svelte';
 const c={delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:null};
 const p=(id,direction)=>({id,name:id,direction,contract:c});
 const stage={id:'stage',name:'Scale stage',operation:{kind:'identity'},inputs:[p('in','input')],outputs:[p('out','output')]};
 const nodes=[{id:'source',name:'Source'},{id:'target',name:'Destination'},{id:'stage',name:'Scale stage',processing:stage}];
 const bundle={id:'bundle',binding:{id:'route',from:{nodeId:'source',portId:'out'},to:{nodeId:'target',portId:'in'}},lanes:[]};
 const close=()=>{};</script>
 {#snippet settings(node)}<label>Factor <input value="2"/></label>{/snippet}
 {#snippet draft()}<div>Source draft</div><div>Transform draft</div><div>Destination draft</div>{/snippet}
 <Lanes {bundle} {nodes} {close} activeTransform="stage" transformSettings={settings} draftConnection={draft}/>`;
 const wrapperCode=transpile(compile(wrapper,{filename:'SignalLanesWrapper.svelte',generate:'server'}).js.code),exports={};
 const wrappedContext={...context,require(name){if(name==='./ProfileSignalLanes.svelte')return {default:Lanes};return context.require(name);}};
 vm.runInNewContext(wrapperCode,{...wrappedContext,exports},{filename:'SignalLanesWrapper.svelte'});
 const body=render(exports.default,{}).body;
 assert.match(body,/class="signal-lane pending-connection[^\"]*"/);assert.match(body,/Source draft[\s\S]*Transform draft[\s\S]*Destination draft/);
 assert.match(body,/<div class="lane-settings[^\"]*" data-transform-settings="stage">/);
 assert.ok(body.indexOf('class="signal-lane pending-connection')<body.indexOf('class="lane-settings'),'draft settings follow the draft row');
 assert.match(componentSource,/transition:slide=\{\{duration:140\}\}/);
 assert.match(componentSource,/lanes\.find\(lane=>lane\.id===selectedLaneId&&lane\.transforms\.includes\(activeTransform\)\)\?\?lanes\.find\(lane=>lane\.transforms\.includes\(activeTransform\)\)/,'programmatic selections resolve to a row, while a clicked row takes priority');
 assert.match(componentSource,/selectTransform\(laneId,id\)/);
 assert.doesNotMatch(componentSource,/<aside class="lane-settings/);
 assert.doesNotMatch(componentSource,/overview-content\.has-settings/);
 assert.match(componentSource,/deleteOnMiddleClick\(event,id,lane\.id\)/,'row middle-click receives its lane id');
 assert.doesNotMatch(componentSource,/settings-close|Close transformation settings/);
});

test('programmatically active shared transform opens beneath the first matching row',()=>{
 const secondLane={...lane,id:'route-2'};
 const body=render(Lanes,{props:{bundle:bundle([lane,secondLane]),nodes,activeTransform:'stage',close(){},transformSettings(){return 'Factor';}}}).body;
 assert.equal((body.match(/data-transform-settings="stage"/g)??[]).length,1);
 const firstRow=body.indexOf('data-lane-id="route"'),firstSettings=body.indexOf('data-transform-settings="stage"'),secondRow=body.indexOf('data-lane-id="route-2"');
 assert.ok(firstRow<firstSettings&&firstSettings<secondRow,'settings follow the first row that contains the active transform');
});

test('active incomplete row keeps its identity, draft controls, and the Add footer in place',()=>{
 const wrapper=`<script>import Lanes from './ProfileSignalLanes.svelte';
 const c={delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:null};
 const p=(id,direction)=>({id,name:id,direction,contract:c});
 const stage={id:'stage',name:'Scale stage',operation:{kind:'identity'},inputs:[p('in','input')],outputs:[p('out','output')]};
 const nodes=[{id:'source',name:'Source'},{id:'target',name:'Destination'},{id:'stage',name:'Scale stage',processing:stage}];
 const lane={id:'incomplete-1',destination:{nodeId:'target',portId:''},sources:[{nodeId:'source',portId:''}],transforms:[],bindingIds:[]};
 const bundle={id:'bundle',binding:{id:'route',from:{nodeId:'source',portId:'out'},to:{nodeId:'target',portId:'in'}},lanes:[lane]};
 const close=()=>{},add=()=>{};</script>
 {#snippet draft()}<div class="draft-source">Source draft</div><div class="draft-chain">Transform draft</div><div class="draft-destination">Destination draft</div>{/snippet}
 <Lanes {bundle} {nodes} {close} addConnection={add} activeIncompleteRowId="incomplete-1" draftConnection={draft}/>`;
 const wrapperCode=transpile(compile(wrapper,{filename:'IncompleteSignalRow.svelte',generate:'server'}).js.code),exports={};
 const wrappedContext={...context,require(name){if(name==='./ProfileSignalLanes.svelte')return {default:Lanes};return context.require(name);}};
 vm.runInNewContext(wrapperCode,{...wrappedContext,exports},{filename:'IncompleteSignalRow.svelte'});
 const body=render(exports.default,{}).body;
 assert.match(body,/<div class="signal-lane[^\"]*"[^>]*data-lane-id="incomplete-1"[^>]*aria-label="Incomplete connection"/);
 assert.match(body,/Source draft[\s\S]*Transform draft[\s\S]*Destination draft/);
 assert.doesNotMatch(body,/pending-connection|New connection draft/);
 assert.match(body,/class="[^"]*\badd-connection\b/,'the footer can add another row while this incomplete row is active');
});

test('an unbundled lane editor renders no standalone transform UI',()=>{
 const body=render(Lanes,{props:{nodes,bundle:undefined,activeTransform:'stage',close(){},transformSettings(node){return node.name;}}}).body;
 assert.doesNotMatch(body,/Transform settings|transform-library|data-transform-settings|data-transform-id/);
});


test('multiple source controllers use separate numbered header rows and matching input badges',()=>{
 const pedals={id:'pedals',name:'Pedals'},multi={...lane,sources:[endpoint('pedals','brake'),endpoint('source','trigger')]};
 const body=renderLanes({bundle:bundle([multi]),nodes:[...nodes,pedals]}),header=body.match(/<header[^>]*>([\s\S]*?)<\/header>/)?.[1]??'';
 assert.equal((header.match(/data-source-id=/g)??[]).length,2);assert.doesNotMatch(header,/ \+ /);
 assert.match(header,/data-source-id="source"[\s\S]*?data-source-number="1"/);assert.match(header,/data-source-id="pedals"[\s\S]*?data-source-number="2"/);
 assert.match(body,/data-endpoint-side="from"[\s\S]*?data-source-number="2"[\s\S]*?<strong[^>]*>brake<\/strong>/);
 assert.match(body,/data-endpoint-side="from"[\s\S]*?data-source-number="1"[\s\S]*?<strong[^>]*>trigger<\/strong>/);
 const single=renderLanes({bundle:bundle([lane])});assert.doesNotMatch(single,/data-source-number=/);
});

import { withoutHydrationMarkers } from './test-component-loader.mjs';
import {installGameReadModelFixture,prepareProfileGameSource} from './game-read-models/ui-fixture.mjs';
import {readModelFixture} from './profile-read-models/test-fixture.mjs';
import {discoveredGames} from './game-test-fixtures.mjs';
import {webcrypto} from 'node:crypto';
import packageInfo from '../../package.json' with {type:'json'};
import assert from 'node:assert/strict';import test from 'node:test';import{readFile}from'node:fs/promises';import vm from'node:vm';import ts from'typescript';import{compile}from'svelte/compiler';import{render}from'svelte/server';import * as server from'svelte/internal/server';import * as svelte from'svelte';import{loadModules,libModuleName}from'./test-module-loader.mjs';
const modules=await loadModules(['./dialog','./profile-canvas/device-identity','./profile-control-connections','./profile-game-source','./profile-virtual-slots','./profile-chain-edit','./profile-connection-draft','./profile-overview-routing','./controllers','./controller-inputs','./persistence/ui-preferences','./ui-settings-guard','./profile-discovery','./profile-wire-layout','./profile-input-availability','./canvas-styling','./canvas-navigation','./profile-canvas-render','./profile-overview-layout','./profile-route-endpoints','./profile-signal-overview','./profile-game-context','./profile-retired-recovery','./profile-desktop-preview','./profile-desktop-runtime','./runtime-config','./panel-input-metadata','./games','./game-telemetry','./game-settings-navigation','./cockpit-history','./profiles','./profile-library','./profile-inventory','./profile-graph','./profile-companion-authoring','./profile-debug-graph','./profile-graph-history','./profile-processing','./profile-transform-drafts','./profile-canvas-construction','./profile-learning','./profile-learning-controller','./profile-automatic','./profile-automatic-controller','./profile-compilation','./profile-runtime','./profile-runtime-controller','./profile-inspection','./profile-inspection-controller','./profile-activity','./profile-activity-controller','./profile-editor','./profile-canvas','./profile-port-browser','./profile-vehicle-conflicts']);
modules.get('./games').updateGameCatalogue(discoveredGames);
modules.set('./profile-read-models/shared',readModelFixture());
modules.set('./profile-resources-shared',{observeProfileResources:()=>()=>{}});
modules.set('./profile-activation-observation',{observeProfileActivation:()=>()=>{}});
modules.set('./streams/shared',{SharedObservations:class {
  constructor(){throw new Error('Server rendering must not open an observation.');}
}});
await installGameReadModelFixture(modules);
modules.set('./profile-samples/shared',{observeProfileNodeSamples(_owner,_nodeId,listener){listener({status:'connecting'});return()=>{};}});
modules.set('./notifications',{notify:()=>{throw new Error('Rendering must not replay save notifications.');}});
modules.set('./profile-palette',(await loadModules(['./profile-palette'])).get('./profile-palette'));
const noRequest=()=>{throw new Error('Rendering/navigation must not send a native request.');};
modules.set('./profile-editor-snapshot',(await loadModules(['./profile-editor-snapshot'])).get('./profile-editor-snapshot'));
modules.set('@tauri-apps/api/core',{isTauri:()=>false,invoke:noRequest});
modules.set('@tauri-apps/api/webviewWindow',{getCurrentWebviewWindow:noRequest});
const componentCache=new Map();async function component(name){if(componentCache.has(name))return componentCache.get(name);const filename=new URL(name,import.meta.url);const{js}=compile(prepareProfileGameSource((await readFile(filename,'utf8')).replace('const overview=true','const overview=false')),{filename:filename.pathname,generate:'server'});const dependencies=new Map();for(const match of js.code.matchAll(/from\s+['"]([^'"]+\.svelte)['"]/g))dependencies.set(libModuleName(match[1],filename),{default:await component(libModuleName(match[1],filename))});const exports={};vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,require(name){name=libModuleName(name,filename);if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(dependencies.has(name))return dependencies.get(name);if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest:noRequest};throw new Error(`Unexpected dependency ${name}`);}},{filename:filename.pathname});componentCache.set(name,exports.default);return exports.default;}
const Button = await component('./Button.svelte');
const ProfilesPanel=await component('./ProfilesPanel.svelte'),ProfileCanvas=await component('./ProfileCanvas.svelte');
const{DEFAULT_PROFILE_ID}=modules.get('./profiles');const{ProfileEditorStore,blankProfile,seedProfile}=modules.get('./profile-editor');const hash=`sha256:${'1'.repeat(64)}`;const uid=n=>`11111111-1111-4111-8111-${String(n).padStart(12,'0')}`;const plain=value=>JSON.parse(JSON.stringify(value));
const resource=(type,n)=>({id:`native:${type}:${n}`,name:`${type} ${n}`,resourceType:type,availability:type==='game-integration'?'unavailable':'online',generation:'1',capabilityRevision:hash,portCount:type==='game-integration'?20000:10,cachedPortCount:10,connections:[{scope:'fixture',key:String(n),route:{id:`route${n}`,transport:type==='osg-module'?'can':type==='game-integration'?'integration':'hid',providerGeneration:'boot',attributes:{gateway:'Gateway-1',owner:'fixture-owner'},baselineReady:false,writable:false,priority:1}}],attributes:{gameId:type==='game-integration'?'dcs':''},diagnostics:type==='game-integration'?['Game closed; waiting for matching context']:[]});
const inventory=['host-controller','osg-module','companion','game-integration'].flatMap(type=>[resource(type,1),resource(type,2)]);
function harness({readOnly=false}={}){const docs=new Map([[DEFAULT_PROFILE_ID,{...blankProfile(uid(1),'Default'),id:DEFAULT_PROFILE_ID}]]);const calls=[];let id=10;const summary=d=>({id:d.id,name:d.name,revision:d.revision,isDefault:d.id===DEFAULT_PROFILE_ID,semanticHash:hash});const session={selectedProfileId:DEFAULT_PROFILE_ID,selectionMode:'manual',state:'stopped',appliedSnapshot:{profileId:DEFAULT_PROFILE_ID,revision:1,semanticHash:hash},fault:null};const api={async list(){return{profiles:[...docs.values()].map(summary),session,readOnly};},async getAssignments(id){calls.push(['get',id]);return{document:plain(docs.get(id)),assignments:[],session};},async editorSave(document,expectedRevision,assignments){calls.push(['save',expectedRevision]);const saved={...plain(document),revision:expectedRevision===null?1:expectedRevision+1};docs.set(saved.id,saved);return{document:saved,assignments:plain(assignments),profiles:[...docs.values()].map(summary),session};}};const client={listAll:async()=>({resources:inventory}),inspect:noRequest};return{docs,calls,client,store:new ProfileEditorStore(api,client,()=>uid(id++))};}
const html=(store,client)=>render(ProfilesPanel,{props:{editorStore:store,resourceClient:client,openGameSettings:noRequest}}).body.replace(/<!--[\s\S]*?-->/g,'');

test('incomplete inventory shows a checking state instead of falsely declaring saved components broken',()=>{
 const seeded=seedProfile(uid(1),[resource('host-controller',1)]),props={document:seeded.document,assignments:seeded.assignments,inventory:[],inventoryLoaded:false,inventoryClient:{inspect:noRequest},selectedId:seeded.document.resources[0].id,change:noRequest};
 const pending=render(ProfileCanvas,{props}).body;assert.ok(pending.includes('Checking availability'));assert.ok(!pending.includes('Broken'));
 const missing=render(ProfileCanvas,{props:{...props,inventoryLoaded:true}}).body;assert.ok(missing.includes('Broken'));
});

async function vehicleWorkspace({readOnly=false}={}){
 const h=harness({readOnly}),document=blankProfile(uid(20),'Vehicle rig'),value=modules.get('./profile-game-context').profileSetGameContext({document,assignments:[]},'assetto-corsa',[]);
 value.document.vehicleTabs=[{id:'roadster',gameId:'assetto-corsa',vehicleId:'roadster_model',vehicleName:'Roadster',nodeIds:[]},{id:'cup',gameId:'assetto-corsa',vehicleId:'cup_model',vehicleName:'Cup car',nodeIds:[]}];
 h.docs.set(document.id,value.document);await h.store.refresh();await h.store.open(document.id);return h;
}
test('all configured aircraft integrations acquire their catalogues and ignore a late reply after changing profiles',async()=>{
 const filename=new URL('./ProfilesPanel.svelte',import.meta.url),source=(await readFile(filename,'utf8')).replace('</script>','captureDcs({loadDcsVehicleCatalogue,get state(){return {dcsCatalogueBusy,dcsCatalogueError,routingInventory};}});</script>'),{js}=compile(prepareProfileGameSource(source),{filename:filename.pathname,generate:'server'}),exports={};let handlers;
 vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,captureDcs(value){handlers=value;},require(name){name=libModuleName(name,filename);if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(name.endsWith('.svelte'))return{default:()=>{}};if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest:noRequest};throw new Error(`Unexpected DCS dependency ${name}`);}},{filename:filename.pathname});
 const prepare=async()=>{const h=harness();await h.store.refresh();h.store.beginBlank([]);let value=modules.get('./profile-game-context').profileSetGameContext(h.store.state.editor,'dcs',[]);value.document.vehicleTabs=[{id:'aircraft',gameId:'dcs',vehicleId:'F-16C_50',vehicleName:'Viper',nodeIds:[]}];value=modules.get('./profile-game-context').profileAddVehicleIntegration(value,'aircraft',[]);value.document.vehicleTabs.push({id:'hornet',gameId:'dcs',vehicleId:'FA-18C_hornet',vehicleName:'Hornet',nodeIds:[]});value=modules.get('./profile-game-context').profileAddVehicleIntegration(value,'hornet',[]);h.store.update(value.document,value.assignments);return h;};
 const viper={...resource('game-integration',3),id:'native:dcs:F-16C',attributes:{gameId:'dcs',aircraftModule:'F-16C',vehicleAliases:'["F-16C_50"]'}};
 const h=await prepare(),calls=[];h.client.dcsVehicle=async vehicleId=>{calls.push(vehicleId);return vehicleId==='F-16C_50'?viper:{...viper,id:'native:dcs:Hornet',attributes:{gameId:'dcs',aircraftModule:'FA-18C_hornet'}};};render(exports.default,{props:{editorStore:h.store,resourceClient:h.client}}).body;
 await handlers.loadDcsVehicleCatalogue();const tab=h.store.state.editor.document.vehicleTabs[0];assert.equal(h.store.state.editor.assignments.find(row=>row.resourceId===tab.nodeIds[0]).sourceId,viper.id);assert.deepEqual(calls,['F-16C_50','FA-18C_hornet']);const hornet=h.store.state.editor.document.vehicleTabs[1];assert.equal(h.store.state.editor.assignments.find(row=>row.resourceId===hornet.nodeIds[0]).sourceId,'native:dcs:Hornet');assert.equal(handlers.state.dcsCatalogueError,'');assert.deepEqual(h.calls,[]);
 const stale=await prepare();let finish;stale.client.dcsVehicle=()=>new Promise(resolve=>finish=resolve);render(exports.default,{props:{editorStore:stale.store,resourceClient:stale.client}}).body;const pending=handlers.loadDcsVehicleCatalogue();stale.store.beginBlank([]);const other=plain(stale.store.state.editor);finish(viper);await pending;assert.deepEqual(plain(stale.store.state.editor),other);assert.deepEqual(stale.calls,[]);
});

test('dropping an integration acquires its source, scope and position in one undoable edit',async()=>{
 const filename=new URL('./ProfilesPanel.svelte',import.meta.url),source=(await readFile(filename,'utf8')).replace('</script>','captureIntegration({addIntegration,history,get state(){return {notice,integrationDropBusy};}});</script>'),{js}=compile(prepareProfileGameSource(source),{filename:filename.pathname,generate:'server'}),exports={};let handlers;
 vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,captureIntegration(value){handlers=value;},require(name){name=libModuleName(name,filename);if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(name.endsWith('.svelte'))return{default:()=>{}};if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest:noRequest};throw new Error('Unexpected integration dependency '+name);}},{filename:filename.pathname});
 const h=harness();await h.store.refresh();h.store.beginBlank([]);const initial=modules.get('./profile-game-context').profileSetGameContext(h.store.state.editor,'dcs',[]);h.store.update(initial.document,initial.assignments);const before=plain(h.store.state.editor),calls=[];
 const observed={...resource('game-integration',3),id:'native:dcs:AH6',attributes:{gameId:'dcs',aircraftModule:'AH-6J',vehicleAliases:'["AH-6J"]'}};h.client.dcsVehicle=async id=>{calls.push(id);return observed;};h.client.listAll=async()=>({resources:[observed]});await h.store.refreshInventory();
 render(exports.default,{props:{editorStore:h.store,resourceClient:h.client}}).body;await handlers.addIntegration({id:'AH-6J',name:'AH-6J'},{x:420,y:235});
 const current=h.store.state.editor,scope=current.document.vehicleTabs[0],block=current.document.resources.find(node=>scope.nodeIds.includes(node.id));assert.ok(block);assert.equal(block.name,'AH-6J');assert.equal(scope.vehicleId,'AH-6J');assert.deepEqual(plain(current.document.editor.positions.find(point=>point.nodeId===block.id)),{nodeId:block.id,x:420,y:235});assert.equal(current.assignments.find(assignment=>assignment.resourceId===block.id).sourceId,observed.id);assert.deepEqual(calls,['AH-6J']);assert.equal(handlers.state.notice,'');assert.equal(handlers.state.integrationDropBusy,false);assert.deepEqual(h.calls,[]);
 const added=plain(current);assert.equal(handlers.history.status.undoLabel,'Add integration');assert.equal(handlers.history.step('undo'),true);assert.deepEqual(plain(h.store.state.editor.document),before.document);assert.deepEqual(plain(h.store.state.editor.assignments),before.assignments);assert.equal(handlers.history.status.canUndo,false);assert.equal(handlers.history.step('redo'),true);assert.deepEqual(plain(h.store.state.editor.document),added.document);assert.deepEqual(plain(h.store.state.editor.assignments),added.assignments);
});

test('component palette offers paired companions and output blocks with all accordions closed',async()=>{
 const Palette=await component('./ProfileComponentPalette.svelte');
 const paired={...resource('companion',1),name:'Browser tablet',portCount:0,attributes:{componentKind:'paired-companion',companionId:'tablet'}};
 const offline={...paired,id:'offline-tablet',name:'Offline tablet',availability:'offline',attributes:{...paired.attributes,companionId:'offline'}};
 const panel={...paired,id:'old-panel',name:'Flight instruments panel',attributes:{companionId:'tablet',publicationHash:hash}};
 const body=render(Palette,{props:{inventory:[...inventory.filter(resource=>resource.resourceType!=='companion'),paired,offline,panel],assignedIds:new Set(),resourceCount:0,virtualCount:0,keyboardAdded:false,mouseAdded:false,refresh:noRequest,addResource:noRequest,addVirtual:noRequest,addDesktop:noRequest}}).body;
 for(const name of ['Component palette','Search components','Add Browser tablet','Add Offline tablet','Add virtual controller','Add keyboard','Add mouse','Controllers','OSG devices','Groups'])assert.ok(body.includes(name),name);
 assert.ok(!body.includes('Flight instruments panel'));for(const label of ['Add Transformation','Add Multiply','Add Map range','Add Compare','Add Format text'])assert.ok(!body.includes(label),label);assert.ok(!body.includes('type="checkbox"'));
 assert.doesNotMatch(body,/data-processing-preset=/);assert.ok(!/<details[^>]*\sopen(?:\s|>)/.test(body),'Every palette accordion starts closed.');
 assert.ok(!/<button[^>]*aria-label="Add Offline tablet"[^>]*disabled/.test(body),'A paired offline companion remains addable.');
 assert.match(body,/<button[^>]*aria-label="Add Offline tablet"[^>]*draggable="true"/);
 for(const label of ['Add virtual controller','Add keyboard','Add mouse'])assert.match(body,new RegExp(`<button[^>]*aria-label="${label}"[^>]*draggable="true"`));
});

test('palette panel rows use exact publications for each compatible companion and expose loading and retry',async()=>{
 const Palette=await component('./ProfileComponentPalette.svelte'),paired={...resource('companion',1),name:'Browser tablet',attributes:{componentKind:'paired-companion',companionId:'tablet'}},other={...paired,id:'small-tablet',name:'Small tablet',attributes:{componentKind:'paired-companion',companionId:'small'}},first={panelId:'instruments',publicationHash:hash,capabilityFingerprint:hash,title:'Old instruments',controlCount:1,assetCount:0},latest={...first,publicationHash:`sha256:${'2'.repeat(64)}`,title:'Flight instruments',controlCount:3,compatibility:[{companionId:'tablet',compatible:true},{companionId:'small',compatible:false,reason:'Too small'}]};
 const props={inventory:[paired,other],assignedIds:new Set(),resourceCount:0,virtualCount:0,keyboardAdded:false,mouseAdded:false,refresh:noRequest,addResource:noRequest,addVirtual:noRequest,addDesktop:noRequest,companionPanels:[first,latest],companionPanelsLoaded:true};
 const body=render(Palette,{props}).body;assert.ok(body.includes('Add Flight instruments to Browser tablet'));assert.ok(!body.includes('Add Flight instruments to Small tablet'));assert.ok(!body.includes('Old instruments'));assert.ok(body.includes(`data-panel-publication="${latest.publicationHash}"`));assert.match(body,/<button[^>]*data-panel-source-id="native:companion:1"[^>]*draggable="true"/);
 const pending=render(Palette,{props:{...props,companionPanelsBusy:true}}).body;assert.ok(pending.includes('Reading saved panels…'));
 const failed=render(Palette,{props:{...props,companionPanelsError:'Disconnected catalogue'}}).body;assert.ok(failed.includes('Retry saved panels'));assert.ok(failed.includes('Disconnected catalogue'));
 const used=render(Palette,{props:{...props,capturedCompanionIds:new Set([paired.id])}}).body;assert.match(used,/<button[^>]*data-panel-source-id="native:companion:1"[^>]*disabled/);
});

test('dropping a companion panel captures and places it in one undoable edit and ignores late metadata after navigation',async()=>{
 const filename=new URL('./ProfilesPanel.svelte',import.meta.url),source=(await readFile(filename,'utf8')).replace('</script>','capturePanelDrop({refreshCompanionPanels,addCompanionPanel,history,get state(){return {notice,companionDropBusy};}});</script>'),{js}=compile(prepareProfileGameSource(source),{filename:filename.pathname,generate:'server'}),exports={};let handlers;
 vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,capturePanelDrop(value){handlers=value;},require(name){name=libModuleName(name,filename);if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(name.endsWith('.svelte'))return{default:()=>{}};if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest:noRequest};throw new Error(`Unexpected panel drop dependency ${name}`);}},{filename:filename.pathname});
 const paired={...resource('companion',1),name:'Browser tablet',attributes:{componentKind:'paired-companion',companionId:'tablet'}},panel={panelId:'instruments',publicationHash:hash,capabilityFingerprint:hash,title:'Flight instruments',controlCount:1,assetCount:0,compatibility:[{companionId:'tablet',compatible:true}]},catalogue={schemaVersion:1,revision:hash,panels:[panel],diagnostics:[]},page={schemaVersion:1,resourceId:paired.id,publicationHash:hash,capabilityFingerprint:hash,identityFingerprint:hash,offset:0,total:0,ports:[],diagnostics:[]};
 const prepare=async()=>{const h=harness();h.client.listAll=async()=>({resources:[paired]});await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank([]);return h;};
 const h=await prepare(),calls=[],client={catalogue:async()=>{calls.push('catalogue');return catalogue;},inspect:async(sourceId,publicationHash)=>{calls.push(['inspect',sourceId,publicationHash]);return page;}};render(exports.default,{props:{editorStore:h.store,resourceClient:h.client,companionClient:client}}).body;await handlers.refreshCompanionPanels();const before=plain(h.store.state.editor);
 await handlers.addCompanionPanel(paired.id,hash,{x:125,y:225});const current=h.store.state.editor,block=current.document.resources[0];assert.equal(block.name,panel.title);assert.deepEqual(plain(current.document.companionAssignments),[{resourceId:block.id,panelId:'instruments',publicationHash:hash}]);assert.deepEqual(plain(current.document.editor.positions),[{nodeId:block.id,x:125,y:225}]);assert.deepEqual(plain(current.assignments),[{resourceId:block.id,sourceId:paired.id,ports:[]}]);assert.equal(current.document.resources.length,1);assert.equal(handlers.state.notice,'');assert.equal(handlers.state.companionDropBusy,false);assert.deepEqual(calls,['catalogue','catalogue',['inspect',paired.id,hash]]);assert.deepEqual(h.calls,[]);
 const undo=handlers.history;assert.equal(undo.step('undo'),true);assert.deepEqual(plain(h.store.state.editor.document),before.document);assert.deepEqual(plain(h.store.state.editor.assignments),before.assignments);assert.equal(undo.step('redo'),true);assert.equal(h.store.state.editor.document.companionAssignments.length,1);
 const stale=await prepare();let finish;const late={catalogue:async()=>catalogue,inspect:()=>new Promise(resolve=>finish=resolve)};render(exports.default,{props:{editorStore:stale.store,resourceClient:stale.client,companionClient:late}}).body;await handlers.refreshCompanionPanels();const pending=handlers.addCompanionPanel(paired.id,hash,{x:10,y:10});for(let i=0;i<10&&!finish;i++)await Promise.resolve();assert.equal(typeof finish,'function');stale.store.beginBlank([]);const other=plain(stale.store.state.editor);finish(page);await pending;assert.deepEqual(plain(stale.store.state.editor),other);assert.deepEqual(stale.calls,[]);
});

test('palette prevents duplicate physical companions across legacy assignments and respects each component capacity',async()=>{
 const Palette=await component('./ProfileComponentPalette.svelte'),paired={...resource('companion',1),name:'Browser tablet',attributes:{componentKind:'paired-companion',companionId:'tablet'}},legacy={...paired,id:'old-panel',attributes:{companionId:'tablet'}};
 const props={inventory:[paired,legacy,resource('host-controller',1)],assignedIds:new Set([legacy.id]),resourceCount:64,virtualCount:8,keyboardAdded:true,mouseAdded:true,refresh:noRequest,addResource:noRequest,addVirtual:noRequest,addDesktop:noRequest};
 const body=render(Palette,{props}).body;
 for(const label of ['Add Browser tablet','Add host-controller 1','Add virtual controller','Add keyboard','Add mouse'])assert.match(body,new RegExp(`<button[^>]*aria-label="${label}"[^>]*disabled`),label);
 const readOnly=render(Palette,{props:{...props,resourceCount:0,virtualCount:0,keyboardAdded:false,mouseAdded:false,assignedIds:new Set(),disabled:true}}).body;
 for(const label of ['Add Browser tablet','Add host-controller 1','Add virtual controller','Add keyboard','Add mouse'])assert.match(readOnly,new RegExp(`<button[^>]*aria-label="${label}"[^>]*disabled`),label);
 assert.ok(!readOnly.includes('draggable="true"'));
});

test('drop addition places one component without shifting implicit existing blocks or changing viewport and is one Undo edit',()=>{
 const {profilePlaceComponent}=modules.get('./profile-palette'),{canvasNodes}=modules.get('./profile-canvas'),graph=modules.get('./profile-graph'),{ProfileGraphHistory}=modules.get('./profile-graph-history');
 const value=seedProfile(uid(4),inventory.filter(item=>item.resourceType==='host-controller'));value.document.editor.positions=[];value.document.editor.viewport={x:-174,y:88,zoom:.6};const before=plain(value),positions=canvasNodes(value.document,value.assignments,inventory).map(node=>({nodeId:node.id,...node.position}));
 const next=graph.graphSetVirtual(value,{id:'dropped',name:'Virtual controller',required:false,layout:{buttons:['fire'],axes:[],hats:[]}});next.document=profilePlaceComponent(value.document,next.document,'dropped',{x:-128.5,y:472.25});
 assert.deepEqual(plain(next.document.editor.positions),[...positions,{nodeId:'dropped',x:-128.5,y:472.25}]);assert.deepEqual(plain(next.document.editor.viewport),before.document.editor.viewport);assert.deepEqual(plain(value),before);
 const history=new ProfileGraphHistory(value);history.commit(next,'Add component');assert.deepEqual(plain(history.undo()),before);assert.deepEqual(plain(history.redo()),plain(next));
 for(const position of [{x:NaN,y:1},{x:0,y:Infinity},{x:1e6+1,y:0}])assert.throws(()=>profilePlaceComponent(value.document,next.document,'dropped',position),/bounded canvas/);
});

test('drop admission rechecks inventory, capacities and companion aliases after a drag starts',()=>{
 const {profilePaletteCanAdd}=modules.get('./profile-palette'),document=blankProfile(uid(5)),paired={...resource('companion',1),attributes:{componentKind:'paired-companion',companionId:'tablet'}},legacy={...paired,id:'old-panel',attributes:{companionId:'tablet'}},assignments=[{resourceId:'other',sourceId:legacy.id,ports:[]}];
 const component={kind:'resource',sourceId:paired.id};assert.equal(profilePaletteCanAdd(component,document,[],[paired,legacy]),true);assert.equal(profilePaletteCanAdd(component,document,assignments,[paired,legacy]),false);assert.equal(profilePaletteCanAdd(component,document,[],[]),false);assert.equal(profilePaletteCanAdd({kind:'resource',sourceId:legacy.id},document,[],[paired,legacy]),false);
 document.resources=Array.from({length:64},(_,i)=>({id:`resource-${i}`,name:'Resource',kind:'device',required:false,ports:[]}));assert.equal(profilePaletteCanAdd(component,document,[],[paired]),false);
 document.virtualOutputs=Array.from({length:8},(_,i)=>({id:`virtual-${i}`}));assert.equal(profilePaletteCanAdd({kind:'virtual'},document,[],[]),false);document.desktopOutputs=[modules.get('./profile-desktop-blocks').desktopBlock('keyboard','desktop')];assert.equal(profilePaletteCanAdd({kind:'desktop'},document,[],[]),false);
});

test('palette additions join the drop group in the same undoable edit for resources and outputs',()=>{
 const {profilePlaceComponent}=modules.get('./profile-palette'),{canvasCreateGroup}=modules.get('./profile-canvas'),{ProfileGraphHistory}=modules.get('./profile-graph-history');
 const before=canvasCreateGroup(blankProfile(uid(6)),'Controls'),after=plain(before);after.resources=[{id:'wheel',name:'Wheel',kind:'device',required:false,ports:[]}];
 const placed=profilePlaceComponent(before,after,'wheel',{x:40,y:60});assert.deepEqual(plain(placed.editor.groups[0].members),['wheel']);
 const virtual=modules.get('./profile-graph').graphSetVirtual({document:placed,assignments:[]},{id:'vjoy',name:'Output',required:false,layout:{buttons:['fire'],axes:[],hats:[]}});
 const second=profilePlaceComponent(placed,virtual.document,'vjoy',{x:100,y:80}),history=new ProfileGraphHistory({document:placed,assignments:[]});history.commit({document:second,assignments:[]},'Add output');assert.deepEqual(plain(history.current.document.editor.groups[0].members),['wheel','vjoy']);assert.deepEqual(plain(history.undo().document.editor.groups[0].members),['wheel']);assert.deepEqual(plain(history.redo().document.editor.groups[0].members),['wheel','vjoy']);
});

test('draft controller effect summary survives save and reopen without claiming applied publication or changing its revision',async()=>{
 const h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();const session=plain(h.store.state.session),{ProfileEditorUndo}=modules.get('./profile-graph-history'),graph=modules.get('./profile-graph'),undo=new ProfileEditorUndo(h.store),devices=h.store.state.editor.document.resources.filter(resource=>resource.kind==='device');
 let value={document:plain(h.store.state.editor.document),assignments:plain(h.store.state.editor.assignments)};value.document.name='Effect choices';value=graph.graphSetRuntimeOverride(value,devices[0].id,true);value=graph.graphSetRuntimeOverride(value,devices[1].id,false);value=graph.graphSetVisibility(value,devices[1].id,'hidden-while-active');value=graph.graphSetVirtual(value,{id:'virtual-one',name:'Requested output',required:false,layout:{buttons:['fire'],axes:[],hats:[]}});undo.edit(value.document,value.assignments,'Edit controller choices');
 const check=()=>{const body=html(h.store,h.client);for(const label of ['Draft controller effects','1 enable while active','1 disable while active','2 keep configured','1 hide-while-active requests','1 requested virtual controllers','Draft requests','Activation checks device support and ownership','Save applies changes when this profile is active.'])assert.ok(body.includes(label),label);assert.deepEqual(plain(h.store.state.session),session);};
 check();assert.deepEqual(h.calls,[]);await h.store.save();const id=h.store.state.editor.document.id;h.store.back();await h.store.open(id);check();assert.deepEqual(h.calls.map(call=>call[0]),['save','get']);
});

test('publication policy follows saved-revision Undo/Redo, reopen, copy and portable export independently of runtime ownership',async()=>{
 const h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();const first=h.store.state.editor.document.resources.find(resource=>resource.kind==='device').id,{ProfileEditorUndo}=modules.get('./profile-graph-history'),{graphSetRuntimeOverride}=modules.get('./profile-graph'),undo=new ProfileEditorUndo(h.store),session=plain(h.store.state.session);
 let value={document:plain(h.store.state.editor.document),assignments:plain(h.store.state.editor.assignments)};value.document.name='Publication policy';value=graphSetRuntimeOverride(value,first,false);undo.edit(value.document,value.assignments,'Disable publication');await h.store.save();const id=h.store.state.editor.document.id;assert.deepEqual(plain(h.docs.get(id).overrides),[{resourceId:first,enabled:false}]);assert.equal(undo.step('undo'),true);assert.deepEqual(plain(h.store.state.editor.document.overrides),[]);assert.equal(undo.step('redo'),true);assert.equal(h.store.state.editor.document.revision,1);h.store.back();await h.store.open(id);assert.deepEqual(plain(h.store.state.editor.document.overrides),[{resourceId:first,enabled:false}]);
 const portable=modules.get('./profiles').parseProfileDocument(modules.get('./profiles').exportProfileDocument(plain(h.store.state.editor.document)));assert.deepEqual(plain(portable.overrides),[{resourceId:first,enabled:false}]);h.store.back();await h.store.beginCopy(id);assert.deepEqual(plain(h.store.state.editor.document.overrides),[{resourceId:first,enabled:false}]);assert.deepEqual(plain(h.store.state.session),session);assert.deepEqual(h.calls.map(call=>call[0]),['save','get','get']);
});

test('group and collapsed-port authoring survives atomic Save, reopen, copy, export and saved-revision Undo/Redo',async()=>{
 const h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();const {ProfileEditorUndo}=modules.get('./profile-graph-history'),{canvasSaveGroup,canvasTogglePorts}=modules.get('./profile-canvas'),undo=new ProfileEditorUndo(h.store),first=h.store.state.editor.document.resources[0].id;
 const grouped=canvasSaveGroup(h.store.state.editor.document,'Controls',[first]);grouped.name='Grouped rig';undo.edit(grouped,undefined,'Group controls');undo.edit(canvasTogglePorts(h.store.state.editor.document,first,'outputs'),undefined,'Collapse outputs');const expected=plain(h.store.state.editor.document.editor);await h.store.save();const id=h.store.state.editor.document.id;assert.equal(h.store.state.editor.document.revision,1);assert.deepEqual(plain(h.docs.get(id).editor),expected);
 assert.equal(undo.step('undo'),true);assert.equal(h.store.state.editor.document.editor.collapsedPortGroups,undefined);assert.equal(h.store.state.editor.document.revision,1);assert.equal(undo.step('redo'),true);assert.deepEqual(plain(h.store.state.editor.document.editor),expected);h.store.back();await h.store.open(id);assert.deepEqual(plain(h.store.state.editor.document.editor),expected);
 const exported=modules.get('./profiles').exportProfileDocument(plain(h.store.state.editor.document));assert.deepEqual(JSON.parse(exported).editor,expected);h.store.back();await h.store.beginCopy(id);assert.deepEqual(plain(h.store.state.editor.document.editor),expected);assert.notEqual(h.store.state.editor.document.id,id);assert.deepEqual(plain(h.store.state.editor.assignments),[]);assert.deepEqual(h.calls.map(call=>call[0]),['save','get','get']);
});

test('Profiles enters a Default-only list with visible Add and native keyboard-operable exact-profile rows',async()=>{
 const h=harness();await h.store.refresh();const body=html(h.store,h.client),plainHtml=body.replace(/<!--[\s\S]*?-->/g,'');
 assert.ok(/<h1[^>]*>Profiles<\/h1>/.test(body));assert.match(body,/<button[^>]*>[^]*?Add/);
 const actions=plainHtml.match(/<div\b[^>]*class="[^"]*\bpage-actions\b[^"]*"[^>]*>([^]*?)<\/div><\/div>/)?.[1];
 assert.ok(actions);assert.match(actions,/<button\b[^>]*>\s*<svg\b[^]*?<\/svg>\s*Import<\/button>\s*<button\b[^>]*>[^]*?Add<\/button>/);
 assert.match(plainHtml,/<div\b[^>]*class="[^"]*\blist-tools\b[^"]*"[^>]*>\s*<span>1 profile<\/span>\s*<\/div>/);
 assert.ok(!body.includes('Refresh profiles'));assert.ok(!body.includes(' components'));
 const row=body.match(/<button[^>]*class="[^"]*\bprofile-row\b[^"]*"[^>]*>/)?.[0];assert.ok(row);assert.match(row,/aria-label="Edit Default"/);assert.match(row,/title="Default"/);
 assert.match(body,/<button[^>]*title="Activate saved profile \(hardware only\)"[^>]*aria-label="Activate Default"[^>]*disabled/);
 assert.match(plainHtml,/<strong[^>]*>Default<\/strong>\s*<(span|small)\b[^>]*>Built-in<\/\1>/);
 assert.ok(!body.includes('Built-in · editable'));assert.doesNotMatch(plainHtml,/>Saved profile<\/(?:span|small)>/);
 assert.doesNotMatch(body,/aria-label="(?:Profile selection mode|Automatic profile selection)"|profile-mode-status/);assert.ok(body.includes('Runtime profile status'));assert.ok(!body.includes('Saved revision'));assert.ok(!body.includes('Profile canvas'));assert.deepEqual(h.calls,[]);
});

test('tile activation applies only the explicit saved target without editor navigation and respects current native admission',async()=>{
 const h=harness();h.docs.set(uid(2),{...blankProfile(uid(2),'Named rig'),revision:7});await h.store.refresh();const row=h.store.state.profiles.find(profile=>profile.id===uid(2)),other=h.store.state.profiles.find(profile=>profile.id===DEFAULT_PROFILE_ID),requests=[],visits=[];
 const stopped={state:'stopped',appliedSnapshot:null,owner:null,degradation:[],fault:null};let status=stopped,statusError=false,finishApply;
 const {ProfileRuntimeClient}=modules.get('./profile-runtime'),client=new ProfileRuntimeClient(async request=>{requests.push(plain(request));if(request.command==='profile_status'){if(statusError)throw new Error('Status disconnected');return status;}if(request.command==='profile_apply')return new Promise(resolve=>{finishApply=resolve;});throw new Error(`Unexpected runtime command ${request.command}`);});
 const filename=new URL('./ProfilesPanel.svelte',import.meta.url),source=(await readFile(filename,'utf8')).replace('</script>','captureActivation({activateProfile,activationDisabled,runtime});</script>'),{js}=compile(prepareProfileGameSource(source),{filename:filename.pathname,generate:'server'}),exports={};let handlers;
 vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,captureActivation(value){handlers=value;},require(name){name=libModuleName(name,filename);
  if(name==='svelte/internal/server')return server;if(name==='svelte')return{...svelte,onDestroy(){}};
  // Preserve the production onState binding while omitting child markup in SSR.
  if(name==='./ProfileRuntimeControls.svelte')return{default:(_payload,props)=>props.controller.subscribe(props.onState)};
  if(name.endsWith('.svelte'))return{default:()=>{}};if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest:noRequest};throw new Error(`Unexpected activation dependency ${name}`);
 }},{filename:filename.pathname});
 render(exports.default,{props:{editorStore:h.store,resourceClient:h.client,runtimeClient:client,onNavigate:id=>visits.push(id)}}).body;
 assert.deepEqual(requests,[]);assert.equal(handlers.activationDisabled(row),true);await handlers.activateProfile(row);assert.deepEqual(requests,[]);
 await handlers.runtime.refresh();assert.equal(handlers.activationDisabled(row),false);const applying=handlers.activateProfile(row);
 const {activationId,...applyRequest}=requests.at(-1);assert.match(activationId,/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/);assert.equal(activationId,handlers.runtime.state.activation.id);assert.deepEqual(applyRequest,{command:'profile_apply',id:row.id,expectedRevision:7,expectedActiveOwner:null});assert.equal(handlers.activationDisabled(row),true);assert.equal(handlers.activationDisabled(other),true);const pendingCount=requests.length;await handlers.activateProfile(other);assert.equal(requests.length,pendingCount);
 const applied={state:'running',appliedSnapshot:{profileId:row.id,revision:7,semanticHash:hash},owner:{session:uid(80),generation:1,profileId:row.id,profileRevision:7,gameId:null},degradation:[],fault:null};finishApply(applied);await applying;
 assert.equal(handlers.activationDisabled(row),true);assert.equal(handlers.activationDisabled(other),false);assert.equal(h.store.state.view,'list');assert.equal(h.store.state.editor,null);assert.deepEqual(h.calls,[]);assert.deepEqual(visits,[]);
 // A retained saved snapshot after Stop must not make that profile look active.
 status={...stopped,appliedSnapshot:applied.appliedSnapshot};await handlers.runtime.refresh();assert.equal(handlers.activationDisabled(row),false);
 for(const state of ['recovery-needed','transitioning','awaiting-game']){
  status=state==='awaiting-game'?{...applied,state}:{...stopped,state};await handlers.runtime.refresh();assert.equal(handlers.activationDisabled(other),true,state);const count=requests.length;await handlers.activateProfile(other);assert.equal(requests.length,count,state);
 }
 status=stopped;await handlers.runtime.refresh();assert.equal(handlers.activationDisabled(row),false);statusError=true;assert.equal(await handlers.runtime.refresh(),false);assert.equal(handlers.activationDisabled(row),true);const staleCount=requests.length;await handlers.activateProfile(row);assert.equal(requests.length,staleCount);handlers.runtime.dispose();
});

test('actual library list exposes Import and saved Export/Delete while corrupt read-only metadata protects every mutation and Default stays undeletable',async()=>{
 const rows=[{id:DEFAULT_PROFILE_ID,name:'Default',revision:1,isDefault:true,semanticHash:hash},{id:uid(2),name:'Named rig',revision:3,isDefault:false,semanticHash:hash}],client={listAll:noRequest,inspect:noRequest},store=new ProfileEditorStore({list:async()=>({profiles:rows,readOnly:true,diagnostics:['Corrupt library preserved.']}),getAssignments:noRequest,editorSave:noRequest},client);
 await store.refresh();const body=html(store,client);assert.ok(body.includes('Corrupt library preserved.'));assert.match(body,/<button[^>]*disabled[^>]*>\s*<svg\b[^]*?<\/svg>[^]*?Import<\/button>/);assert.match(body,/<button[^>]*aria-label="Delete Named rig"[^>]*disabled/);assert.ok(!body.includes('aria-label="Delete Default"'));assert.match(body,/<button[^>]*title="Export profile"[^>]*aria-label="Export Default"[^>]*>[\s\S]*?<svg\b/);assert.ok(!/<button[^>]*aria-label="Export Default"[^>]*disabled/.test(body));
});
test('Add opens a complete seeded editor with Save/Cancel/Back, zero routes, and every category including closed games',async()=>{const h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();const body=html(h.store,h.client);assert.ok(!body.includes('aria-label="Export saved profile"'));assert.match(body,/<button[^>]*>[\s\S]*?Cancel<\/button>/);for(const label of ['NEW PROFILE DRAFT','Cancel','Back to Profiles','Profile canvas','Fit all','Auto-layout','Search profile blocks','0 signal routes','0 transformations','0 requested virtual controllers','0 hide-while-active requests'])assert.ok(body.includes(label),label);assert.match(body,/<div class="editor-save-actions[^"]*">[\s\S]*?<button[^>]*class="primary-button[^"]*"[^>]*>[\s\S]*?Save<\/button>/);for(const r of inventory)assert.ok(body.includes(r.name),r.name);assert.equal((body.match(/class="resource-block /g)||[]).length,8);assert.ok(!body.includes('aria-label="Profile selection mode"'));assert.ok(body.includes('Game integration'));assert.ok(body.includes('OSG peripheral'));assert.ok(body.includes('Physical controller'));assert.ok(body.includes('Companion'));assert.ok(!body.includes('metadata-section'));assert.ok(body.includes('aria-label="Integration catalogue unavailable. Check the selected game and aircraft configuration."'));assert.deepEqual(h.calls,[]);h.store.back(true);assert.equal(h.docs.size,1);assert.ok(/<h1[^>]*>Profiles<\/h1>/.test(html(h.store,h.client)));});
test('Save adds the named row; exact reopening and unsaved Back preserve saved layout without runtime effects',async()=>{const h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();const next=plain(h.store.state.editor.document);next.name='Rally rig';next.editor.viewport={x:25,y:80,zoom:.6};h.store.update(next);await h.store.save();h.store.back();let body=html(h.store,h.client);assert.ok(body.includes('Edit Rally rig'));assert.ok(body.includes('Edit Default'));await h.store.open(next.id);body=html(h.store,h.client);assert.ok(body.includes('aria-label="Export saved profile"'));assert.match(body,/<h1[^>]*aria-label="Rally rig"[^>]*>/);assert.ok(body.includes('aria-label="Edit profile name"'));assert.ok(!/<input[^>]*aria-label="Profile name"/.test(body));assert.ok(body.includes('translate(25px,80px) scale(0.6)'));const changed=plain(h.store.state.editor.document);changed.name='Unsaved';h.store.update(changed);assert.equal(h.store.back(),false);assert.match(html(h.store,h.client),/<h1[^>]*aria-label="Unsaved"[^>]*>/);h.store.back(true);assert.equal(h.docs.get(next.id).name,'Rally rig');assert.equal(h.store.state.session.selectedProfileId,DEFAULT_PROFILE_ID);assert.deepEqual(h.calls.map(c=>c[0]),['save','get']);});
test('physical resources use the streamlined inspector without generic catalogue or transport metadata',()=>{const r=resource('osg-module',1);r.portCount=20000;r.connections.push({...r.connections[0],key:'usb',route:{...r.connections[0].route,id:'usb',transport:'usb'}});const seeded=seedProfile(uid(1),[r]);const node=seeded.document.resources[0];node.ports=[{id:'altitude',name:'Altitude',direction:'output',contract:{delivery:'state',schema:{type:'number',min:0,max:100000,unit:'ft'},freshnessMs:500,fallback:null}},{id:'light',name:'Warning light',direction:'input',contract:{delivery:'action',parameters:[{id:'value',name:'Value',schema:{type:'boolean'}}],semantics:'setter',endpoint:'indicator',readable:true,display:null,ownership:null}}];const body=render(ProfileCanvas,{props:{document:seeded.document,assignments:seeded.assignments,inventory:[r],inventoryClient:{inspect:noRequest},selectedId:node.id,change:noRequest}}).body;assert.ok(body.includes('OSG peripheral'));assert.ok(body.includes('Inputs for '+node.name+' (0 / 1)'));assert.ok(body.includes('Outputs for '+node.name+' (0 / 1)'));for(const label of ['>CAN<','>USB<','Details','Gateway-1','fixture-owner','Ports · 2','Transport attributes','Available ports · 20000'])assert.ok(!body.includes(label),label);assert.ok(!body.includes('class="signal-edge"'));});
test('physical controller blocks retain the profile alias and show the assigned device identity',()=>{const observed=resource('host-controller',1),seeded=seedProfile(uid(1),[observed]),node=seeded.document.resources[0];node.name='VKB right · cyclic';observed.name='VKBsim Gladiator EVO R';const assigned=render(ProfileCanvas,{props:{document:seeded.document,assignments:seeded.assignments,inventory:[observed],inventoryClient:{inspect:noRequest},change:noRequest}}).body;assert.match(assigned,/aria-label="VKB right · cyclic · Physical controller"/);assert.match(assigned,/title="VKBsim Gladiator EVO R">VKBsim Gladiator EVO R<\/span>/);const offline=render(ProfileCanvas,{props:{document:seeded.document,assignments:seeded.assignments,inventory:[],inventoryClient:{inspect:noRequest},change:noRequest}}).body;assert.ok(offline.includes('>Offline device</span>'));const unassigned=render(ProfileCanvas,{props:{document:seeded.document,assignments:[],inventory:[observed],inventoryClient:{inspect:noRequest},change:noRequest}}).body;assert.ok(unassigned.includes('>Unassigned</span>'));});
test('a removed saved game integration keeps its block identity and shows the broken-source alert',()=>{const seeded=seedProfile(uid(1),inventory);const game=seeded.document.resources.find(r=>r.kind==='game');const body=render(ProfileCanvas,{props:{document:seeded.document,assignments:seeded.assignments,inventory,inventoryClient:{inspect:noRequest},selectedId:game.id,change:noRequest,openGameSettings:noRequest}}).body;assert.match(withoutHydrationMarkers(body),/\bSettings<\/button>/);assert.ok(!body.includes('metadata-section'));assert.ok(body.includes('controller-actions'));const offline=render(ProfileCanvas,{props:{document:seeded.document,assignments:seeded.assignments,inventory:[],inventoryClient:{inspect:noRequest},selectedId:game.id,change:noRequest}}).body;assert.ok(offline.includes('Broken · This component was removed from inventory.'));assert.ok(offline.includes(`data-node-id="${game.id}"`));});
test('Default editor name is protected; render, navigation and Save do not call runtime control commands',async()=>{const h=harness();await h.store.refresh();await h.store.open(DEFAULT_PROFILE_ID);const body=html(h.store,h.client);assert.match(body,/<h1[^>]*aria-label="Default"[^>]*>/);assert.ok(!body.includes('aria-label="Edit profile name"'));assert.ok(!/<input[^>]*aria-label="Profile name"/.test(body));const source=await readFile(new URL('./ProfilesPanel.svelte',import.meta.url),'utf8');for(const path of ['profile_select','profile_apply','integration_start','dcs_start','game_activate'])assert.ok(!source.includes(path));assert.ok(source.includes('{@attach showDialog}'));assert.ok(source.includes('store.beginBlank([])'));assert.ok(!source.includes('fitOnMount={editor.baseRevision===null}'));});
test('copy editor preserves mixed graph/layout without standalone transform blocks and leaves machine resources unassigned',async()=>{
  const fixture=JSON.parse(await readFile(new URL('../../tests/fixtures/profiles/mixed.json',import.meta.url),'utf8'));
  const h=harness();h.docs.set(fixture.id,fixture);await h.store.refresh();await h.store.beginCopy(fixture.id);const body=html(h.store,h.client);
  assert.ok(body.includes('Unassigned'));assert.ok(!body.includes('Start from'));assert.ok(!body.includes('Copy source profile'));assert.ok(!body.includes('>Transform</span>'));assert.doesNotMatch(body,/class="processing-block/);assert.ok(body.includes('Virtual controller'));assert.equal((body.match(/class="signal-edge(?: |")/g)||[]).length,6);assert.deepEqual(plain(h.store.state.editor.document.bindings),fixture.bindings);assert.deepEqual(plain(h.store.state.editor.document.processingNodes),fixture.processingNodes);
  assert.deepEqual(plain(h.store.state.editor.document.editor),fixture.editor);assert.equal(h.store.state.editor.assignments.length,0);assert.equal(h.docs.size,2);assert.deepEqual(h.calls,[['get',fixture.id]]);
});
test('game settings round-trip retains the same editor store, draft identity, latest edits and applied snapshot',async()=>{
  const {visitGameSettings,returnFromGameSettings}=modules.get('./game-settings-navigation');const h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();const id=h.store.state.editor.document.id;const before=plain(h.calls),applied=h.store.state.session.appliedSnapshot;
  const origin={view:'profiles',returnState:{editorStore:h.store,profileId:id,selection:{resourceId:h.store.state.editor.document.resources[0].id}}};const visit=visitGameSettings('dcs',origin);
  const edit=plain(h.store.state.editor.document);edit.name='Kept while settings are open';h.store.update(edit);
  const returned=returnFromGameSettings(visit);assert.equal(returned,origin);assert.equal(returned.returnState.editorStore,h.store);assert.equal(h.store.state.editor.document.id,id);assert.equal(h.store.state.editor.document.name,edit.name);assert.equal(h.store.state.session.appliedSnapshot,applied);assert.deepEqual(h.calls,before);assert.ok(html(h.store,h.client).includes(edit.name));
});
async function panelNavigation(store,client,onNavigate) {
  const filename=new URL('./ProfilesPanel.svelte',import.meta.url),source=(await readFile(filename,'utf8')).replace('</script>','capturePanelNavigation({requestNavigation,getNavigation,restoreNavigation,keepEditing,cancel,openProfile,back});</script>');
  const {js}=compile(prepareProfileGameSource(source),{filename:filename.pathname,generate:'server'}),exports={};let navigation;
  vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,capturePanelNavigation(value){navigation=value;},require(name){name=libModuleName(name,filename);
    if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(name.endsWith('.svelte'))return{default:()=>{}};
    if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest:noRequest};throw new Error(`Unexpected Panel navigation dependency ${name}`);
  }},{filename:filename.pathname});
  render(exports.default,{props:{editorStore:store,resourceClient:client,onNavigate}}).body;return navigation;
}
test('profile navigation reports real page changes and Keep editing cancels history restoration without dropping the dirty editor',async()=>{
  const h=harness();await h.store.refresh();const visits=[],decisions=[];
  const panel=await panelNavigation(h.store,h.client,id=>visits.push(id));
  await panel.openProfile(DEFAULT_PROFILE_ID);assert.deepEqual(visits,[DEFAULT_PROFILE_ID]);
  const clean=h.store.state.editor,epoch=h.store.editorEpoch;
  panel.requestNavigation(()=>decisions.push('settings'),()=>decisions.push('cancel'),true);
  assert.equal(h.store.state.editor,clean,'Visiting Settings keeps a clean editor and its history identity');assert.equal(h.store.editorEpoch,epoch);assert.deepEqual(decisions,['settings']);decisions.length=0;
  const changed=plain(h.store.state.editor.document);changed.editor.viewport={x:99,y:22,zoom:.7};h.store.update(changed);const editor=h.store.state.editor;
  panel.requestNavigation(()=>decisions.push('left'),()=>decisions.push('cancel'),true);
  assert.equal(panel.getNavigation(),DEFAULT_PROFILE_ID);assert.deepEqual(decisions,[]);
  panel.keepEditing();assert.deepEqual(decisions,['cancel']);assert.equal(h.store.state.editor,editor);
  await panel.restoreNavigation(DEFAULT_PROFILE_ID);assert.equal(h.store.state.editor,editor);assert.deepEqual(h.calls,[['get',DEFAULT_PROFILE_ID]]);
  panel.requestNavigation(()=>decisions.push('left'),()=>decisions.push('cancel'));panel.cancel();
  assert.deepEqual(decisions,['cancel','left']);assert.equal(panel.getNavigation(),null);assert.deepEqual(visits,[DEFAULT_PROFILE_ID]);
  await panel.restoreNavigation(DEFAULT_PROFILE_ID);panel.back();assert.deepEqual(visits,[DEFAULT_PROFILE_ID,null]);
  assert.deepEqual(h.calls,[['get',DEFAULT_PROFILE_ID],['get',DEFAULT_PROFILE_ID]]);
});
test('restoring a discarded profile draft falls back to the list without saving or changing runtime selection',async()=>{
  const h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();const discardedId=h.store.state.editor.document.id,session=plain(h.store.state.session);h.store.back(true);
  const visits=[],panel=await panelNavigation(h.store,h.client,id=>visits.push(id));
  await panel.restoreNavigation(discardedId);assert.equal(panel.getNavigation(),null);assert.deepEqual(visits,[]);
  assert.equal(h.docs.size,1);assert.deepEqual(plain(h.store.state.session),session);assert.deepEqual(h.calls,[['get',discardedId]]);
});
// Expose the real App handlers inside the SSR closure; production has no test API.
async function appHarness() {
  const filename=new URL('../App.svelte',import.meta.url);
  const source=(await readFile(filename,'utf8')).replace('</script>',`captureAppNavigation({navigate,openGameSettings,returnToSettingsOrigin,readSettingsHash,setPanel(panel){profilesPanel=panel;},get state(){return{view,selectedGameId,settingsVisit};}});</script>`);
  const {js}=compile(prepareProfileGameSource(source),{filename:filename.pathname,generate:'server'});
  const helpers=await loadModules(['./profile-automatic','./profile-retired-recovery','./profile-desktop-preview','./system-inventory','./profiles','./profile-runtime','./profile-runtime-controller','./runtime-config','./panel-input-metadata','./games','./game-settings-navigation','./cockpit-history','./assistant/page-context','./gateway-capabilities','./controller-lifecycle','./devices','./profile-editor-open']);
  const exports={},events=[];let navigation,location=new URL('http://localhost/#workspace');
  const window={get location(){return location;},dispatchEvent(event){events.push(event);}};
  const history={pushState(_state,_unused,url){location=new URL(url,location);},replaceState(_state,_unused,url){location=new URL(url,location);}};
  const Icon=await component('./Icon.svelte');
  vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,URL,window,history,crypto:webcrypto,CustomEvent:class{constructor(type,{detail}){this.type=type;this.detail=detail;}},captureAppNavigation(value){navigation=value;},require(name){name=libModuleName(name,filename);
    if(name===libModuleName('../../package.json',import.meta.url))return packageInfo;
    if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;
    if(name.endsWith('/Icon.svelte'))return{default:Icon};
    if(name.endsWith('/Button.svelte'))return{default:Button};
    if(name.endsWith('/ProfilesPanel.svelte'))return{default:()=>{throw new Error('Profiles mounted before its section was opened.');}};
    if(name.endsWith('.svelte'))return{default:()=>{}};
    if(name.endsWith('/can-input-observations'))return{canInputTopic:noRequest,observeCanPanel:noRequest};
    const key=name.replace('./lib/','./');if(helpers.has(key))return helpers.get(key);
    if(name.endsWith('/gateway'))return{gatewayRequest:noRequest,GatewayError:Error,releaseOnExit:noRequest,openCockpitLink:noRequest};
    if(name.endsWith('/gateway-workspace'))return{GatewayWorkspace:class{constructor(){noRequest();}}};
    if(name.endsWith('/companion-startup'))return{restoreCompanionPanels:noRequest};
    if(name.endsWith('/designer-compiler/open-bridge'))return{connectDesignerOpen:noRequest};
    if(name==='@tauri-apps/api/core')return{invoke:noRequest,isTauri:()=>false};
    if(name==='@tauri-apps/api/webviewWindow')return{getCurrentWebviewWindow:noRequest};
    if(name==='./game-read-models/shared')return modules.get('./game-read-models/shared');if(name==='./profile-read-models/shared')return modules.get('./profile-read-models/shared');if(name.endsWith('/persistence/ui-preferences'))return modules.get('./persistence/ui-preferences');if(name.endsWith('/notifications'))return{notify:noRequest};throw new Error(`Unexpected App dependency ${name}`);
  }},{filename:filename.pathname});
  const body=render(exports.default).body;
  return{body,navigation,events,setHash(hash){const oldURL=location.href;location.hash=hash;navigation.readSettingsHash({oldURL});},get hash(){return location.hash;}};
}
test('actual App sidebar exposes Profiles without eagerly mounting its list/editor on the overview',async()=>{
  const {body}=await appHarness();assert.match(body,/<nav[^>]*aria-label="Main navigation"/);assert.match(body.replace(/<!--[\s\S]*?-->/g,''),/<button[^>]*title="Profiles"[^>]*>[^]*?Profiles<\/button>/);assert.ok(!body.includes('Profile canvas'));assert.ok(!/<h1[^>]*>Profiles<\/h1>/.test(body));
});
test('opening the standalone Debug section follows the existing unsaved profile navigation guard',async()=>{
  const app=await appHarness(),h=harness();await h.store.refresh();h.store.beginBlank([]);
  const {ProfileNavigationGuard}=modules.get('./profile-editor'),guard=new ProfileNavigationGuard(h.store),nav=app.navigation,editor=h.store.state.editor,session=h.store.state.session;
  nav.navigate('profiles');nav.setPanel({requestNavigation:next=>guard.request(next),getNavigation:()=>h.store.state.editor?.document.id??null});
  nav.navigate('debug');assert.equal(nav.state.view,'profiles');assert.equal(guard.awaitingChoice,true);guard.keepEditing();assert.equal(h.store.state.editor,editor);
  nav.navigate('debug');guard.discard();assert.equal(nav.state.view,'debug');assert.equal(h.store.state.editor,null);assert.equal(h.store.state.session,session);assert.deepEqual(h.calls,[]);
});
test('actual App game-settings handlers retain the original profile through game changes, return and guarded sidebar departure',async()=>{
  const app=await appHarness(),h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();
  const {ProfileNavigationGuard}=modules.get('./profile-editor');const guard=new ProfileNavigationGuard(h.store),nav=app.navigation;
  nav.navigate('profiles');nav.setPanel({requestNavigation:next=>guard.request(next),getNavigation:()=>h.store.state.editor?.document.id??null});const original=h.store.state.editor,applied=h.store.state.session.appliedSnapshot;
  const returnState={editorStore:h.store,profileId:original.document.id,selection:{resourceId:original.document.resources[0].id}};
  nav.openGameSettings('dcs',returnState);const origin=nav.state.settingsVisit.origin;assert.equal(nav.state.view,'games');assert.equal(origin.view,'profiles');assert.equal(origin.returnState,returnState);assert.equal(h.store.state.editor,original);
  nav.openGameSettings('x-plane-12');assert.equal(nav.state.settingsVisit.origin,origin);assert.equal(nav.state.selectedGameId,'x-plane-12');
  nav.returnToSettingsOrigin();assert.equal(nav.state.view,'profiles');assert.equal(app.events.at(-1).detail,returnState);assert.equal(h.store.state.editor,original);
  nav.navigate('games');assert.equal(nav.state.view,'profiles');assert.equal(guard.awaitingChoice,true);guard.keepEditing();assert.equal(h.store.state.editor,original);
  nav.openGameSettings('dcs',returnState);nav.navigate('devices');assert.equal(nav.state.view,'profiles');assert.equal(nav.state.settingsVisit,null);assert.equal(h.store.state.editor,original);guard.discard();assert.equal(nav.state.view,'devices');assert.equal(h.store.state.editor,null);assert.equal(h.store.state.session.appliedSnapshot,applied);assert.deepEqual(h.calls,[]);
  nav.navigate('games');assert.equal(nav.state.settingsVisit,null);assert.equal(nav.state.selectedGameId,'');
});
test('actual App hash navigation keeps the draft and saved canvas on browser Back without creating an ordinary Games return target',async()=>{
  const app=await appHarness(),h=harness();await h.store.refresh();await h.store.refreshInventory();h.store.beginBlank();
  const document=plain(h.store.state.editor.document);document.editor.viewport={x:72,y:-40,zoom:.7};h.store.update(document);const editor=h.store.state.editor;
  app.navigation.navigate('profiles');app.setHash('#games/dcs/integration');assert.equal(app.navigation.state.settingsVisit.origin.view,'profiles');assert.equal(app.navigation.state.settingsVisit.origin.hash,'#workspace');
  app.setHash('#games/x-plane-11/integration');assert.equal(app.navigation.state.settingsVisit.origin.hash,'#workspace');app.setHash('#workspace');assert.equal(app.navigation.state.view,'profiles');assert.equal(app.navigation.state.settingsVisit,null);assert.equal(h.store.state.editor,editor);assert.deepEqual(plain(h.store.state.editor.document.editor.viewport),document.editor.viewport);assert.deepEqual(h.calls,[]);
  app.navigation.navigate('games');assert.equal(app.navigation.state.settingsVisit,null);app.setHash('#games/dcs/integration');assert.equal(app.navigation.state.settingsVisit,null);
});
test('retained selection metadata never marks an inactive profile as active or selected',async()=>{const h=harness();await h.store.refresh();const body=html(h.store,h.client);assert.ok(!body.includes('Selected for runtime'));assert.ok(!body.includes('<span>Active</span>'));assert.deepEqual(h.calls,[]);});
test('profile list and editors keep runtime controls visible without a Debug entry point or diagnostic views',async()=>{
 const h=harness();await h.store.refresh();let body=html(h.store,h.client);
 const debugButtons=markup=>[...markup.matchAll(/<button\b[^>]*>([^]*?)<\/button>/g)].filter(([,content])=>content.replace(/<[^>]*>/g,'').trim()==='Debug');
 const title=body.indexOf('<h1'),add=body.indexOf('Add'),stop=body.indexOf('aria-label="Runtime profile status"'),list=body.indexOf('aria-label="Saved profiles"');
 assert.ok(title<add&&add<stop&&stop<list);assert.equal(debugButtons(body).length,0,'The profile list has no Debug entry point.');assert.ok(!body.includes('Applied port samples'));assert.ok(!body.includes('Native graph preflight'));assert.ok(!body.includes('Keyboard and mouse recording preview'));assert.ok(!body.includes('Saved revision'));assert.deepEqual(h.calls,[]);
 await h.store.open(DEFAULT_PROFILE_ID);body=html(h.store,h.client);assert.ok(body.indexOf('Back to Profiles')<body.indexOf('<h1'));const saveButton=body.indexOf('Save</button>',body.indexOf('class="editor-save-actions"'));assert.ok(saveButton>=0&&saveButton<body.indexOf('Runtime profile status'));assert.ok(body.indexOf('Runtime profile status')<body.indexOf('Profile canvas'));assert.ok(!body.includes('Applied port samples'));assert.ok(!body.includes('Native graph preflight'));
 assert.equal(debugButtons(body).length,0,'An existing profile editor has no Debug entry point.');h.store.beginBlank([]);assert.equal(debugButtons(html(h.store,h.client)).length,0,'A new profile editor has no Debug entry point.');
 const source=await readFile(new URL('./ProfilesPanel.svelte',import.meta.url),'utf8');assert.ok(!source.includes('debugOpen'));assert.ok(!source.includes('<ProfileDebugView'));assert.ok(!source.includes('<ProfileLiveInspector'));assert.ok(!source.includes('<ProfileDesktopControls'));
});

test('actual Add handler opens an empty editor immediately without requiring or truncating inventory',async()=>{
 for(const loaded of [false,true]){
  const h=harness();await h.store.refresh();if(loaded)await h.store.refreshInventory();
  const filename=new URL('./ProfilesPanel.svelte',import.meta.url),source=(await readFile(filename,'utf8')).replace('</script>','captureAdd({add});</script>'),{js}=compile(prepareProfileGameSource(source),{filename:filename.pathname,generate:'server'}),exports={};let handlers;
  vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,captureAdd(value){handlers=value;},require(name){name=libModuleName(name,filename);if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(name.endsWith('.svelte'))return{default:()=>{}};if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest:noRequest};throw new Error(`Unexpected Add dependency ${name}`);}},{filename:filename.pathname});
  render(exports.default,{props:{editorStore:h.store,resourceClient:h.client}}).body;handlers.add();
  assert.equal(h.store.state.view,'editor');assert.equal(h.store.state.editor.baseRevision,null);assert.deepEqual(plain(h.store.state.editor.document.resources),[]);assert.deepEqual(plain(h.store.state.editor.assignments),[]);assert.deepEqual(h.calls,[]);
 }
});

test('profile list keeps Add and Import actions while mode selection remains outside the list and editor',async()=>{
 const h=harness();await h.store.refresh();const body=html(h.store,h.client),actions=body.match(/<div\b[^>]*class="[^"]*\bpage-actions\b[^"]*"[^>]*>([^]*?)<\/div><\/div>/)?.[1],runtimeCard=body.match(/<section\b[^>]*aria-label="Runtime profile status"[^>]*>([^]*?)<\/section>/)?.[1];
 assert.ok(actions);assert.ok(!actions.includes('Debug'));assert.ok(actions.includes('Add'));assert.ok(actions.includes('Import'));assert.ok(runtimeCard);assert.ok(!runtimeCard.includes('Activate a saved profile from its tile'));assert.doesNotMatch(body,/aria-label="(?:Profile selection mode|Automatic profile selection)"|profile-mode-status/);assert.deepEqual(h.calls,[]);
 await h.store.open(DEFAULT_PROFILE_ID);const editorBody=html(h.store,h.client);assert.doesNotMatch(editorBody,/aria-label="(?:Profile selection mode|Automatic profile selection)"|profile-mode-status/);assert.ok(!editorBody.includes('Activate this profile when ready. Saving it keeps the current active profile.'));
});

test('profile editor keeps history with Save and game context first in the components column',async()=>{
 const h=harness();await h.store.refresh();await h.store.open(DEFAULT_PROFILE_ID);const body=html(h.store,h.client).replace(/<!--[\s\S]*?-->/g,'');
 const context=body.match(/<select[^>]*aria-label="Game context"[^>]*>([^]*?)<\/select>/)?.[1];assert.ok(context);assert.match(context,/<option value=""[^>]*>None<\/option>/);
 const column=body.indexOf('class="profile-components-column'),contextPosition=body.indexOf('aria-label="Game context"'),palettePosition=body.indexOf('aria-label="Component palette"');
 assert.ok(column>=0&&column<contextPosition&&contextPosition<palettePosition);
 for(const game of discoveredGames)assert.ok(context.includes(`value="${game.id}"`),game.name);
 const runtime=body.match(/<section[^>]*aria-label="Runtime profile status"[^>]*>([^]*?)<\/section>/)?.[1];assert.ok(runtime!==undefined);assert.ok(!runtime.includes('Game context'));assert.ok(!runtime.includes('Activate profile'));assert.ok(!body.includes('class="group-editor"'));
 const historyGroups=[...body.matchAll(/<div\b([^>]*aria-label="Edit history"[^>]*)>([^]*?)<\/div>/g)];assert.equal(historyGroups.length,1);assert.match(historyGroups[0][1],/role="group"/);
 for(const label of ['Undo','Redo']){const control=historyGroups[0][2].match(new RegExp(`<button\\b[^>]*aria-label="${label}"[^>]*>([^]*?)<\\/button>`));assert.ok(control,label);assert.match(control[1],/<svg\b/);}
 const actions=body.indexOf('class="editor-save-actions'),history=body.indexOf('aria-label="Edit history"'),runtimePosition=body.indexOf('aria-label="Runtime profile status"');
 const saveButton=body.indexOf('Save</button>',actions);assert.ok(actions>=0&&actions<history&&history<runtimePosition);assert.ok(history<saveButton&&saveButton<runtimePosition);assert.ok(history<body.indexOf('aria-label="Search profile blocks"'));assert.deepEqual(h.calls.map(call=>call[0]),['get']);
});

test('game context includes games without an integration without creating an integration block',async()=>{
 const games=modules.get('./games'),id='custom-11111111-1111-4111-8111-111111111111',custom={id,name:'Local custom game',provider:null,custom:true,installed:true,launchSupported:true};
 games.updateGameCatalogue([...discoveredGames,custom]);
 try{
  const h=harness(),document=blankProfile(uid(22),'Custom context'),value=modules.get('./profile-game-context').profileSetGameContext({document,assignments:[]},id,[]);
  h.docs.set(document.id,value.document);await h.store.refresh();await h.store.open(document.id);
  const first=html(h.store,h.client),context=first.match(/<select[^>]*aria-label="Game context"[^>]*>([^]*?)<\/select>/)?.[1];assert.ok(context);assert.match(context,new RegExp(`<option[^>]*value="${id}"[^>]*>${custom.name}<\\/option>`));assert.ok(!first.includes('aria-label="Profile vehicle tabs"'));assert.equal(value.document.resources.length,0);assert.equal(value.assignments.length,0);
  games.updateGameCatalogue(discoveredGames);const missing=html(h.store,h.client);
  assert.ok(!missing.includes(`value="${id}"`));assert.deepEqual(plain(h.store.state.editor.document.eligibility.gameIds),[id]);
 }finally{games.updateGameCatalogue(discoveredGames);}
});

test('profile workspace keeps every integration in one canvas without tabs or a vehicle picker',async()=>{
 const h=await vehicleWorkspace(),before=plain(h.store.state.editor),calls=plain(h.calls),body=html(h.store,h.client);
 assert.doesNotMatch(body,/Profile vehicle tabs|Add vehicle tab|Tab vehicle|profile-vehicle-canvas|Remove [^"]+ tab|Choose a vehicle to start/);
 assert.match(body,/Integrations/);assert.match(body,/data-integration-vehicle-id="roadster_model"/);assert.match(body,/data-integration-vehicle-id="cup_model"/);
 assert.deepEqual(plain(h.store.state.editor),before);assert.deepEqual(h.calls,calls);
});

test('read-only workspace keeps the unified canvas visible and disables integration additions',async()=>{
 const h=await vehicleWorkspace({readOnly:true}),before=plain(h.store.state.editor),body=html(h.store,h.client);
 assert.match(body,/aria-label="Profile canvas"/);assert.doesNotMatch(body,/Profile vehicle tabs|Tab vehicle/);
 for(const id of ['roadster_model','cup_model'])assert.match(body,new RegExp('<button[^>]*data-integration-vehicle-id="'+id+'"[^>]*disabled'));
 assert.deepEqual(plain(h.store.state.editor),before);assert.deepEqual(h.calls,[['get',uid(20)]]);
});

test('fresh active ownership puts its tile first and stale or absent ownership restores ordinary ordering and tile appearance',async()=>{
 const h=harness(),activeId=uid(3);h.docs.set(activeId,{...blankProfile(activeId,'Zulu rig'),revision:3});h.docs.set(uid(2),blankProfile(uid(2),'Alpha rig'));await h.store.refresh();
 const before=plain(h.store.state.profiles),{ProfileRuntimeClient}=modules.get('./profile-runtime'),{ProfileRuntimeController}=modules.get('./profile-runtime-controller');
 const appliedSnapshot={profileId:activeId,revision:3,semanticHash:hash},stopped={state:'stopped',appliedSnapshot:null,owner:null,degradation:[],fault:null};
 let status={...stopped,state:'running',appliedSnapshot,owner:{session:uid(81),generation:1,profileId:activeId,profileRevision:3,gameId:null}},failStatus=false;
 const runtime=new ProfileRuntimeController(new ProfileRuntimeClient(async request=>{assert.equal(request.command,'profile_status');if(failStatus)throw new Error('Native status disconnected');return status;}));await runtime.refresh();
 const filename=new URL('./ProfilesPanel.svelte',import.meta.url),{js}=compile(prepareProfileGameSource(await readFile(filename,'utf8')),{filename:filename.pathname,generate:'server'}),exports={};
 vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,require(name){name=libModuleName(name,filename);
  if(name==='svelte/internal/server')return server;if(name==='svelte')return{...svelte,onDestroy(){}};
  if(name==='./Button.svelte')return{default:Button};
  if(name==='./profile-runtime-controller')return{...modules.get(name),ProfileRuntimeController:class{constructor(){return runtime;}}};
  if(name.endsWith('.svelte'))return{default:()=>{}};if(modules.has(name))return modules.get(name);if(name==='./gateway')return{gatewayRequest:noRequest};throw new Error(`Unexpected tile dependency ${name}`);
 }},{filename:filename.pathname});
 const tiles=()=>[...render(exports.default,{props:{editorStore:h.store,resourceClient:h.client}}).body.matchAll(/<li\b[^>]*class="([^"]*\bprofile-tile\b[^"]*)"[^>]*>([^]*?)<\/li>/g)].map(([,classes,body])=>({classes:classes.split(/\s+/),name:body.match(/aria-label="Edit ([^"]+)"/)?.[1],body}));
 let rows=tiles();assert.deepEqual(rows.map(row=>row.name),['Zulu rig','Default','Alpha rig']);assert.ok(rows[0].classes.includes('profile-active'));assert.ok(!rows[0].classes.includes('profile-muted'));assert.ok(rows[0].body.includes('Deactivate Zulu rig'));for(const row of rows.slice(1)){assert.ok(row.classes.includes('profile-muted'));assert.ok(!row.classes.includes('profile-active'));}
 failStatus=true;assert.equal(await runtime.refresh(),false);assert.equal(runtime.state.status.owner.profileId,activeId);
 rows=tiles();assert.deepEqual(rows.map(row=>row.name),['Default','Alpha rig','Zulu rig']);for(const row of rows)assert.ok(!row.classes.includes('profile-active')&&!row.classes.includes('profile-muted'));
 failStatus=false;status={...stopped,appliedSnapshot};await runtime.refresh();rows=tiles();assert.deepEqual(rows.map(row=>row.name),['Default','Alpha rig','Zulu rig']);for(const row of rows){assert.ok(!row.classes.includes('profile-active')&&!row.classes.includes('profile-muted'));assert.ok(!row.body.includes('<span>Active</span>'));}
 status={...status,state:'degraded',degradation:['Optional resource unavailable'],owner:{session:uid(82),generation:2,profileId:activeId,profileRevision:3,gameId:null}};await runtime.refresh();rows=tiles();assert.equal(rows[0].name,'Zulu rig');assert.ok(rows[0].classes.includes('profile-active'));assert.ok(rows[1].classes.includes('profile-muted'));
 assert.deepEqual(plain(h.store.state.profiles),before,'Active-first presentation must not reorder saved profile metadata.');assert.deepEqual(h.calls,[]);runtime.dispose();
});

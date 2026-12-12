import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import {compile} from 'svelte/compiler';
import {render} from 'svelte/server';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import * as compiler from '../../packages/widget-compiler/src/index.ts';
import * as artifact from '../../packages/widget-runtime/src/artifact.ts';
import * as behavior from '../../packages/widget-runtime/src/behavior.ts';
import * as editor from './generic-widget-editor.ts';
import * as mountedEditor from './designer-compiler/mounted-editor.ts';
import * as library from './compiled-companion-library.ts';
import * as panelActions from './panel-actions.ts';
import * as saveWorkflow from './designer-compiler/save-workflow.ts';
import { PendingDesignerInputs } from './designer-compiler/pending-inputs.ts';
import {loadComponent} from './test-component-loader.mjs';

const Button=await loadComponent('./Button.svelte');
const filename=new URL('./GenericWidgetDesigner.svelte',import.meta.url);
const source=await readFile(filename,'utf8');
const flush=async()=>{for(let i=0;i<10;i++)await Promise.resolve();};
function harness(initial='',active=true){
  let api,closed=0;const builds=[],exports={},document={activeElement:null,hidden:false,hasFocus:()=>true};
  const input=source.replace('</script>',`${initial}\ncapture({openWorkspace,invalidate,compile,inspectDraft,editDraft,get pendingFence(){return typeof pendingInputs==='undefined'?undefined:pendingInputs},get busy(){return busy},get compiled(){return compiled},get progress(){return compilationProgress},get error(){return error},inspectSave,compileSave,setSavePending,saveSource});</script>`);
  const js=compile(input,{filename:filename.pathname,generate:'server'}).js.code;
  vm.runInNewContext(ts.transpileModule(js,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{
    exports,structuredClone,crypto,console,AbortController,capture:value=>api=value,document,
    require(name){
      if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;
      if(name==='./Button.svelte')return {default:Button};
      if(name.endsWith('.svelte'))return {default(){}};
      if(name==='../../packages/widget-compiler/src/index.ts')return {...compiler,compileWidget:(snapshot,options)=>new Promise((resolve,reject)=>builds.push({snapshot,options,resolve,reject}))};
      if(name==='../../packages/widget-runtime/src/artifact.ts')return artifact;
      if(name==='../../packages/widget-runtime/src/behavior.ts')return behavior;
      if(name==='./generic-widget-editor.ts')return editor;
      if(name==='./designer-compiler/mounted-editor')return mountedEditor;
      if(name==='./designer-compiler/pending-inputs')return {PendingDesignerInputs:class extends PendingDesignerInputs{constructor(){super(()=>document.activeElement);}}};
      throw Error(name);
    },
  });
  const html=render(exports.default,{props:{source:compiler.createToggleSource(),active,onsave:async()=>{},oncancel(){closed++;}}}).body.replaceAll('<!---->', '');
  return {api,builds,html,document,get closed(){return closed;}};
}

test('native discard closes the exact widget without browser confirmation and returns its pre-close metadata',()=>{
  for(const initial of ['',"draft.title='Unsaved widget';"]){
    const h=harness(initial),before=h.api.inspectDraft(false);
    const result=h.api.editDraft({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:before.dirty}});
    assert.equal(h.closed,1);assert.deepEqual(result,before);assert.equal(Object.hasOwn(result,'draft'),false);
  }
});

test('native discard cannot close an inactive widget or interrupt canvas and layer drags or compilation',()=>{
  for(const initial of ["drag={} as any;","canvasPress={} as any;","draggedLayer='layer';",'busy=true;','saving=true;']){
    const h=harness(initial),before=h.api.inspectDraft(false);
    assert.throws(()=>h.api.editDraft({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:true}}),/busy/i);
    assert.equal(h.closed,0);
  }
  const h=harness('',false),before=h.api.inspectDraft(false);
  assert.equal(h.api.editDraft({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:true}}),undefined);
  assert.equal(h.closed,0);
});

test('mounted widgets expose a pending input fence before onchange commits the draft',()=>{
  const h=harness(),control={};h.document.activeElement=control;
  assert.ok(h.api.pendingFence,'The widget must track input before blur commits it');
  h.api.pendingFence.input({target:control});
  const before=h.api.inspectDraft(false);
  assert.equal(before.busy,true);
  assert.throws(()=>h.api.editDraft({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:false}}),/busy/i);
  assert.equal(h.closed,0);
  h.api.pendingFence.change({target:control});assert.equal(h.api.inspectDraft(false).busy,false);
});

const panelFilename=new URL('./CompiledCompanionDesigner.svelte',import.meta.url);
const panelSource=await readFile(panelFilename,'utf8');
function panelHarness(initial='',native=async()=>({host:{snapshotToken:'host'}}),widgetView){
  let api,apply;const exports={},mounts=[],navigations=[],document={hidden:false,activeElement:null,hasFocus:()=>true,addEventListener(){}};
  const input=panelSource.replace(/<\/script>\s*<svelte:window/,`\nready=true;draft=newCompiledDraft();dirty=false;trackPanel();${initial}\ncapture({load:async()=>{workspace=(await store.loadSnapshot()).workspace;},saveMounted,get error(){return error},inspectEditor,getNavigation,closeWidget,pendingInputs,changeAssignments(){assignmentEdits=new Map([['companion',true]]);dirty=true;},get panelMetadata(){return mountedPanel?.inspect(false)},get workspace(){return workspace},get draft(){return draft},get widgetEditor(){return widgetEditor}});</script>\n\n<svelte:window`);
  const js=compile(input,{filename:panelFilename.pathname,generate:'server'}).js.code;
  vm.runInNewContext(ts.transpileModule(js,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{
    exports,structuredClone,crypto,console,AbortController,capture:value=>api=value,document,widgetView,
    require(name){
      if(name==='svelte/internal/server')return server;if(name==='svelte')return {...svelte,onMount:callback=>mounts.push(callback)};
      if(name==='./Button.svelte')return {default:Button};
      if(name.endsWith('.svelte'))return {default(){}};
      if(name==='./compiled-companion-library')return {...library,CompiledWorkspaceStore:class extends library.CompiledWorkspaceStore{constructor(){super({readSnapshot:async()=>({revision:0,libraryRevision:0,value:library.emptyCompiledWorkspace()}),read:async()=>library.emptyCompiledWorkspace(),write:async()=>{throw Error('manual write unexpected');}});}}};
      if(name==='./designer-compiler/mounted-editor')return mountedEditor;
      if(name==='./designer-compiler/pending-inputs')return {PendingDesignerInputs:class extends PendingDesignerInputs{constructor(){super(()=>document.activeElement);}}};
      if(name==='@tauri-apps/api/core')return {invoke:native};
      if(name==='./designer-compiler/save-bridge')return {connectDesignerSave:()=>()=>{}};
      if(name==='./designer-compiler/save-workflow')return saveWorkflow;
      if(name==='./gateway')return {gatewayRequest:async()=>({companions:{host:{snapshotToken:'host'}}})};
      if(name==='./designer-compiler/editor-bridge')return {connectDesignerEditor(_inspect,edit){apply=edit;return ()=>{};}};
      if(name==='../../packages/widget-runtime/src/index.ts')return {canonicalWidget:JSON.stringify};
      if(name==='./panel-actions')return {...panelActions,panelAssignmentTargets:()=>[]};
      if(name==='./companion-panel-resolution')return {panelDestinationWarnings:()=>[]};
      return {};
    },
  });
  render(exports.default,{props:{openSettings(){},onNavigate:value=>navigations.push(value)}}).body;
  mounts.forEach(callback=>callback());
  return {api,apply,navigations,document};
}

test('native panel discard closes only the requested panel and leaves the saved workspace intact',()=>{
  for(const initial of ['', 'dirty=true;']){
    const h=panelHarness(initial),before=h.api.inspectEditor(),workspace=h.api.workspace;
    assert.deepEqual(h.apply({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:before.dirty}}),before);
    assert.equal(h.api.draft,undefined);assert.equal(h.api.inspectEditor(),undefined);
    assert.equal(h.api.workspace,workspace);assert.equal(h.navigations.at(-1).kind,'main');
  }
});

test('visible widget discard preserves the underlying panel and rejects a ticket addressed to that hidden panel',()=>{
  const h=panelHarness(`widgetEditor=blankWidgetSource();const widgetMounted=new MountedEditor('widget',()=>({draft:widgetEditor!,dirty:true,canUndo:false,canRedo:false,busy:false,history:[]}));widgetDesigner={inspectDraft:(includeDraft:boolean)=>widgetMounted.inspect(includeDraft),editDraft:(ticket:any)=>widgetMounted.apply(ticket,{validate:(input:any)=>input,replace(){},undo(){},redo(){},discard:closeWidget})} as any;`);
  const widget=h.api.inspectEditor(),panel=h.api.draft,workspace=h.api.workspace,hidden=h.api.panelMetadata;
  assert.throws(()=>h.apply({editorId:hidden.editorId,expectedEditorRevision:hidden.editorRevision,edit:{kind:'discard',approvedDirty:true}}),/editor/i);
  assert.equal(h.api.draft,panel);assert.ok(h.api.widgetEditor);
  assert.deepEqual(h.apply({editorId:widget.editorId,expectedEditorRevision:widget.editorRevision,edit:{kind:'discard',approvedDirty:true}}),widget);
  assert.equal(h.api.widgetEditor,undefined);assert.equal(h.api.draft,panel);assert.equal(h.api.workspace,workspace);
  assert.equal(h.api.getNavigation().kind,'panel');assert.equal(h.navigations.at(-1).kind,'panel');
});

test('panel discard guards reject dirty approval gaps, busy operations, drags and inactive views',()=>{
  for(const [initial,pattern] of [['dirty=true;',/approval/i],['busy=true;',/busy/i],['saving=true;',/busy/i],['drag={} as any;',/busy/i]]){
    const h=panelHarness(initial),before=h.api.inspectEditor(),panel=h.api.draft;
    assert.throws(()=>h.apply({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:false}}),pattern);
    assert.equal(h.api.draft,panel);assert.equal(h.navigations.length,0);
  }
  const h=panelHarness('active=false;'),before=h.api.inspectEditor();
  assert.equal(h.apply({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:true}}),undefined);
  assert.ok(h.api.draft);
});

test('assignment-only changes to an already dirty panel fence pending approved discards',()=>{
  const h=panelHarness('dirty=true;'),before=h.api.inspectEditor(),panel=h.api.draft;
  h.api.changeAssignments();
  assert.throws(()=>h.apply({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:true}}),/revision/i);
  assert.equal(h.api.draft,panel);assert.equal(h.navigations.length,0);
});

test('panel input remains busy until its change handler commits typed text',()=>{
  const h=panelHarness(),control={};h.document.activeElement=control;
  h.api.pendingInputs.input({target:control});const before=h.api.inspectEditor();
  assert.equal(before.busy,true);
  assert.throws(()=>h.apply({editorId:before.editorId,expectedEditorRevision:before.editorRevision,edit:{kind:'discard',approvedDirty:false}}),/busy/i);
  assert.ok(h.api.draft);h.api.pendingInputs.change({target:control});assert.equal(h.api.inspectEditor().busy,false);
  assert.equal(new PendingDesignerInputs().busy,false);
});

test('pending input guards ignore unfocused controls and events without targets',()=>{
  const control={},other={};let focused=control;
  const fence=new PendingDesignerInputs(()=>focused);
  fence.input({target:null});fence.change({target:null});assert.equal(fence.busy,false);
  fence.input({target:control});assert.equal(fence.busy,true);
  focused=other;assert.equal(fence.busy,false);
  focused=null;assert.equal(fence.busy,false);
  focused=control;fence.change({target:control});assert.equal(fence.busy,false);
});
test('Preview replaces Try and opening it compiles once, tracks progress and reuses a current build',async()=>{
  const h=harness();assert.match(h.html,/>\s*Preview<\/button>/);assert.doesNotMatch(h.html,/>\s*Try<\/button>/);
  h.api.openWorkspace('Preview');assert.equal(h.builds.length,1);assert.equal(h.api.busy,true);
  assert.equal(h.api.progress,undefined);
  h.builds[0].options.onProgress({phase:'rasterizing',completed:2,total:8});assert.equal(h.api.progress,.25);
  h.api.openWorkspace('Design');h.api.openWorkspace('Preview');assert.equal(h.builds.length,1);
  const bundle={artifact:{width:240,height:144}};h.builds[0].resolve(bundle);await flush();
  assert.equal(h.api.compiled,bundle);assert.equal(h.api.busy,false);assert.equal(h.api.progress,1);
  h.api.openWorkspace('Design');h.api.openWorkspace('Preview');assert.equal(h.builds.length,1);
});
test('cancel discards late progress and results; reopening Preview builds afresh',async()=>{
  const h=harness();h.api.openWorkspace('Preview');const old=h.builds[0];h.api.invalidate();
  assert.equal(old.options.signal.aborted,true);assert.equal(h.api.busy,false);
  old.options.onProgress({phase:'rasterizing',completed:9,total:10});old.resolve({stale:true});await flush();
  assert.equal(h.api.progress,undefined);assert.equal(h.api.compiled,undefined);
  h.api.openWorkspace('Design');h.api.openWorkspace('Preview');assert.equal(h.builds.length,2);assert.equal(h.api.busy,true);
  h.builds[1].resolve({fresh:true});await flush();assert.deepEqual(h.api.compiled,{fresh:true});
});
test('compile failure stops loading and permits retry without an automatic retry loop',async()=>{
  const h=harness();h.api.openWorkspace('Preview');h.builds[0].reject(Error('Invalid design'));await flush();
  assert.equal(h.api.busy,false);assert.match(h.api.error,/Invalid design/);assert.equal(h.builds.length,1);
  const retry=h.api.compile();assert.equal(h.builds.length,2);assert.equal(h.api.error,'');
  h.builds[1].resolve({valid:true});await retry;assert.deepEqual(h.api.compiled,{valid:true});
});
test('loading renders an accessible progress bar and cancel action in the preview workspace',()=>{
  const h=harness("tab='Preview';busy=true;compilationProgress=.25;");
  assert.match(h.html,/class="preview-loading[^\"]*"[^>]*aria-label="Preparing preview"[^>]*aria-busy="true"/);
  assert.match(h.html,/<progress[^>]*aria-label="Widget compilation"[^>]*value="0.25"/);
  assert.match(h.html,/25%/);assert.match(h.html,/>\s*Cancel<\/button>/);assert.doesNotMatch(h.html,/Compile this design to try it/);
});

test('mounted widget save capture uses actual compile fence and ignores only its owned save lock',async()=>{
 const h=harness();const before=h.api.inspectSave(false);assert.equal(before.visible,true);assert.equal(before.artifactHash,undefined);
 const compiling=h.api.compileSave();h.builds[0].resolve({artifactHash:'a'.repeat(64)});await compiling;
 assert.equal(h.api.inspectSave(false).artifactHash,`sha256:${'a'.repeat(64)}`);assert.equal(h.api.saveSource().id,h.builds[0].snapshot.id);
 h.api.setSavePending(true);assert.equal(h.api.inspectSave(false).busy,true);assert.equal(h.api.inspectSave(true).busy,false);
 h.document.hidden=true;assert.equal(h.api.inspectSave(true).visible,true);assert.equal(harness('',false).api.inspectSave(false).visible,false);
 h.api.invalidate();assert.equal(h.api.inspectSave(true).artifactHash,undefined);
});

test('mounted panel Prepare compiles its current UI draft and returns its live host token without saving',async()=>{
 const h=panelHarness("draft.widgets.push({id:'placed',pageId:draft.pages[0].id,label:'Toggle',sourceId:workspace.sources[0].id,parameters:{},bounds:{x:0,y:0,width:.1,height:.1}});draft=structuredClone(draft);"),before=h.api.inspectEditor();
 const result=await h.api.saveMounted({kind:'prepare',editorId:before.editorId,expectedEditorRevision:before.editorRevision,expectedWorkspaceRevision:0,expectedLibraryRevision:0},'prepare').catch(reason=>{throw new Error(h.api.error||reason.message);});
 assert.equal(result.kind,'panel');assert.equal(result.editorId,before.editorId);assert.match(result.artifactHash,/^sha256:[a-f0-9]{64}$/);assert.equal(result.expectedHostToken,'host');assert.equal(h.api.draft.id,h.api.getNavigation().id);
});





test('mounted panel Save adopts returned workspace, preserves failed assignments and reports its post-save revision',async()=>{
 let writes=0,uploads=0,application='failed';
 const h=panelHarness("draft.widgets.push({id:'placed',pageId:draft.pages[0].id,label:'Toggle',sourceId:workspace.sources[0].id,parameters:{},bounds:{x:0,y:0,width:.1,height:.1}});draft=structuredClone(draft);dirty=true;",async(command,args)=>{
  if(command==='designer_editor_save_workspace'){writes++;return {revision:writes,libraryRevision:writes,value:structuredClone(args.workspace)};}
  assert.equal(command,'designer_editor_save_companion');
  if(args.command==='companion_publish_begin'){uploads++;return {uploadId:'upload'};}
  if(args.command==='companion_publish_commit')return {selectionCommitted:true,panelSaveApplication:{state:application,error:application==='failed'?'Release touch':null}};
  return {host:{snapshotToken:'host',instances:[],clients:[]}};
 });
 await h.api.load();const before=h.api.inspectEditor(),ticket={kind:'prepare',editorId:before.editorId,expectedEditorRevision:before.editorRevision,expectedWorkspaceRevision:0,expectedLibraryRevision:0};
 const prepared=await h.api.saveMounted(ticket,'prepare');
 const result=await h.api.saveMounted({...ticket,kind:'save',expectedBuild:{artifactHash:prepared.artifactHash,target:prepared.target,expectedHostToken:prepared.expectedHostToken}},'save');
 assert.equal(writes,1);assert.equal(uploads,1);assert.equal(result.revision,1);assert.equal(result.selection.state,'failed');assert.equal(h.api.inspectEditor().dirty,true);assert.equal(h.api.workspace.drafts[0].id,h.api.draft.id);assert.equal(h.api.error,'Release touch');
 application='applied';
 const next=h.api.inspectEditor(),saved=await h.api.saveMounted({...ticket,kind:'save',expectedEditorRevision:next.editorRevision,expectedWorkspaceRevision:1,expectedLibraryRevision:1,expectedBuild:{artifactHash:prepared.artifactHash,target:prepared.target,expectedHostToken:prepared.expectedHostToken}},'save-again');
 assert.equal(saved.selection.state,'committed');assert.equal(h.api.inspectEditor().dirty,false);assert.equal(saved.editorRevision,h.api.inspectEditor().editorRevision);assert.ok(saved.editorRevision>next.editorRevision);assert.equal(h.api.error,'');
});

test('mounted widget Save persists its visible source, closes the widget and reports no panel uncertainty',async()=>{
 const widget=harness(),compiling=widget.api.compileSave();widget.builds[0].resolve({artifactHash:'b'.repeat(64)});await compiling;
 let writes=0;
 const h=panelHarness("error='Earlier selection failure';widgetEditor=workspace.sources[0];widgetBase=widgetEditor;widgetDesigner=widgetView;",async(command,args)=>{
  assert.equal(command,'designer_editor_save_workspace');writes++;return {revision:1,libraryRevision:2,value:structuredClone(args.workspace)};
 },widget.api);
 await h.api.load();const before=h.api.inspectEditor(),prepared=widget.api.inspectSave(false);
 assert.match(prepared.artifactHash,/^sha256:[a-f0-9]{64}$/);
 const result=await h.api.saveMounted({kind:'save',editorId:before.editorId,expectedEditorRevision:before.editorRevision,expectedWorkspaceRevision:0,expectedLibraryRevision:0,expectedBuild:{artifactHash:prepared.artifactHash,target:prepared.target}},'widget-save');
 assert.equal(writes,1);assert.equal(result.kind,'widget');assert.equal(result.selection,undefined);assert.equal(result.libraryRevision,2);assert.equal(h.api.widgetEditor,undefined);assert.equal(h.api.error,'');assert.equal(widget.api.inspectSave(false).busy,false);
});

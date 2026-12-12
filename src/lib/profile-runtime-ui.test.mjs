import { loadComponent, withoutHydrationMarkers } from './test-component-loader.mjs';
import {readModelFixture} from './profile-read-models/test-fixture.mjs';
import {discoveredGames} from './game-test-fixtures.mjs';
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
const modules=await loadModules(['./games','./profiles','./profile-runtime','./profile-runtime-controller']);
modules.set('./Button.svelte',{default:await loadComponent('./Button.svelte')});
modules.get('./games').updateGameCatalogue(discoveredGames);
const {ProfileRuntimeClient}=modules.get('./profile-runtime'),{ProfileRuntimeController}=modules.get('./profile-runtime-controller');
const id='11111111-1111-4111-8111-111111111111',other='33333333-3333-4333-8333-333333333333',session='22222222-2222-4222-8222-222222222222',hash=`sha256:${'1'.repeat(64)}`;
const stopped=()=>({state:'stopped',appliedSnapshot:null,owner:null,degradation:[],fault:null});
const running=()=>({...stopped(),state:'running',appliedSnapshot:{profileId:id,revision:3,semanticHash:hash},owner:{session,generation:4,profileId:id,profileRevision:3,gameId:'dcs'}});
const editor=()=>({id,revision:3,baseRevision:3,dirty:false,readOnly:false});
const profiles=[{id,name:'DCS rig',revision:3,isDefault:false,semanticHash:hash}];
const plain=value=>JSON.parse(JSON.stringify(value));
const deferred=()=>{let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return{promise,resolve,reject};};
function harness(){const calls=[];let response=stopped(),progress={};const client=new ProfileRuntimeClient(async request=>{calls.push(plain(request));if(request.command==='profile_status')return response;if(request.command.startsWith('profile_activation_')){if(request.command==='profile_activation_cancel')progress={...progress,phase:'cancelling',cancelRequested:true,canCancel:false};return{activationId:request.activationId,profileId:controller.state.activation?.profileId??id,phase:'preparing',cancelRequested:false,canCancel:true,message:'Preparing profile devices.',companions:[],outcome:null,error:null,...progress};}if(request.command==='profile_apply')return running();return stopped();});const controller=new ProfileRuntimeController(client);return{calls,client,controller,setStatus(value){response=value;},setProgress(value){progress=value;}};}

// Expose the actual Svelte handlers and poll lifecycle; SSR has no DOM or mounted effects.
async function component({gameContext=''}={}){
  const models=readModelFixture(),progressListeners=new Set();const filename=new URL('./ProfileRuntimeControls.svelte',import.meta.url);
  const source=(await readFile(filename,'utf8')).replace("gameId = $state('');","gameId = $state(initialGameContext);").replace('</script>',`captureRuntimeControls({apply,stop,recover,cancelPending,watchStatus,mountProgress(){mounted=true;return watchProgress();},mountStatus(){mounted=true;return watchStatus();},setActive(value){active=value;},get view(){return view;}});</script>`);
  const {js}=compile(source,{filename:filename.pathname,generate:'server'}),exports={};let handlers;
  const timers=new Map(),events=new Map(),document={hidden:false,addEventListener(name,listener){events.set(name,listener);},removeEventListener(name,listener){if(events.get(name)===listener)events.delete(name);}};
  const window={setInterval(callback){timers.set(1,callback);return 1;},clearInterval(id){timers.delete(id);}};
  vm.runInNewContext(ts.transpileModule(js.code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,{exports,TextEncoder,window,document,initialGameContext:gameContext,captureRuntimeControls(value){handlers=value;},require(name){if(name==='./profile-read-models/shared')return models;if(name==='./profile-activation-observation')return{observeProfileActivation:listener=>{progressListeners.add(listener);return()=>progressListeners.delete(listener);}};if(name==='svelte/internal/server')return server;if(name==='svelte')return svelte;if(modules.has(name))return modules.get(name);throw new Error(`Unexpected dependency ${name}`);}},{filename:filename.pathname});
  return{models,progressListeners,render(props){const html=withoutHydrationMarkers(render(exports.default,{props}).body);return{html,handlers};},timers,events,document};
}
const button=(html,label)=>html.match(new RegExp(`<button\\b[^>]*>\\s*${label}[^]*?<\\/button>`))?.[0]??'';

test('runtime SSR/navigation is read-only and unsaved, new, read-only or stale editor state cannot start a profile',async()=>{
  const view=await component(),h=harness();let result=view.render({controller:h.controller,profiles});assert.deepEqual(h.calls,[]);assert.ok(result.html.includes('Checking active profile'));assert.ok(!result.html.includes('Activate profile'));
  await h.controller.refresh();h.calls.length=0;
  for(const patch of [{dirty:true},{readOnly:true},{baseRevision:null},{revision:4}]){result=view.render({controller:h.controller,profiles,editor:{...editor(),...patch}});assert.match(button(result.html,'Activate profile'),/disabled/);await result.handlers.apply();}
  assert.deepEqual(h.calls,[]);assert.ok(result.html.includes('Save your changes before activating this profile'));
});
test('starting a saved profile sends its exact saved state and explicit game while the UI shows the active profile',async()=>{
  const view=await component({gameContext:'dcs'}),h=harness();await h.controller.refresh();h.calls.length=0;
  let result=view.render({controller:h.controller,profiles,editor:editor(),gameIds:['dcs']});assert.ok(!button(result.html,'Activate profile').includes('disabled'));assert.ok(result.html.includes('DCS World'));assert.ok(!result.html.includes('X-Plane 12'));
  await result.handlers.apply();assert.match(h.calls[0].activationId,/^[a-f0-9-]{36}$/);assert.deepEqual(h.calls,[{command:'profile_apply',id,expectedRevision:3,gameId:'dcs',expectedActiveOwner:null,activationId:h.calls[0].activationId}]);
  result=view.render({controller:h.controller,profiles,editor:{...editor(),revision:4,baseRevision:4,dirty:true}});assert.ok(result.html.includes('Active profile \u00b7 DCS rig'));assert.ok(!result.html.includes('revision'));assert.ok(!result.html.includes('Generation'));assert.ok(!result.html.includes(session));assert.ok(!result.html.includes('Activate profile'));assert.ok(result.html.includes('Saving this profile updates its active configuration'));assert.match(button(result.html,'Retry saved changes'),/disabled/);
});
test('a game choice retained from another profile never silently falls back to hardware-only Apply',async()=>{
  const view=await component({gameContext:'x-plane-12'}),h=harness();await h.controller.refresh();h.calls.length=0;const result=view.render({controller:h.controller,profiles,editor:editor(),gameIds:['dcs']});assert.match(button(result.html,'Activate profile'),/disabled/);assert.ok(result.html.includes('Choose a game context eligible for this profile'));await result.handlers.apply();assert.deepEqual(h.calls,[]);
});
test('Cancel activation stays enabled during preparation and targets its exact attempt without deactivating another profile',async()=>{
  const view=await component(),h=harness();await h.controller.refresh();const pending=deferred();h.client.apply=async()=>{h.calls.push({command:'profile_apply'});return pending.promise;};const applying=h.controller.apply(editor());
  let result=view.render({controller:h.controller,profiles,editor:editor()});assert.ok(result.html.includes('Activating DCS rig'));assert.ok(!button(result.html,'Cancel activation').includes('disabled'));assert.equal(button(result.html,'Deactivate'),'');assert.equal(button(result.html,'Pause'),'');
  const activationId=h.controller.state.activation.id;await result.handlers.cancelPending();assert.equal(h.controller.state.pending,'apply');result=view.render({controller:h.controller,profiles,editor:editor()});assert.match(button(result.html,'Cancelling…'),/disabled/);
  h.setProgress({phase:'cancelled',cancelRequested:true,canCancel:false,outcome:'inactive',message:'Activation cancelled.'});pending.reject(new Error('Profile preparation was cancelled by a newer native control.'));assert.equal(await applying,false);
  result=view.render({controller:h.controller,profiles,editor:editor()});assert.ok(result.html.includes('No profile active'));assert.ok(result.html.includes('Activation cancelled.'));assert.ok(!result.html.includes('newer native control'));assert.equal(button(result.html,'Deactivate'),'');assert.equal(h.calls.filter(call=>call.command==='profile_stop').length,0);assert.equal(h.calls.find(call=>call.command==='profile_activation_cancel').activationId,activationId);
});
test('only a mounted active pending attempt subscribes to activation progress',async()=>{
  const view=await component(),h=harness(),pending=deferred();
  h.client.apply=()=>pending.promise;
  const applying=h.controller.apply(editor());
  const inactive=view.render({controller:h.controller,active:false});
  assert.equal(inactive.handlers.mountProgress(),undefined);
  const active=view.render({controller:h.controller});
  const stop=active.handlers.mountProgress();
  assert.equal(view.progressListeners.size,1);
  const activation=h.controller.state.activation;
  const progress={activationId:activation.id,profileId:id,phase:'activating',canCancel:true,cancelRequested:false,message:'Applying devices',companions:[],outcome:null,error:null};
  for(const listener of view.progressListeners)listener(progress);
  assert.equal(h.controller.state.progress.message,'Applying devices');
  assert.deepEqual(h.calls,[]);
  stop();assert.equal(view.progressListeners.size,0);
  pending.resolve(running());await applying;
});

test('recovery reports native results without retrying failed Apply',async()=>{
  const view=await component(),h=harness();let result;h.setStatus({...stopped(),state:'recovery-needed',fault:'Native output release must be retried.'});await h.controller.refresh();result=view.render({controller:h.controller,profiles,editor:editor()});assert.ok(result.html.includes('Native output release must be retried.'));assert.ok(button(result.html,'Recover'));await result.handlers.recover();assert.equal(h.calls.at(-1).command,'profile_recover');
  h.client.apply=async()=>{h.calls.push({command:'profile_apply'});throw new Error('Backend unavailable.');};h.setStatus({...running(),state:'degraded',degradation:['Optional companion disconnected.']});await h.controller.apply(editor());result=view.render({controller:h.controller,profiles,editor:editor()});assert.ok(result.html.includes('Backend unavailable.'));assert.ok(result.html.includes('Some profile resources are unavailable. Open Debug for details.'));assert.ok(!result.html.includes('Optional companion disconnected.'));assert.equal(h.calls.filter(call=>call.command==='profile_apply').length,1);
});
test('failed activation renders the same native and request fault once with Recover inside its banner',async()=>{
  const view=await component(),h=harness(),fault='The companion did not supply its fresh neutral baseline.';await h.controller.refresh();
  h.client.apply=async()=>{throw fault;};h.setStatus({...stopped(),state:'recovery-needed',fault});assert.equal(await h.controller.apply(editor()),false);
  assert.equal(h.controller.state.error,fault);assert.equal(h.controller.state.status.fault,fault);
  for(const props of [{compact:true},{editor:editor()}]){
    const {html}=view.render({controller:h.controller,profiles,...props});assert.equal(html.split(fault).length-1,1);assert.equal((html.match(/role="alert"/g)??[]).length,1);assert.equal((html.match(/class="[^"]*\brecover-runtime\b/g)??[]).length,1);assert.ok(html.indexOf(fault)<html.indexOf('recover-runtime'));assert.ok(!html.includes('Recover outputs'));
  }
  const pending=deferred();h.client.recover=()=>pending.promise;const recovering=h.controller.recover();let result=view.render({controller:h.controller,profiles,compact:true});assert.match(button(result.html,'Recover'),/disabled/);assert.ok(result.html.includes('Recovering outputs…'));
  pending.reject(new Error('Recovery service unavailable.'));assert.equal(await recovering,false);result=view.render({controller:h.controller,profiles,compact:true});assert.equal(result.html.split(fault).length-1,1);assert.equal(result.html.split('Recovery service unavailable.').length-1,1);assert.equal((result.html.match(/role="alert"/g)??[]).length,1);assert.ok(button(result.html,'Recover'));
  h.client.recover=async()=>stopped();h.setStatus(stopped());assert.equal(await h.controller.recover(),true);result=view.render({controller:h.controller,profiles,compact:true});assert.ok(!result.html.includes('role="alert"'));assert.equal(button(result.html,'Recover'),'');
});

test('recovery without a native fault still has an explanatory banner and a Recover action',async()=>{
  const view=await component(),h=harness();h.setStatus({...stopped(),state:'recovery-needed'});await h.controller.refresh();const result=view.render({controller:h.controller,profiles,compact:true});assert.ok(result.html.includes('Recover this profile before activating it again.'));assert.ok(button(result.html,'Recover'));assert.equal((result.html.match(/role="alert"/g)??[]).length,1);
});

test('cancelled takeover gives one clear recovery message instead of the internal cancellation fault',async()=>{
  const view=await component(),h=harness(),pending=deferred();await h.controller.refresh();h.client.apply=()=>pending.promise;
  const applying=h.controller.apply(editor());await h.controller.cancelPendingActivation();
  const message='Activation cancelled. Recover outputs before activating another profile.';
  h.setProgress({phase:'cancelled',cancelRequested:true,canCancel:false,message,outcome:'recovery-needed',error:'Internal takeover was cancelled.'});h.setStatus({...stopped(),state:'recovery-needed',fault:'Internal takeover was cancelled.'});
  pending.reject(new Error('Profile preparation was cancelled by a newer native control.'));await applying;
  const result=view.render({controller:h.controller,profiles,compact:true});assert.equal(result.html.split(message).length-1,1);assert.ok(!result.html.includes('Internal takeover'));assert.ok(button(result.html,'Recover'));assert.ok(!result.html.includes('newer native control'));
});

test('runtime status shares passive stream baselines only while active and cleanup never stops a run',async()=>{
 const view=await component(),h=harness(),result=view.render({controller:h.controller,active:false});assert.equal(result.handlers.mountStatus(),undefined);assert.deepEqual(h.calls,[]);
 result.handlers.setActive(true);const cleanup=result.handlers.watchStatus();assert.equal(view.models.count('runtime'),1);assert.equal(h.controller.state.stale,false);
 view.models.emit('runtime',{status:'ready',value:{profileSession:running(),readOnly:false}});assert.equal(h.controller.state.status.owner.profileId,id);
 view.models.emit('runtime',{status:'lost',error:'overflow'});assert.equal(h.controller.state.stale,true);assert.equal(view.timers.size,0);assert.equal(view.events.size,0);
 cleanup();assert.equal(view.models.count('runtime'),0);result.handlers.setActive(false);assert.equal(result.handlers.watchStatus(),undefined);assert.deepEqual(h.calls,[]);
});

test('waiting launch displays neutral hardware, blocks Apply and keeps Stop available',async()=>{
  const view=await component(),h=harness();h.setStatus({...running(),state:'awaiting-game',owner:{...running().owner,gameId:null}});await h.controller.refresh();h.calls.length=0;
  const result=view.render({controller:h.controller,profiles,editor:{...editor(),id:other}});assert.ok(result.html.includes('Outputs remain neutral'));assert.ok(result.html.includes('game context is verified'));assert.match(button(result.html,'Activate profile'),/disabled/);assert.ok(!button(result.html,'Deactivate').includes('disabled'));assert.equal(button(result.html,'Pause'),'');await result.handlers.apply();assert.deepEqual(h.calls,[]);await result.handlers.stop();assert.deepEqual(h.calls,[{command:'profile_stop'}]);
});

test('compact list runtime shares status streams without repeating healthy profile headings, help or tile actions',async()=>{
  const view=await component(),h=harness();await h.controller.refresh();h.calls.length=0;
  let result=view.render({controller:h.controller,profiles,compact:true});assert.ok(!result.html.includes('No profile active'));assert.ok(!result.html.includes('Activate a saved profile from its tile'));assert.equal(button(result.html,'Activate profile'),'');assert.equal(button(result.html,'Deactivate'),'');assert.deepEqual(h.calls,[]);
  const cleanup=result.handlers.mountStatus();await new Promise(resolve=>setImmediate(resolve));assert.deepEqual(h.calls,[]);assert.equal(view.models.count('runtime'),1);cleanup();assert.equal(view.models.count('runtime'),0);assert.equal(view.timers.size,0);assert.equal(view.events.size,0);
  h.setStatus(running());await h.controller.refresh();h.calls.length=0;
  result=view.render({controller:h.controller,profiles,compact:true});assert.ok(!result.html.includes('Active profile'));assert.equal(button(result.html,'Deactivate'),'');assert.ok(!result.html.includes('Activate a saved profile from its tile'));assert.deepEqual(h.calls,[]);
  result=view.render({controller:h.controller,profiles,editor:editor()});assert.ok(result.html.includes('Active profile · DCS rig'));assert.ok(button(result.html,'Deactivate'));assert.ok(result.html.includes('Saving this profile updates its active configuration'));assert.deepEqual(h.calls,[]);
});

test('compact list runtime preserves recovery actions, unavailable-resource notices and native status errors',async()=>{
  const view=await component(),h=harness();h.setStatus({...stopped(),state:'recovery-needed',fault:'Native output release must be retried.'});await h.controller.refresh();h.calls.length=0;
  let result=view.render({controller:h.controller,profiles,compact:true});assert.ok(result.html.includes('Native output release must be retried.'));assert.ok(button(result.html,'Recover'));assert.equal(button(result.html,'Activate profile'),'');await result.handlers.recover();assert.deepEqual(h.calls,[{command:'profile_recover'}]);
  h.setStatus({...running(),state:'degraded',degradation:['Optional companion disconnected.']});await h.controller.refresh();result=view.render({controller:h.controller,profiles,compact:true});assert.ok(result.html.includes('Some profile resources are unavailable. Open Debug for details.'));assert.equal(button(result.html,'Deactivate'),'');
  h.client.status=async()=>{throw new Error('Native service disconnected.');};assert.equal(await h.controller.refresh(),false);result=view.render({controller:h.controller,profiles,compact:true});assert.ok(result.html.includes('Current native status is unavailable:'));assert.ok(result.html.includes('Native service disconnected.'));
});

test('compact list shows activation target and a dedicated Cancel button while keeping completion truthful',async()=>{
  const view=await component(),h=harness();await h.controller.refresh();const pending=deferred();h.client.apply=async()=>pending.promise;
  const applying=h.controller.apply(editor());let result=view.render({controller:h.controller,profiles,compact:true});assert.ok(result.html.includes('Activating DCS rig'));assert.ok(button(result.html,'Cancel activation'));assert.equal(button(result.html,'Deactivate'),'');
  pending.resolve(running());assert.equal(await applying,true);result=view.render({controller:h.controller,profiles,compact:true});assert.equal(button(result.html,'Cancel activation'),'');assert.equal(h.controller.state.status.owner.profileId,id);assert.equal(h.calls.filter(call=>call.command==='profile_stop').length,0);
});

test('initial unavailable paged runtime keeps independent Deactivate visible and sends Stop once in full and compact views',async()=>{
 for(const compact of [false,true]){
 const h=harness(),pending=deferred(),view=await component();h.controller.observe({status:'error',error:'Immutable profile-rule page expired.'});
 let stops=0;h.client.stop=async()=>{stops++;return pending.promise;};let result=view.render({controller:h.controller,profiles,compact});
 assert.equal(h.controller.state.status,null);assert.ok(button(result.html,'Deactivate'));assert.ok(!button(result.html,'Deactivate').includes('disabled'));assert.ok(!result.html.includes('Active profile ·'));assert.ok(!result.html.includes('Activate profile'));
 const stopping=result.handlers.stop();assert.equal(stops,1);result=view.render({controller:h.controller,profiles,compact});assert.match(button(result.html,'Deactivate'),/disabled/);await result.handlers.stop();assert.equal(stops,1);
 pending.resolve(stopped());await stopping;assert.equal(h.controller.state.stale,true);h.controller.observe({status:'ready',value:{profileSession:stopped(),readOnly:false}});result=view.render({controller:h.controller,profiles,compact});assert.equal(button(result.html,'Deactivate'),'');
 }
});

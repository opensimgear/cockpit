import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile,mkdir,writeFile,readdir} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {resolve,dirname,join,relative,isAbsolute} from 'node:path';
import {fileURLToPath} from 'node:url';
import {nativePage,until} from '../../scripts/reactive/cdp.mjs';

const repo=resolve(dirname(fileURLToPath(import.meta.url)),'../..');
const below=(root,path)=>{const part=relative(root,path);return part!==''&&!isAbsolute(part)&&part!=='..'&&!part.startsWith('..\\')&&!part.startsWith('../');};
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const json=async path=>JSON.parse((await readFile(path,'utf8')).replace(/^\uFEFF/,''));
const ms=value=>value.split(',').map(part=>part.trim()).map(part=>part.endsWith('ms')?Number.parseFloat(part):Number.parseFloat(part)*1000);
function noMotion(style,label){
 assert.ok(ms(style.transitionDuration).every(value=>value===0),`${label}: transitions must be disabled`);
 assert.ok(style.animationName.split(',').every(name=>name.trim()==='none'),`${label}: no animation is expected`);
 assert.equal(style.runningAnimations,0,`${label}: no active transition/animation may remain`);
}

test('native Assistant honors reduced motion without a provider turn',{
 skip:process.env.OSG_ASSISTANT_REDUCED_MOTION_NATIVE!=='1',timeout:120000,
},async t=>{
 const owned=await json(resolve(process.env.OSG_ASSISTANT_MOTION_OWNED));
 const root=resolve(owned.root),database=resolve(process.env.OSG_SQLITE_DATABASE);
 const directory=resolve(process.env.OSG_ASSISTANT_MOTION_ROOT??join(root,'reduced-motion-proof'));
 assert.ok(below(join(repo,'.tmp'),root)&&below(root,database)&&below(root,directory));
 assert.ok(owned.guardPath&&below(root,resolve(owned.guardPath)),'Require the private empty native-provider PATH guard');
 assert.deepEqual(await readdir(owned.guardPath),[],'Do not stage or launch even a synthetic provider');
 await mkdir(directory,{recursive:false});
 const evidence={scope:'Criterion 7 reduced motion and basic Escape focus in the native development WebView',
  fixtureSha256:sha(await readFile(fileURLToPath(import.meta.url))),database,appPid:owned.pid,
  disclosure:'Actual AssistantToolCalls compiled component, separate inert completed-operation props; not a transcript or provider receipt',
  spinner:'Unqualified here: testing is internal state with no inert props seam; starting Test/probe is forbidden',
  messages:false,providerLaunchRequested:false,authentication:false,credentials:false,registryWrites:false,hardware:false,
  invocationScope:'Runner-side allowlist for explicit fixture calls only; no page-wide IPC interception or audit',
  providerSafety:'Empty native-provider PATH, unavailable adapters, absent composer, and independent launcher-owned process checks',
  explicitNativeCalls:[],explicitRejected:[],cleanupErrors:[]};
 let page,initial,initialMedia,selected=false;
 const allowedNative=new Set(['persistence_status','mcp_assistant_settings_get','mcp_assistant_settings_select','mcp_managed_acp_providers']);
 const invoke=async(command,args={})=>{
  if(!allowedNative.has(command)){evidence.explicitRejected.push(command);throw Error(`Motion fixture forbids explicit native command: ${command}`);}
  if(command==='mcp_assistant_settings_select')assert.ok(['acpCodex','off'].includes(args.provider),'Only inert selection and Off restoration are allowed');
  else assert.deepEqual(Object.keys(args),[],'Explicit fixture reads accept no arguments');
  const row={command,completed:false,...(command==='mcp_assistant_settings_select'?{provider:args.provider}:{})};evidence.explicitNativeCalls.push(row);
  const response=await page.evaluate(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,30000);
  row.completed=true;return response;
 };
 const media=value=>page.call('Emulation.setEmulatedMedia',{features:value?[{name:'prefers-reduced-motion',value}]:[]});
 async function settle(){await page.evaluate(`(async()=>{
  const targets=[document.querySelector('#assistant-drawer'),document.querySelector('#assistant-motion-component .disclosure')].filter(Boolean);
  await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
  await Promise.all(targets.flatMap(node=>node.getAnimations()).map(animation=>animation.finished.catch(()=>{})));
  await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
 })()`);}
 async function styles(){return page.evaluate(`(() => {
  const read=node=>{if(!node)throw Error('Missing actual motion target');const style=getComputedStyle(node),box=node.getBoundingClientRect();
   const matrix=style.transform==='none'?new DOMMatrixReadOnly():new DOMMatrixReadOnly(style.transform);
   return {transitionProperty:style.transitionProperty,transitionDuration:style.transitionDuration,animationName:style.animationName,
    animationDuration:style.animationDuration,transform:style.transform,translateY:matrix.m42,matrixA:matrix.m11,matrixB:matrix.m12,
    opacity:style.opacity,visibility:style.visibility,width:box.width,height:box.height,
    runningAnimations:node.getAnimations().filter(animation=>animation.playState==='running'||animation.pending).length};};
  return {reduce:matchMedia('(prefers-reduced-motion: reduce)').matches,
   drawer:read(document.querySelector('#assistant-drawer')),
   disclosure:read(document.querySelector('#assistant-motion-component .disclosure')),
   open:document.querySelector('#assistant-motion-component details').open};
 })()`);}
 async function toggleDrawer(){await page.evaluate(`document.querySelector('#assistant-drawer-toggle').click()`);}
 async function disclosure(){await page.evaluate(`document.querySelector('#assistant-motion-component summary').click()`);await settle();}
 try{
  page=await nativePage();
  const storage=await invoke('persistence_status');assert.equal(resolve(storage.path).toLowerCase(),database.toLowerCase());assert.equal(storage.processId,owned.pid);
  assert.ok(await page.evaluate(`location.origin==='http://127.0.0.1:1420'||location.origin==='http://localhost:1420'`),'Use the native dev app with its real Vite component modules');
  initialMedia=await page.evaluate(`matchMedia('(prefers-reduced-motion: reduce)').matches`);
  const providers=await invoke('mcp_managed_acp_providers');assert.ok(providers.length>0&&providers.every(provider=>provider.installed===false),'All real adapters must be unavailable under the private PATH guard');
  initial=await invoke('mcp_assistant_settings_get');assert.equal(initial.provider,'off');assert.equal(initial.ready,false);
  const unavailable=await invoke('mcp_assistant_settings_select',{expectedRevision:initial.selectionRevision,provider:'acpCodex'});
  selected=true;assert.equal(unavailable.provider,'acpCodex');assert.equal(unavailable.ready,false);assert.equal(unavailable.connectionRevision,0);
  await until(()=>page.evaluate(`!!document.querySelector('#assistant-drawer-toggle')&&!!document.querySelector('#assistant-drawer')`));
  assert.equal(await page.evaluate(`!!document.querySelector('#assistant-submit')`),false,'No composer or send action is available');
  await page.evaluate(`(async()=>{
   const response=await fetch('/src/lib/assistant/AssistantDrawer.svelte');if(!response.ok)throw Error('Real drawer module unavailable');
   const source=await response.text(),url=source.match(/from\\s+["']([^"']*\\/svelte\\.js(?:\\?[^"']*)?)["']/)?.[1];
   if(!url)throw Error('Cannot locate the matching compiled Svelte runtime');
   const {mount,unmount,tick}=await import(url),{default:ToolCalls}=await import('/src/lib/assistant/AssistantToolCalls.svelte');
   const host=document.createElement('section');host.id='assistant-motion-component';host.setAttribute('aria-label','Inert motion qualification component');
   Object.assign(host.style,{position:'fixed',left:'16px',top:'16px',zIndex:'2147483640',background:'var(--surface)',padding:'12px'});document.body.appendChild(host);
   const instance=mount(ToolCalls,{target:host,props:{operations:[{tool:'read_only_motion_fixture',state:'completed',operationId:null}],showCalls:false}});
   window.__assistantMotionMount={host,instance,unmount,tick};await tick();
  })()`);
  await media('no-preference');await settle();
  const baseline=await styles();assert.equal(baseline.reduce,false);assert.equal(baseline.open,false);
  assert.ok(ms(baseline.drawer.transitionDuration).includes(160)&&baseline.drawer.transitionProperty.includes('transform'),'The real drawer must have its nonzero normal-motion control');
  assert.ok(ms(baseline.disclosure.transitionDuration).includes(120)&&baseline.disclosure.transitionProperty.includes('transform'),'The real disclosure must have its nonzero normal-motion control');
  assert.ok(baseline.drawer.width>0&&baseline.drawer.height>0&&baseline.disclosure.width>0&&baseline.disclosure.height>0);
  assert.ok(Math.abs(baseline.drawer.translateY-18)<0.1);evidence.baseline=baseline;
  await toggleDrawer();await until(()=>page.evaluate(`document.querySelector('#assistant-drawer-toggle').ariaExpanded==='true'`));await settle();
  assert.equal(await page.evaluate(`document.activeElement===document.querySelector('#assistant-drawer .conversation')`),true,'Unconfigured drawer focuses its actual conversation region');
  await disclosure();const expanded=await styles();assert.equal(expanded.open,true);assert.ok(Math.abs(expanded.disclosure.matrixB-1)<0.01);
  await media('reduce');await settle();const reduced=await styles();assert.equal(reduced.reduce,true);noMotion(reduced.drawer,'Drawer');noMotion(reduced.disclosure,'Disclosure');
  await disclosure();assert.equal((await styles()).open,false);await disclosure();const reducedExpanded=await styles();assert.equal(reducedExpanded.open,true);noMotion(reducedExpanded.disclosure,'Expanded disclosure');
  await page.evaluate(`document.querySelector('#assistant-drawer .conversation').focus()`);
  await page.call('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});await page.call('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape'});
  await until(()=>page.evaluate(`document.querySelector('#assistant-drawer-toggle').ariaExpanded==='false'&&document.activeElement.id==='assistant-drawer-toggle'`));
  const closed=await styles();noMotion(closed.drawer,'Closed drawer');assert.equal(closed.drawer.transform,'none');assert.equal(closed.drawer.visibility,'hidden');
  await toggleDrawer();await until(()=>page.evaluate(`document.querySelector('#assistant-drawer-toggle').ariaExpanded==='true'`));await settle();
  noMotion((await styles()).drawer,'Reopened drawer');
  await media('no-preference');await settle();const restored=await styles();assert.ok(ms(restored.drawer.transitionDuration).includes(160));assert.ok(ms(restored.disclosure.transitionDuration).includes(120));
  evidence.reduced=reduced;evidence.reducedExpanded=reducedExpanded;evidence.reducedClosed=closed;evidence.restoredControl=restored;
  evidence.inertDisclosureText=await page.evaluate(`document.querySelector('#assistant-motion-component').innerText`);
  assert.match(evidence.inertDisclosureText,/read only motion fixture/);
  evidence.providers=providers.map(({provider,installed,connectionRevision})=>({provider,installed,connectionRevision}));
  evidence.ok=true;
 }catch(error){evidence.ok=false;evidence.error=String(error);}
 finally{
  const cleanup=async(label,work)=>{try{await work();}catch(error){evidence.cleanupErrors.push({label,error:String(error)});}};
  if(page){
   await cleanup('close drawer',async()=>{if(await page.evaluate(`document.querySelector('#assistant-drawer-toggle')?.ariaExpanded==='true'`))await toggleDrawer();});
   await cleanup('unmount inert component',()=>page.evaluate(`(async()=>{const value=window.__assistantMotionMount;if(value){await value.unmount(value.instance);value.host.remove();delete window.__assistantMotionMount;}})()`));
   if(selected)await cleanup('restore Off',async()=>{const current=await invoke('mcp_assistant_settings_get');const restored=await invoke('mcp_assistant_settings_select',{expectedRevision:current.selectionRevision,provider:'off'});assert.equal(restored.provider,'off');assert.equal(restored.ready,false);evidence.finalProvider=restored.provider;});
   await cleanup('restore media',async()=>{await media(null);assert.equal(await page.evaluate(`matchMedia('(prefers-reduced-motion: reduce)').matches`),initialMedia);});
   page.close();
  }
  if(evidence.ok)await cleanup('verify explicit invocation receipts',async()=>{
   assert.deepEqual(evidence.explicitRejected,[]);assert.ok(evidence.explicitNativeCalls.every(row=>row.completed));
   for(const command of allowedNative)assert.ok(evidence.explicitNativeCalls.some(row=>row.command===command),`Missing explicit invocation receipt: ${command}`);
   assert.deepEqual(evidence.explicitNativeCalls.filter(row=>row.command==='mcp_assistant_settings_select').map(row=>row.provider),['acpCodex','off']);
  });
  if(evidence.cleanupErrors.length)evidence.ok=false;
  await writeFile(join(directory,evidence.ok?'evidence.json':'failure.json'),JSON.stringify(evidence,null,2)+'\n',{flag:'wx'});
 }
 t.diagnostic(JSON.stringify({directory,scope:evidence.scope,drawer:!!evidence.reduced,disclosure:!!evidence.reducedExpanded,spinnerQualified:false,providerLaunchRequested:false,explicitInvocations:evidence.explicitNativeCalls.length}));
 assert.equal(evidence.ok,true,JSON.stringify({error:evidence.error,cleanupErrors:evidence.cleanupErrors}));
});

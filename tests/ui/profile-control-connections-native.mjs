// Real editor, browser bridge and native inventory; no mapping is activated.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFile,mkdir} from 'node:fs/promises';
import {resolve} from 'node:path';
import {randomUUID} from 'node:crypto';
import {loadModules} from '../../src/lib/test-module-loader.mjs';
const modules=await loadModules(['./profile-debug-controller','./profile-processing','./profile-desktop-blocks']);
const {debugControllerResource,debugControllerPorts,debugControllerLayout}=modules.get('./profile-debug-controller');
const {processingTemplate}=modules.get('./profile-processing'),{desktopBlock}=modules.get('./profile-desktop-blocks');
const require=createRequire(import.meta.url),module=process.env.OSG_PLAYWRIGHT_MODULE??'playwright';
const {chromium}=require(module),{expect}=require(module+'/test');
const origin=process.env.OSG_COCKPIT_UI_URL??'http://127.0.0.1:5173',artifacts=resolve('.research/profile-control-connections-live');
async function native(request){const reply=await(await fetch(origin+'/api/gateway/',{method:'POST',headers:{Origin:origin,'Content-Type':'application/json','X-OSG-Client':'1'},body:JSON.stringify({...request,clientId:'control-connections-native'})})).json();assert.equal(reply.ok,true,reply.error);return reply.state;}

test('control connection badges expose labeled routes without actuating controls or saving',{timeout:180_000},async()=>{
 await mkdir(artifacts,{recursive:true});
 const document=JSON.parse(await readFile(new URL('../../examples/dcs-bios/feature-lab.profile.json',import.meta.url),'utf8'));
 const debug=debugControllerResource('debug','Test signals'),layout=debugControllerLayout(debug);layout.hats=['hat-1'];debug.ports=debugControllerPorts(layout);
 const stick={...structuredClone(debug),id:'stick',name:'Offline stick',kind:'device'},virtual={id:'virtual',name:'Flight output',required:false,layout,ports:debug.ports.map(port=>({...port,direction:'input'}))};
 const companion={id:'panel',name:'Flight panel',kind:'companion',required:false,ports:[{...structuredClone(debug.ports[0]),id:'switch',name:'Panel switch'},{...structuredClone(debug.ports[0]),id:'lamp',name:'Landing lamp',direction:'input'}]};
 const keyboard=desktopBlock('keyboard','keys'),mouse=desktopBlock('mouse','mouse'),combine=processingTemplate('any','combine');
 const axis=stick.ports.find(port=>port.id==='axis-1'),pointer=mouse.ports.find(port=>port.id==='pointer-x'),normalize=processingTemplate('range-map','normalize',axis.contract,pointer.contract);
 Object.assign(document,{name:`Connection badges ${randomUUID()}`,eligibility:{gameIds:[]},resources:[debug,stick,companion],processingNodes:[combine,normalize],virtualOutputs:[virtual],desktopOutputs:[keyboard,mouse],bindings:[],visibility:[],overrides:[],companionAssignments:[],vehicleTabs:[]});
 const connect=(fromNode,fromPort,toNode,toPort)=>document.bindings.push({id:`route-${document.bindings.length+1}`,from:{nodeId:fromNode,portId:fromPort},to:{nodeId:toNode,portId:toPort}});
 connect('debug','button-1','combine',combine.inputs[0].id);connect('stick','button-1','combine',combine.inputs[1].id);connect('combine',combine.outputs[0].id,'virtual','button-1');
 connect('debug','button-2','keys','key-4');connect('debug','axis-1','virtual','axis-1');connect('debug','hat-1','virtual','hat-1');
 connect('stick','axis-1','normalize',normalize.inputs[0].id);connect('normalize',normalize.outputs[0].id,'mouse','pointer-x');
 connect('panel','switch','virtual','button-2');connect('debug','button-3','panel','lamp');
 const ids=[...document.resources,...document.virtualOutputs,...document.desktopOutputs,...document.processingNodes].map(node=>node.id);
 document.editor={positions:ids.map((nodeId,index)=>({nodeId,x:index%3*450,y:Math.floor(index/3)*300})),viewport:{x:0,y:0,zoom:1}};
 const imported=(await native({command:'profile_import',document,name:document.name})).profiles.document;
 const browser=await chromium.launch({headless:true,...(process.env.OSG_BROWSER_CHANNEL?{channel:process.env.OSG_BROWSER_CHANNEL}:{})});
 const page=await browser.newPage({viewport:{width:1500,height:1050}}),errors=[],calls=[];
 page.on('pageerror',error=>errors.push(error.message));
 page.on('request',request=>{if(request.url().includes('/api/gateway/')){try{calls.push(JSON.parse(request.postData()??'{}').command);}catch{}}});
 try{
  const compiled=await(await fetch(origin+'/src/lib/ProfilesPanel.svelte')).text(),runtime=compiled.match(/from ["']([^"']*\/svelte\.js[^"']*)["']/)?.[1];assert.ok(runtime);
  const path='/__control_connections_native';
  await page.route(origin+path,route=>route.fulfill({contentType:'text/html',body:`<html><body><div class='cockpit'><main style='height:100dvh;padding:24px'><div id='test'></div></main></div><script type='module'>
   import {mount} from '${runtime}';import Profiles from '/src/lib/ProfilesPanel.svelte';
   import {ProfilesClient} from '/src/lib/profiles.ts';import {ProfileEditorStore} from '/src/lib/profile-editor.ts';import {ProfileInventoryClient} from '/src/lib/profile-inventory.ts';import {gatewayRequest} from '/src/lib/gateway.ts';import '/src/app.css';
   const resources=new ProfileInventoryClient(async request=>(await gatewayRequest(request)).profileResources);
   const store=new ProfileEditorStore(new ProfilesClient(async request=>(await gatewayRequest(request)).profiles),resources);
   window.__connectionStore=store;mount(Profiles,{target:document.querySelector('#test'),props:{editorStore:store,resourceClient:resources}});
  </script></body></html>`}));
  await page.goto(origin+path);await page.getByRole('button',{name:`Edit ${document.name}`,exact:true}).click();
  const select=async id=>{await page.locator(`[data-node-id=${id}] .block-heading`).dispatchEvent('click');await expect(page.getByRole('region',{name:'Block settings',exact:true})).toBeVisible();};
  const badge=(node,id)=>page.locator(`[data-connection-node=${node}][data-control-connection="${id}"]`);
  const tooltip=page.locator('[role=tooltip]:popover-open');
  async function inspect(node,id,labels){const target=badge(node,id);await expect(target).toBeVisible();const box=await target.boundingBox();assert.ok(box.width>=24&&box.height>=24);await expect(target.locator('svg')).toHaveCount(1);await target.hover();await expect(tooltip).toBeVisible();for(const label of labels)await expect(tooltip).toContainText(label);const bounds=await tooltip.boundingBox();assert.ok(bounds.x>=0&&bounds.y>=0&&bounds.x+bounds.width<=1500&&bounds.y+bounds.height<=1050);await page.keyboard.press('Escape');await expect(tooltip).toHaveCount(0);}
  await select('debug');await inspect('debug','button-1',['Connected to','Flight output','Button 1']);await inspect('debug','button-2',['Keyboard','A']);await inspect('debug','axis-1',['Flight output','Axis 1']);await inspect('debug','hat-1',['Flight output','Hat 1']);
  await expect(badge('debug','button-8')).toHaveCount(0);
  const trigger=badge('debug','button-1');await trigger.focus();await expect(tooltip).toContainText('Flight output');await trigger.press('Enter');await expect(tooltip).toBeVisible();
  await page.screenshot({path:resolve(artifacts,'debug-badges.png')});await page.keyboard.press('Escape');
  // The hover target edge is useful even outside the visible icon, and the tooltip remains readable while hovered.
  const box=await trigger.boundingBox();await page.mouse.move(500,200);await page.mouse.move(box.x+2,box.y+box.height-2);await expect(tooltip).toBeVisible();await tooltip.hover();await page.waitForTimeout(200);await expect(tooltip).toBeVisible();await page.keyboard.press('Escape');
  await select('virtual');await inspect('virtual','button-1',['Connected from','Test signals','Offline stick','Button 1']);await inspect('virtual','hat-1',['Test signals','Hat 1']);await page.screenshot({path:resolve(artifacts,'virtual-badges.png')});
  await select('keys');await inspect('keys','key-4',['Connected from','Test signals','Button 2']);await expect(badge('keys','key-5')).toHaveCount(0);await page.screenshot({path:resolve(artifacts,'keyboard-badges.png')});
  await select('mouse');await inspect('mouse','pointer-x',['Offline stick','Axis 1']);
  await select('stick');await inspect('stick','button-1',['Flight output','Button 1']);await inspect('stick','axis-1',['Mouse','Pointer X']);await page.screenshot({path:resolve(artifacts,'physical-badges.png')});
  await select('panel');
  await expect(page.getByRole('region',{name:'Companion outputs',exact:true})).toContainText('Panel switch');
  await inspect('panel','switch',['Flight output','Button 2']);
  await expect(page.getByRole('region',{name:'Companion inputs',exact:true})).toContainText('Landing lamp');
  await inspect('panel','lamp',['Connected from','Test signals','Button 3']);
  // Route edits recompute the same mounted badge immediately without a save.
  await select('keys');await page.evaluate(()=>{const store=window.__connectionStore,editor=store.state.editor,document=structuredClone(editor.document);document.bindings=document.bindings.filter(binding=>binding.to.nodeId!=='keys');store.update(document,structuredClone(editor.assignments));});await expect(badge('keys','key-4')).toHaveCount(0);
  await page.evaluate(async runtime=>{
   const [{mount},{default:Controls},{CONTROL_CONNECTION_CONTEXT,controlConnectionIndex}]=await Promise.all([import(runtime),import('/src/lib/DebugControllerControls.svelte'),import('/src/lib/profile-control-connections.ts')]);
   const document=window.__connectionStore.state.editor.document,resource=document.resources.find(item=>item.id==='debug');
   const host=window.document.createElement('div');host.id='active-input-check';host.style.cssText='position:fixed;top:100px;left:400px;width:420px;padding:20px;background:var(--surface);z-index:10000';window.document.body.append(host);
   window.__controlChanges=[];const links=controlConnectionIndex(document,[]);
   const layout={buttons:resource.ports.filter(port=>port.id.startsWith('button-')).map(port=>port.id),axes:[{portId:'axis-1',range:'bipolar',fallback:0},{portId:'axis-2',range:'bipolar',fallback:0}],hats:['hat-1']};
   mount(Controls,{target:host,context:new Map([[CONTROL_CONNECTION_CONTEXT,{lookup:(nodeId,portId)=>links.get(nodeId)?.get(portId)}]]),props:{nodeId:'debug',layout,active:true,change:changes=>window.__controlChanges.push(...changes)}});
  },runtime);
  const active=page.locator('#active-input-check'),activeBadge=active.locator('[data-control-connection="button-1"]');
  await activeBadge.click();await activeBadge.press('Space');await activeBadge.press('Enter');assert.deepEqual(await page.evaluate(()=>window.__controlChanges),[]);
  await page.keyboard.press('Escape');const actualButton=active.getByRole('button',{name:'Button 1',exact:true});await actualButton.click();assert.deepEqual(await page.evaluate(()=>window.__controlChanges),[{portId:'button-1',value:true},{portId:'button-1',value:false}]);
  assert.ok(!calls.some(command=>['profile_debug_controller_input','profile_apply','profile_editor_save','profile_save'].includes(command)),JSON.stringify(calls));
  assert.equal((await native({command:'profile_export',id:imported.id})).profiles.document.revision,imported.revision);
  assert.deepEqual(errors,[]);
 }catch(error){await page.screenshot({path:resolve(artifacts,'failure.png')});console.log('Browser errors:',errors);throw error;}finally{await browser.close();const current=(await native({command:'profile_get',id:imported.id})).profiles.document;await native({command:'profile_delete',id:imported.id,expectedRevision:current.revision});}
});

// Run against the standard browser dev cockpit and its real native gateway
// bridge. Use an isolated OSG_SQLITE_DATABASE when starting that dev server.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFile,mkdir} from 'node:fs/promises';
import {resolve} from 'node:path';
import {randomUUID} from 'node:crypto';
const require=createRequire(import.meta.url),module=process.env.OSG_PLAYWRIGHT_MODULE??'playwright';
const {chromium}=require(module),{expect}=require(module+'/test');
const origin=process.env.OSG_COCKPIT_UI_URL??'http://127.0.0.1:5173';
const artifacts=resolve('.research/profile-block-contract-live');
async function raw(request){return (await fetch(origin+'/api/gateway/',{method:'POST',headers:{Origin:origin,'Content-Type':'application/json','X-OSG-Client':'1'},body:JSON.stringify({...request,clientId:'block-contract-native'})})).json();}
async function native(request){const reply=await raw(request);assert.equal(reply.ok,true,reply.error);return reply.state;}

test('the DCS example uses standard controls and broken inventory references cannot be saved',{timeout:180_000},async()=>{
 await mkdir(artifacts,{recursive:true});
 const example=JSON.parse(await readFile(new URL('../../examples/dcs-bios/feature-lab.profile.json',import.meta.url),'utf8'));
 const name=`Block contract ${randomUUID()}`;
 example.desktopOutputs.push({id:'partial-mouse',name:'Mouse',required:false,scope:{kind:'selected-game'},actions:[{portId:'pointer-x',action:{kind:'pointer',axis:'x',speed:1400,curve:1}}],ports:[{id:'pointer-x',name:'Custom saved pointer label',direction:'input',contract:{delivery:'state',schema:{type:'number',min:-1,max:1,unit:null},freshnessMs:1000,fallback:0}}]});
 example.editor.positions.push({nodeId:'partial-mouse',x:2500,y:1900});
 const imported=(await native({command:'profile_import',document:example,name})).profiles.document;
 const browser=await chromium.launch({headless:true,...(process.env.OSG_BROWSER_CHANNEL?{channel:process.env.OSG_BROWSER_CHANNEL}:{})});
 const page=await browser.newPage({viewport:{width:1500,height:1050}}),errors=[];
 page.on('pageerror',error=>errors.push(error.message));
 try{
  const compiled=await(await fetch(origin+'/src/lib/ProfilesPanel.svelte')).text();
  const runtime=compiled.match(/from ["']([^"']*\/svelte\.js[^"']*)["']/)?.[1];assert.ok(runtime);
  const path='/__block_contract_native';
  await page.route(origin+path,route=>route.fulfill({contentType:'text/html',body:`<html><body><div class='cockpit'><main style='height:100dvh;padding:24px'><div id='test'></div></main></div><script type='module'>
   import {mount} from '${runtime}';import Profiles from '/src/lib/ProfilesPanel.svelte';
   import {ProfilesClient} from '/src/lib/profiles.ts';import {ProfileEditorStore} from '/src/lib/profile-editor.ts';import {ProfileInventoryClient} from '/src/lib/profile-inventory.ts';import {gatewayRequest} from '/src/lib/gateway.ts';import '/src/app.css';
   const resources=new ProfileInventoryClient(async request=>(await gatewayRequest(request)).profileResources);
   const store=new ProfileEditorStore(new ProfilesClient(async request=>(await gatewayRequest(request)).profiles),resources);
   window.__blockStore=store;mount(Profiles,{target:document.querySelector('#test'),props:{editorStore:store,resourceClient:resources}});
  </script></body></html>`}));
  await page.goto(origin+path);
  await page.getByRole('button',{name:`Edit ${name}`,exact:true}).click();
  await page.locator('[data-node-id=dcs-keyboard] .block-heading').dispatchEvent('click');
  const keyboard=page.getByRole('region',{name:'Keyboard editor',exact:true});
  await expect(keyboard.getByRole('button',{name:/^Configure /})).toHaveCount(105);
  await expect(keyboard.getByRole('button',{name:'Configure A',exact:true})).toBeVisible();
  await keyboard.getByRole('button',{name:'Configure F12',exact:true}).click();
  const down=keyboard.getByText('Down (ms)',{exact:true}).locator('input');await expect(down).toHaveValue('40');
  await page.screenshot({path:resolve(artifacts,'keyboard.png')});
  const untouched=(await native({command:'profile_export',id:imported.id})).profiles.document;
  assert.equal(untouched.desktopOutputs.find(item=>item.id==='dcs-keyboard').actions.length,1,'Opening the catalogue must not save defaults.');
  await down.fill('65');await down.press('Tab');
  await page.locator('[data-node-id=partial-mouse] .block-heading').dispatchEvent('click');
  const mouse=page.getByRole('region',{name:'Mouse editor',exact:true});
  await expect(mouse.getByRole('button',{name:/^Configure /})).toHaveCount(11);
  await mouse.getByRole('button',{name:'Configure Pointer Y',exact:true}).click();
  const speed=mouse.getByText('Speed (px/s)',{exact:true}).locator('input');await speed.fill('700');await speed.press('Tab');
  await page.screenshot({path:resolve(artifacts,'mouse.png')});
  const save=page.locator('.editor-save-actions').getByRole('button',{name:'Save',exact:true});
  await save.click();await expect(save).toBeDisabled();
  const saved=(await native({command:'profile_export',id:imported.id})).profiles.document;
  assert.equal(saved.desktopOutputs.find(item=>item.id==='dcs-keyboard').actions[0].action.downMs,65);
  const pointer=saved.desktopOutputs.find(item=>item.id==='partial-mouse');assert.equal(pointer.actions.length,2);assert.equal(pointer.actions.find(item=>item.portId==='pointer-x').action.speed,1400);assert.equal(pointer.actions.find(item=>item.portId==='pointer-y').action.speed,700);
  await page.evaluate(()=>{const editor=window.__blockStore.state.editor,document=structuredClone(editor.document),assignments=structuredClone(editor.assignments);document.name+=' checked';document.resources.push({id:'removed-controller',name:'Deleted controller',kind:'device',required:false,ports:[]});document.editor.positions.push({nodeId:'removed-controller',x:0,y:0});assignments.push({resourceId:'removed-controller',sourceId:'removed-native-controller',ports:[]});window.__blockStore.update(document,assignments);});
  await expect(save).toBeDisabled();
  const removedBlock=page.locator('[data-node-id=removed-controller]');
  await expect(removedBlock.getByRole('img',{name:'Source removed from inventory',exact:true})).toBeVisible();
  await page.locator('[data-node-id=removed-controller] .block-heading').dispatchEvent('click');
  const inspector=page.getByRole('region',{name:'Block settings',exact:true});await expect(inspector).toContainText('Remove this block before saving');
  await expect(inspector.getByRole('region',{name:'Live inputs',exact:true})).toBeVisible();
  await page.screenshot({path:resolve(artifacts,'broken.png')});
  const broken=await page.evaluate(()=>({document:window.__blockStore.state.editor.document,assignments:window.__blockStore.state.editor.assignments}));
  const rejected=await raw({command:'profile_editor_save',...broken,expectedRevision:saved.revision});assert.equal(rejected.ok,false);assert.match(rejected.error,/Remove broken components/);
  assert.equal((await native({command:'profile_export',id:imported.id})).profiles.document.revision,saved.revision);
  await inspector.getByRole('button',{name:'Remove',exact:true}).click();await expect(page.locator('[data-node-id=removed-controller]')).toHaveCount(0);await expect(save).toBeEnabled();
  await save.click();await expect(save).toBeDisabled();
  assert.deepEqual(errors,[]);
 }finally{
  await browser.close();const current=(await native({command:'profile_get',id:imported.id})).profiles.document;await native({command:'profile_delete',id:imported.id,expectedRevision:current.revision});
 }
});

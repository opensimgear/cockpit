// Exercise the mounted editor and real native operations with delayed delivery.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {mkdir} from 'node:fs/promises';
import {resolve} from 'node:path';
import {randomUUID} from 'node:crypto';
import {loadModules} from '../../src/lib/test-module-loader.mjs';
const {blankProfile}=(await loadModules(['./profile-editor'])).get('./profile-editor');
const require=createRequire(import.meta.url),module=process.env.OSG_PLAYWRIGHT_MODULE??'playwright';
const {chromium}=require(module),{expect}=require(module+'/test');
const origin=process.env.OSG_COCKPIT_UI_URL??'http://127.0.0.1:5173',artifacts=resolve('.research/profile-navigation-notice-live');
const deferred=()=>{let resolve;const promise=new Promise(done=>resolve=done);return{promise,resolve};};
async function native(request){const reply=await(await fetch(origin+'/api/gateway/',{method:'POST',headers:{Origin:origin,'Content-Type':'application/json','X-OSG-Client':'1'},body:JSON.stringify({...request,clientId:'navigation-notice-native'})})).json();assert.equal(reply.ok,true,reply.error);return reply.state;}

test('navigation wait notices clear after success or failure without bypassing in-flight or unsaved-change guards',{timeout:90_000},async()=>{
 await mkdir(artifacts,{recursive:true});
 const name=`Navigation notice ${randomUUID().slice(0,8)}`,document=blankProfile(randomUUID(),name);
 const imported=(await native({command:'profile_import',document,name})).profiles.document;
 const browser=await chromium.launch({headless:true,...(process.env.OSG_BROWSER_CHANNEL?{channel:process.env.OSG_BROWSER_CHANNEL}:{})});
 const page=await browser.newPage({viewport:{width:1500,height:1050}}),errors=[];let held=null;
 page.on('pageerror',error=>errors.push(error.message));
 try{
  const compiled=await(await fetch(origin+'/src/lib/ProfilesPanel.svelte')).text(),runtime=compiled.match(/from ["']([^"']*\/svelte\.js[^"']*)["']/)?.[1];assert.ok(runtime);
  const path='/__navigation_notice_native';
  await page.route(origin+path,route=>route.fulfill({contentType:'text/html',body:`<html><body><div class='cockpit'><main style='height:100dvh;padding:24px'><button id='leave-profile'>Leave profile</button><div id='test'></div></main></div><script type='module'>
   import {mount} from '${runtime}';import Profiles from '/src/lib/ProfilesPanel.svelte';
   import {ProfilesClient} from '/src/lib/profiles.ts';import {ProfileEditorStore} from '/src/lib/profile-editor.ts';import {ProfileInventoryClient} from '/src/lib/profile-inventory.ts';import {gatewayRequest} from '/src/lib/gateway.ts';import '/src/app.css';
   const resources=new ProfileInventoryClient(async request=>(await gatewayRequest(request)).profileResources);
   const store=new ProfileEditorStore(new ProfilesClient(async request=>(await gatewayRequest(request)).profiles),resources);
   window.__noticeStore=store;window.__visits=0;window.__cancelled=0;
   const panel=mount(Profiles,{target:document.querySelector('#test'),props:{editorStore:store,resourceClient:resources}});
   window.__leaveProfile=()=>panel.requestNavigation(()=>window.__visits++,()=>window.__cancelled++);
   document.querySelector('#leave-profile').onclick=window.__leaveProfile;
  </script></body></html>`}));
  await page.route(origin+'/api/gateway/',async route=>{
   const request=route.request().postDataJSON(),pending=held;
   if(!pending||request.command!==pending.command)return route.continue();
   pending.started.resolve();await pending.release.promise;
   if(pending.fail)request.expectedRevision+=1000; // Real native revision-conflict failure; retain the submitted draft.
   await route.continue({postData:JSON.stringify(request)});
  });
  await page.goto(origin+path);await page.getByRole('button',{name:`Edit ${name}`,exact:true}).click();
  const wait=page.getByText('Wait for the current profile operation to finish before leaving.',{exact:true});
  const libraryWait=page.getByText('Wait for the current library operation before leaving.',{exact:true});
  const save=()=>page.locator('.editor-save-actions').getByRole('button',{name:'Save',exact:true});
  const exportSaved=()=>native({command:'profile_export',id:imported.id}).then(reply=>reply.profiles.document);
  let saved=await exportSaved();
  for(const fail of [false,true]){
   const title=`${name} ${fail?'retry':'saved'}`;
   await page.getByRole('button',{name:'Edit profile name',exact:true}).click();await page.locator('.profile-name-input').fill(title);await page.locator('.profile-name-input').press('Enter');
   held={command:'profile_editor_save',fail,started:deferred(),release:deferred()};await save().click();await held.started.promise;
   await page.getByRole('button',{name:'Leave profile',exact:true}).click();await expect(wait).toBeVisible();
   assert.equal(await page.evaluate(()=>window.__noticeStore.state.busy),true);assert.equal(await page.evaluate(()=>window.__visits),fail?1:0);
   await expect(page.locator('.editor-save-actions').getByRole('button',{name:'Saving…',exact:true})).toBeDisabled();
   held.release.resolve();await expect(save()).toBeVisible();await expect(wait).toHaveCount(0);held=null;
   assert.equal(await page.evaluate(()=>window.__noticeStore.state.busy),false);
   if(fail){
    const error=await page.evaluate(()=>window.__noticeStore.state.error);assert.match(error,/revision|changed/i);await expect(page.locator('.workspace-error[role=alert]')).toContainText(error);
    assert.equal((await exportSaved()).revision,saved.revision);await expect(save()).toBeEnabled();
    await page.getByRole('button',{name:'Leave profile',exact:true}).click();const confirm=page.getByRole('alertdialog');await expect(confirm).toContainText('Keep your unsaved changes?');await confirm.getByRole('button',{name:'Keep editing',exact:true}).click();
    assert.equal(await page.evaluate(()=>window.__visits),1);
    await expect(page.getByRole('heading',{name:title,exact:true})).toBeVisible();
   }else{
    saved=await exportSaved();assert.equal(saved.name,title);assert.equal(saved.revision,imported.revision+1);
    await page.getByRole('button',{name:'Leave profile',exact:true}).click();assert.equal(await page.evaluate(()=>window.__visits),1);await expect(page.getByRole('heading',{name:'Profiles',exact:true})).toBeVisible();
    await page.getByRole('button',{name:`Edit ${title}`,exact:true}).click();
   }
  }
  // The library uses its own busy flag, and its wait notice has the same lifecycle.
  held={command:'profile_export',fail:false,started:deferred(),release:deferred()};await page.getByRole('button',{name:'Export saved profile',exact:true}).click();await held.started.promise;
  await page.evaluate(()=>window.__leaveProfile());await expect(libraryWait).toHaveCount(1);held.release.resolve();
  const exportDialog=page.getByRole('alertdialog').filter({hasText:'Export saved profile'});await expect(exportDialog.getByLabel('Exported profile JSON')).toBeVisible();await expect(libraryWait).toHaveCount(0);held=null;
  await exportDialog.getByRole('button',{name:'Close',exact:true}).click();await expect(save()).toBeEnabled();
  await page.screenshot({path:resolve(artifacts,'ready-after-failed-save.png')});assert.deepEqual(errors,[]);
 }catch(error){await page.screenshot({path:resolve(artifacts,'failure.png')});throw error;}
 finally{held?.release.resolve();await browser.close();const current=(await native({command:'profile_get',id:imported.id})).profiles.document;await native({command:'profile_delete',id:imported.id,expectedRevision:current.revision});}
});

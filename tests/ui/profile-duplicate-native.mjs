// Exercise the running dev frontend and native gateway in an isolated browser.
// Forward IPC through the existing native window without navigating its draft.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {mkdir} from 'node:fs/promises';
import {resolve} from 'node:path';
const require=createRequire(import.meta.url),module=process.env.OSG_PLAYWRIGHT_MODULE??'playwright';
const {chromium}=require(module),{expect}=require(module+'/test');

test('Add and Duplicate select the editable name and copies use available numbered names',{timeout:120000},async()=>{
  const host=await chromium.connectOverCDP(process.env.OSG_NATIVE_CDP_URL??'http://127.0.0.1:9222');
  const nativePage=host.contexts().flatMap(context=>context.pages()).find(page=>/127\.0\.0\.1:1420|localhost:1420|tauri\.localhost/.test(page.url()));
  assert.ok(nativePage,'Start the native dev cockpit before running this test.');
  const originalUrl=nativePage.url(),prefix=`Duplicate UI ${Date.now()}`,names=new Set([prefix]);
  const native=request=>nativePage.evaluate(request=>window.__TAURI_INTERNALS__.invoke('gateway_request',{request:{...request,clientId:'profile-duplicate-native'}}),request);
  const browser=await chromium.launch({headless:true,...(process.env.OSG_BROWSER_CHANNEL?{channel:process.env.OSG_BROWSER_CHANNEL}:{})});
  const page=await browser.newPage({viewport:{width:1440,height:1050}}),errors=[];
  page.on('pageerror',error=>errors.push(error.message));
  await page.route('**/api/gateway/**',async route=>{
    const result=await native(route.request().postDataJSON());
    await route.fulfill({status:200,contentType:'application/json',body:JSON.stringify(result)});
  });
  const nameInput=page.getByRole('textbox',{name:'Profile name',exact:true});
  async function selectedName(name){
    await expect(nameInput).toHaveValue(name);await expect(nameInput).toBeFocused();
    assert.deepEqual(await nameInput.evaluate(input=>[input.selectionStart,input.selectionEnd]),[0,name.length]);
    await expect(page.getByText('Start from',{exact:true})).toHaveCount(0);
    await expect(page.getByRole('combobox',{name:'Copy source profile',exact:true})).toHaveCount(0);
  }
  async function save(){
    await page.getByRole('button',{name:'Save',exact:true}).click();
    await expect(page.getByRole('button',{name:'Export saved profile',exact:true})).toBeVisible();
    await expect(page.getByRole('button',{name:'Save',exact:true})).toBeDisabled();
  }
  async function list(){await page.getByRole('button',{name:'Back to Profiles',exact:false}).click();}
  try{
    await page.goto(process.env.OSG_PROFILES_UI_URL??'http://127.0.0.1:1420');
    await page.getByRole('navigation',{name:'Main navigation'}).getByRole('button',{name:'Profiles',exact:true}).click();
    await expect(page.getByRole('button',{name:'Edit Default',exact:true})).toBeVisible();
    await page.getByRole('button',{name:'Add',exact:true}).click();await selectedName('New profile');
    await nameInput.fill(prefix);await nameInput.press('Enter');await save();await list();
    for(const suffix of [' copy',' copy 1',' copy 2',' copy 3']){
      await page.getByRole('button',{name:`Edit ${prefix}`,exact:true}).click();
      const duplicate=page.getByRole('button',{name:'Duplicate',exact:true});await expect(duplicate.locator('svg')).toHaveCount(1);await duplicate.click();
      const name=prefix+suffix;names.add(name);await selectedName(name);await nameInput.press('Enter');await save();await list();
    }
    // Dirty edits stay guarded; canceling Duplicate retains the edited source.
    await page.getByRole('button',{name:`Edit ${prefix}`,exact:true}).click();
    await page.getByRole('button',{name:'Edit profile name',exact:true}).click();await nameInput.fill(prefix+' edited');await nameInput.press('Enter');
    await page.getByRole('button',{name:'Duplicate',exact:true}).click();
    await page.getByRole('alertdialog').getByRole('button',{name:'Keep editing',exact:true}).click();
    await expect(page.getByRole('heading',{name:prefix+' edited',exact:true})).toBeVisible();
    await page.getByRole('button',{name:'Duplicate',exact:true}).click();
    await page.getByRole('alertdialog').getByRole('button',{name:'Discard and continue',exact:true}).click();
    await selectedName(prefix+' copy 4');
    const artifacts=resolve('.research/profile-duplicate-native');await mkdir(artifacts,{recursive:true});
    await page.screenshot({path:resolve(artifacts,'duplicate-name-selected.png'),fullPage:true});
    assert.deepEqual(errors,[]);assert.equal(nativePage.url(),originalUrl);
  }finally{
    await browser.close();
    try{
      const result=await native({command:'profile_list'});assert.equal(result.ok,true,result.error);
      for(const profile of result.state.profiles.profiles.filter(profile=>names.has(profile.name))){
        const deleted=await native({command:'profile_delete',id:profile.id,expectedRevision:profile.revision});assert.equal(deleted.ok,true,deleted.error);
      }
    }finally{await host.close();}
  }
});

// Import the complete portable rig through the native Profiles UI, make one
// semantic transform edit, save, reopen, and compare the persisted graph.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {nativePage,until} from '../../scripts/reactive/cdp.mjs';

const fixture=JSON.parse(await readFile(new URL('../../tests/fixtures/profiles/complete-rig.json',import.meta.url),'utf8'));
const page=await nativePage();
const evaluate=expression=>page.evaluate(expression);
const request=value=>evaluate(`import('/src/lib/gateway.ts').then(({gatewayRequest})=>gatewayRequest(${JSON.stringify(value)}))`);
const click=async expression=>{
 await until(()=>evaluate(`(()=>{const e=${expression};if(!e||e.disabled)return false;e.dispatchEvent(new MouseEvent('click',{bubbles:true}));return true;})()`));
};
const saved=id=>request({command:'profile_get',id}).then(result=>result.profiles.document);
const profileName=`Complete rig native ${Date.now()}`;
let profileId,profileRevision;
const routeLabels=[
 'Inspect signals from Third party A to Combined third party controller',
 'Inspect signals from Third party B to Combined third party controller',
 'Inspect signals from Companion panel to Combined third party controller',
 'Inspect signals from OSG CAN device A to Combined OSG controller',
 'Inspect signals from OSG CAN device B to Combined OSG controller',
 'Inspect signals from OSG direct USB device to Combined OSG controller',
 'Inspect signals from Separate OSG command module to DCS game data and commands',
 'Inspect signals from DCS game data and commands to OSG CAN device A',
 'Inspect signals from DCS game data and commands to Companion panel',
];
const visibleRoutes=()=>evaluate(`([...document.querySelectorAll('.signal-edge-hit')].map(edge=>edge.getAttribute('aria-label')).filter(label=>label?.startsWith('Inspect signals from '))).sort()`);
const assertVisibleRoutes=async()=>{
 const labels=await until(visibleRoutes,value=>routeLabels.every(label=>value.includes(label)));
 assert.deepEqual(labels,routeLabels.slice().sort(),'Native overview must expose all nine expected source-to-destination pairs.');
};
const returnToList=async(onlyOwned=false)=>{
 const title=await evaluate(`document.querySelector('.profile-title-button')?.textContent.trim()??null`);
 if(onlyOwned&&title!==profileName)return false;
 if(title){
  await click(`[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='Back to Profiles')`);
  const discard=await evaluate(`(()=>{const dialog=document.querySelector('dialog[role="alertdialog"]');return dialog?.querySelector('h2')?.textContent.trim()==='Keep your unsaved changes?'&&[...dialog.querySelectorAll('button')].some(button=>button.textContent.trim()==='Discard and continue');})()`);
  if(discard){
   assert.equal(title,profileName,'Refusing to discard changes outside the test-created profile.');
   await click(`[...document.querySelectorAll('dialog[role="alertdialog"] button')].find(e=>e.textContent.trim()==='Discard and continue')`);
  }
  await until(()=>evaluate(`document.querySelector('[aria-label="Breadcrumb"] [aria-current="page"]')?.textContent.trim()==='Profiles'`));
  return true;
 }
 return await evaluate(`document.querySelector('[aria-label="Breadcrumb"] [aria-current="page"]')?.textContent.trim()==='Profiles'`);
};
const layoutShape=document=>{
 const positions=document.editor.positions;
 assert.equal(positions.length,fixture.editor.positions.length,'Auto-layout must retain a position for each block.');
 assert.equal(new Set(positions.map(item=>item.nodeId)).size,positions.length,'Every graph block must have one unique saved position.');
 assert.deepEqual(positions.map(item=>item.nodeId).sort(),fixture.editor.positions.map(item=>item.nodeId).sort(),'Auto-layout must retain all original block identities.');
 for(const item of positions)assert.ok(Number.isFinite(item.x)&&Number.isFinite(item.y),`Block ${item.nodeId} must have finite coordinates.`);
 assert.notDeepEqual(positions,fixture.editor.positions,'Auto-layout should replace the densely packed fixture positions.');
 return positions;
};

try{
 const initial=await evaluate(`({dirty:document.body.textContent.includes('Unsaved changes.'),editor:!!document.querySelector('.profile-title-button'),page:document.querySelector('[aria-label="Breadcrumb"] [aria-current="page"]')?.textContent.trim()})`);
 assert.equal(initial.dirty,false,'Refusing to navigate away from an unrelated unsaved profile draft.');

 // Use the ordinary Profiles navigation and portable-profile import dialog.
 if(initial.editor)await returnToList();
 else if(initial.page!=='Profiles'){
  await click(`document.querySelector('nav button[title=Profiles]')`);
  await until(()=>evaluate(`document.querySelector('[aria-label="Breadcrumb"] [aria-current="page"]')?.textContent.trim()==='Profiles'`));
 }
 await click(`[...document.querySelectorAll('.page-actions button')].find(e=>e.textContent.trim()==='Import')`);
 await until(()=>evaluate(`!!document.querySelector('dialog[role="alertdialog"] textarea')`));
 await evaluate(`(()=>{const dialog=document.querySelector('dialog[role="alertdialog"]');const name=dialog.querySelector('input:not([type=file])'),json=dialog.querySelector('textarea');if(!name||!json)throw Error('Profile import controls are unavailable');name.value=${JSON.stringify(profileName)};name.dispatchEvent(new Event('input',{bubbles:true}));json.value=${JSON.stringify(JSON.stringify(fixture))};json.dispatchEvent(new Event('input',{bubbles:true}));})()`);
 await click(`[...document.querySelectorAll('dialog[role="alertdialog"] button')].find(e=>e.textContent.trim()==='Import as new profile')`);
 await until(()=>evaluate(`document.querySelector('.profile-title-button')?.textContent.trim()===${JSON.stringify(profileName)}`));
 const imported=(await request({command:'profile_list'})).profiles.profiles.find(profile=>profile.name===profileName);
 assert.ok(imported,'UI import should create a saved profile in the native library.');
 profileId=imported.id;profileRevision=(await saved(profileId)).revision;

 // At this tight spacing, some paths need the accessible route buttons.
 const compactRoutes=await until(()=>evaluate(`[...document.querySelectorAll('.signal-edge-hit,[data-missing-overview-route]')].map(e=>e.getAttribute('aria-label')).filter(s=>s?.startsWith('Inspect signals from ')).sort()`),labels=>labels.length===routeLabels.length);
 assert.deepEqual(compactRoutes,routeLabels.slice().sort());
 await click(`document.querySelector('button[data-missing-overview-route][aria-label="Inspect signals from DCS game data and commands to Companion panel"]')`);
 await until(()=>evaluate(`!!document.querySelector('button[data-transform-id="altitude-format"]')`));
 assert.equal(await evaluate(`document.body.textContent.includes('Unsaved changes.')`),false);

 // The fixture is intentionally densely packed. Run the production canvas
 // Auto-layout, then open the DCS-to-companion route in the signal overview.
 await click(`document.querySelector('button[aria-label="Auto-layout"]')`);
 await assertVisibleRoutes();
 await until(()=>evaluate(`!!document.querySelector('.signal-edge-hit[aria-label="Inspect signals from DCS game data and commands to Companion panel"]')`));
 await click(`document.querySelector('.signal-edge-hit[aria-label="Inspect signals from DCS game data and commands to Companion panel"]')`);
 await click(`document.querySelector('button[data-transform-id="altitude-format"]')`);
 const format=await until(()=>evaluate(`(()=>{const root=document.querySelector('[data-transform-settings="altitude-format"]');if(!root)return null;return [...root.querySelectorAll('label')].map(label=>({label:label.textContent.trim(),input:label.querySelector('input')?.value??null}));})()`),value=>value?.some(field=>field.label.startsWith('Decimals')));
 const decimals=format.find(field=>field.label.startsWith('Decimals'));
 assert.equal(decimals.input,'1');
 await evaluate(`(()=>{const root=document.querySelector('[data-transform-settings="altitude-format"]'),input=[...root.querySelectorAll('label')].find(label=>label.textContent.trim().startsWith('Decimals'))?.querySelector('input');if(!input)throw Error('Formatter decimals control is unavailable');input.value='2';input.dispatchEvent(new Event('input',{bubbles:true}));})()`);
 await until(()=>evaluate(`document.body.textContent.includes('Unsaved changes.')`));
 await click(`[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='Save')`);
 await until(()=>evaluate(`!document.body.textContent.includes('Unsaved changes.')`));
 const persisted=await saved(profileId);
 const expected=JSON.parse(JSON.stringify(fixture));expected.id=profileId;expected.name=profileName;expected.revision=profileRevision+1;
 expected.processingNodes.find(node=>node.id==='altitude-format').operation.decimals=2;
 expected.editor.positions=layoutShape(persisted);
 const byId=(a,b)=>a.id.localeCompare(b.id);
 const normalize=d=>({...d,processingNodes:[...d.processingNodes].sort(byId)});
 profileRevision=expected.revision;
 assert.deepEqual(normalize(persisted),normalize(expected),'Native save must preserve the complete portable graph except the edited formatter precision and generated profile metadata.');
 assert.deepEqual(persisted.bindings,fixture.bindings,'All exact binding IDs and endpoints must survive native save.');

 // Leave the clean editor and reopen the saved profile through the list.
 await returnToList();
 await click(`[...document.querySelectorAll('button.profile-row')].find(e=>e.title===${JSON.stringify(profileName)})`);
 await until(()=>evaluate(`document.querySelector('.profile-title-button')?.textContent.trim()===${JSON.stringify(profileName)}`));
 assert.deepEqual(await saved(profileId),persisted,'Reopened profile must retain all routes and transform payloads.');
 layoutShape(await saved(profileId));
 await assertVisibleRoutes();
 await click(`document.querySelector('.signal-edge-hit[aria-label="Inspect signals from DCS game data and commands to Companion panel"]')`);
 await click(`document.querySelector('button[data-transform-id="altitude-format"]')`);
 const reopenedFormat=await until(()=>evaluate(`(()=>{const root=document.querySelector('[data-transform-settings="altitude-format"]');return root?[...root.querySelectorAll('label')].map(label=>({label:label.textContent.trim(),input:label.querySelector('input')?.value??null})):null;})()`),fields=>fields?.some(field=>field.label.startsWith('Decimals')));
 assert.equal(reopenedFormat.find(field=>field.label.startsWith('Decimals')).input,'2','Reopened formatter UI must show the saved precision.');
 console.log(JSON.stringify({profileId,revision:profileRevision,routes:persisted.bindings.length,processingNodes:persisted.processingNodes.length,virtualOutputs:persisted.virtualOutputs.length,formatterDecimals:2,reopened:true}));
}finally{
 if(profileId){
  await returnToList(true).catch(()=>{});
  const current=(await request({command:'profile_list'})).profiles.profiles.find(profile=>profile.id===profileId);
  assert.ok(current,`Created profile ${profileId} should still exist for cleanup.`);
  const result=await request({command:'profile_delete',id:profileId,expectedRevision:current.revision});
  assert.equal(result.profiles?.deletedId??result.deletedId,profileId,'Cleanup must confirm deletion of the exact test profile.');
 }
 await page.close();
}

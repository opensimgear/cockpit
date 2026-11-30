import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {mkdir,writeFile} from 'node:fs/promises';
import {resolve} from 'node:path';
import {loadModules} from '../../src/lib/test-module-loader.mjs';

const require=createRequire(import.meta.url),module=process.env.OSG_PLAYWRIGHT_MODULE??'playwright';
const {chromium}=require(module),{expect}=require(module+'/test');
const origin=process.env.OSG_COCKPIT_UI_URL??'http://127.0.0.1:1420';
const artifacts=resolve('.research/key-transforms-native');

test('keyboard behavior belongs to independent editable transforms in the running cockpit overview',{timeout:120_000},async()=>{
 const modules=await loadModules(['./profile-editor','./profile-desktop-blocks','./profile-graph']);
 const {blankProfile}=modules.get('./profile-editor'),{desktopBlock}=modules.get('./profile-desktop-blocks');
 const {graphConnect}=modules.get('./profile-graph');
 let graph={document:blankProfile('abce0123-4567-489a-9bcd-ef0123456789','Keyboard transform check'),assignments:[]};
 const contract={delivery:'state',schema:{type:'boolean'},freshnessMs:1000,fallback:false};
 graph.document.resources=[{id:'controller',name:'Controller',kind:'device',required:false,ports:[
  {id:'first',name:'Button 1',direction:'output',contract},
  {id:'second',name:'Button 2',direction:'output',contract},
 ]}];
 graph.document.desktopOutputs=[desktopBlock('keyboard','keyboard')];
 graph.document.editor.positions=[{nodeId:'controller',x:40,y:70},{nodeId:'keyboard',x:740,y:70}];
 graph=graphConnect(graph,{nodeId:'controller',portId:'first'},{nodeId:'keyboard',portId:'key-4'});
 graph=graphConnect(graph,{nodeId:'controller',portId:'second'},{nodeId:'keyboard',portId:'key-5'});
 await mkdir(artifacts,{recursive:true});
 const harness=`<script>
 import Routing from '../../src/lib/ProfileRoutingEditor.svelte';
 let graph=$state(${JSON.stringify(graph)});
 const inventoryClient={inspect:async()=>{throw Error('This check must not inspect or change native resources.')}};
 function change(next){graph=next;window.__keyTransformDocument=JSON.parse(JSON.stringify(next.document));}
 window.__keyTransformDocument=JSON.parse(JSON.stringify(graph.document));
 </script>
 <Routing document={graph.document} assignments={graph.assignments} inventory={[]} {inventoryClient} {change}/>`;
 await writeFile(resolve(artifacts,'Harness.svelte'),harness);
 const compiled=await(await fetch(origin+'/src/lib/ProfilesPanel.svelte')).text();
 const runtime=compiled.match(/from ["']([^"']*\/svelte\.js[^"']*)["']/)?.[1];
 assert.ok(runtime,'The running development cockpit must supply its Svelte runtime.');
 const browser=await chromium.launch({headless:true,...(process.env.OSG_BROWSER_CHANNEL?{channel:process.env.OSG_BROWSER_CHANNEL}:{})});
 const page=await browser.newPage({viewport:{width:1520,height:1050},reducedMotion:'reduce'});
 const errors=[];page.on('pageerror',error=>errors.push(error.message));
 const path='/__key_transform_check';
 await page.route(origin+path,route=>route.fulfill({contentType:'text/html',body:`<html><body><div class="cockpit"><main style="height:100dvh;padding:24px"><div id="test"></div></main></div><script type="module">import {mount} from '${runtime}';import Harness from '/.research/key-transforms-native/Harness.svelte';import '/src/app.css';mount(Harness,{target:document.querySelector('#test')});</script></body></html>`}));
 const document=()=>page.evaluate(()=>window.__keyTransformDocument);
 try{
  await page.goto(origin+path);
  await expect(page.locator('.resource-block.desktop')).toHaveCount(1);
  await page.locator('.resource-block.desktop .block-heading').click();
  const keyboard=page.getByRole('region',{name:'Keyboard editor',exact:true});
  await keyboard.getByRole('button',{name:'Configure A',exact:true}).click();
  await expect(keyboard.getByLabel('Behavior',{exact:true})).toHaveCount(0);
  const edge=page.locator('.signal-edge-hit').first();await edge.focus();await edge.press('Enter');
  await expect(page.locator('.signal-lane')).toHaveCount(2);
  await expect(page.locator('.signal-lane').first().locator('[data-endpoint-side="to"] input')).toHaveValue('A');
  await expect(page.locator('.signal-lane').nth(1).locator('[data-endpoint-side="to"] input')).toHaveValue('B');
  const first=page.locator('.signal-lane').first();
  await first.locator('.insert-transform').click();
  const settings=page.getByRole('region',{name:'Transformation settings',exact:true});
  await expect(settings).toHaveCount(1);
  await settings.getByLabel('Transformation type',{exact:true}).selectOption('tap');
  await settings.getByLabel('Trigger',{exact:true}).selectOption('release');
  await expect.poll(async()=>((await document()).processingNodes.find(node=>node.operation.rule?.kind==='tap')?.operation.rule.edge)).toBe('release');
  await expect(page.locator('.route-error-icon')).toHaveCount(0);
  await page.screenshot({path:resolve(artifacts,'tap-release.png')});
  const second=page.locator('.signal-lane').nth(1);
  await second.locator('.insert-transform').click();
  await expect(settings).toHaveCount(1);
  await settings.getByLabel('Transformation type',{exact:true}).selectOption('repeat');
  await settings.getByLabel('Frequency (Hz)',{exact:true}).fill('7.5');
  await expect.poll(async()=>((await document()).processingNodes.find(node=>node.operation.rule?.kind==='repeat')?.operation.rule.frequencyHz)).toBe(7.5);
  await first.locator('.transform-chip').click();
  await expect(settings).toHaveCount(1);
  await settings.getByLabel('Transformation type',{exact:true}).selectOption('repeat');
  await settings.getByLabel('Frequency (Hz)',{exact:true}).fill('20');
  await expect.poll(async()=>((await document()).processingNodes.filter(node=>node.operation.rule?.kind==='repeat').map(node=>node.operation.rule.frequencyHz).sort((a,b)=>a-b))).toEqual([7.5,20]);
  await expect(page.locator('.route-error-icon')).toHaveCount(0);
  await page.screenshot({path:resolve(artifacts,'independent-repeat.png')});
  await expect(settings.getByLabel('Transformation type',{exact:true}).locator('option[value="hold"]')).toHaveCount(0);
  await first.locator('.transform-chip').click({button:'middle'});
  await expect(first.locator('.transform-chip')).toHaveCount(0);
  await expect.poll(async()=>(await document()).bindings.length).toBe(3);
  await expect(page.locator('.route-error-icon')).toHaveCount(0);
  const result=await document();
  assert.equal(result.bindings.length,3);
  assert.deepEqual(result.desktopOutputs,JSON.parse(JSON.stringify(graph.document.desktopOutputs)));
  assert.deepEqual(errors,[]);
 }finally{await browser.close();}
});

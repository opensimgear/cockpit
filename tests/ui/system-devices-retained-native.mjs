// Run on a disposable Cockpit database with one free compatible vJoy slot.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {fileURLToPath} from 'node:url';
import {mkdir,writeFile} from 'node:fs/promises';
import {resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import test from 'node:test';
import {browserPage,nativePage,until} from '../../scripts/reactive/cdp.mjs';

const browserUrl=process.env.OSG_DEVICES_RETAINED_BROWSER_URL;
const enabled=!!browserUrl||process.env.OSG_DEVICES_RETAINED_NATIVE==='1';
const transport=browserUrl?'browser-dev':'native';
const artifacts=resolve(process.env.OSG_DEVICES_RETAINED_ARTIFACTS??'.tmp/devices-retained-'+transport);
const feederPath=fileURLToPath(new URL('./external-vjoy-owner.ps1',import.meta.url));
const clientId='devices-retained-proof';

test(`${transport} Devices uses exact retained topology and reuses unchanged capability pages`,{
  skip:!enabled||process.platform!=='win32',timeout:120_000,
},async()=>{
  await mkdir(artifacts,{recursive:true});
  const page=browserUrl?await browserPage(browserUrl):await nativePage();
  const calls=[],errors=[],frames=[];
  let feeder,probeInstalled=false;
  const request=async value=>{
    const payload={...value,clientId};
    if(browserUrl)return page.evaluate(`(async()=>{
      const response=await fetch('/api/gateway/',{method:'POST',headers:{'Content-Type':'application/json','X-OSG-Client':'1'},body:${JSON.stringify(JSON.stringify(payload))}});
      const reply=await response.json();if(!response.ok||!reply.ok)throw Error(reply.error);return reply.state;
    })()`);
    const reply=await page.evaluate(`window.__TAURI_INTERNALS__.invoke('gateway_request',{request:${JSON.stringify(payload)}})`);
    assert.equal(reply.ok,true,`${value.command}: ${reply.error}`);return reply.state;
  };
  const stopTrace=page.listen(({method,params})=>{
    if(method==='Runtime.exceptionThrown')errors.push(params.exceptionDetails);
    if(method!=='Network.requestWillBeSent'||!params.request.postData)return;
    if(!['/gateway_request','/api/gateway/'].includes(new URL(params.request.url).pathname))return;
    const body=JSON.parse(params.request.postData),value=body.request??body;
    if(value.clientId!==clientId)calls.push(value);
  });
  const count=command=>calls.filter(value=>value.command===command).length;
  const documentReady=async()=>{
    try{return await page.evaluate(`!!document.querySelector('nav[aria-label="Main navigation"]')`);}
    catch(error){
      if(/Execution context was destroyed|Cannot find context/.test(String(error)))return false;
      throw error;
    }
  };
  const navigate=label=>until(()=>page.evaluate(`(()=>{
    const button=[...document.querySelectorAll('nav[aria-label="Main navigation"] button')]
      .find(node=>(node.title||node.textContent.trim())===${JSON.stringify(label)});
    if(!button)return false;button.click();return true;
  })()`));
  const click=name=>until(()=>page.evaluate(`(()=>{
    const root=document.querySelector('[aria-label="System devices"]');
    const button=[...(root?.querySelectorAll('button')??[])].find(node=>
      (node.getAttribute('aria-label')||node.title||node.textContent.trim())===${JSON.stringify(name)});
    if(!button||button.disabled)return false;button.click();return true;
  })()`));
  const memory=()=>page.evaluate(`import('/src/lib/persistence/inventory-storage.ts').then(async({inventoryStorage})=>{
    await inventoryStorage.refresh();
    const value=inventoryStorage.getItem('osg-system-inventory-v1');return value?JSON.parse(value):null;
  })`);
  const visible=async()=>{
    const stored=await memory();if(!stored)return null;
    return page.evaluate(`import('/src/lib/system-inventory.ts').then(({isVisibleSystemComponent})=>
      ${JSON.stringify(stored.components)}.filter(isVisibleSystemComponent))`);
  };
  const sidebar=()=>page.evaluate(`document.querySelector('nav[aria-label="Main navigation"] button[title="Devices"] .nav-count')?.textContent.trim()`);
  const listIds=()=>page.evaluate(`[...document.querySelectorAll('[aria-label="System devices"] .system-list [data-component-id]')].map(node=>node.dataset.componentId).sort()`);
  const selectComponent=id=>until(()=>page.evaluate(`(()=>{
    const row=[...document.querySelectorAll('[aria-label="System devices"] .system-list [data-component-id]')]
      .find(node=>node.dataset.componentId===${JSON.stringify(id)});
    if(!row)return false;row.click();return true;
  })()`));
  const liveStatus=()=>page.evaluate(`(()=>{
    const panel=document.querySelector('[aria-label="Device status"]');
    const owner=[...(panel?.querySelectorAll('dt')??[])].find(node=>node.textContent.trim()==='Owner');
    return panel&&{status:panel.querySelector('.status-summary')?.textContent.trim(),owner:owner?.nextElementSibling?.textContent.trim()};
  })()`);
  const latest=()=>page.evaluate('window.__devicesRetainedProbe?.frames.at(-1)');
  const rootId=(frame,kind)=>frame?.devices?.[kind]?.$gamePage?.id;
  const noPassive=()=>assert.equal(count('system_inventory'),0,'Retained Devices must not issue legacy passive inventory reads');
  const uniquePages=()=>{
    const pages=calls.filter(value=>value.command==='system_inventory_read_model_page');
    const keys=pages.map(value=>JSON.stringify([value.id,value.offset]));
    assert.equal(new Set(keys).size,keys.length,'Unchanged immutable cache pages must not be fetched again');
    return pages.length;
  };
  const resolveRoots=()=>page.evaluate(`(async()=>{
    const {GamePages}=await import('/src/lib/game-read-models/pages.ts');
    const request=async(id,offset)=>{
      const value={command:'system_inventory_read_model_page',id,offset,clientId:${JSON.stringify(clientId)}};
      const reply=window.__TAURI_INTERNALS__
        ?await window.__TAURI_INTERNALS__.invoke('gateway_request',{request:value})
        :await(await fetch('/api/gateway/',{method:'POST',headers:{'Content-Type':'application/json','X-OSG-Client':'1'},body:JSON.stringify(value)})).json();
      if(!reply.ok)throw Error(reply.error);return reply.state.systemInventoryReadModelPage;
    };
    const pages=new GamePages(request);
    const devices=window.__devicesRetainedProbe.frames.at(-1).devices;
    return {virtual:await pages.resolve(devices.virtual,new AbortController().signal),
      topology:await pages.resolve(devices.topology,new AbortController().signal)};
  })()`);
  async function startFeeder(slot){
    feeder=spawn('powershell.exe',['-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',feederPath,'-Slot',String(slot)],
      {windowsHide:true,stdio:['pipe','pipe','pipe']});
    const lines=createInterface({input:feeder.stdout});let stderr='';feeder.stderr.setEncoding('utf8').on('data',value=>stderr+=value);
    return new Promise((resolve,reject)=>{
      const timer=setTimeout(()=>reject(Error('External owner failed to acquire the free vJoy slot')),12_000);
      feeder.once('error',error=>{clearTimeout(timer);reject(error);});
      feeder.once('exit',code=>{if(code!==0){clearTimeout(timer);reject(Error(`External owner exited ${code}: ${stderr}`));}});
      lines.once('line',line=>{clearTimeout(timer);try{resolve(JSON.parse(line));}catch(error){reject(error);}});
    });
  }
  async function release(){
    if(!feeder||feeder.exitCode!==null)return;
    const stopped=once(feeder,'exit');feeder.stdin.end('release\n');assert.equal((await stopped)[0],0);
  }
  try{
    await page.call('Network.enable',{maxPostDataSize:65536});await page.call('Runtime.enable');
    await until(documentReady,Boolean,60_000);
    // Capture the initial sidebar source loads, before Devices becomes visible.
    await page.call('Page.reload');
    await until(documentReady);
    await navigate('Overview');
    await page.evaluate(`(async()=>{
      const {SharedObservations}=await import('/src/lib/streams/shared.ts');
      const observations=new SharedObservations(),frames=[];
      window.__devicesRetainedProbe={observations,frames};
      observations.subscribe('system.inventory',state=>{if(state.status==='ready')frames.push(state.frame.payload);});
    })()`);probeInstalled=true;
    const initial=await until(latest,frame=>frame?.devices?.ready&&rootId(frame,'virtual')&&rootId(frame,'topology'));
    assert.equal((await request({command:'profile_status'})).profiles.profileSession.owner,null);
    let components=await until(visible,rows=>rows?.length>0);
    await until(async()=>Number(await sidebar())===(await visible())?.length);
    const sidebarBeforeDevices=Number(await sidebar());noPassive();
    await navigate('Devices');
    components=await until(async()=>{
      const current=await visible(),ids=await listIds();
      return current?.length&&JSON.stringify(ids)===JSON.stringify(current.map(row=>row.id).sort())?current:null;
    });
    const baseline=await resolveRoots();
    assert.ok(Array.isArray(baseline.virtual.virtualDevices));
    assert.ok(Array.isArray(baseline.topology.hiddenDevices));
    assert.ok(Array.isArray(baseline.topology.controllerAssociations));
    const associationChecks=[];
    for(const association of baseline.topology.controllerAssociations){
      const component=components.find(row=>row.targets.some(target=>target.kind==='controller'&&target.id===association.controllerId));
      if(!component)continue;
      const destination=association.usbKey?['usb',association.usbKey]
        :association.moduleId?['module',association.moduleId]:association.gatewayId?['gateway',association.gatewayId]:null;
      if(!destination)continue;
      assert.ok(component.targets.some(target=>target.kind===destination[0]&&target.id===destination[1]),
        `Physical association for ${association.controllerId} must remain on its retained destination`);
      associationChecks.push({controllerId:association.controllerId,componentId:component.id});
    }
    await click('Topology');
    const graphIds=await until(()=>page.evaluate(`[...document.querySelectorAll('[aria-label="System topology"] [data-component-id]')]
      .map(node=>node.dataset.componentId).filter(id=>id!=='host').sort()`),ids=>ids.length===components.length);
    assert.deepEqual(graphIds,components.map(row=>row.id).sort());
    await click('List');
    const inspected=components.find(row=>row.targets.some(target=>target.kind==='controller'))??components[0];
    await selectComponent(inspected.id);
    await until(()=>page.evaluate(`history.state?.osgCockpit?.route.componentId`),value=>value===inspected.id);
    await navigate('Overview');await page.evaluate('history.back()');
    await until(()=>page.evaluate(`history.state?.osgCockpit?.route.componentId`),value=>value===inspected.id);
    await until(()=>page.evaluate(`!!document.querySelector('[aria-label="Component details"]')`));
    await click('Back to Devices');await until(listIds,ids=>ids.length===components.length);
    noPassive();const baselinePages=uniquePages();
    const slot=baseline.virtual.virtualDevices.find(row=>row.backend==='vjoy'&&row.status==='free'&&row.buttons>0);
    assert.ok(slot,'Use a free configured vJoy slot for independent ownership revisions');
    const beforeOwnership=await latest();const topologyRoot=rootId(beforeOwnership,'topology');
    const ready=await startFeeder(slot.slot);assert.equal(ready.state,'ready');assert.equal(ready.slot,slot.slot);
    await until(latest,frame=>rootId(frame,'virtual')!==rootId(beforeOwnership,'virtual'));
    const rawBusy=(await resolveRoots()).virtual.virtualDevices.find(row=>row.id===slot.id);
    assert.equal(rawBusy.status,'busy');
    await selectComponent(components.find(row=>row.targets.some(target=>target.kind==='virtual'&&target.id===slot.id)).id);
    const expectedOwner=row=>row.owner??(row.ownerPid?`PID ${row.ownerPid}`:'None observed');
    const busyUi=await until(liveStatus,state=>state?.status.split(' · ').includes('busy')&&state.owner===expectedOwner(rawBusy));
    assert.equal(rootId(await latest(),'topology'),topologyRoot,'Ownership must preserve the identical topology root');
    noPassive();uniquePages();
    const busyRoot=rootId(await latest(),'virtual');
    await release();
    await until(latest,frame=>rootId(frame,'virtual')!==busyRoot);
    const rawFree=(await resolveRoots()).virtual.virtualDevices.find(row=>row.id===slot.id);
    assert.equal(rawFree.status,'free');
    const freeUi=await until(liveStatus,state=>state?.status.split(' · ').includes('free')&&state.owner===expectedOwner(rawFree));
    assert.equal(rootId(await latest(),'topology'),topologyRoot);
    await delay(300);const ownershipPages=uniquePages();noPassive();
    await click('Back to Devices');await until(listIds,ids=>ids.length===components.length);
    await click('Refresh');
    await until(()=>count('system_inventory'),value=>value===1);
    assert.equal(calls.find(value=>value.command==='system_inventory').refresh,true);
    await until(()=>page.evaluate(`(()=>{
      const button=[...document.querySelectorAll('[aria-label="System devices"] button')]
        .find(node=>node.textContent.trim()==='Refresh');
      return button&&!button.disabled;
    })()`));
    await delay(300);assert.equal(count('system_inventory'),1,'Manual Refresh executes exactly once');uniquePages();
    frames.push(...await page.evaluate('window.__devicesRetainedProbe.frames'));
    const final=await resolveRoots();assert.equal(final.virtual.virtualDevices.find(row=>row.slot===slot.slot)?.status,'free');
    assert.equal((await request({command:'profile_status'})).profiles.profileSession.owner,null);
    assert.deepEqual(errors,[]);
    const evidence={transport,sidebarBeforeDevices,visibleIds:components.map(row=>row.id).sort(),graphIds,
      physicalAssociationCount:baseline.topology.controllerAssociations.length,associationChecks,deepLink:inspected.id,
      passiveInventoryReads:0,manualRefreshReads:1,baselinePages,ownershipPages,externalOwnerPid:ready.pid,
      slot:slot.slot,slotReleased:true,ownership:{rawBusy,busyUi,rawFree,freeUi},topologyRoot,frames,calls};
    await writeFile(resolve(artifacts,'evidence.json'),JSON.stringify(evidence,null,2));
    console.log(JSON.stringify({...evidence,frames:frames.length,calls:calls.length}));
  }catch(error){
    await writeFile(resolve(artifacts,'failure.json'),JSON.stringify({error:String(error),calls,errors},null,2));throw error;
  }finally{
    try{await release();}finally{
      if(feeder?.exitCode===null){feeder.kill();await once(feeder,'exit');}
      if(probeInstalled)await page.evaluate('window.__devicesRetainedProbe?.observations.close(); delete window.__devicesRetainedProbe').catch(()=>{});
      stopTrace();await page.close();
    }
  }
});

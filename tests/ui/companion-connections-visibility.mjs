import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {createServer} from 'node:net';
import {mkdir,writeFile} from 'node:fs/promises';
import {resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import test from 'node:test';
import {browserPage,nativePage,until} from '../../scripts/reactive/cdp.mjs';
import {redactDiagnostic,verifiedServerKey} from './native/browser-trust.mjs';
const browserUrl=process.env.OSG_COMPANION_CONNECTIONS_BROWSER_URL??process.env.OSG_NAVIGATION_BROWSER_URL;
const transport=browserUrl?'browser-dev':'native';
const enabled=process.env.OSG_COMPANION_CONNECTIONS_VISIBILITY==='1'
  &&process.env.OSG_NAVIGATION_PRIVATE_LISTENER==='1'
  &&process.env.OSG_NAVIGATION_ISOLATED_DATABASE==='1';
const clientId='companion-connections-visibility-fixture';
async function privateLoopbackPort(){
  const server=createServer();
  await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',resolve);});
  const {port}=server.address();await new Promise((resolve,reject)=>server.close(error=>error?reject(error):resolve()));return port;
}
test(`${transport} retained Companion roster follows independent listener and real browser changes without passive getters`,{
  skip:!enabled,timeout:120000,
},async()=>{
  const page=browserUrl?await browserPage(browserUrl):await nativePage();
  const request=value=>page.evaluate(`(async()=>{
    const request=${JSON.stringify({...value,clientId})};
    const result=window.__TAURI_INTERNALS__?.invoke
      ?await window.__TAURI_INTERNALS__.invoke('gateway_request',{request})
      :await(await fetch('/api/gateway/',{method:'POST',headers:{'Content-Type':'application/json','X-OSG-Client':'1'},body:JSON.stringify(request)})).json();
    if(!result.ok)throw Error(result.error);return result.state;
  })()`);
  const companion=async(command,companion={})=>(await request({command,companion})).companions;
  const getters=[],shortOfferMs=2500;
  const requestBodies=new Map(),initialPeerIds=new Set();
  let pausedWithoutBody=0;
  let initial,enabledByFixture=false,peerId,browser,offerRequests=0,traceError;
  let phase='startup',primaryError;
  const checkpoint=label=>{phase=label;console.log('Companion roster: '+label);};
  let stopTrace=()=>{};
  const hidden=value=>page.evaluate(`(()=>{
    if(${value})Object.defineProperty(document,'hidden',{configurable:true,value:true});else delete document.hidden;
    document.dispatchEvent(new Event('visibilitychange'));
  })()`);
  const nav=async label=>{
    await until(()=>page.evaluate(`(()=>{
      const button=[...document.querySelectorAll('nav[aria-label="Main navigation"] button')]
        .find(node=>(node.title||node.textContent.trim())===${JSON.stringify(label)});
      if(!button)return false;button.click();return true;
    })()`));
    await until(()=>page.evaluate(`document.querySelector('[aria-label="Breadcrumb"] [aria-current="page"]')?.textContent.trim()===${JSON.stringify(label)}`));
  };
  const noGetters=()=>assert.deepEqual(getters,[],'Visible, hidden and reopened consumers must not request broad Companion getters');
  const tiles=()=>page.evaluate(`[...document.querySelectorAll('.companions .companion-tile')].map(node=>({
    name:node.querySelector('h3')?.textContent.trim(),connection:node.querySelector('.connection-state')?.textContent.trim()}))`);
  const pairingLink=()=>page.evaluate(`document.querySelector('[aria-label="Browser pairing link"]')?.value`);
  try{
    await until(()=>page.evaluate(`!!document.querySelector('nav[aria-label="Main navigation"]')`));
    initial=(await companion('companion_status')).listener;
    assert.equal(initial.configuredEnabled,false,'Use a fresh disposable listener database');
    const originalClients=(await companion('companion_status')).host.clients;
    assert.deepEqual(originalClients,[]);originalClients.forEach(row=>initialPeerIds.add(row.companionId));
    await nav('Overview');
    await page.call('Network.enable',{maxPostDataSize:65536});
    await page.call('Fetch.enable',{patterns:[{urlPattern:'*gateway_request',requestStage:'Response'},
      {urlPattern:'*/api/gateway/',requestStage:'Response'}]});
    stopTrace=page.listen(({method,params})=>{
      if(!['Network.requestWillBeSent','Fetch.requestPaused'].includes(method))return;
      const path=new URL(params.request.url).pathname;
      const postData=params.request.postData??requestBodies.get(params.networkId);
      let request;
      try{const body=JSON.parse(postData??'{}');request=body.request??body;}catch{request={};}
      if(method==='Network.requestWillBeSent'){
        if(params.request.postData)requestBodies.set(params.requestId,params.request.postData);
        if(!['/gateway_request','/api/gateway/'].includes(path))return;
        if(request.clientId!==clientId&&['companion_status','companion_inventory'].includes(request.command))getters.push(request);
        return;
      }
      if(!postData)pausedWithoutBody++;
      if(request.command==='companion_pair_offer'&&request.clientId!==clientId&&++offerRequests===1){
        // Shorten only the portal presentation timer; the host retains the real one-use offer.
        void (async()=>{
          const response=await page.call('Fetch.getResponseBody',{requestId:params.requestId});
          const payload=JSON.parse(response.base64Encoded?Buffer.from(response.body,'base64').toString('utf8'):response.body);
          assert.equal(payload.ok,true);assert.ok(payload.state.companions.pairing.browserUrl);
          payload.state.companions.pairing.ttlMs=shortOfferMs;
          await page.call('Fetch.fulfillRequest',{requestId:params.requestId,responseCode:params.responseStatusCode,
            responseHeaders:params.responseHeaders.filter(header=>header.name.toLowerCase()!=='content-length'),
            body:Buffer.from(JSON.stringify(payload)).toString('base64')});
        })().catch(error=>{traceError=error;});return;
      }
      void page.call('Fetch.continueResponse',{requestId:params.requestId}).catch(()=>{});
    });
    await nav('Companions');
    await until(()=>page.evaluate(`document.querySelector('.companions')?.innerText.includes('No companions paired')`));
    noGetters();
    checkpoint('initial retained empty roster');
    await hidden(true);
    const port=await privateLoopbackPort();
    const {listener}=await companion('companion_enable',{expectedSettingsRevision:initial.settingsRevision,
      address:'127.0.0.1',advertisedHost:'127.0.0.1',port,discovery:false});
    enabledByFixture=true;assert.equal(listener.enabled,true);
    await delay(350);noGetters();
    checkpoint('listener enabled while hidden');
    await hidden(false);
    await until(()=>page.evaluate(`(()=>{const b=[...document.querySelectorAll('.companions button')]
      .find(node=>node.textContent.trim()==='Pair');if(!b||b.disabled)return false;b.click();return true;})()`));
    await until(()=>page.evaluate(`!!document.querySelector('[aria-label="Pair companion"]')`));
    await page.evaluate(`document.querySelector('[aria-label="Pair companion"] input[value="browser"]').click()`);
    const firstLink=await until(()=>{if(traceError)throw traceError;return pairingLink();});
    checkpoint('first browser offer displayed');
    await hidden(true);await delay(shortOfferMs+750);
    assert.equal(offerRequests,1,'An expired offer must not cause another action while hidden');noGetters();
    checkpoint('hidden expired offer stayed quiescent');
    await hidden(false);
    const currentLink=await until(()=>{if(traceError)throw traceError;return pairingLink();},value=>Boolean(value)&&value!==firstLink);
    assert.equal(offerRequests,2,'A current retained roster permits one replacement offer after reveal');noGetters();
    checkpoint('replacement offer follows current revealed roster');

    const certificate=(await companion('companion_browser_certificate')).certificatePem;
    const serverKey=await verifiedServerKey(currentLink,certificate);
    const {chromium}=createRequire(import.meta.url)(process.env.OSG_PLAYWRIGHT_MODULE??'playwright');
    browser=await chromium.launch({headless:true,channel:process.env.OSG_BROWSER_CHANNEL??'msedge',
      args:['--ignore-certificate-errors-spki-list='+serverKey]});
    await hidden(true);
    const client=await browser.newPage();await client.goto(currentLink,{waitUntil:'domcontentloaded'});
    const paired=await until(async()=>(await companion('companion_status')).host.clients.find(row=>row.connected===true));
    peerId=paired.companionId;assert.ok(peerId);
    checkpoint('real browser paired while roster hidden');
    await delay(350);assert.deepEqual(await tiles(),[],'Hidden roster must wait for its current retained baseline');noGetters();
    await hidden(false);
    await until(tiles,rows=>rows.length===1&&rows[0].name===paired.name.trim()&&rows[0].connection==='Connected');
    await until(()=>page.evaluate(`!document.querySelector('[aria-label="Pair companion"]')`));noGetters();
    checkpoint('revealed roster displays connected browser');
    await browser.close();browser=undefined;
    await until(tiles,rows=>rows.length===1&&rows[0].connection==='Offline');noGetters();
    checkpoint('independent browser disconnect displayed');
    await hidden(true);await companion('companion_revoke',{companionId:peerId});peerId=undefined;
    await delay(300);noGetters();await hidden(false);
    await until(tiles,rows=>rows.length===0);noGetters();
    console.log(JSON.stringify({transport,passiveStatusReads:0,passiveInventoryReads:0,hiddenPairingOffers:0,
      replacementOffersAfterReveal:1,realBrowserPairing:true,hiddenHostCommit:true,visibleDisconnect:true,reopenRevocation:true,pausedWithoutBody}));
  }catch(error){
    primaryError=error;
    const directory=resolve('.tmp/companion-connections-'+transport,String(Date.now()));await mkdir(directory,{recursive:true});
    const dom=await page.evaluate(`({text:document.body.innerText,linkPresent:!!document.querySelector('[aria-label="Browser pairing link"]')?.value,
      buttons:[...document.querySelectorAll('[aria-label="Pair companion"] button')].map(node=>({text:node.textContent.trim(),disabled:node.disabled}))})`).catch(()=>null);
    await writeFile(resolve(directory,'failure.json'),redactDiagnostic(JSON.stringify({phase,error:String(error),traceError:String(traceError),offerRequests,getters,pausedWithoutBody,dom},null,2)));
    console.log(JSON.stringify({failureDirectory:directory,phase,offerRequests}));throw error;
  }finally{
    const cleanupErrors=[];
    const cleanup=async(label,work)=>{try{await work();}catch(error){cleanupErrors.push({label,error:redactDiagnostic(String(error))});}};
    await cleanup('resume intercepted responses',()=>page.call('Fetch.disable'));
    await cleanup('show document',()=>hidden(false));
    await cleanup('close paired browser',()=>browser?.close());
    const createdPeers=new Set(peerId?[peerId]:[]);
    await cleanup('identify disposable peers',async()=>{
      const current=await companion('companion_status');
      for(const row of current.host.clients)if(!initialPeerIds.has(row.companionId))createdPeers.add(row.companionId);
    });
    for(const companionId of createdPeers)await cleanup('revoke fixture browser',()=>companion('companion_revoke',{companionId}));
    await cleanup('close pairing form',async()=>{
      if(!await page.evaluate(`!!document.querySelector('[aria-label="Pair companion"]')`))return;
      await page.evaluate(`([...document.querySelectorAll('[aria-label="Pair companion"] button')]
        .find(node=>node.textContent.trim()==='Cancel'&&!node.disabled))?.click()`);
      await until(()=>page.evaluate(`!document.querySelector('[aria-label="Pair companion"]')`),Boolean,2000);
    });
    if(enabledByFixture)await cleanup('restore private listener and host',async()=>{
      const current=(await companion('companion_status')).listener;await companion('companion_pair_cancel');
      if(current.configuredEnabled)await companion('companion_disable',{expectedSettingsRevision:current.settingsRevision});
      const restored=await companion('companion_status');assert.equal(restored.listener.enabled,false);assert.deepEqual(restored.host.clients,[]);
    });
    stopTrace();await cleanup('close fixture page',()=>page.close());
    if(cleanupErrors.length){console.error(JSON.stringify({cleanupErrors,privateDatabaseRetired:process.env.OSG_SQLITE_DATABASE}));if(!primaryError)throw Error('Companion roster cleanup failed');}
  }
});

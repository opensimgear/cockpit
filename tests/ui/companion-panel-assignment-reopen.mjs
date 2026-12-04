import assert from 'node:assert/strict';
import {createHash, randomUUID, X509Certificate} from 'node:crypto';
import {createRequire} from 'node:module';
import {createServer} from 'node:net';
import {resolve} from 'node:path';
import {connect} from 'node:tls';
import {mkdir,writeFile} from 'node:fs/promises';
import {setTimeout as delay} from 'node:timers/promises';
import test from 'node:test';
import {pathToFileURL} from 'node:url';
import {browserPage, nativePage, until} from '../../scripts/reactive/cdp.mjs';
import {redactDiagnostic} from './native/browser-trust.mjs';

const browserUrl = process.env.OSG_PANEL_ASSIGNMENT_BROWSER_URL;
const enabled = process.env.OSG_PANEL_ASSIGNMENT_REOPEN === '1'
  && process.env.OSG_NAVIGATION_PRIVATE_LISTENER === '1'
  && process.env.OSG_NAVIGATION_ISOLATED_DATABASE === '1';

async function loopbackPort() {
  const server = createServer();
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  const {port} = server.address();
  await new Promise((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
  return port;
}

async function listenerPin(port) {
  return new Promise((resolve, reject) => {
    const socket = connect({host: '127.0.0.1', port, rejectUnauthorized: false}, () => {
      try {
        const key = new X509Certificate(socket.getPeerCertificate().raw).publicKey;
        resolve(createHash('sha256').update(key.export({type: 'spki', format: 'der'})).digest('base64'));
      } catch (error) { reject(error); } finally { socket.destroy(); }
    });
    socket.once('error', reject);
    socket.setTimeout(5000, () => socket.destroy(Error('Listener certificate check timed out')));
  });
}

test('Panel editor reconciles background assignments and preserves unsaved selections on reopen', {
  skip: !enabled, timeout: 120_000,
}, async () => {
  const page = browserUrl ? await browserPage(browserUrl) : await nativePage();
  const companion = (command, companion = {}) => page.evaluate(`(async()=>{
    const request=${JSON.stringify({command,companion,clientId:'panel-assignment-reopen-fixture'})};
    const result=window.__TAURI_INTERNALS__?.invoke
      ?await window.__TAURI_INTERNALS__.invoke('gateway_request',{request})
      :await(await fetch('/api/gateway/',{method:'POST',headers:{'Content-Type':'application/json','X-OSG-Client':'1'},body:JSON.stringify(request)})).json();
    if(!result.ok)throw Error(result.error);return result.state.companions;
  })()`);
  const click = (selector, text) => until(() => page.evaluate(`(() => {
    const target = [...document.querySelectorAll(${JSON.stringify(selector)})]
      .find(node => node.checkVisibility() && !node.disabled
        && (${!text} || node.textContent.trim() === ${JSON.stringify(text ?? '')}));
    if (!target) return false;
    target.click(); return true;
  })()`));
  const visibility = hidden => page.evaluate(`(() => {
    if (${hidden}) Object.defineProperty(document, 'hidden', {configurable: true, value: true});
    else delete document.hidden;
    document.dispatchEvent(new Event('visibilitychange'));
  })()`);
  const checkbox = id => `[aria-label="Panel configuration"] input[value="${id}"]`;
  const selected = id => page.evaluate(`document.querySelector(${JSON.stringify(checkbox(id))})?.checked`);
  const panelTitle = 'Assignment fixture ' + randomUUID();
  const peerIds = [];
  const getterReads=[];
  const timeline=[],inflight=new Map(),receiptReads=new Set();
  const artifacts=resolve('.tmp/companion-assignment-'+(browserUrl?'browser':'native'),String(Date.now()));
  await mkdir(artifacts,{recursive:true});
  let saveStatusOrdinal=0;
  let browser, listener, primaryError, checkpoint='setup', phase='passive', stopTrace = () => {};
  const passiveReads=()=>getterReads.filter(row=>row.phase==='passive');
  try {
    await page.call('Network.enable', {maxPostDataSize: 65536});
    stopTrace = page.listen(({method, params}) => {
      if(method==='Network.requestWillBeSent'&&params.request.method==='POST'){
        const path=new URL(params.request.url).pathname;
        if(path.startsWith('/api/observe/')||path.startsWith('/observation_'))return;
        let request={};try{const body=JSON.parse(params.request.postData??'{}');request=body.request??body;}catch{}
        const command=request.command??decodeURIComponent(path.split('/').at(-1));
        const fixture=request.clientId==='panel-assignment-reopen-fixture';
        const purpose=!fixture&&phase==='save-prescan'&&command==='companion_status'
          ?(++saveStatusOrdinal===1?'cold-restore-readiness':'assignment-host-token'):undefined;
        const row={id:params.requestId,command,fixture,phase,checkpoint,purpose,startedMs:performance.now()};
        inflight.set(row.id,row);timeline.push({...row,event:'begin'});
        if(!fixture&&['companion_status','companion_inventory'].includes(command))getterReads.push({phase,command,purpose});
      }else if(method==='Network.responseReceived'){
        const row=inflight.get(params.requestId);if(row)row.httpStatus=params.response.status;
      }else if(['Network.loadingFinished','Network.loadingFailed'].includes(method)){
        const row=inflight.get(params.requestId);if(!row)return;inflight.delete(params.requestId);
        const receipt={...row,event:method==='Network.loadingFinished'?'complete':'failed',elapsedMs:performance.now()-row.startedMs,
          ...(params.errorText?{error:params.errorText}:{})};timeline.push(receipt);
        if(method==='Network.loadingFinished'){
          const task=page.call('Network.getResponseBody',{requestId:params.requestId}).then(({body,base64Encoded})=>{
            let reply;try{reply=JSON.parse(base64Encoded?Buffer.from(body,'base64').toString('utf8'):body);}catch{return;}
            if(reply&&typeof reply==='object'&&typeof reply.ok==='boolean')receipt.ok=reply.ok;
            if(reply?.error)receipt.error=redactDiagnostic(typeof reply.error==='string'?reply.error:String(reply.error.code??'Native request failed'));
          }).catch(()=>{receipt.bodyUnavailable=true;});
          receiptReads.add(task);void task.finally(()=>receiptReads.delete(task));
        }
      }
    });
    const initial = await companion('companion_status');
    assert.equal(initial.listener.configuredEnabled, false, 'Use a fresh disposable database');
    assert.equal(initial.host.clients.length, 0, 'Use a fresh disposable host');
    const port = await loopbackPort();
    ({listener} = await companion('companion_enable', {address: '127.0.0.1', advertisedHost: '127.0.0.1', port,
      discovery: false, expectedSettingsRevision: initial.listener.settingsRevision}));
    assert.equal(listener.enabled, true);
    const pin = await listenerPin(port);
    const require = createRequire(import.meta.url);
    const {chromium} = require(process.env.OSG_PLAYWRIGHT_MODULE ?? 'playwright');
    browser = await chromium.launch({channel: process.env.OSG_BROWSER_CHANNEL ?? 'msedge', headless: true,
      args: ['--ignore-certificate-errors-spki-list=' + pin]});
    for (let index = 0; index < 2; index++) {
      const {pairing} = await companion('companion_pair_offer', {kind: 'browser'});
      const url = new URL(pairing.browserUrl);
      assert.equal(url.origin, 'https://127.0.0.1:' + port);
      const client = await browser.newPage();
      await client.goto(url.href, {waitUntil: 'domcontentloaded'});
      const peer = await until(async () => (await companion('companion_status')).host.clients
        .find(row => !peerIds.includes(row.companionId)));
      peerIds.push(peer.companionId);
    }
    const [local, external] = peerIds;
    checkpoint='two real browsers paired';console.log('Assignment: '+checkpoint);
    const fixtureLibrary = pathToFileURL(resolve(process.env.OSG_PANEL_FIXTURE_SOURCE ?? '.',
      'src/lib/compiled-companion-library.ts'));
    const {newCompiledDraft, blankWidgetSource, compilePanelDraft} = await import(fixtureLibrary.href);
    const draft = newCompiledDraft(panelTitle), source = blankWidgetSource();
    draft.widgets.push({id: 'placement', pageId: draft.pages[0].id, sourceId: source.id,
      label: source.title, parameters: {}, bounds: {x: 0, y: 0, width: 0.5, height: 0.5}});
    const panel = await compilePanelDraft(draft, [source]);
    const {publicationHash} = panel;
    await page.evaluate(`(async () => {
      const library = await import('/src/lib/compiled-companion-library.ts');
      const {sendPublication} = await import('/src/lib/companions.ts');
      const {gatewayRequest} = await import('/src/lib/gateway.ts');
      const store = new library.CompiledWorkspaceStore();
      const workspace = await store.load();
      const {draft, source, panel} = ${JSON.stringify({draft, source, panel})};
      await store.save({...workspace, drafts: [...workspace.drafts, draft], sources: [...workspace.sources, source],
        publications: {...workspace.publications, [draft.id]: [panel]}});
      await sendPublication(panel, async (command, companion) => (await gatewayRequest({command, companion})).companions);
    })()`);
    const instanceId = () => 'assignment-' + randomUUID();
    const assign = async companionId => {
      const state = await companion('companion_assign', {companionId, publicationHash, instanceId: instanceId()});
      assert.ok(state.host.instances.some(row => row.companionId === companionId && row.publicationHash === publicationHash));
    };
    await click('nav[aria-label="Main navigation"] button[title="Companions"]');
    const open = () => click(`[aria-label="Panels"] button[aria-label="Edit ${panelTitle}"]`);
    await open();
    await until(() => selected(local), value => value === false);
    await assign(local);
    await until(() => selected(local), value => value === true, 5000)
      .catch(cause => { throw Error('The visible editor missed a committed assignment.', {cause}); });
    assert.deepEqual(passiveReads(),[],'The visible roster and editor targets must use retained state without broad getters');
    checkpoint='visible committed assignment';console.log('Assignment: '+checkpoint);
    await click(checkbox(local));
    assert.equal(await selected(local), false);

    await visibility(true);
    await assign(external);
    await delay(350);
    assert.deepEqual(passiveReads(),[], 'A hidden editor must not request broad getters for a background assignment');
    assert.equal(await selected(external), undefined,'The hidden editor must withdraw target rows until a current roster baseline arrives');
    await visibility(false);
    await until(() => selected(external));
    assert.equal(await selected(local), false, 'The fresh baseline must preserve the deliberate local uncheck');
    assert.deepEqual(passiveReads(),[],'Reopening editor targets must use the current retained assignment baseline');
    checkpoint='current assignment baseline preserves deliberate local edit';console.log('Assignment: '+checkpoint);

    // Saving deliberately fetches the exact host token for the assignment plan.
    phase='save-prescan';
    await click('.compiled-designer button.primary-button', 'Save');
    checkpoint='explicit Save clicked';console.log('Assignment: '+checkpoint);
    await until(() => page.evaluate(`document.body.innerText.includes('Saved and assigned')`),Boolean,browserUrl?15000:45000);
    phase='passive';
    assert.deepEqual(getterReads.filter(row=>row.phase==='save-prescan').map(row=>row.purpose),
      ['cold-restore-readiness','assignment-host-token'],'Cold Save performs exactly the restore and assignment-token action prescans');
    const saved = await companion('companion_status');
    assert.deepEqual(saved.host.instances.filter(row => row.publicationHash === publicationHash)
      .map(row => row.companionId), [external]);
    await click('.compiled-designer button.header-back');
    await open();
    await until(() => selected(external));
    assert.equal(await selected(local), false);
    assert.deepEqual(passiveReads(),[],'Saved editor reopen must not issue broad companion getters');
    console.log(JSON.stringify({transport: browserUrl ? 'browser-dev' : 'native', visibleCommit: true,
      passiveGetterReads:0,hiddenReads:0,actionPrescanReads:2,localEditPreserved:true,savedAndReopened:true}));
    await Promise.allSettled([...receiptReads]);
    await writeFile(resolve(artifacts,'evidence.json'),JSON.stringify({getterReads,timeline,unresolved:[...inflight.values()]},null,2));
  } catch(error) {
    primaryError=error;
    await Promise.allSettled([...receiptReads]);
    const dom=await page.evaluate(`({text:document.body.innerText,buttons:[...document.querySelectorAll('.compiled-designer button')]
      .filter(node=>node.checkVisibility()).map(node=>({text:node.textContent.trim(),disabled:node.disabled}))})`).catch(()=>null);
    await writeFile(resolve(artifacts,'failure.json'),redactDiagnostic(JSON.stringify({checkpoint,error:String(error),getterReads,timeline,unresolved:[...inflight.values()],dom},null,2)));
    console.log(JSON.stringify({failureDirectory:artifacts,checkpoint}));throw error;
  } finally {
    stopTrace();
    const cleanupErrors=[];
    const cleanup=async(label,work)=>{try{await work();}catch(error){cleanupErrors.push({label,error:String(error)});}};
    await cleanup('show document',()=>visibility(false));
    await cleanup('close browser peers',()=>browser?.close());
    const createdPeers=new Set(peerIds);
    if(listener)await cleanup('identify disposable peers',async()=>{
      const current=await companion('companion_status');for(const row of current.host.clients)createdPeers.add(row.companionId);
    });
    for (const companionId of createdPeers) await cleanup('revoke fixture peer',()=>companion('companion_revoke', {companionId}));
    if (listener) await cleanup('restore listener',async()=>{
      await companion('companion_pair_cancel');
      await companion('companion_disable', {expectedSettingsRevision: listener.settingsRevision});
      const restored=await companion('companion_status');assert.equal(restored.listener.configuredEnabled,false);assert.deepEqual(restored.host.clients,[]);
    });
    await cleanup('close fixture page',()=>page.close());
    if(cleanupErrors.length){console.error(JSON.stringify({cleanupErrors,privateDatabaseRetired:process.env.OSG_SQLITE_DATABASE}));if(!primaryError)throw Error('Assignment fixture cleanup failed');}
  }
});

import assert from 'node:assert/strict';
import {createHash, randomUUID, X509Certificate} from 'node:crypto';
import {readFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {createServer} from 'node:net';
import {resolve} from 'node:path';
import test from 'node:test';
import {connect} from 'node:tls';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

const require = createRequire(import.meta.url);
const player = 'Connected · panel active';
const channelId = 'flight-channel-0';
const outputId = 'flight-output-0';
const buttonId = 'flight-input-0';

test('one paired browser can reconnect without resetting another panel in the same profile', {
  skip: process.env.OSG_COMPANION_PEER_ISOLATION_NATIVE !== '1', timeout:90000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE,'Use an isolated native database.');
  const cockpit = await nativePage();
  const invoke = (command,args = {}) => cockpit.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const submit = (command,fields = {}) => invoke('gateway_request',{
    request:{command,...fields,clientId:'companion-peer-isolation'},
  });
  const request = async (command,fields = {}) => {
    const reply = await submit(command,fields);
    assert.equal(reply.ok,true,`${command}: ${reply.error}`);
    return reply.state;
  };
  const companion = async (command,fields = {}) => (await request(command,{companion:fields})).companions;
  const listener = async () => (await companion('companion_inventory')).listener;
  const host = async () => (await companion('companion_status')).host;
  const status = async () => (await request('profile_status')).profiles.profileSession;
  const peers = [];
  let browser, profile, listening = false;
  try {
    await until(()=>cockpit.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    const storage = await invoke('persistence_status');
    assert.equal(resolve(storage.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    assert.equal((await status()).owner,null);
    const before = await listener();
    assert.equal(before.configuredEnabled,false);
    const reservation = createServer();
    await new Promise((ok,fail)=>reservation.once('error',fail).listen(0,'127.0.0.1',ok));
    const {port} = reservation.address();
    await new Promise(ok=>reservation.close(ok));
    await companion('companion_enable',{address:'127.0.0.1',advertisedHost:'127.0.0.1',port,
      discovery:false,expectedSettingsRevision:before.settingsRevision});
    listening = true;

    const pin = await new Promise((ok,fail)=>{
      const socket = connect({host:'127.0.0.1',port,rejectUnauthorized:false},()=>{
        try {
          const certificate = new X509Certificate(socket.getPeerCertificate().raw);
          ok(createHash('sha256').update(certificate.publicKey.export({type:'spki',format:'der'})).digest('base64'));
        } catch (error) { fail(error); }
        finally { socket.destroy(); }
      });
      socket.on('error',fail);
    });
    const {chromium} = require(process.env.OSG_PLAYWRIGHT_MODULE ?? 'playwright');
    browser = await chromium.launch({channel:process.env.OSG_BROWSER_CHANNEL ?? 'msedge',headless:true,
      args:['--ignore-certificate-errors-spki-list='+pin]});
    const publication = JSON.parse(await readFile(new URL('../../scripts/fixtures/compiled-flight-publication.json',import.meta.url)));
    const publish = async value => {
      const bytes = Buffer.from(JSON.stringify(value));
      const {uploadId} = await companion('companion_publish_begin',{size:bytes.length});
      for (let offset=0; offset<bytes.length; offset+=8192) {
        await companion('companion_publish_chunk',{uploadId,offset,bytes:[...bytes.subarray(offset,offset+8192)]});
      }
      await companion('companion_publish_commit',{uploadId,saveAsLatest:false});
    };
    await publish(publication);

    const assignments = [];
    const {profiles:{document}} = await request('profile_create',{name:'Independent browser panels'});
    profile = document;
    for (const id of ['panel-a','panel-b']) {
      const context = await browser.newContext();
      await context.addInitScript(()=>{
        window.hostFeedbackCount = 0;
        const Worker = window.SharedWorker;
        window.SharedWorker = class extends Worker {
          constructor(...args) {
            super(...args);
            this.port.addEventListener('message',({data})=>{
              if (data?.reply?.feedback) {
                window.hostFeedbackCount++;
                window.latestHostFeedback = data.reply.feedback;
              }
            });
          }
        };
      });
      const page = await context.newPage();
      const existing = new Set((await host()).clients.map(row=>row.companionId));
      const offer = await companion('companion_pair_offer',{kind:'browser'});
      const url = new URL(offer.pairing.browserUrl);
      assert.equal(url.origin,`https://127.0.0.1:${port}`);
      await page.goto(url.href,{waitUntil:'domcontentloaded'});
      const peer = await until(async ()=>(await host()).clients.find(row=>!existing.has(row.companionId)));
      const instanceId = `${id}-${randomUUID()}`;
      peers.push({page,url,instanceId,companionId:peer.companionId});
      await companion('companion_assign',{companionId:peer.companionId,instanceId,publicationHash:publication.publicationHash});
      await page.getByText(player,{exact:true}).waitFor();
      const source = await until(async ()=>(await request('profile_resources_list')).profileResources.resources.find(
        row=>row.attributes?.companionId===peer.companionId));
      const {profileResources} = await request('profile_resources_inspect',{resourceId:source.id});
      const ports = [['button',buttonId],['lamp',`feedback:${channelId}:${outputId}`]].map(([portId,observedPortId])=>{
        const port = profileResources.ports.find(row=>row.descriptor.id===observedPortId);
        assert.ok(port,observedPortId);
        return {...port,profilePortId:portId,observedPortId};
      });
      document.resources.push({id,name:id,kind:'companion',required:true,
        ports:ports.map(port=>({...port.descriptor,id:port.profilePortId}))});
      document.companionAssignments.push({resourceId:id,publicationHash:publication.publicationHash});
      document.bindings.push({id:`${id}-lamp`,from:{nodeId:id,portId:'button'},to:{nodeId:id,portId:'lamp'}});
      assignments.push({resourceId:id,sourceId:source.id,ports:ports.map(port=>({
        profilePortId:port.profilePortId,observedPortId:port.observedPortId,expectedContractHash:port.contractHash,
      }))});
    }
    profile = (await request('profile_editor_save',{document,assignments,expectedRevision:document.revision})).profiles.document;
    const {profiles:{profileSession:applied}} = await request('profile_apply',{
      id:profile.id,expectedRevision:profile.revision,expectedActiveOwner:null,
    });
    assert.equal(applied.state,'running');
    const [a,b] = peers;
    const instance = async peer => (await host()).instances.find(row=>row.instanceId===peer.instanceId);
    const feedback = (peer,value,after = 0,hash = publication.publicationHash) => until(() => peer.page.evaluate(()=>({
      count:window.hostFeedbackCount,frame:window.latestHostFeedback,
    })),({count,frame})=>
      count>after && frame?.controllerInstanceId===peer.instanceId && frame.publicationHash===hash &&
      frame.values.some(sample=>sample.channelId===channelId &&
        sample.outputId===outputId && sample.status==='fresh' && sample.value===value));
    const press = peer => peer.page.getByRole('button',{name:'probe: press',exact:true}).click();
    for (const peer of peers) {
      await peer.page.getByText(player,{exact:true}).waitFor();
      await feedback(peer,false);
      await press(peer);
      await feedback(peer,true);
    }

    const aBefore = await instance(a);
    const bBefore = await instance(b);
    await a.page.goto('about:blank',{waitUntil:'domcontentloaded'});
    await until(()=>instance(a),row=>row && !row.connected && !row.armed);
    const bWhileAway = await instance(b);
    assert.equal(bWhileAway.sessionId,bBefore.sessionId);
    assert.ok(bWhileAway.connected && bWhileAway.armed && bWhileAway.values[buttonId]===true);
    const awayCount = await b.page.evaluate(()=>window.hostFeedbackCount);
    const held = await feedback(b,true,awayCount);
    assert.equal(held.frame.sessionId,bBefore.sessionId);

    await a.page.goto(a.url.href,{waitUntil:'domcontentloaded'});
    await a.page.getByText(player,{exact:true}).waitFor();
    const aAfter = await until(()=>instance(a),row=>row?.armed && row.values[buttonId]===false);
    assert.notEqual(aAfter.sessionId,aBefore.sessionId);
    assert.equal((await feedback(a,false)).frame.sessionId,aAfter.sessionId);
    const restoredCount = await b.page.evaluate(()=>window.hostFeedbackCount);
    assert.equal((await feedback(b,true,restoredCount)).frame.sessionId,bBefore.sessionId);
    await press(a);
    await feedback(a,true);
    assert.deepEqual((await status()).owner,applied.owner);

    const canonical = JSON.parse(publication.canonicalDocument);
    canonical.ui.title = 'Replacement panel A';
    const canonicalDocument = JSON.stringify(canonical);
    const replacement = {...publication,canonicalDocument,
      publicationHash:'sha256:'+createHash('sha256').update(canonicalDocument).digest('hex')};
    await publish(replacement);
    const refused = await submit('companion_assign',{companion:{
      companionId:a.companionId,instanceId:a.instanceId,publicationHash:replacement.publicationHash,
    }});
    assert.equal(refused.ok,false);
    assert.match(refused.error,/active profile owns/i);
    assert.equal((await instance(a)).publicationHash,publication.publicationHash);
    assert.deepEqual((await status()).owner,applied.owner);
    const bAfterRefusal = await instance(b);
    assert.equal(bAfterRefusal.sessionId,bBefore.sessionId);
    assert.ok(bAfterRefusal.armed && bAfterRefusal.values[buttonId]===true);

    const edited = {...profile,companionAssignments:profile.companionAssignments.map(assignment=>
      assignment.resourceId==='panel-a' ? {...assignment,publicationHash:replacement.publicationHash} : assignment)};
    const saved = await request('profile_editor_save',{
      document:edited,assignments,expectedRevision:profile.revision,
    });
    profile = saved.profiles.document;
    assert.equal(saved.profiles.saveApplication?.state,'applied',JSON.stringify(saved.profiles.saveApplication));
    const replacementOwner = await until(status,row=>row.owner?.profileId===profile.id &&
      row.owner.profileRevision===profile.revision && row.state==='running');
    assert.notDeepEqual(replacementOwner.owner,applied.owner);
    await a.page.locator(`[data-publication-hash="${replacement.publicationHash}"]`).waitFor();
    const replacementBaseline = await until(()=>instance(a),row=>row?.armed &&
      row.publicationHash===replacement.publicationHash && row.values[buttonId]===false);
    assert.equal(replacementBaseline.profileOwned,true);
    assert.equal((await feedback(a,false,0,replacement.publicationHash)).frame.sessionId,replacementBaseline.sessionId);
    assert.equal((await instance(b)).publicationHash,publication.publicationHash);
    await press(a);
    await feedback(a,true,0,replacement.publicationHash);
    assert.deepEqual((await status()).owner,replacementOwner.owner);

    await request('profile_stop');
    assert.equal((await status()).owner,null);
    await until(()=>instance(a),row=>row?.publicationHash===publication.publicationHash && row.armed &&
      !row.profileOwned && row.values[buttonId]===false);
  } finally {
    try {
      if (profile) {
        await request('profile_stop');
        assert.equal((await status()).owner,null);
        await request('profile_delete',{id:profile.id,expectedRevision:profile.revision});
      }
      for (const peer of peers) {
        await companion('companion_unassign',{instanceId:peer.instanceId});
        await companion('companion_revoke',{companionId:peer.companionId});
      }
      if (listening) {
        await companion('companion_disable',{expectedSettingsRevision:(await listener()).settingsRevision});
        assert.equal((await listener()).configuredEnabled,false);
        const remaining = await host();
        assert.ok(peers.every(peer=>!remaining.clients.some(row=>row.companionId===peer.companionId) &&
          !remaining.instances.some(row=>row.instanceId===peer.instanceId)));
      }
    } finally {
      await browser?.close();
      cockpit.close();
    }
  }
});

import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {mkdir, writeFile} from 'node:fs/promises';
import {dirname, resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

test('running Cockpit keeps saved artwork until a desktop decision', {
  skip: process.env.OSG_GAME_ARTWORK_APPROVAL_NATIVE !== '1',
  timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const invoke = (command, args={}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const native = async request => {
    const reply = await invoke('gateway_request', {request:{...request,clientId:'artwork-approval-live-portal'}});
    assert.equal(reply.ok, true, reply.error);
    return reply.state.games;
  };
  const client = new Client({name:'Artwork approval acceptance',version:'1.0.0'});
  const call = async (name, args) => {
    const reply = await client.callTool({name,arguments:args});
    return reply.structuredContent ?? JSON.parse(reply.content.find(item=>item.type==='text').text);
  };
  try {
    await until(()=>page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const database = await invoke('persistence_status');
    assert.equal(resolve(database.path).toLowerCase(), resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const installPath = resolve(dirname(database.path), 'Artwork Fixture');
    const executable = resolve(installPath, 'ArtworkFixture.exe');
    await mkdir(installPath, {recursive:true});
    await writeFile(executable, 'Fixture');
    const {addedGameId:gameId} = await native({command:'game_add',name:'Artwork Fixture',
      installPath,executable,imagePath:resolve('tests/fixtures/artwork/landscape.jpg')});
    const artwork = async () => (await native({command:'game_get_state'})).catalogue.find(row=>row.id===gameId).background;
    const original = await artwork();
    assert.ok(original?.image);

    const {settingsRevision} = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create', {
      name:'Artwork approval acceptance',scope:'write',expectedSettingsRevision:settingsRevision,
    });
    const revisions = await invoke('mcp_settings_get');
    const settings = await invoke('mcp_settings_update', {settings:{
      enabled:true,port:revisions.port,expectedSettingsRevision:revisions.settingsRevision,
    }});
    await until(async ()=>(await invoke('mcp_settings_get')).running);
    await client.connect(new StreamableHTTPClientTransport(new URL(settings.endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}},
    }));
    const crop = await call('game_background_save', {gameId,positionX:23,operationId:randomUUID()});
    assert.equal(crop.ok,true,JSON.stringify(crop.error));
    const saved = await artwork();
    assert.equal(saved.positionX,23);

    const args = {gameId,path:null,operationId:randomUUID()};
    assert.equal((await call('game_background_save',{...args,confirmed:true})).error.code,'invalid_arguments');
    const pending = await call('game_background_save',args);
    assert.equal(pending.data.state,'awaiting-approval',JSON.stringify(pending.error));
    assert.deepEqual(await artwork(),saved);
    const cancelled = await call('operation_cancel',{operationId:args.operationId});
    assert.equal(cancelled.data.state,'cancelled');
    assert.deepEqual(await artwork(),saved);

    await native({command:'game_background_save',gameId,path:null});
    assert.equal(await artwork(),null);
  } finally {
    await client.close().catch(()=>{});
    page.close();
  }
});

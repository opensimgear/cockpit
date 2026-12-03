import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {createServer} from 'node:net';
import {resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from '../../scripts/reactive/cdp.mjs';

test('a pending native MCP approval becomes stale after an interrupted Cockpit relaunches', {
  skip: process.platform!=='win32' || process.env.OSG_MCP_APPROVAL_RESTART_NATIVE!=='1',
  timeout:60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE && process.env.OSG_NATIVE_CDP_URL,'Use an isolated database and debug endpoint.');
  await assert.rejects(()=>fetch(new URL('/json/version',process.env.OSG_NATIVE_CDP_URL),{
    signal:AbortSignal.timeout(2000),
  }),'Use a free native debug port.');
  const executable = resolve('src-tauri/target/debug/osg-cockpit.exe');
  let app, page, client;
  const invoke = (command,args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const start = async () => {
    app = spawn(executable,[],{windowsHide:true,stdio:'ignore'});
    await once(app,'spawn');
    page = await until(async()=>{
      assert.equal(app.exitCode,null,'The isolated Cockpit exited before attaching.');
      try { return await nativePage(); } catch { return null; }
    });
    await until(()=>page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    const storage = await invoke('persistence_status');
    assert.equal(storage.processId,app.pid);
    assert.equal(resolve(storage.path).toLowerCase(),resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
  };
  const connect = async (endpoint,token) => {
    client = new Client({name:'Native approval restart fixture',version:'1'});
    await client.connect(new StreamableHTTPClientTransport(new URL(endpoint),{
      requestInit:{headers:{Authorization:`Bearer ${token}`}},reconnectionOptions:{maxRetries:0},
    }));
  };
  const call = async (name,args) => (await client.callTool({name,arguments:args})).structuredContent;
  const ok = async (name,args) => {
    const reply = await call(name,args);
    assert.equal(reply.ok,true,JSON.stringify(reply.error));
    return reply.data;
  };
  const settings = () => ok('local_settings_get',{scope:'desktop'});

  try {
    await start();
    const {settingsRevision} = await invoke('mcp_settings_get');
    const credential = await invoke('mcp_credential_create',{
      name:'Approval restart writer',scope:'write',expectedSettingsRevision:settingsRevision,
    });
    const reservation = createServer();
    await new Promise((ok,fail)=>reservation.once('error',fail).listen(0,'127.0.0.1',ok));
    const {port} = reservation.address();
    await new Promise(ok=>reservation.close(ok));
    const config = await invoke('mcp_settings_update',{settings:{enabled:true,port,
      expectedSettingsRevision:(await invoke('mcp_settings_get')).settingsRevision}});
    await until(async()=>(await invoke('mcp_settings_get')).running);
    await connect(config.endpoint,credential.token);
    const before = await settings();
    assert.equal(before.settings.enabled,false);
    const mutation = {scope:'desktop',operationId:randomUUID(),expectedSettingsRevision:before.revision,
      expectedActiveOwner:null,settings:{enabled:true,scope:{kind:'desktop-wide'}}};
    const pending = await ok('local_settings_save',mutation);
    assert.equal(pending.state,'awaiting-approval');
    assert.equal((await invoke('mcp_approval_review')).proposalId,pending.proposalId);
    await until(()=>page.evaluate("document.querySelector('.approval-review[open]') !== null"));
    assert.equal((await ok('operation_status',{operationId:mutation.operationId})).state,'awaiting-approval');

    const oldPid = app.pid;
    const closed = once(app,'exit');
    assert.equal(app.kill(),true,'Interrupt only the isolated fixture process.');
    await until(()=>app.exitCode!==null || app.signalCode!==null,Boolean,8000);
    assert.deepEqual(await closed,[null,'SIGTERM']);
    await client.close().catch(()=>{});
    page.close();

    await start();
    assert.notEqual(app.pid,oldPid);
    await until(async()=>(await invoke('mcp_settings_get')).running);
    await connect(config.endpoint,credential.token);
    assert.equal(await invoke('mcp_approval_review'),null);
    const retired = await ok('operation_status',{operationId:mutation.operationId});
    assert.equal(retired.state,'stale');
    assert.equal(retired.proposalId,pending.proposalId);
    assert.equal(retired.result.error.code,'approval_stale');
    assert.equal((await call('local_settings_save',mutation)).error.code,'approval_stale');
    await assert.rejects(async()=>invoke('mcp_approval_respond',{
      proposalId:pending.proposalId,approved:true,password:null,
    }),/no longer pending/);
    const after = await settings();
    assert.equal(after.revision,before.revision);
    assert.deepEqual(after.settings,before.settings);

    const operationId = randomUUID();
    const next = await ok('local_settings_save',{...mutation,operationId});
    assert.equal(next.state,'awaiting-approval');
    assert.notEqual(next.proposalId,pending.proposalId);
    assert.equal((await ok('operation_cancel',{operationId})).state,'cancelled');
  } finally {
    try { await client?.close().catch(()=>{}); }
    finally {
      page?.close();
      if (app && app.exitCode===null && app.signalCode===null) {
        const closed = once(app,'exit');
        app.kill();
        await closed;
      }
    }
  }
});

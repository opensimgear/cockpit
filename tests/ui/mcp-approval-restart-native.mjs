import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {createServer} from 'node:net';
import {resolve} from 'node:path';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from './mcp-approval-page.mjs';

// Make a real approval occupy one regular slot. Failed mutations against an
// absent profile fill the other 127 without changing the saved library.
async function cancelUnderLoad({call, ok, invoke, page, settings, before, mutation, pending, context}) {
  const operation = {operationId:mutation.operationId};
  const absent = randomUUID();
  const rename = () => call('profile_rename',{
    id:absent,name:'Unwritten approval fixture',expectedRevision:1,operationId:randomUUID(),
  });
  for (let index=0; index<127; index++) {
    const failed = await rename();
    assert.equal(failed.ok,false);
    assert.ok(failed.operationId);
    assert.notEqual(failed.error.code,'capacity');
  }
  assert.equal((await rename()).error.code,'capacity');
  assert.equal((await ok('operation_status',operation)).state,'awaiting-approval');
  assert.equal((await ok('local_settings_save',mutation)).proposalId,pending.proposalId);
  assert.equal((await invoke('mcp_approval_review')).proposalId,pending.proposalId);

  const started = performance.now();
  const cancelled = await ok('operation_cancel',operation);
  assert.equal(cancelled.state,'cancelled');
  assert.equal(cancelled.proposalId,pending.proposalId);
  const stop = {operationId:randomUUID()};
  const receipt = await ok('profile_stop',stop);
  const elapsedMs = Math.round(performance.now()-started);
  assert.deepEqual(await ok('profile_stop',stop),receipt);
  assert.equal((await ok('operation_status',stop)).state,'completed');
  assert.equal((await rename()).error.code,'capacity','Urgent admission cannot evict ordinary receipts.');

  await until(()=>page.evaluate("!document.querySelector('.approval-review[open]')"));
  await assert.rejects(()=>invoke('mcp_approval_respond',{
    proposalId:pending.proposalId,approved:true,password:null,
  }),/no longer pending/);
  const status = await ok('operation_status',operation);
  assert.equal(status.operationId,operation.operationId);
  assert.equal(status.state,'cancelled');
  assert.equal(status.proposalId,pending.proposalId);
  assert.equal(status.result.error.code,'approval_cancelled');
  assert.deepEqual(await call('local_settings_save',mutation),{...status.result,operationId:mutation.operationId});
  const after = await settings();
  assert.equal(after.revision,before.revision);
  assert.deepEqual(after.settings,before.settings);
  context.diagnostic(JSON.stringify({ordinarySlots:128,elapsedMs,state:status.state,lateApprovalRejected:true}));
}

const expiredMode = process.env.OSG_MCP_APPROVAL_RESTART_EXPIRED === '1';
const cancelMode = process.env.OSG_MCP_CANCEL_UNDER_LOAD === '1';
const linux = process.platform==='linux' && !!process.env.OSG_MCP_RESTART_EXECUTABLE;
const terminal = expiredMode || cancelMode;
const condition = cancelMode ? 'cancelled under load' : expiredMode ? 'expired' : 'pending';
test(`native MCP approval ${condition} ${terminal?'survives':'becomes stale after'} an interrupted Cockpit relaunch`, {
  skip: (!linux && process.platform!=='win32') || process.env.OSG_MCP_APPROVAL_RESTART_NATIVE!=='1',
  timeout:expiredMode?210000:cancelMode?120000:60000,
}, async context => {
  assert.ok(!(cancelMode && expiredMode),'Choose one terminal state for this run.');
  const debug = linux ? process.env.OSG_MCP_WEBKIT_URL : process.env.OSG_NATIVE_CDP_URL;
  assert.ok(process.env.OSG_SQLITE_DATABASE && debug,'Use an isolated database and debug endpoint.');
  await assert.rejects(()=>fetch(new URL('/json/version',debug),{
    signal:AbortSignal.timeout(2000),
  }),'Use a free native debug port.');
  const executable = linux ? process.env.OSG_MCP_RESTART_EXECUTABLE : resolve('src-tauri/target/debug/osg-cockpit.exe');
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
    // Linux rejects enabling desktop output before the approval stage.
    // Review a real scope change there while keeping output disabled.
    const scopeOnly = linux || cancelMode;
    const mutation = {scope:'desktop',operationId:randomUUID(),expectedSettingsRevision:before.revision,
      expectedActiveOwner:null,settings:{enabled:!scopeOnly,scope:{
        kind:scopeOnly && before.settings.scope.kind==='desktop-wide'?'application':'desktop-wide',
      }}};
    const pending = await ok('local_settings_save',mutation);
    assert.equal(pending.state,'awaiting-approval');
    const review = await invoke('mcp_approval_review');
    assert.equal(review.proposalId,pending.proposalId);
    await until(()=>page.evaluate("document.querySelector('.approval-review[open]') !== null"));
    assert.equal((await ok('operation_status',{operationId:mutation.operationId})).state,'awaiting-approval');

    if (cancelMode) {
      await cancelUnderLoad({call,ok,invoke,page,settings,before,mutation,pending,context});
    }
    if (expiredMode) {
      const key = `restart-expiry-${randomUUID()}`;
      await page.evaluate(`(async()=>{
        const api=window.__TAURI_INTERNALS__,state={events:[]};
        window[${JSON.stringify(key)}]=state;
        state.handler=api.transformCallback(event=>state.events.push({event:event.event,at:Date.now()}));
        state.eventId=await api.invoke('plugin:event|listen',{
          event:'mcp-approval-review',target:{kind:'Any'},handler:state.handler,
        });
      })()`);
      try {
        assert.ok(review.expiresAtMs-Date.now()>90000,'Use the real native 120-second deadline.');
        while (Date.now()<review.expiresAtMs+100) {
          await new Promise(resolve=>setTimeout(resolve,Math.min(30000,Math.max(1,review.expiresAtMs+100-Date.now()))));
          context.diagnostic(`Waiting for native approval expiry; ${Math.max(0,review.expiresAtMs-Date.now())} ms remain.`);
        }
        // Observe native publication before a post-expiry IPC read can lazily
        // expire the ledger. The dialog also has an independent renderer timer.
        const events=await until(()=>page.evaluate(`window[${JSON.stringify(key)}].events`),events=>events.length>0,5000);
        assert.equal(events.length,1,JSON.stringify(events));
        assert.equal(events[0].event,'mcp-approval-review');
        assert.ok(Math.abs(events[0].at-review.expiresAtMs)<5000,JSON.stringify(events));
        await until(()=>page.evaluate("document.querySelector('.approval-review[open]') === null"));
        const expired=await ok('operation_status',{operationId:mutation.operationId});
        assert.equal(expired.state,'expired');
        assert.equal(expired.proposalId,pending.proposalId);
        context.diagnostic(JSON.stringify({operationId:mutation.operationId,proposalId:pending.proposalId,
          expiresAtMs:review.expiresAtMs,publishedAtMs:events[0].at,state:expired.state}));
      } finally {
        await page.evaluate(`(async()=>{
          const state=window[${JSON.stringify(key)}];
          window.__TAURI_EVENT_PLUGIN_INTERNALS__?.unregisterListener('mcp-approval-review',state.eventId);
          await window.__TAURI_INTERNALS__.invoke('plugin:event|unlisten',{event:'mcp-approval-review',eventId:state.eventId});
          window.__TAURI_INTERNALS__.unregisterCallback?.(state.handler);
          delete window[${JSON.stringify(key)}];
        })()`);
      }
    }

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
    const recoveredState = cancelMode ? 'cancelled' : expiredMode ? 'expired' : 'stale';
    const errorCode = 'approval_' + recoveredState;
    assert.equal(retired.operationId,mutation.operationId);
    assert.equal(retired.state,recoveredState);
    assert.equal(retired.proposalId,pending.proposalId);
    assert.equal(retired.result.error.code,errorCode);
    assert.equal((await call('local_settings_save',mutation)).error.code,errorCode);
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

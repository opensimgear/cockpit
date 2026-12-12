import assert from 'node:assert/strict';
import {execFile, spawn} from 'node:child_process';
import {once} from 'node:events';
import { randomUUID } from 'node:crypto';
import { createServer } from 'node:net';
import {resolve} from 'node:path';
import test from 'node:test';
import {promisify} from 'node:util';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from './mcp-approval-page.mjs';
import {verifySameHostCleanup} from './native/cleanup-companion-fixture.mjs';
import {verifyCancelledCleanup} from './native/cleanup-cancellation.mjs';

async function freePort() {
  const server = createServer();
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const {port} = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

test('running Cockpit scopes reassignment and checks approved offline inventory cleanup', {
  skip: process.env.OSG_MCP_CONTROLLER_REASSIGN_NATIVE !== '1',
  timeout: process.env.OSG_MCP_CLEANUP_RESTART_EXECUTABLE || process.env.OSG_MCP_CLEANUP_COMPANION_PROBE ? 150000 : 60000,
}, async context => {
  const restartExecutable = process.env.OSG_MCP_CLEANUP_RESTART_EXECUTABLE;
  const ownProcess = process.platform === 'linux' && !!restartExecutable;
  let app;
  async function stopFixture() {
    if (!app || app.exitCode !== null || app.signalCode !== null) return;
    const exited = once(app, 'exit');
    assert.ok(app.kill(), 'Only stop the child created by this fixture');
    await exited;
  }
  async function startFixture() {
    assert.ok(process.env.OSG_MCP_WEBKIT_URL && process.env.OSG_SQLITE_DATABASE);
    app = spawn(restartExecutable, [], {stdio:'ignore'});
    await once(app, 'spawn');
  }
  if (ownProcess) {
    context.after(stopFixture);
    await startFixture();
  }
  let page = await nativePage();
  const invoke = (command, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const settings = () => invoke('mcp_settings_get');
  async function assertIsolated() {
    if (!ownProcess) return;
    const db = await invoke('persistence_status');
    assert.equal(db.processId, app.pid);
    assert.equal(resolve(db.path), resolve(process.env.OSG_SQLITE_DATABASE));
  }
  const configure = async (enabled, port) => invoke('mcp_settings_update', {settings:{
    enabled,port,expectedSettingsRevision:(await settings()).settingsRevision,
  }});
  const credentials = [];
  const clients = [];
  let initial;
  const connectToken = async (endpoint, token, scope) => {
    const client = new Client({name:`Controller reassignment ${scope} fixture`,version:'1'});
    clients.push(client);
    await client.connect(new StreamableHTTPClientTransport(new URL(endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${token}`}}, reconnectionOptions:{maxRetries:0},
    }));
    return client;
  };
  const connect = async (endpoint, scope) => {
    const record = await invoke('mcp_credential_create', {
      name:`Controller reassignment ${scope} fixture`,scope,expectedSettingsRevision:(await settings()).settingsRevision,
    });
    credentials.push(record.credential.id);
    return {client:await connectToken(endpoint, record.token, scope),token:record.token};
  };
  const call = async (client, name, args) => (await client.callTool({name,arguments:args})).structuredContent;
  try {
    await until(() => page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    await assertIsolated();
    initial = await settings();
    assert.equal(initial.enabled, false, 'Use an isolated dev Cockpit instance');
    const {endpoint} = await configure(true, await freePort());
    const {client:reader} = await connect(endpoint, 'read');
    const {client:writer,token:writerToken} = await connect(endpoint, 'write');
    const readers = (await reader.listTools()).tools;
    const preview = readers.find(tool => tool.name === 'controller_reassign_preview');
    assert.ok(preview, 'A read credential must discover controller reassignment evidence');
    assert.equal(preview.annotations.readOnlyHint, true);
    assert.equal(preview.inputSchema.additionalProperties, false);
    assert.ok(!readers.some(tool => tool.name === 'controller_reassign'));
    const mutation = (await writer.listTools()).tools.find(tool => tool.name === 'controller_reassign');
    assert.ok(mutation);
    assert.equal(mutation.annotations.readOnlyHint, false);
    const pair = {sourceId:randomUUID(),observedId:randomUUID()};
    const request = {...pair,operationId:randomUUID(),expectedActiveOwner:null,expectedInventoryHash:`sha256:${'a'.repeat(64)}`};
    await assert.rejects(() => call(reader, 'controller_reassign', request), /does not permit changes/i);
    const missing = await call(reader, 'controller_reassign_preview', pair);
    assert.equal(missing.ok, false);
    assert.match(missing.error.message, /unknown remembered controller/i);
    const stale = await call(writer, 'controller_reassign', request);
    assert.equal(stale.ok, false);
    assert.equal(stale.error.code, 'revision_conflict');
    assert.equal((await call(writer, 'controller_reassign', {...request,expectedInventoryHash:'invalid'})).error.code, 'invalid_arguments');
    const cleanupPreview = readers.find(tool => tool.name === 'controller_forget_preview');
    assert.ok(cleanupPreview, 'A read credential must discover offline controller cleanup evidence');
    assert.equal(cleanupPreview.annotations.readOnlyHint, true);
    assert.ok(!readers.some(tool => tool.name === 'controller_forget'));
    const cleanup = (await writer.listTools()).tools.find(tool => tool.name === 'controller_forget');
    assert.equal(cleanup?.annotations.readOnlyHint, false);
    const {observedId: _observedId, ...forget} = request;
    await assert.rejects(() => call(reader, 'controller_forget', forget), /does not permit changes/i);
    const absentCleanup = await call(reader, 'controller_forget_preview', {sourceId:forget.sourceId});
    assert.equal(absentCleanup.ok, false);
    assert.equal((await call(writer, 'controller_forget', forget)).error.code, 'revision_conflict');
    const gatewayTarget = {gatewayId:'stm32:1234567890abcdefabcdef12', moduleId:'a'.repeat(32)};
    assert.ok(readers.some(tool => tool.name === 'gateway_module_forget_preview' && tool.annotations.readOnlyHint),
      'A read credential must discover gateway module cleanup evidence');
    assert.ok(!readers.some(tool => tool.name === 'gateway_module_forget'));
    const gatewayForget = (await writer.listTools()).tools.find(tool => tool.name === 'gateway_module_forget');
    assert.ok(gatewayForget?.annotations.destructiveHint);
    const forgetModule = {...gatewayTarget, expectedRosterHash:`sha256:${'a'.repeat(64)}`,
      expectedActiveOwner:null, operationId:randomUUID()};
    await assert.rejects(() => call(reader, 'gateway_module_forget', forgetModule), /does not permit changes/i);
    assert.equal((await call(reader, 'gateway_module_forget_preview', gatewayTarget)).error.code, 'revision_conflict');
    assert.equal((await call(writer, 'gateway_module_forget', forgetModule)).error.code, 'revision_conflict');
    assert.equal((await call(writer, 'gateway_module_forget', {...forgetModule, expectedRosterHash:'invalid'})).error.code, 'invalid_arguments');
    for (const [previewName, mutationName, target, hashField] of [
      ['gateway_controller_preview', 'gateway_controller_change', {...gatewayTarget,action:'disable'}, 'expectedStateHash'],
      ['gateway_layout_preview', 'gateway_layout_apply', {gatewayId:gatewayTarget.gatewayId}, 'expectedLayoutHash'],
    ]) {
      assert.ok(readers.some(tool => tool.name === previewName && tool.annotations.readOnlyHint),
        'A read credential must discover gateway controller and layout review');
      assert.ok(!readers.some(tool => tool.name === mutationName));
      const request = {...target,[hashField]:`sha256:${'b'.repeat(64)}`,expectedActiveOwner:null,operationId:randomUUID()};
      await assert.rejects(() => call(reader, mutationName, request), /does not permit changes/i);
      assert.equal((await call(reader, previewName, target)).error.code, 'revision_conflict');
      assert.equal((await call(writer, mutationName, request)).error.code, 'revision_conflict');
      assert.equal((await call(writer, mutationName, {...request,[hashField]:`sha256:${'x'.repeat(64)}`})).error.code, 'invalid_arguments');
    }
    const picoTarget = {...gatewayTarget,gatewayId:'pico:OSG-PICO-0123456789abcdef'};
    assert.equal((await call(reader, 'gateway_controller_preview', {...picoTarget,action:'enable'})).error.code, 'revision_conflict');
    assert.equal((await call(reader, 'gateway_layout_preview', {gatewayId:picoTarget.gatewayId})).error.code, 'invalid_arguments');
    const actionTarget = {kind:'gateway',...gatewayTarget};
    assert.ok(readers.some(tool => tool.name === 'device_actions_list' && tool.annotations.readOnlyHint),
      'A read credential must discover standalone module action catalogues');
    assert.ok(readers.some(tool => tool.name === 'device_actions_state' && tool.annotations.readOnlyHint));
    assert.equal((await call(reader, 'device_actions_list', {target:actionTarget})).error.code, 'revision_conflict');
    const stateArgs = {target:{kind:'usb',key:'absent-usb-action-fixture'},
      expectedRouteHash:`sha256:${'a'.repeat(64)}`,expectedCatalogueRevision:1};
    assert.equal((await call(reader, 'device_actions_state', stateArgs)).error.code, 'revision_conflict');
    assert.equal((await call(reader, 'device_actions_state', {...stateArgs,expectedRouteHash:`sha256:${'x'.repeat(64)}`})).error.code, 'invalid_arguments');
    assert.ok(!readers.some(tool => tool.name === 'device_action_invoke'));
    const invokeTool = (await writer.listTools()).tools.find(tool => tool.name === 'device_action_invoke');
    assert.ok(invokeTool?.annotations.readOnlyHint === false, 'A write credential must discover approved standalone actions');
    const actionArgs = {...stateArgs,target:actionTarget,actionId:'led.set_enabled',values:[true],
      expectedActiveOwner:null,operationId:randomUUID()};
    await assert.rejects(() => call(reader, 'device_action_invoke', actionArgs), /does not permit changes/i);
    assert.equal((await call(writer, 'device_action_invoke', actionArgs)).error.code, 'revision_conflict');
    assert.equal((await call(writer, 'device_action_invoke', {...actionArgs,values:[{}]})).error.code, 'invalid_arguments');
    const gatewayHistory = {id:`gateway:${gatewayTarget.gatewayId}`};
    assert.ok(readers.some(tool => tool.name === 'gateway_history_preview' && tool.annotations.readOnlyHint),
      'A read credential must discover aggregate gateway history review');
    assert.ok(!readers.some(tool => tool.name === 'gateway_history_remove'));
    const eraseGateway = {...gatewayHistory,expectedRevision:1,operationId:randomUUID()};
    await assert.rejects(() => call(reader, 'gateway_history_remove', eraseGateway), /does not permit changes/i);
    assert.equal((await call(reader, 'gateway_history_preview', gatewayHistory)).error.code, 'revision_conflict');
    assert.equal((await call(writer, 'gateway_history_remove', eraseGateway)).error.code, 'revision_conflict');
    assert.ok(readers.some(tool => tool.name === 'devices_cleanup_preview' && tool.annotations.readOnlyHint),
      'A read credential must discover mixed device cleanup review');
    assert.ok(readers.some(tool => tool.name === 'device_history_preview' && tool.annotations.readOnlyHint),
      'Read credentials discover local device history preview');
    assert.ok(!readers.some(tool => tool.name === 'device_history_remove'));
    const history = (await writer.listTools()).tools.find(tool => tool.name === 'device_history_remove');
    assert.equal(history?.annotations.readOnlyHint, false);
    const removeHistory = {id:`history:${randomUUID()}`,expectedRevision:1,operationId:randomUUID()};
    await assert.rejects(() => call(reader, 'device_history_remove', removeHistory), /does not permit changes/i);
    assert.equal((await call(reader, 'device_history_preview', {id:removeHistory.id})).ok, false);
    const historyFixture = {id:removeHistory.id,name:'Remembered USB fixture',type:'controller',role:'',presence:'offline',
      hidden:false,enabled:null,owner:null,capture:'unknown',status:'Disconnected',diagnostics:[],connections:[],
      targets:[],evidence:[],references:[],firstSeen:1,lastSeen:2,observedAt:2,provider:'controllers',stale:true,
      forget:{allowed:false,reason:'Refresh first',effect:'Local history'}};
    const orphanId = `module:${gatewayTarget.gatewayId}/${gatewayTarget.moduleId}`;
    const retainedId = `resource:${randomUUID()}`;
    const gatewayRows = [
      {...historyFixture,...gatewayHistory,name:'Remembered gateway fixture',type:'gateway',provider:'gateways',
        targets:[{kind:'gateway',id:gatewayTarget.gatewayId}]},
      {...historyFixture,id:orphanId,type:'osg',provider:'gateways',
        connections:[{id:'gateway-only',from:gatewayHistory.id,to:orphanId,transport:'can',current:false}],
        targets:[{kind:'module',id:gatewayTarget.moduleId,gatewayId:gatewayTarget.gatewayId}]},
      {...historyFixture,id:retainedId,type:'osg',provider:'gateways',
        connections:[{id:'gateway-route',from:gatewayHistory.id,to:retainedId,transport:'can',current:false},
          {id:'independent-usb',from:'host',to:retainedId,transport:'usb',current:false}],
        targets:[{kind:'module',id:'b'.repeat(32),gatewayId:gatewayTarget.gatewayId},{kind:'usb',id:'independent-usb'}]},
    ];
    const historyClient = 'trusted-device-history-fixture';
    const seeded = await until(async () => {
      const read = await invoke('gateway_request', {request:{command:'ui_preferences_get',key:'remembered',clientId:historyClient}});
      assert.equal(read.ok, true, read.error);
      const {revision,value} = read.state.uiPreferences;
      const memory = value ?? {components:[],forgotten:{}};
      const save = await invoke('gateway_request', {request:{command:'ui_preferences_save',key:'remembered',clientId:historyClient,
        expectedRevision:revision,value:{components:[...memory.components,historyFixture,...gatewayRows],forgotten:memory.forgotten}}});
      if (!save.ok) assert.match(save.error, /revision conflict/i);
      return save;
    }, result => result.ok);
    const stored = await call(reader, 'device_history_preview', {id:removeHistory.id});
    assert.equal(stored.ok, true, JSON.stringify(stored.error));
    const {revision: readRevision, ...historySummary} = stored.data;
    assert.ok(readRevision >= seeded.state.uiPreferences.revision);
    assert.deepEqual(historySummary, {id:removeHistory.id,name:'Remembered USB fixture',type:'controller',provider:'controllers',lastSeen:2});
    const aggregate = await call(reader, 'gateway_history_preview', gatewayHistory);
    assert.equal(aggregate.ok, true, JSON.stringify(aggregate.error));
    assert.deepEqual(aggregate.data.removedIds, [gatewayHistory.id,orphanId]);
    assert.deepEqual(aggregate.data.retainedIds, [retainedId]);
    assert.equal(aggregate.data.eligible, true);
    const cleanupTargets = [
      {kind:'remembered',id:gatewayHistory.id},
      {kind:'remembered',id:removeHistory.id},
      {kind:'controller',sourceId:randomUUID()},
    ];
    const batch = await call(reader, 'devices_cleanup_preview', {targets:cleanupTargets});
    assert.equal(batch.ok, true, JSON.stringify(batch.error));
    assert.match(batch.data.previewHash, /^sha256:[a-f0-9]{64}$/);
    assert.equal(batch.data.expiresInSeconds, 300);
    assert.deepEqual(batch.data.targets.map(item => item.target), cleanupTargets);
    assert.deepEqual(batch.data.targets.map(item => item.eligible), [true,true,false]);
    assert.equal((await call(reader, 'devices_cleanup_preview', {targets:[cleanupTargets[0],cleanupTargets[0]]})).error.code, 'invalid_arguments');
    assert.ok(!readers.some(tool => tool.name === 'devices_cleanup_apply'));
    assert.ok((await writer.listTools()).tools.some(tool => tool.name === 'devices_cleanup_apply'
      && tool.annotations.destructiveHint), 'A write credential must discover approved mixed device cleanup');
    const applyFrom = (preview, selectedIds) => ({
      previewId:preview.data.previewId, previewHash:preview.data.previewHash,
      selectedIds, expectedActiveOwner:null, operationId:randomUUID(),
    });
    const borrowed = applyFrom(batch, [batch.data.targets[1].id]);
    await assert.rejects(() => call(reader, 'devices_cleanup_apply', borrowed), /does not permit changes/i);
    assert.equal((await call(writer, 'devices_cleanup_apply', borrowed)).error.code, 'access_denied');
    const writerBatch = await call(writer, 'devices_cleanup_preview', {targets:cleanupTargets});
    assert.equal(writerBatch.ok, true, JSON.stringify(writerBatch.error));
    const blocked = applyFrom(writerBatch, [writerBatch.data.targets[2].id]);
    assert.equal((await call(writer, 'devices_cleanup_apply', blocked)).error.code, 'resource_changed');
    const proposed = applyFrom(writerBatch, [writerBatch.data.targets[1].id]);
    const pending = await call(writer, 'devices_cleanup_apply', proposed);
    assert.equal(pending.data?.state, 'awaiting-approval', JSON.stringify(pending));
    const cancelled = await call(writer, 'operation_cancel', {operationId:proposed.operationId});
    assert.equal(cancelled.data?.state, 'cancelled', JSON.stringify(cancelled));
    assert.equal((await call(reader, 'device_history_preview', {id:removeHistory.id})).ok, true);
    const refreshedBatch = await call(writer, 'devices_cleanup_preview', {targets:cleanupTargets.slice(0, 2)});
    assert.equal(refreshedBatch.ok, true, JSON.stringify(refreshedBatch.error));
    const approvedBatch = applyFrom(refreshedBatch, refreshedBatch.data.targets.map(item => item.id).reverse());
    const awaiting = await call(writer, 'devices_cleanup_apply', approvedBatch);
    assert.equal(awaiting.data?.state, 'awaiting-approval', JSON.stringify(awaiting));
    const review = await until(() => invoke('mcp_approval_review'),
      current => current?.proposalId === awaiting.data.proposalId);
    assert.ok(review.summary.includes(`remembered:${gatewayHistory.id}`));
    assert.ok(review.summary.includes(`remembered:${removeHistory.id}`));
    await invoke('mcp_approval_respond', {proposalId:review.proposalId,approved:true,password:null});
    const finished = await until(
      () => call(writer, 'operation_status', {operationId:approvedBatch.operationId}),
      current => !['awaiting-approval','executing'].includes(current?.data?.state),
    );
    assert.equal(finished.data?.state, 'completed', JSON.stringify(finished));
    assert.deepEqual(finished.data.result.data.receipts, refreshedBatch.data.targets.map(item => ({id:item.id,state:'removed'})));
    assert.deepEqual(await call(writer, 'devices_cleanup_apply', approvedBatch), finished.data.result);
    assert.equal((await call(reader, 'device_history_preview', {id:removeHistory.id})).ok, false);
    assert.equal((await call(reader, 'gateway_history_preview', gatewayHistory)).ok, false);
    assert.equal((await call(reader, 'device_history_preview', {id:retainedId})).ok, true);
    const verifyIndependentRoute = async () => {
      const read = await invoke('gateway_request', {
        request:{command:'ui_preferences_get',key:'remembered',clientId:historyClient},
      });
      assert.equal(read.ok, true, read.error);
      const rows = read.state.uiPreferences.value.components;
      assert.ok(!rows.some(row => [gatewayHistory.id, orphanId, removeHistory.id].includes(row.id)));
      const independent = rows.find(row => row.id === retainedId);
      assert.equal(independent.provider, 'usb');
      assert.deepEqual(independent.targets, [{kind:'usb',id:'independent-usb'}]);
      assert.deepEqual(independent.connections.map(route => route.id), ['independent-usb']);
    };
    await verifyIndependentRoute();
    assert.equal((await call(writer, 'ui_preferences_save', {key:'remembered',expectedRevision:0,value:null,
      operationId:randomUUID()})).error.code, 'invalid_arguments');
    const checkCancelled = ownProcess && await verifyCancelledCleanup({
      invoke, call:(name, args) => call(writer, name, args), seed:historyFixture,
    });
    const companionProbe = process.env.OSG_MCP_CLEANUP_COMPANION_PROBE;
    if (companionProbe) {
      await verifySameHostCleanup({invoke,call:(name,args) => call(writer,name,args),freePort,executable:companionProbe});
    }
    if (restartExecutable) {
      await Promise.allSettled(clients.map(client => client.close()));
      page.close();
      if (ownProcess) {
        await stopFixture();
        await startFixture();
      } else await promisify(execFile)('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
        '-File', resolve('tests/ui/restart-mcp-cockpit.ps1'), '-Executable', restartExecutable,
        '-Workspace', process.cwd(), '-ConfigPath', process.env.OSG_DCS_BIOS_CONFIG,
        '-UiPort', String(new URL(process.env.OSG_NATIVE_DEV_ORIGIN).port),
        '-DebugPort', String(new URL(process.env.OSG_NATIVE_CDP_URL).port),
      ], {timeout:45000});
      page = await until(async () => {
        let candidate;
        try {
          candidate = await nativePage();
          if ((await candidate.evaluate('window.__TAURI_INTERNALS__.invoke("mcp_settings_get")'))?.running) return candidate;
        } catch {}
        candidate?.close();
        return null;
      }, Boolean, 45000);
      await assertIsolated();
      const restarted = await connectToken(endpoint, writerToken, 'write');
      const recovered = await call(restarted, 'operation_status', {operationId:approvedBatch.operationId});
      assert.deepEqual(recovered, finished, 'Completed cleanup receipts must survive restarting Cockpit');
      assert.deepEqual(await call(restarted, 'devices_cleanup_apply', approvedBatch), finished.data.result);
      assert.equal((await call(restarted, 'device_history_preview', {id:removeHistory.id})).ok, false);
      await verifyIndependentRoute();
      if (checkCancelled) await checkCancelled((name, args) => call(restarted, name, args));
    }
    console.log(JSON.stringify({readPreview:true,writeScoped:true,absentEvidenceRejected:true,offlineCleanupScoped:true,
      gatewayCleanupScoped:true,gatewayLifecycleScoped:true,standaloneActionReadsScoped:true,standaloneActionInvokeScoped:true,
      historyApprovalScoped:true,gatewayHistoryPreviewVerified:true,mixedCleanupPreviewVerified:true,
      mixedCleanupApprovalVerified:true,mixedCleanupRestartVerified:Boolean(restartExecutable),
      sameHostCompanionCleanupVerified:Boolean(companionProbe),noPhysicalControllerRequired:true}));
  } finally {
    try {
      await Promise.allSettled(clients.map(client => client.close()));
      for (const id of credentials) {
        await invoke('mcp_credential_revoke', {id,expectedSettingsRevision:(await settings()).settingsRevision});
      }
      if (initial && (await settings()).enabled) await configure(false, initial.port);
    } finally { await page.close(); }
  }
});

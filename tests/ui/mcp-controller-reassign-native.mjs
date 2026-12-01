import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { createServer } from 'node:net';
import test from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

async function freePort() {
  const server = createServer();
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const {port} = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

test('running Cockpit scopes reassignment and rejects missing controller evidence', {
  skip: process.env.OSG_MCP_CONTROLLER_REASSIGN_NATIVE !== '1',
  timeout: 60000,
}, async () => {
  const page = await nativePage();
  const invoke = (command, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
  );
  const settings = () => invoke('mcp_settings_get');
  const configure = async (enabled, port) => invoke('mcp_settings_update', {settings:{
    enabled,port,expectedSettingsRevision:(await settings()).settingsRevision,
  }});
  const credentials = [];
  const clients = [];
  let initial;
  const connect = async (endpoint, scope) => {
    const record = await invoke('mcp_credential_create', {
      name:`Controller reassignment ${scope} fixture`,scope,expectedSettingsRevision:(await settings()).settingsRevision,
    });
    credentials.push(record.credential.id);
    const client = new Client({name:`Controller reassignment ${scope} fixture`,version:'1'});
    clients.push(client);
    await client.connect(new StreamableHTTPClientTransport(new URL(endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${record.token}`}}, reconnectionOptions:{maxRetries:0},
    }));
    return client;
  };
  const call = async (client, name, args) => (await client.callTool({name,arguments:args})).structuredContent;
  try {
    await until(() => page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    initial = await settings();
    assert.equal(initial.enabled, false, 'Use an isolated dev Cockpit instance');
    const {endpoint} = await configure(true, await freePort());
    const reader = await connect(endpoint, 'read');
    const writer = await connect(endpoint, 'write');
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
    console.log(JSON.stringify({readPreview:true,writeScoped:true,absentEvidenceRejected:true,offlineCleanupScoped:true,noPhysicalControllerRequired:true}));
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

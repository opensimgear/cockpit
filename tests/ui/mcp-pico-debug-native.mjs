import assert from 'node:assert/strict';
import { randomBytes, randomUUID } from 'node:crypto';
import { resolve } from 'node:path';
import test from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

test('running Cockpit scopes native Pico debug tools and refuses an absent gateway', {
  skip: process.env.OSG_MCP_PICO_DEBUG !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const page = await nativePage();
  const clients = [];
  const invoke = (command, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
  );
  const call = async (client, name, args) => (await client.callTool({ name, arguments: args })).structuredContent;
  const gatewayId = 'pico:OSG-PICO-' + randomBytes(8).toString('hex');
  try {
    await until(() => page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const databasePath = (await invoke('persistence_status')).path;
    assert.equal(resolve(databasePath).toLowerCase(), resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const { port, settingsRevision } = await invoke('mcp_settings_get');
    const enabled = await invoke('mcp_settings_update', { settings: { enabled: true, port, expectedSettingsRevision: settingsRevision } });
    await until(async () => (await invoke('mcp_settings_get')).running);
    for (const scope of ['read', 'write']) {
      const credential = await invoke('mcp_credential_create', {
        name: `Pico debug acceptance ${scope}`, scope,
        expectedSettingsRevision: (await invoke('mcp_settings_get')).settingsRevision,
      });
      const client = new Client({ name: `Pico debug ${scope}`, version: '1' });
      clients.push(client);
      await client.connect(new StreamableHTTPClientTransport(new URL(enabled.endpoint), {
        requestInit: { headers: { Authorization: `Bearer ${credential.token}` } },
      }));
    }
    const [reader, writer] = clients;
    async function definitions(client) {
      const found = [];
      let cursor;
      do {
        const page = await client.listTools(cursor ? { cursor } : undefined);
        found.push(...page.tools.filter(tool => tool.name.startsWith('debug_device')));
        cursor = page.nextCursor;
      } while (cursor);
      return found;
    }
    assert.deepEqual((await definitions(reader)).map(tool => tool.name), ['debug_devices_get']);
    const available = await definitions(writer);
    assert.equal(available.find(tool => tool.name === 'debug_devices_get').annotations.readOnlyHint, true);
    const change = available.find(tool => tool.name === 'debug_device_change');
    assert.equal(change.annotations.readOnlyHint, false);
    const keepalive = change.inputSchema.properties.change.oneOf.find(entry => entry.properties.kind.const === 'keepalive');
    assert.deepEqual(new Set(keepalive.required), new Set(['kind', 'moduleId', 'boot']));

    const described = await call(reader, 'debug_devices_get', { gatewayId });
    assert.equal(described.ok, false);
    assert.match(described.error.message, /unknown gateway session/i);
    const operationId = randomUUID();
    const args = { gatewayId, operationId, expectedActiveOwner: null, change: { kind: 'add', preset: 'radio' } };
    await assert.rejects(() => call(reader, 'debug_device_change', args), /does not permit changes/i);
    const rejected = await call(writer, 'debug_device_change', args);
    assert.equal(rejected.ok, false);
    assert.match(rejected.error.message, /unknown gateway session/i);
    assert.deepEqual(await call(writer, 'debug_device_change', args), rejected);
    const receipt = await call(writer, 'operation_status', { operationId });
    assert.equal(receipt.data.state, 'failed');
  } finally {
    await Promise.allSettled(clients.map(client => client.close()));
    page.close();
  }
});

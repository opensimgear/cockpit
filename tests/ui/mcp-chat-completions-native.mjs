import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { resolve } from 'node:path';
import test from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

const tool = 'cockpit_connection_check';
const panel = '.api-connection';
const model = 'fixture-chat-model';

function completeProbe(response) {
  const send = (delta, finish_reason = null) => response.write('data: ' + JSON.stringify({
    choices: [{ index: 0, delta, finish_reason }],
  }) + '\r\n\r\n');
  response.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
  send({ role: 'assistant', tool_calls: [{ index: 0, id: 'call_probe', type: 'function', function: { name: tool, arguments: '{' } }] });
  send({ tool_calls: [{ index: 0, function: { arguments: '}' } }] });
  send({}, 'tool_calls');
  response.end('data: [DONE]\r\n\r\n');
}

test('running Cockpit tests an API connection using a transient key and a fragmented tool call', {
  skip: process.env.OSG_MCP_CHAT_COMPLETIONS !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const fixtureKey = `loopback-fixture-${randomUUID()}`;
  let page, received, fixtureError, attempts = 0;
  const clients = [];
  const fixture = createServer(async (request, response) => {
    try {
      assert.equal(request.method, 'POST');
      assert.equal(request.url, '/v1/chat/completions');
      assert.equal(request.headers.authorization, `Bearer ${fixtureKey}`);
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const modelInput = Buffer.concat(chunks).toString();
      assert.ok(!modelInput.includes(fixtureKey));
      const body = JSON.parse(modelInput);
      assert.equal(body.model, model);
      assert.equal(body.stream, true);
      assert.equal(body.tools[0].function.name, tool);
      assert.equal(body.tool_choice.function.name, tool);
      if (++attempts === 1) {
        received = response;
      } else if (attempts === 2) {
        response.writeHead(401, { 'Content-Type': 'application/json' });
        response.end(JSON.stringify({ error: `sensitive fixture error ${fixtureKey}` }));
      } else {
        completeProbe(response);
      }
    } catch (error) {
      fixtureError = error;
      response.destroy();
    }
  });
  fixture.listen(0, '127.0.0.1');
  try {
    await once(fixture, 'listening');
    page = await nativePage();
    await until(() => page.evaluate(`(() => {
      const settings = [...document.querySelectorAll('.sidebar-bottom button')]
        .find(button => (button.title || button.textContent.trim()) === 'Settings');
      if (!settings) return false;
      settings.click();
      return true;
    })()`));
    await until(() => page.evaluate("document.querySelector('#settings-tab-ai')?.click(); Boolean(document.querySelector('#api-connection-key'))"));
    const invoke = (command, args = {}) => page.evaluate(
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
    );
    const databasePath = (await invoke('persistence_status')).path;
    assert.equal(resolve(databasePath).toLowerCase(), resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const click = selector => until(() => page.evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element || element.disabled) return false;
      element.click();
      return true;
    })()`));
    const fill = (selector, value) => page.evaluate(`(() => {
      const input = document.querySelector(${JSON.stringify(selector)});
      input.value = ${JSON.stringify(value)};
      input.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    const endpoint = `http://127.0.0.1:${fixture.address().port}/v1`;
    const submit = async () => {
      await fill('#api-connection-key', fixtureKey);
      await until(() => page.evaluate(`(() => {
        const button = document.querySelector('${panel} button[type=submit]');
        if (button.disabled) return false;
        button.click();
        return true;
      })()`));
    };
    await fill('#api-connection-endpoint', endpoint);
    await fill('#api-connection-model', model);
    await submit();
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(received);
    });
    assert.equal(await page.evaluate("document.querySelector('#api-connection-key').value"), '');
    completeProbe(received);
    await until(() => page.evaluate(`document.querySelector('${panel} [role=status]')?.textContent.includes('supports streaming')`));
    await submit();
    const alert = await until(() => page.evaluate(`document.querySelector('${panel} [role=alert]')?.textContent`));
    assert.match(alert, /API key|connection/i);
    assert.ok(!alert.includes(fixtureKey));
    assert.equal(await page.evaluate("document.querySelector('#api-connection-key').value"), '');
    assert.equal(attempts, 2);
    const settings = () => invoke('mcp_chat_completions_settings_get');
    assert.deepEqual(await settings(), { revision: 0, provider: null });
    await fill('#api-connection-key', fixtureKey);
    await click('#api-connection-save');
    const saved = await until(settings, value => value.revision === 1);
    assert.deepEqual(saved, { revision: 1, provider: { endpoint, model } });
    assert.equal(attempts, 3, 'Saving must verify the exact binding.');
    assert.equal(await page.evaluate("document.querySelector('#api-connection-key').value"), '');
    await click('#settings-tab-general');
    await click('#settings-tab-ai');
    await until(() => page.evaluate("document.querySelector('#api-connection-model')?.value === 'fixture-chat-model'"));
    assert.equal(await page.evaluate("document.querySelector('#api-connection-key').value"), '');
    await click('#api-connection-test-saved');
    await until(() => attempts === 4);
    await until(() => page.evaluate(`document.querySelector('${panel} [role=status]')?.textContent.includes('supports streaming')`));

    const credentials = {};
    for (const scope of ['read', 'write']) {
      const { settingsRevision } = await invoke('mcp_settings_get');
      credentials[scope] = await invoke('mcp_credential_create', {
        name: `API connection acceptance ${scope}`, scope, expectedSettingsRevision: settingsRevision,
      });
    }
    const { port, settingsRevision } = await invoke('mcp_settings_get');
    const mcp = await invoke('mcp_settings_update', { settings: { enabled: true, port, expectedSettingsRevision: settingsRevision } });
    await until(async () => (await invoke('mcp_settings_get')).running);
    for (const scope of ['read', 'write']) {
      const client = new Client({ name: `API connection ${scope}`, version: '1.0.0' });
      clients.push(client);
      await client.connect(new StreamableHTTPClientTransport(new URL(mcp.endpoint), {
        requestInit: { headers: { Authorization: `Bearer ${credentials[scope].token}` } },
      }));
    }
    const [reader, writer] = clients;
    const metadata = await reader.callTool({ name: 'assistant_api_connection_get', arguments: {} });
    assert.deepEqual(metadata.structuredContent.data, saved);
    const probeArgs = { expectedRevision: saved.revision, operationId: randomUUID() };
    const probe = (client, args) => client.callTool({ name: 'assistant_api_connection_probe', arguments: args });
    await assert.rejects(() => probe(reader, probeArgs), /does not permit changes/i);
    assert.equal(attempts, 4);
    const checked = await probe(writer, probeArgs);
    assert.deepEqual(checked.structuredContent.data, { model, streaming: true, tools: true });
    assert.equal(attempts, 5);
    await probe(writer, probeArgs);
    assert.equal(attempts, 5, 'Replaying the operation must not invoke the provider again.');

    await click('#api-connection-remove');
    assert.deepEqual(await until(settings, value => value.revision === 2), { revision: 2, provider: null });
    const stale = await probe(writer, { ...probeArgs, operationId: randomUUID() });
    assert.equal(stale.structuredContent.ok, false);
    assert.equal(attempts, 5, 'Removed credentials must not reach the provider.');

    await fill('#api-connection-endpoint', endpoint);
    await fill('#api-connection-model', model);
    await fill('#api-connection-key', fixtureKey);
    await click('#api-connection-save');
    await until(settings, value => value.revision === 3);
    const { DatabaseSync } = await import('node:sqlite');
    const database = new DatabaseSync(databasePath, { timeout: 5000 });
    try {
      const damaged = database.prepare("UPDATE records SET payload=? WHERE domain='secrets' AND key='assistant-chat-completions' AND revision=3");
      assert.equal(damaged.run(Buffer.from('fixture damaged credential')).changes, 1);
    } finally {
      database.close();
    }
    await click('#settings-tab-general');
    await click('#settings-tab-ai');
    assert.deepEqual(await settings(), { revision: 3, provider: null, unavailable: true });
    await until(() => page.evaluate(`document.querySelector('${panel}')?.textContent.includes('Saved API connection unavailable')`));
    await click('#api-connection-remove');
    assert.deepEqual(await until(settings, value => value.revision === 4), { revision: 4, provider: null });
    assert.equal(attempts, 6, 'Recovering a damaged credential must not contact the provider.');
    assert.ifError(fixtureError);
  } finally {
    await Promise.allSettled(clients.map(client => client.close()));
    received?.end();
    fixture.closeAllConnections();
    await new Promise(resolve => fixture.close(resolve));
    page?.close();
  }
});

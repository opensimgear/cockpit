import assert from 'node:assert/strict';
import test from 'node:test';
import { delivery } from '../../../src/lib/streams/fixtures.mjs';
import { componentPage, expect, render } from './browser.mjs';

const token = 'osg_mcp_' + 'a'.repeat(64);
const endpoint = 'http://127.0.0.1:54438/mcp';
const client = { id: 'client-a', scope: 'read', name: 'Assistant', createdAt: 1792622400000 };
const secret = page => page.getByLabel('New MCP token');
const button = (page, name) => page.getByRole('button', { name, exact: true });

async function nativeSettings(t, changes = {}) {
  const page = await componentPage(t);
  const logs = [];
  page.on('console', message => logs.push(message.text()));
  t.after(() => assert.equal(logs.some(line => line.includes(token)), false));
  const packet = delivery({ topic: 'settings.mcp', payload: {
    settingsRevision: 0, enabled: false, port: 54438, endpoint, running: false, error: null,
    credentials: [], protocolVersions: ['2026-07-28', '2025-11-25'], readOnly: false, ...changes,
  } });
  await page.evaluate(({ packet, client, token }) => {
    window.isTauri = true;
    window.writes = [];
    window.clipboardWrites = [];
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: async value => { window.clipboardWrites.push(value); } },
    });
    const status = packet.frame.payload;
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 1,
      async invoke(command, args) {
        if (command === 'observation_subscribe') {
          if (args.topic !== 'settings.mcp') return args.topic;
          args.channel.onmessage(structuredClone(packet));
          return packet.subscriptionId;
        }
        if (command === 'observation_acknowledge' || command === 'observation_unsubscribe') return;
        if (command === 'mcp_credential_create' || command === 'mcp_credential_take') {
          window.writes.push({ command, args });
          const credential = command === 'mcp_credential_take'
            ? status.credentials.find(item => item.id === args.id)
            : { ...client, name: args.name, scope: args.scope };
          delete status.approvedTokenId;
          status.credentials = [credential];
          status.settingsRevision++;
          return structuredClone({ token, status, credential });
        }
        throw new Error('Unexpected native call ' + command);
      },
    };
  }, { packet, client, token });
  await render(page, 'SettingsPanel', { section: 'ai', light: false }, ['onToggleTheme']);
  return page;
}

test('browser-only settings explain where to manage AI access and disable the switch', async t => {
  const page = await componentPage(t);
  await render(page, 'McpSettings', {});
  await expect(page.getByRole('switch', { name: 'Enable MCP server' })).toBeDisabled();
  await expect(page.getByText('Desktop app required')).toBeVisible();
  await expect(page.getByText(/Open the Cockpit desktop app/)).toBeVisible();
  await expect(button(page, 'Create token')).toHaveCount(0);
});

test('native access uses the chosen scope and clears the one-time token when leaving AI settings', async t => {
  const page = await nativeSettings(t, { enabled: true });
  await expect(page.getByText('Waiting to start')).toBeVisible();
  await expect(page.getByText(/has not started listening/)).toBeVisible();
  await expect(page.getByRole('switch', { name: 'Enable MCP server' })).toBeChecked();
  const create = button(page, 'Create token');
  await expect(create).toBeDisabled();
  await page.getByLabel('Client name').fill('  Assistant  ');
  const access = page.getByRole('combobox', { name: 'Access' });
  await expect(access).toHaveValue('read');
  await access.selectOption({ label: 'Configure' });
  await create.click();
  await expect(secret(page)).toHaveValue(token);
  await expect(create).toBeDisabled();
  assert.deepEqual(await page.evaluate(() => window.writes), [
    { command: 'mcp_credential_create', args: { name: 'Assistant', scope: 'write', expectedSettingsRevision: 0 } },
  ]);
  await page.getByRole('tab', { name: 'Styling' }).click();
  await page.getByRole('tab', { name: 'AI integration' }).click();
  await expect(page.getByText('Assistant', { exact: true })).toBeVisible();
  await expect(secret(page)).toHaveCount(0);
  assert.equal(await page.evaluate(value => JSON.stringify([localStorage, sessionStorage]).includes(value), token), false);
});

for (const action of ['Hide token', 'Copy token', 'Copy client configuration']) {
  test('approved access can be revealed once and cleared via ' + action, async t => {
    const page = await nativeSettings(t, { credentials: [client], approvedTokenId: client.id });
    await expect(page.getByText('Approved token ready')).toBeVisible();
    const show = button(page, 'Show token for Assistant');
    await show.click();
    await expect(secret(page)).toHaveValue(token);
    await button(page, action).click();
    await expect(secret(page)).toHaveCount(0);
    await expect(show).toHaveCount(0);
    const copies = await page.evaluate(() => window.clipboardWrites);
    if (action === 'Hide token') assert.deepEqual(copies, []);
    if (action === 'Copy token') assert.deepEqual(copies, [token]);
    if (action === 'Copy client configuration') {
      assert.equal(copies.length, 1);
      const config = JSON.parse(copies[0]).mcpServers.opensimgear;
      assert.equal(config.url, endpoint);
      assert.equal(config.headers.Authorization, 'Bearer ' + token);
    }
  });
}

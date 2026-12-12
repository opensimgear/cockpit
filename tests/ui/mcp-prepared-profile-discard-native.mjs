import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {createServer} from 'node:net';
import test from 'node:test';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StreamableHTTPClientTransport} from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import {nativePage, until} from './mcp-approval-page.mjs';
import {verifyMountedProfileSession} from './mcp-mounted-profile-session.mjs';
import {verifyFirstProfileOpen} from './mcp-mounted-profile-open.mjs';

async function unusedPort() {
  const server = createServer();
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const {port} = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

const mountedSession = process.env.OSG_MCP_MOUNTED_PROFILE_NATIVE === '1';
test(mountedSession ? 'native MCP edits mounted profiles and distinguishes Save, failed reapply and recovery'
  : 'native MCP discards only the caller’s prepared profile without saving or activating', {
  skip: !mountedSession && process.env.OSG_MCP_PREPARED_PROFILE_DISCARD_NATIVE !== '1', timeout: mountedSession ? 75_000 : 45_000,
}, async () => {
  const page = await nativePage();
  const invoke = (name, args = {}) => page.evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)},${JSON.stringify(args)})`,
  );
  const settings = () => invoke('mcp_settings_get');
  const configure = async (enabled, port) => invoke('mcp_settings_update', {settings:{
    enabled, port, expectedSettingsRevision:(await settings()).settingsRevision,
  }});
  const credentials = [], clients = [];
  let initial;
  const connect = async (endpoint, scope) => {
    const record = await invoke('mcp_credential_create', {
      name:`Prepared profile fixture ${scope}`, scope, expectedSettingsRevision:(await settings()).settingsRevision,
    });
    credentials.push(record.credential.id);
    const client = new Client({name:'Prepared profile discard fixture', version:'1'});
    clients.push(client);
    await client.connect(new StreamableHTTPClientTransport(new URL(endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${record.token}`}}, reconnectionOptions:{maxRetries:0},
    }));
    return client;
  };
  const call = async (client, name, args) => (await client.callTool({name, arguments:args})).structuredContent;
  try {
    await until(() => page.evaluate('typeof window.__TAURI_INTERNALS__?.invoke === "function"'));
    initial = await settings();
    assert.equal(initial.enabled, false, 'Use an isolated dev Cockpit instance');
    const {endpoint} = await configure(true, await unusedPort());
    const writer = await connect(endpoint, 'write'), outsider = await connect(endpoint, 'write');
    const reader = await connect(endpoint, 'read');
    if (mountedSession) await verifyFirstProfileOpen({page, writer, call});
    const tool = 'profile_prepared_discard';
    assert.ok((await writer.listTools()).tools.some(entry => entry.name === tool));
    assert.ok(!(await reader.listTools()).tools.some(entry => entry.name === tool));
    const profiles = await call(writer, 'profiles_list', {});
    assert.equal(profiles.ok, true, JSON.stringify(profiles));
    const runtime = async () => {
      const current = await call(writer, 'profile_status', {});
      assert.equal(current.ok, true, JSON.stringify(current));
      const {owner, state} = current.data.profileSession;
      return {owner, state};
    };
    const beforeRuntime = await runtime();
    const open = selector => until(() => page.evaluate(`(() => {
      const button = document.querySelector(${JSON.stringify(selector)});
      if (!button || button.disabled || !button.getClientRects().length) return false;
      button.click();
      return true;
    })()`));
    await open('nav[aria-label="Main navigation"] button[title="Profiles"]');
    await open('section.profiles-workspace .page-actions button.primary-button');
    const title = () => page.evaluate(`document.querySelector('button[aria-label="Edit profile name"] span')?.textContent`);
    await until(() => page.evaluate(`!!document.querySelector('input[aria-label="Profile name"]')`));
    await page.evaluate(`(() => {
      const input = document.querySelector('input[aria-label="Profile name"]');
      input.value = 'Mounted fixture profile';
      input.dispatchEvent(new Event('input',{bubbles:true}));
      input.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}));
    })()`);
    await until(title, value => value === 'Mounted fixture profile');
    const prepared = await call(writer, 'profile_prepare_changes', {name:'Discarded fixture profile', expectedRevision:null});
    assert.equal(prepared.ok, true, JSON.stringify(prepared));
    const args = {draftId:prepared.data.draftId, operationId:randomUUID()};
    await assert.rejects(() => call(reader, tool, args), /does not permit changes/i);
    const unrelated = {...args, draftId:randomUUID(), operationId:randomUUID()};
    const foreign = await call(outsider, tool, {...args, operationId:randomUUID()});
    const missing = await call(outsider, tool, unrelated);
    assert.equal(foreign.error.code, 'draft_expired');
    assert.deepEqual(foreign.error, missing.error);
    const discarded = await call(writer, tool, args);
    assert.equal(discarded.ok, true, JSON.stringify(discarded));
    assert.deepEqual(discarded.data.effects, {saved:false, selected:false, applied:false});
    assert.deepEqual(await call(writer, tool, args), discarded);
    assert.equal((await call(writer, 'profile_save_prepared', {...args, operationId:randomUUID()})).error.code, 'draft_expired');
    assert.deepEqual(await call(writer, 'profiles_list', {}), profiles);
    assert.deepEqual(await runtime(), beforeRuntime);
    assert.equal(await title(), 'Mounted fixture profile');
    if (mountedSession) {
      await verifyMountedProfileSession({page, writer, reader, outsider, call, title});
    }
  } finally {
    await Promise.allSettled(clients.map(client => client.close()));
    try {
      for (const id of credentials) {
        await invoke('mcp_credential_revoke', {id, expectedSettingsRevision:(await settings()).settingsRevision});
      }
      if (initial && (await settings()).enabled) await configure(false, initial.port);
    } finally { page.close(); }
  }
});

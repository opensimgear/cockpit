import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { createServer } from 'node:net';
import { randomUUID } from 'node:crypto';
import test from 'node:test';
import { promisify } from 'node:util';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';

const fixtureId = process.env.OSG_AUTOSTART_QUALIFICATION_ID;
const runKey = String.raw`HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run`;
const approvedKey = String.raw`HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run`;
const reg = (...args) => promisify(execFile)('reg.exe', args, {windowsHide:true});
const uri = 'cockpit://observations/settings.autostart';

async function freePort() {
  const server = createServer();
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const {port} = server.address();
  await new Promise(resolve => server.close(resolve));
  return port;
}

test('native auto-start follows both Windows registry sources and retires its hidden reader', {
  skip: process.platform !== 'win32' || !fixtureId,
  timeout: 60_000,
}, async () => {
  assert.match(fixtureId, /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/);
  const name = `OpenSimGear-Autostart-Test-${fixtureId}`;
  const unrelatedName = `${name}-Unrelated`;
  const systemRunKey = runKey.replace('HKCU', 'HKLM');
  const registrationKeys = [runKey, approvedKey, systemRunKey, approvedKey.replace('HKCU', 'HKLM')];
  const add = (key, type, value, valueName = name) => reg('add', key, '/v', valueName, '/t', type, '/d', value, '/f');
  const remove = (key, valueName = name) => reg('delete', key, '/v', valueName, '/f');
  // The dedicated qualification plugin identity must start empty. Do not
  // create startup registry keys or replace an existing registration.
  for (const key of [runKey, approvedKey, systemRunKey]) {
    await reg('query', key);
  }
  for (const key of registrationKeys) {
    await assert.rejects(reg('query', key, '/v', name), {code:1});
  }
  await assert.rejects(reg('query', runKey, '/v', unrelatedName), {code:1});
  const page = await nativePage();
  let reads = 0;
  let runCreated = false, overrideCreated = false, unrelatedCreated = false;
  let enableAttempted = false;
  let mcp, writer, credential, writeCredential, initialMcp;
  const opening = new Set(), tokens = [], retired = new Set(), errors = [];
  const stop = page.listen(({method, params}) => {
    if (method === 'Network.loadingFinished' && opening.delete(params.requestId)) {
      void page.call('Network.getResponseBody', {requestId:params.requestId})
        .then(({body}) => tokens.push(JSON.parse(body))).catch(error => errors.push(error));
    }
    if (method !== 'Network.requestWillBeSent' || params.request.method !== 'POST') return;
    const path = new URL(params.request.url).pathname;
    if (path === '/desktop_preferences') reads++;
    if (path === '/observation_subscribe' && JSON.parse(params.request.postData).topic === 'settings.autostart') opening.add(params.requestId);
    if (path === '/observation_unsubscribe') retired.add(JSON.parse(params.request.postData).subscriptionId);
  });
  const settingsButton = `Array.from(document.querySelectorAll('.sidebar-bottom button'))
    .find(button => button.textContent.trim() === 'Settings')`;
  const tab = id => page.evaluate(`document.querySelector('#settings-tab-${id}').click()`);
  const control = '[aria-label="Start Cockpit when I sign in"]';
  const current = () => page.evaluate(`document.querySelector('${control}:not(:disabled)')?.getAttribute('aria-checked')`);
  const expect = enabled => until(current, value => value === String(enabled));
  const invoke = (command, args = {}) => page.evaluate(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`);
  const mcpStatus = () => invoke('mcp_settings_get');
  const call = async (client, name, args) => {
    const reply = await client.callTool({name,arguments:args});
    return reply.structuredContent ?? JSON.parse(reply.content.find(part => part.type === 'text').text);
  };
  const mcpEnabled = async enabled => {
    await until(async () => {
      const {contents} = await mcp.readResource({uri});
      const payload = JSON.parse(contents[0].text).frame.payload;
      if (payload.enabled !== enabled) return false;
      assert.equal(payload.error, null);
      assert.match(payload.registrationHash, /^sha256:[a-f0-9]{64}$/);
      return true;
    });
  };
  const desktopAutostart = async () => {
    const body = await call(mcp, 'desktop_autostart_get', {});
    assert.equal(body.ok, true, JSON.stringify(body.error));
    const status = body.data;
    assert.equal(status.supported, true);
    assert.equal(typeof status.enabled, 'boolean');
    assert.match(status.registrationHash, /^sha256:[a-f0-9]{64}$/);
    assert.equal(status.error, null);
    assert.doesNotMatch(JSON.stringify(status), /cmd\.exe|exit [01]|powershell|OpenSimGear-Autostart-Test/i,
      'Auto-start status must not expose a raw command or registration path');
    return status;
  };
  try {
    await until(() => page.evaluate(`!!(${settingsButton})`));
    await page.call('Network.enable', {maxPostDataSize:65536});
    await page.evaluate(`(${settingsButton}).click()`);
    await expect(false);
    await until(() => tokens.length === 1);
    initialMcp = await mcpStatus();
    assert.equal(initialMcp.enabled, false, 'Use a private dev database with MCP disabled initially');
    credential = await invoke('mcp_credential_create', {
      name:`Auto-start fixture ${fixtureId}`, scope:'read', expectedSettingsRevision:initialMcp.settingsRevision,
    });
    const mcpSettings = await invoke('mcp_settings_update', {settings:{enabled:true, port:await freePort(),
      expectedSettingsRevision:credential.status.settingsRevision}});
    mcp = new Client({name:'Auto-start fixture',version:'1'});
    await mcp.connect(new StreamableHTTPClientTransport(new URL(mcpSettings.endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${credential.token}`}}, reconnectionOptions:{maxRetries:0},
    }));
    assert.ok((await mcp.listResources()).resources.some(resource => resource.uri === uri));
    const readTools = (await mcp.listTools()).tools;
    const statusTool = readTools.find(tool => tool.name === 'desktop_autostart_get');
    assert.ok(statusTool, 'The read credential must discover native auto-start status');
    assert.equal(statusTool.annotations?.readOnlyHint, true);
    assert.ok(!readTools.some(tool => tool.name === 'desktop_autostart_set'));
    const currentSettings = await mcpStatus();
    writeCredential = await invoke('mcp_credential_create', {
      name:`Auto-start writer ${fixtureId}`, scope:'write', expectedSettingsRevision:currentSettings.settingsRevision,
    });
    writer = new Client({name:'Auto-start writer',version:'1'});
    await writer.connect(new StreamableHTTPClientTransport(new URL(mcpSettings.endpoint), {
      requestInit:{headers:{Authorization:`Bearer ${writeCredential.token}`}}, reconnectionOptions:{maxRetries:0},
    }));
    const writeTool = (await writer.listTools()).tools.find(tool => tool.name === 'desktop_autostart_set');
    assert.ok(writeTool, 'The write credential must discover native auto-start mutation');
    assert.equal(writeTool.annotations?.readOnlyHint, false);
    await mcpEnabled(false);
    const baseline = await desktopAutostart();
    assert.equal(baseline.enabled, false);
    await assert.rejects(() => call(mcp, 'desktop_autostart_set', {
      operationId:randomUUID(),enabled:true,expectedRegistrationHash:baseline.registrationHash,
    }), /does not permit changes/i);
    for (const expectedRegistrationHash of ['invalid', baseline.registrationHash.toUpperCase()]) {
      const malformed = await call(writer, 'desktop_autostart_set', {
        operationId:randomUUID(),enabled:false,expectedRegistrationHash,
      });
      assert.equal(malformed.ok, false);
      assert.equal(malformed.error.code, 'invalid_arguments');
    }

    await add(runKey, 'REG_SZ', 'cmd.exe /c exit 0');
    runCreated = true;
    await expect(true);
    await mcpEnabled(true);
    const runHash = await desktopAutostart();
    assert.equal(runHash.enabled, true);
    assert.notEqual(runHash.registrationHash, baseline.registrationHash);

    await add(runKey, 'REG_SZ', 'cmd.exe /c exit 1');
    await expect(true);
    const editedRunHash = await desktopAutostart();
    assert.equal(editedRunHash.enabled, true, 'Editing the Run command preserves enabled status');
    assert.notEqual(editedRunHash.registrationHash, runHash.registrationHash,
      'The fingerprint must cover the exact Run registration value');
    const stale = await call(writer, 'desktop_autostart_set', {
      operationId:randomUUID(),enabled:false,expectedRegistrationHash:runHash.registrationHash,
    });
    assert.equal(stale.ok, false);
    assert.equal(stale.error.code, 'registration_conflict');
    assert.deepEqual(await desktopAutostart(), editedRunHash);
    await assert.rejects(() => invoke('set_autostart', {
      enabled:false,expectedRegistrationHash:runHash.registrationHash,
    }), /registration.*changed|changed.*registration/i);
    assert.deepEqual(await desktopAutostart(), editedRunHash);

    const disableArgs = {operationId:randomUUID(),enabled:false,expectedRegistrationHash:editedRunHash.registrationHash};
    const disabled = await call(writer, 'desktop_autostart_set', disableArgs);
    assert.equal(disabled.ok, true, JSON.stringify(disabled.error));
    assert.equal(disabled.data.supported, true);
    assert.equal(disabled.data.enabled, false);
    assert.match(disabled.data.registrationHash, /^sha256:[a-f0-9]{64}$/);
    assert.notEqual(disabled.data.registrationHash, editedRunHash.registrationHash);
    await expect(false);
    await assert.rejects(reg('query', runKey, '/v', name), {code:1});
    runCreated = false;
    assert.deepEqual(await call(writer, 'desktop_autostart_set', disableArgs), disabled);
    await add(runKey, 'REG_SZ', 'cmd.exe /c exit 1');
    runCreated = true;
    await expect(true);
    assert.deepEqual(await call(writer, 'desktop_autostart_set', disableArgs), disabled);
    assert.deepEqual(await desktopAutostart(), editedRunHash,
      'Replaying a completed operation must preserve a later external registration');

    await add(approvedKey, 'REG_BINARY', '030000000000000000000001');
    overrideCreated = true;
    await expect(false);
    await mcpEnabled(false);
    const approvedHash = await desktopAutostart();
    assert.equal(approvedHash.enabled, false);
    assert.notEqual(approvedHash.registrationHash, editedRunHash.registrationHash,
      'The fingerprint must cover StartupApproved state as well as the Run value');

    await add(runKey, 'REG_SZ', 'cmd.exe /c exit 0', unrelatedName);
    unrelatedCreated = true;
    const unrelatedHash = await desktopAutostart();
    assert.equal(unrelatedHash.registrationHash, approvedHash.registrationHash,
      'Unrelated startup entries must not change this app registration fingerprint');
    await remove(runKey, unrelatedName);
    unrelatedCreated = false;
    assert.equal(reads, 0, 'Visible registry changes must deliver values without status requests');

    await tab('styling');
    await until(() => retired.has(tokens[0]));
    await remove(approvedKey);
    overrideCreated = false;
    assert.equal(await current(), undefined);
    assert.equal(reads, 0);
    await tab('general');
    await expect(true);
    await until(() => tokens.length === 2);
    assert.notEqual(tokens[0], tokens[1]);
    assert.equal(reads, 0);
    const reopenedHash = await desktopAutostart();
    assert.equal(reopenedHash.enabled, true);
    assert.notEqual(reopenedHash.registrationHash, approvedHash.registrationHash);

    await page.evaluate(`document.querySelector('${control}').click()`);
    await expect(false);
    await assert.rejects(reg('query', runKey, '/v', name), {code:1});
    runCreated = false;
    assert.equal(reads, 0);

    const beforeEnable = await desktopAutostart();
    enableAttempted = true;
    const enabled = await call(writer, 'desktop_autostart_set', {
      operationId:randomUUID(),enabled:true,expectedRegistrationHash:beforeEnable.registrationHash,
    });
    assert.equal(enabled.ok, true, JSON.stringify(enabled.error));
    assert.equal(enabled.data.enabled, true);
    assert.match(enabled.data.registrationHash, /^sha256:[a-f0-9]{64}$/);
    await expect(true);
    const registrations = await Promise.allSettled([runKey, systemRunKey].map(key => reg('query', key, '/v', name)));
    const commands = registrations.filter(result => result.status === 'fulfilled').map(result => result.value.stdout);
    assert.ok(commands.length > 0, 'Enabling must install the exact scoped startup registration');
    assert.ok(commands.every(command => /REG_SZ\s+"[^"\r\n]*\\osg-cockpit\.exe"\s*$/i.test(command)),
      'The registered executable must be quoted so Windows handles installation paths with spaces');
    const finalDisable = await call(writer, 'desktop_autostart_set', {
      operationId:randomUUID(),enabled:false,expectedRegistrationHash:enabled.data.registrationHash,
    });
    assert.equal(finalDisable.ok, true, JSON.stringify(finalDisable.error));
    assert.equal(finalDisable.data.enabled, false);
    await expect(false);
    for (const key of [runKey, systemRunKey]) await assert.rejects(reg('query', key, '/v', name), {code:1});
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({runValueChanged:true,taskManagerOverrideChanged:true,hiddenReaderRetired:true,
      visibleStatusReads:0,visibleOpenReads:reads,manualDisable:true,mcpResource:true,
      readTool:true,writeTool:true,readScopeDenied:true,staleMcpDenied:true,staleUiDenied:true,
      nativeEnable:true,nativeDisable:true,operationReplay:true,
      runFingerprint:true,approvedFingerprint:true,unrelatedEntryIgnored:true,noCommandLeak:true}));
  } finally {
    try {
      if (enableAttempted) {
        for (const key of registrationKeys) {
          try { await reg('query', key, '/v', name); }
          catch (error) { if (error.code === 1) continue; throw error; }
          await remove(key);
        }
        runCreated = false;
        overrideCreated = false;
      }
      if (unrelatedCreated) await remove(runKey, unrelatedName);
      if (overrideCreated) await remove(approvedKey);
      if (runCreated) await remove(runKey).catch(async error => {
        if (error.code !== 1) throw error;
        await assert.rejects(reg('query', runKey, '/v', name), {code:1});
      });
    } finally {
      stop();
      try {
        await mcp?.close();
        await writer?.close();
        if (writeCredential) {
          const status = await mcpStatus();
          await invoke('mcp_credential_revoke', {id:writeCredential.credential.id, expectedSettingsRevision:status.settingsRevision});
        }
        if (credential) {
          const status = await mcpStatus();
          const revoked = await invoke('mcp_credential_revoke', {id:credential.credential.id, expectedSettingsRevision:status.settingsRevision});
          await invoke('mcp_settings_update', {settings:{enabled:false,port:initialMcp.port,expectedSettingsRevision:revoked.settingsRevision}});
        }
        await page.evaluate(`document.querySelector('nav[aria-label="Main navigation"] button[title="Overview"]').click()`);
      } finally { await page.close(); }
    }
  }
});

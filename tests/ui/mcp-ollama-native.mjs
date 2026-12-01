import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { resolve } from 'node:path';
import test from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';
import { verifySavedProfileNavigation } from './mcp-assistant-profile-navigation.mjs';
import { verifyAssistantNotifications } from './mcp-assistant-notifications.mjs';
import { finishTranscriptCheck, reviewEarlierMessages, verifyReadingPosition } from './mcp-assistant-transcript.mjs';
import { invalidMediaPrompt, sendInvalidMediaReply, stopAfterPartialReply, turnOutcome, verifyFailedTurns, verifyInvalidMediaFailure } from './mcp-ollama-failure-scenario.mjs';
const tool = (name, args) => ({
  message: { role: 'assistant', tool_calls: [{ function: { index: 0, name, arguments: args } }] },
  done: true,
});
const send = (response, ...frames) => {
  if (!response.headersSent) response.writeHead(200, { 'Content-Type': 'Application/X-NDJSON; charset=utf-8' });
  for (const frame of frames) response.write(JSON.stringify(frame) + '\n');
  response.end();
};
test('running Cockpit discovers and executes a native tool, then fences a stopped Ollama turn', {
  skip: process.env.OSG_MCP_OLLAMA !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const operationId = randomUUID(), lateId = randomUUID();
  const committedId = randomUUID(), failedOperationId = randomUUID();
  const approvalIds = [randomUUID(), randomUUID()];
  const savedName = `Ollama acceptance ${operationId.slice(0, 8)}`;
  const lateName = `Stopped Ollama acceptance ${lateId.slice(0, 8)}`;
  const committedName = `Committed before Stop ${committedId.slice(0, 8)}`;
  const failedOperationName = `Completed before failure ${failedOperationId.slice(0, 8)}`;
  let requests = 0, modelLists = 0, modelProbes = 0, finishingResponse, pending, committedResponse, offResponse, fixtureError;
  let failingResponse;
  let reviewTarget;
  const fixture = createServer(async (request, response) => {
    try {
      if (request.method === 'GET' && request.url === '/api/tags') {
        modelLists++;
        response.writeHead(200, { 'Content-Type': 'application/json' });
        response.end(JSON.stringify({ models: [{ name: 'fixture-model' }] }));
        return;
      }
      assert.equal(request.method, 'POST');
      assert.equal(request.url, '/api/chat');
      assert.equal(request.headers.accept, 'application/x-ndjson');
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
      assert.equal(body.model, 'fixture-model');
      assert.equal(body.stream, true);
      const offered = body.tools.map(item => item.function.name);
      const last = body.messages.at(-1);
      if (offered.includes('cockpit_connection_check')) {
        modelProbes++;
        assert.deepEqual(offered, ['cockpit_connection_check']);
        assert.equal(last.content, 'Call cockpit_connection_check now.');
        assert.equal(body.messages.length, 2);
        send(response, tool('cockpit_connection_check', {}));
        return;
      }
      if (++requests === 26 && last.content === invalidMediaPrompt) return sendInvalidMediaReply(response);
      switch (requests) {
        case 1:
        case 4:
          assert.equal(offered.includes('profile_create'), false);
          assert.ok(offered.includes('cockpit_tools'));
          assert.equal(last.content, requests === 1 ? 'Create a profile' : 'Stop this turn');
          if (requests === 4) {
            assert.deepEqual(body.messages.slice(1).map(({ role, content }) => ({ role, content })), [
              { role: 'user', content: 'Create a profile' },
              { role: 'assistant', content: 'Profile created.' },
              { role: 'user', content: 'Stop this turn' },
            ]);
          }
          send(response, tool('cockpit_tools', { name: 'profile_create' }));
          break;
        case 2:
        case 5:
          assert.ok(offered.includes('profile_create'));
          assert.equal(last.tool_name, 'cockpit_tools');
          assert.equal(JSON.parse(last.content).availableNextRound, 'profile_create');
          if (requests === 5) pending = response;
          else send(response, tool('profile_create', { operationId, name: savedName }));
          break;
        case 3:
          assert.equal(last.tool_name, 'profile_create');
          assert.equal(JSON.parse(last.content).ok, true);
          finishingResponse = response;
          break;
        case 6:
          assert.equal(body.messages.length, 2, 'A new conversation should have no previous messages.');
          assert.equal(last.content, 'Fresh conversation');
          send(response, { message: { role: 'assistant', content: 'Ready.' }, done: true });
          break;
        case 7:
          assert.equal(last.content, 'Save before stopping');
          send(response, tool('cockpit_tools', { name: 'profile_create' }));
          break;
        case 8:
          assert.ok(offered.includes('profile_create'));
          send(response, tool('profile_create', { operationId: committedId, name: committedName }));
          break;
        case 9:
          assert.equal(JSON.parse(last.content).ok, true);
          committedResponse = response;
          break;
        case 10:
        case 13:
          assert.ok(last.content.startsWith('Request deletion review'));
          send(response, tool('cockpit_tools', { name: 'profile_delete' }));
          break;
        case 11:
        case 14:
          assert.ok(offered.includes('profile_delete'));
          send(response, tool('profile_delete', {
            id: reviewTarget.id,
            expectedRevision: reviewTarget.revision,
            operationId: approvalIds[requests === 11 ? 0 : 1],
          }));
          break;
        case 12:
        case 15:
          assert.equal(JSON.parse(last.content).data.state, 'awaiting-approval');
          send(response, { message: { role: 'assistant', content: 'Cockpit requested a decision.' }, done: true });
          break;
        case 16:
          assert.equal(last.content, 'Fence this Ollama turn');
          offResponse = response;
          break;
        case 17:
          assert.equal(last.content, 'Fail after partial output');
          response.writeHead(200, { 'Content-Type': 'application/x-ndjson' });
          response.write(JSON.stringify({ message: { role: 'assistant', content: 'Partial fixture answer' }, done: false }) + '\n');
          failingResponse = response;
          break;
        case 18:
          assert.equal(last.content, 'Ask after failed turn');
          assert.equal(body.messages.some(message => message.content?.includes('Fail after partial output')
            || message.content?.includes('Partial fixture answer')), false,
          'A failed turn must not be replayed to Ollama.');
          send(response, { message: { role: 'assistant', content: 'Recovered.' }, done: true });
          break;
        case 19:
          assert.equal(last.content, 'Fail after completed tool');
          assert.equal(offered.includes('profile_create'), false);
          assert.ok(offered.includes('cockpit_tools'));
          send(response, tool('cockpit_tools', { name: 'profile_create' }));
          break;
        case 20:
          assert.equal(last.tool_name, 'cockpit_tools');
          assert.equal(JSON.parse(last.content).availableNextRound, 'profile_create');
          assert.ok(offered.includes('profile_create'));
          send(response, tool('profile_create', { operationId: failedOperationId, name: failedOperationName }));
          break;
        case 21:
          assert.equal(last.tool_name, 'profile_create');
          assert.equal(JSON.parse(last.content).ok, true);
          response.writeHead(200, { 'Content-Type': 'application/x-ndjson' });
          response.write(JSON.stringify({ message: { role: 'assistant', content: 'Partial after commit' }, done: false }) + '\n');
          failingResponse = response;
          break;
        case 22:
          assert.equal(last.content, 'Ask after committed failure');
          assert.equal(body.messages.some(message => message.content?.includes('Fail after completed tool')
            || message.content?.includes('Partial after commit')
            || message.content?.includes(failedOperationId)), false,
          'A failed turn and its completed operation must not be replayed to Ollama.');
          send(response, { message: { role: 'assistant', content: 'Recovered after commit.' }, done: true });
          break;
        case 23:
          assert.equal(last.content, 'Check the assistant tool catalogue');
          send(response, tool('cockpit_tools', { prefix: 'assistant_' }));
          break;
        case 24: {
          assert.equal(last.tool_name, 'cockpit_tools');
          const catalogueResult = JSON.parse(last.content);
          assert.equal(catalogueResult.ok, true);
          const catalogueNames = catalogueResult.catalogue.tools.map(item => item.name);
          assert.ok(catalogueNames.includes('assistant_provider_get'));
          assert.equal(catalogueNames.includes('assistant_provider_select'), false);
          assert.equal(catalogueNames.includes('assistant_turn_start'), false);
          assert.ok(offered.includes('cockpit_tools'));
          assert.equal(offered.includes('assistant_provider_select'), false);
          send(response, tool('cockpit_tools', { name: 'assistant_provider_select' }));
          break;
        }
        case 25:
          assert.equal(last.tool_name, 'cockpit_tools');
          assert.equal(JSON.parse(last.content).ok, false);
          assert.equal(offered.includes('assistant_provider_select'), false, 'Denied tools must not have a schema offered.');
          send(response, { message: { role: 'assistant', content: 'Catalogue access checked.' }, done: true });
          break;
        default:
          assert.fail('Unexpected Ollama request after stopping.');
      }
    } catch (error) {
      fixtureError = error;
      response.writeHead(500).end();
    }
  });
  fixture.listen(0, '127.0.0.1');
  let page;
  const clients = [];
  try {
    if (!fixture.listening) await once(fixture, 'listening');
    page = await nativePage();
    await until(() => page.evaluate("typeof window.__TAURI_INTERNALS__?.invoke === 'function'"));
    const invoke = (command, args = {}) => page.evaluate(
      `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`,
    );
    const profiles = async () => {
      const result = await invoke('gateway_request', { request: { command: 'profile_list', clientId: 'ollama-native-acceptance' } });
      assert.equal(result.ok, true, result.error);
      return result.state.profiles.profiles;
    };
    const input = (selector, value, event = 'input') => page.evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      element.value = ${JSON.stringify(value)};
      element.dispatchEvent(new Event(${JSON.stringify(event)}, { bubbles: true }));
    })()`);
    const click = selector => page.evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
    const askReady = () => until(() => page.evaluate("document.querySelector('#local-assistant-ask')?.disabled === false"));
    const recorded = await invoke('persistence_status');
    assert.equal(resolve(recorded.path).toLowerCase(), resolve(process.env.OSG_SQLITE_DATABASE).toLowerCase());
    const openAISettings = async () => {
      await until(() => page.evaluate(`(() => {
        const button = [...document.querySelectorAll('.sidebar-bottom button')]
          .find(item => (item.title || item.textContent.trim()) === 'Settings');
        if (!button) return false;
        button.click();
        return true;
      })()`));
      await until(() => page.evaluate("!!document.querySelector('#settings-tab-ai')"));
      await click('#settings-tab-ai');
      await until(() => page.evaluate("document.querySelector('#assistant-provider')?.disabled === false"));
    };
    await openAISettings();
    const panel = '[aria-label="Local assistant"]';
    const drawer = '#assistant-drawer';
    await until(() => page.evaluate("document.querySelector('#local-assistant-enabled')?.disabled === false"));
    assert.equal(await page.evaluate("!!document.querySelector('#assistant-drawer-toggle')"), false);
    const defaults = await invoke('mcp_ollama_settings_get');
    assert.deepEqual(defaults, { revision: 0, settings: { enabled: false, port: 11434, model: '' } });
    await click('#local-assistant-enabled');
    await input(`${panel} input[type=number]`, String(fixture.address().port));
    await click('#local-assistant-find-models');
    await until(() => page.evaluate("!!document.querySelector('#local-assistant-discovered-models option[value=fixture-model]')"));
    await input('#local-assistant-discovered-models', 'fixture-model', 'change');
    await click('#local-assistant-test-model');
    await until(() => page.evaluate("document.querySelector('#local-assistant-model-test-result')?.textContent.includes('fixture-model is ready')"));
    await click('#local-assistant-save');
    const savedSettings = await until(() => invoke('mcp_ollama_settings_get'), value => value.revision === 1);
    assert.deepEqual(savedSettings.settings, { enabled: true, port: fixture.address().port, model: 'fixture-model' });
    const selection = () => invoke('mcp_assistant_settings_get');
    const defaultSelection = await selection();
    assert.equal(defaultSelection.provider, 'off', 'Saving an Ollama connection must not select it.');
    assert.equal(defaultSelection.selectionRevision, 0);
    assert.equal(await page.evaluate("!!document.querySelector('#assistant-drawer-toggle')"), false);
    await assert.rejects(() => invoke('mcp_assistant_ask', {
      requestId: randomUUID(), selectionRevision: 0, expectedRevision: savedSettings.revision,
      prompt: 'The assistant must stay off',
    }), /Enable the assistant first/);
    assert.equal(requests, 0, 'An unselected connection must not receive a chat request.');
    await input('#assistant-provider', 'ollama', 'change');
    await click('#assistant-provider-save');
    const selected = await until(selection, value => value.provider === 'ollama');
    assert.equal(selected.selectionRevision, 1);
    await click('#settings-tab-general');
    await click('#settings-tab-ai');
    await until(() => page.evaluate("document.querySelector('#local-assistant-enabled')?.checked && document.querySelector('#local-assistant-model')?.value === 'fixture-model'"));
    assert.equal(modelLists, 1);
    assert.equal(modelProbes, 1);
    const credentials = {};
    for (const scope of ['read', 'write']) {
      const { settingsRevision } = await invoke('mcp_settings_get');
      credentials[scope] = await invoke('mcp_credential_create', {
        name: `Ollama acceptance ${scope}`, scope, expectedSettingsRevision: settingsRevision,
      });
    }
    const { port, settingsRevision } = await invoke('mcp_settings_get');
    const settings = await invoke('mcp_settings_update', { settings: { enabled: true, port, expectedSettingsRevision: settingsRevision } });
    await until(async () => (await invoke('mcp_settings_get')).running);
    for (const scope of ['read', 'write']) {
      const client = new Client({ name: `Ollama readiness acceptance ${scope}`, version: '1.0.0' });
      clients.push(client);
      await client.connect(new StreamableHTTPClientTransport(new URL(settings.endpoint), {
        requestInit: { headers: { Authorization: `Bearer ${credentials[scope].token}` } },
      }));
    }
    const [reader, writer] = clients;
    const externalToolNames = (await writer.listTools()).tools.map(item => item.name);
    assert.ok(externalToolNames.includes('assistant_provider_select'));
    assert.ok(externalToolNames.includes('assistant_turn_start'));
    const modelPort = fixture.address().port;
    const modelArgs = { port: modelPort, model: 'fixture-model', operationId: randomUUID() };
    const modelsViaMcp = await reader.callTool({ name: 'assistant_ollama_models', arguments: { port: modelPort } });
    assert.deepEqual(modelsViaMcp.structuredContent.data.models, ['fixture-model']);
    await assert.rejects(() => reader.callTool({ name: 'assistant_ollama_probe', arguments: modelArgs }), /does not permit changes/i);
    assert.equal(modelProbes, 1, 'Read credentials must not reach the probe endpoint.');
    const probeViaMcp = await writer.callTool({ name: 'assistant_ollama_probe', arguments: modelArgs });
    assert.deepEqual(probeViaMcp.structuredContent.data, { model: 'fixture-model', streaming: true, tools: true });
    assert.equal(modelLists, 2);
    assert.equal(modelProbes, 2);
    const readSettings = await reader.callTool({ name: 'assistant_ollama_settings_get', arguments: {} });
    assert.deepEqual(readSettings.structuredContent.data, savedSettings);
    const settingsChange = { ...savedSettings.settings, expectedRevision: savedSettings.revision };
    const writeSettings = (client, changes) => client.callTool({
      name: 'assistant_ollama_settings_save',
      arguments: { ...settingsChange, operationId: randomUUID(), ...changes },
    });
    await assert.rejects(() => writeSettings(reader, { enabled: false }), /does not permit changes/i);
    const untested = await writeSettings(writer, { model: 'untested' });
    assert.match(untested.structuredContent.error.message, /Test this Ollama model and port/);
    assert.deepEqual(await invoke('mcp_ollama_settings_get'), savedSettings);
    await until(() => page.evaluate("!!document.querySelector('#assistant-drawer-toggle')"));
    await click('#assistant-drawer-toggle');
    await until(() => page.evaluate("document.activeElement.id === 'assistant-draft'"));
    assert.equal(await page.evaluate("document.querySelector('#assistant-drawer textarea').disabled"), false);
    await input(`${drawer} textarea`, 'Create a profile');
    await page.evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
    await until(() => page.evaluate("document.activeElement.id === 'assistant-drawer-toggle' && document.activeElement.getAttribute('aria-expanded') === 'false'"));
    await click('.cockpit-home');
    await click('#assistant-drawer-toggle');
    assert.equal(await page.evaluate("document.querySelector('#assistant-drawer textarea').value"), 'Create a profile');
    await askReady();
    await click('#local-assistant-ask');
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(finishingResponse);
    });
    await until(() => page.evaluate(`(() => {
      const row = document.querySelector('#assistant-tool-progress [data-operation-id="${operationId}"][data-phase="completed"]');
      return row?.querySelector('strong')?.textContent.trim() === 'profile_create';
    })()`));
    await verifyAssistantNotifications(page, () => click('#assistant-drawer-toggle'));
    await reviewEarlierMessages(page);
    finishingResponse.writeHead(200, { 'Content-Type': 'application/x-ndjson' });
    finishingResponse.write(JSON.stringify({
      message: { role: 'assistant', content: 'Profile ', thinking: 'Private fixture reasoning' }, done: false,
    }) + '\n');
    await until(() => page.evaluate("document.querySelector('#assistant-streaming-text')?.textContent === 'Profile '"));
    await verifyReadingPosition(page);
    assert.equal(await page.evaluate("document.querySelector('#assistant-drawer').textContent.includes('Private fixture reasoning')"), false);
    assert.equal(await page.evaluate("!!document.querySelector('[aria-label=\"Assistant response\"] .answer')"), false);
    await click('#assistant-drawer-toggle');
    await click('#assistant-drawer-toggle');
    await verifyReadingPosition(page);
    assert.equal(await page.evaluate("document.querySelector('#assistant-streaming-text')?.textContent"), 'Profile ');
    finishingResponse.end(JSON.stringify({ message: { role: 'assistant', content: 'created.' }, done: true }) + '\n');
    await until(async () => {
      if (fixtureError) throw fixtureError;
      return page.evaluate("document.querySelector('[aria-label=\"Assistant response\"] .answer')?.textContent === 'Profile created.'");
    });
    const receipt = await page.evaluate("document.querySelector('[aria-label=\"Native operations\"] li')?.textContent");
    assert.match(receipt, /profile_create\s*completed/);
    assert.ok(receipt.includes(operationId));
    await verifyReadingPosition(page);
    assert.equal((await profiles()).filter(profile => profile.name === savedName).length, 1);

    await input(`${drawer} textarea`, 'Stop this turn');
    await askReady();
    await click('#local-assistant-ask');
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(pending);
    });
    await finishTranscriptCheck(page);
    await stopAfterPartialReply(page, pending, 'Stop this turn', () => click('#local-assistant-stop'));
    await until(() => page.evaluate(`document.querySelector('${drawer} .request-status').textContent === 'Stopped.'`));
    await input(`${drawer} textarea`, 'Ready after Stop');
    await until(() => page.evaluate("document.querySelector('#local-assistant-ask')?.disabled === false"), Boolean, 5000);
    assert.equal(pending.writableEnded, false, 'Stop must settle the Ask while Ollama still withholds its reply.');
    await until(() => pending.destroyed, Boolean, 5000);
    send(pending,
      { message: { role: 'assistant', content: 'Late text after cancellation' }, done: false },
      tool('profile_create', { operationId: lateId, name: lateName }));
    await until(() => page.evaluate("document.querySelector('#assistant-new-conversation')?.disabled === false"));
    assert.equal(await page.evaluate("document.querySelector('#assistant-drawer').textContent.includes('Late text after cancellation')"), false);
    assert.equal((await profiles()).some(profile => profile.name === lateName), false);
    assert.equal(requests, 5);
    assert.ifError(fixtureError);
    await click('#assistant-new-conversation');
    await until(() => page.evaluate("!document.querySelector('#assistant-drawer .answer')"));
    await input(`${drawer} textarea`, 'Fresh conversation');
    await askReady();
    await click('#local-assistant-ask');
    await until(() => page.evaluate("document.querySelector('#assistant-drawer .answer')?.textContent === 'Ready.'"));
    await input(`${drawer} textarea`, 'Save before stopping');
    await askReady();
    await click('#local-assistant-ask');
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(committedResponse);
    });
    await stopAfterPartialReply(page, committedResponse, 'Save before stopping', () => click('#local-assistant-stop'));
    await until(() => page.evaluate(`document.querySelector('${drawer} .request-status').textContent === 'Stopped.'`));
    await until(() => page.evaluate(`document.querySelector('[aria-label="Native operations"] li')?.textContent.includes(${JSON.stringify(committedId)})`), Boolean, 5000);
    assert.equal(committedResponse.writableEnded, false, 'Stop must return the committed receipt before Ollama replies.');
    send(committedResponse, { message: { role: 'assistant', content: 'Completed.' }, done: true });
    await verifySavedProfileNavigation({page, operationId:committedId, profile:(await profiles()).find(profile => profile.name === committedName)});
    const savedProfile = (await profiles()).find(profile => profile.name === savedName);
    const reviewDocument = await invoke('gateway_request', {
      request: { command: 'profile_get', clientId: 'ollama-native-acceptance', id: savedProfile.id },
    });
    reviewTarget = reviewDocument.state.profiles.document;
    assert.equal(reviewTarget.id, savedProfile.id);
    const phaseVisible = (operationId, phase) => page.evaluate(
      `!!document.querySelector(${JSON.stringify(`#assistant-drawer [data-operation-id="${operationId}"][data-phase="${phase}"]`)})`,
    );
    for (const [index, decision] of ['decline', 'approve'].entries()) {
      await input(`${drawer} textarea`, `Request deletion review ${index + 1}`);
      await askReady();
      await click('#local-assistant-ask');
      await until(async () => {
        if (fixtureError) throw fixtureError;
        return page.evaluate("!!document.querySelector('dialog.approval-review[open]')");
      });
      await until(() => page.evaluate(`document.querySelector('#assistant-pending-approval')?.textContent.includes(${JSON.stringify(savedName)})`));
      assert.equal(await page.evaluate("document.querySelector('#assistant-pending-approval button')"), null);
      assert.ok((await profiles()).some(profile => profile.id === reviewTarget.id));
      await click(`dialog.approval-review button[value="${decision}"]`);
      await until(() => phaseVisible(approvalIds[index], decision === 'approve' ? 'completed' : 'rejected'));
      assert.equal((await profiles()).some(profile => profile.id === reviewTarget.id), decision === 'decline');
      await until(() => page.evaluate("!document.querySelector('#assistant-pending-approval')"));
    }
    assert.equal(await phaseVisible(approvalIds[0], 'rejected'), true);
    await openAISettings();
    await page.evaluate(`(() => {
      window.__ollamaFenceDone = false;
      void window.__TAURI_INTERNALS__.invoke('mcp_assistant_ask', ${JSON.stringify({
        requestId: randomUUID(), selectionRevision: selected.selectionRevision,
        expectedRevision: savedSettings.revision, prompt: 'Fence this Ollama turn', history: [],
      })}).then(() => { window.__ollamaFenceDone = true; }, () => { window.__ollamaFenceDone = true; });
    })()`);
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(offResponse);
    });
    await input('#assistant-provider', 'off', 'change');
    await click('#assistant-provider-save');
    const switchedOff = await until(selection, value => value.provider === 'off');
    await until(() => page.evaluate("!document.querySelector('#assistant-drawer-toggle')"));
    await until(() => page.evaluate('window.__ollamaFenceDone'), Boolean, 5000);
    assert.equal(offResponse.writableEnded, false, 'Switching Off must settle the Ask before Ollama responds.');
    send(offResponse, { message: { role: 'assistant', content: 'Late text after Off' }, done: true });
    assert.equal(await page.evaluate("document.body.textContent.includes('Late text after Off')"), false);
    await input('#assistant-provider', 'ollama', 'change');
    await click('#assistant-provider-save');
    const reselected = await until(selection, value => value.provider === 'ollama');
    assert.equal(reselected.selectionRevision, switchedOff.selectionRevision + 1);
    await until(() => page.evaluate("!!document.querySelector('#assistant-drawer-toggle')"));
    await click('#assistant-drawer-toggle');
    const ask = async prompt => {
      await input(`${drawer} textarea`, prompt);
      await askReady();
      await click('#local-assistant-ask');
    };
    await verifyFailedTurns({
      page, ask, profiles, operationId:failedOperationId, profileName:failedOperationName,
      failStream:(rawError, trailingText) => failingResponse.end([
        ...trailingText.map(content => JSON.stringify({ message: { role: 'assistant', content }, done: false })),
        rawError, '',
      ].join('\n')),
      checkFixture:() => { if (fixtureError) throw fixtureError; },
    });
    await ask('Check the assistant tool catalogue');
    await until(() => {
      if (fixtureError) throw fixtureError;
      return turnOutcome(page, 'completed', 'Check the assistant tool catalogue');
    });
    await verifyInvalidMediaFailure(page, ask, () => { if (fixtureError) throw fixtureError; });
    const disabled = await writeSettings(writer, { enabled: false });
    assert.equal(disabled.structuredContent.data.revision, 2);
    assert.equal(disabled.structuredContent.data.settings.enabled, false);
    const stillSelected = await selection();
    assert.equal(stillSelected.provider, 'ollama');
    await until(() => page.evaluate("!!document.querySelector('#assistant-drawer-toggle')"));
    await click('#assistant-drawer-toggle');
    await until(() => page.evaluate("document.querySelector('#assistant-drawer')?.textContent.includes('Set up and test Ollama')"));
    assert.equal(await page.evaluate("!!document.querySelector('#local-assistant-ask')"), false);
    await assert.rejects(() => invoke('mcp_assistant_ask', {
      requestId: randomUUID(), selectionRevision: stillSelected.selectionRevision,
      expectedRevision: disabled.structuredContent.data.revision, prompt: 'This must not run',
    }), /Enable the local assistant|Set up and test Ollama/i);
    await input('#assistant-provider', 'off', 'change');
    await click('#assistant-provider-save');
    const off = await until(selection, value => value.provider === 'off');
    assert.equal(off.selectionRevision, stillSelected.selectionRevision + 1);
    await until(() => page.evaluate("!document.querySelector('#assistant-drawer-toggle')"));
    assert.equal(requests, 26);
  } finally {
    await Promise.allSettled(clients.map(client => client.close()));
    page?.close();
    fixture.closeAllConnections();
    await new Promise(resolve => fixture.close(resolve));
  }
});

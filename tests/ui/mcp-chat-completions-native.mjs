import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { resolve } from 'node:path';
import test from 'node:test';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { nativePage, until } from '../../scripts/reactive/cdp.mjs';
import { checkConversationProviderInput, handleOwnedAnswer, verifyOwnedConversation } from './mcp-assistant-conversation.mjs';
import { verifyApiDraftProbe } from './mcp-api-draft-probe.mjs';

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

function completeTool(response, id, name, args) {
  const encoded = JSON.stringify(args);
  const boundary = Math.max(1, Math.floor(encoded.length / 2));
  response.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
  for (const delta of [
    { role: 'assistant', tool_calls: [{ index: 0, id, type: 'function', function: { name, arguments: encoded.slice(0, boundary) } }] },
    { tool_calls: [{ index: 0, function: { arguments: encoded.slice(boundary) } }] },
  ]) {
    response.write('data: ' + JSON.stringify({ choices: [{ index: 0, delta, finish_reason: null }] }) + '\r\n\r\n');
  }
  response.end('data: ' + JSON.stringify({ choices: [{ index: 0, delta: {}, finish_reason: 'tool_calls' }] }) + '\r\n\r\ndata: [DONE]\r\n\r\n');
}

function toolResult(body, callId) {
  const result = body.messages.findLast(message => message.role === 'tool');
  assert.equal(result?.tool_call_id, callId, 'Tool results must retain the exact provider call ID.');
  const assistant = body.messages.findLast(message => message.role === 'assistant' && message.tool_calls?.length);
  assert.equal(assistant.tool_calls[0].id, callId);
  assert.equal(typeof assistant.tool_calls[0].function.arguments, 'string');
  return JSON.parse(result.content);
}

function completeText(response, content) {
  response.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
  response.end('data: ' + JSON.stringify({ choices: [{ index: 0, delta: { content }, finish_reason: 'stop' }] })
    + '\r\n\r\ndata: [DONE]\r\n\r\n');
}

test('running Cockpit tests an API connection using a transient key and a fragmented tool call', {
  skip: process.env.OSG_MCP_CHAT_COMPLETIONS !== '1', timeout: 60000,
}, async () => {
  assert.ok(process.env.OSG_SQLITE_DATABASE, 'Use an isolated native database.');
  const fixtureKey = `loopback-fixture-${randomUUID()}`;
  const draftKey = `loopback-draft-${randomUUID()}`, draftModel = 'unsaved-draft-model';
  const operationId = randomUUID(), lateId = randomUUID(), approvalId = randomUUID();
  const profileName = 'API assistant acceptance ' + operationId.slice(0, 8);
  const lateName = 'Fenced API assistant ' + lateId.slice(0, 8);
  const mutation = randomUUID(), ownedName = 'MCP conversation ' + mutation.slice(0, 8);
  let page, received, enrollmentResponse, fixtureError, attempts = 0;
  let chatRequests = 0, finishingResponse, lateResponse, savedProfile, ownedResponse, ownedStoppedResponse, ownedClearResponse, ownedRequests = 0;
  const clients = [];
  const fixture = createServer(async (request, response) => {
    try {
      assert.equal(request.method, 'POST');
      const testingDraft = request.url === '/draft/chat/completions';
      assert.equal(request.url, testingDraft ? '/draft/chat/completions' : '/v1/chat/completions');
      assert.equal(request.headers.authorization, `Bearer ${testingDraft ? draftKey : fixtureKey}`);
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const modelInput = Buffer.concat(chunks).toString();
      assert.ok(!modelInput.includes(fixtureKey) && !modelInput.includes(draftKey));
      const body = JSON.parse(modelInput);
      assert.equal(body.model, testingDraft ? draftModel : model);
      assert.equal(body.stream, true);
      if (testingDraft) assert.deepEqual(body.tools.map(item => item.function.name), [tool]);
      if (!body.tools.some(item => item.function.name === tool)) {
        const offered = body.tools.map(item => item.function.name);
        assert.ok(offered.includes('cockpit_tools'));
        const prompt = body.messages.findLast(message => message.role === 'user')?.content;
        if (prompt?.startsWith('MCP owned ')) {
          ownedRequests++;
          if (prompt === 'MCP owned answer') {
            if (handleOwnedAnswer({ body, response, completeTool, toolResult, mutation, name: ownedName })) ownedResponse = response;
          } else {
            checkConversationProviderInput(body, prompt);
            if (prompt === 'MCP owned stop') ownedStoppedResponse = response;
            else if (prompt === 'MCP owned clear') ownedClearResponse = response;
            else if (prompt === 'MCP owned fresh') completeText(response, 'Fresh conversation.');
            else assert.fail('Unexpected owned assistant prompt.');
          }
          return;
        }
        switch (++chatRequests) {
          case 1:
            assert.equal(prompt, 'Create an API profile');
            assert.equal(offered.includes('profile_create'), false);
            completeTool(response, 'api_discover', 'cockpit_tools', { name: 'profile_create' });
            return;
          case 2:
            assert.equal(toolResult(body, 'api_discover').availableNextRound, 'profile_create');
            assert.ok(offered.includes('profile_create'));
            completeTool(response, 'api_create', 'profile_create', { operationId, name: profileName });
            return;
          case 3: {
            const created = toolResult(body, 'api_create');
            assert.equal(created.ok, true);
            assert.equal(created.data.document.name, profileName);
            savedProfile = created.data.document;
            completeTool(response, 'api_readback', 'profiles_list', {});
            return;
          }
          case 4: {
            const readback = toolResult(body, 'api_readback');
            assert.equal(readback.ok, true);
            assert.ok(readback.data.profiles.some(profile => profile.name === profileName));
            finishingResponse = response;
            return;
          }
          case 5:
            assert.equal(prompt, 'Fence this API turn');
            completeTool(response, 'api_late_discover', 'cockpit_tools', { name: 'profile_create' });
            return;
          case 6:
            assert.equal(toolResult(body, 'api_late_discover').availableNextRound, 'profile_create');
            assert.ok(offered.includes('profile_create'));
            lateResponse = response;
            return;
          case 7:
            assert.equal(prompt, 'Review deletion of the API profile');
            completeTool(response, 'api_delete_discover', 'cockpit_tools', { name: 'profile_delete' });
            return;
          case 8:
            assert.equal(toolResult(body, 'api_delete_discover').availableNextRound, 'profile_delete');
            completeTool(response, 'api_delete', 'profile_delete', {
              operationId: approvalId, id: savedProfile.id, expectedRevision: savedProfile.revision,
            });
            return;
          case 9:
            assert.equal(toolResult(body, 'api_delete').data.state, 'awaiting-approval');
            completeText(response, 'Awaiting your decision.');
            return;
          default:
            assert.fail('Unexpected API assistant round.');
        }
      }
      assert.equal(body.tools[0].function.name, tool);
      assert.equal(body.tool_choice.function.name, tool);
      if (++attempts === 1) {
        received = response;
      } else if (attempts === 2) {
        response.writeHead(401, { 'Content-Type': 'application/json' });
        response.end(JSON.stringify({ error: `sensitive fixture error ${fixtureKey}` }));
      } else if (attempts === 6) {
        enrollmentResponse = response;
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
    const fill = (selector, value, event = 'input') => page.evaluate(`(() => {
      const input = document.querySelector(${JSON.stringify(selector)});
      input.value = ${JSON.stringify(value)};
      input.dispatchEvent(new Event(${JSON.stringify(event)}, { bubbles: true }));
    })()`);
    const endpoint = `http://127.0.0.1:${fixture.address().port}/v1`;
    const selectionSettings = () => invoke('mcp_assistant_settings_get');
    assert.equal((await selectionSettings()).provider, 'off');
    const dock = '#assistant-drawer-toggle';
    assert.equal(await page.evaluate(`Boolean(document.querySelector('${dock}'))`), false);
    await fill('#assistant-provider', 'chatCompletions', 'change');
    await click('#assistant-provider-save');
    const setup = await until(selectionSettings, value => value.provider === 'chatCompletions');
    assert.equal(setup.ready, false);
    await until(() => page.evaluate(`document.querySelector('${dock}')?.textContent.includes('Setup required')`));
    await click(dock);
    await until(() => page.evaluate("document.querySelector('#assistant-drawer')?.textContent.includes('Save and test your API connection') && !document.querySelector('#local-assistant-ask') && document.activeElement?.getAttribute('aria-label') === 'Close assistant'"));
    await click(dock);
    await fill('#assistant-provider', 'off', 'change');
    await click('#assistant-provider-save');
    await until(selectionSettings, value => value.provider === 'off');
    assert.equal(attempts, 0, 'Selecting an unconfigured provider must not contact it.');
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
    for (const scope of ['read', 'write', 'other']) {
      const { settingsRevision } = await invoke('mcp_settings_get');
      credentials[scope] = await invoke('mcp_credential_create', {
        name: `API connection acceptance ${scope}`, scope: scope === 'other' ? 'write' : scope, expectedSettingsRevision: settingsRevision,
      });
    }
    const { port, settingsRevision } = await invoke('mcp_settings_get');
    const mcp = await invoke('mcp_settings_update', { settings: { enabled: true, port, expectedSettingsRevision: settingsRevision } });
    await until(async () => (await invoke('mcp_settings_get')).running);
    for (const scope of ['read', 'write', 'other']) {
      const client = new Client({ name: `API connection ${scope}`, version: '1.0.0' });
      clients.push(client);
      await client.connect(new StreamableHTTPClientTransport(new URL(mcp.endpoint), {
        requestInit: { headers: { Authorization: `Bearer ${credentials[scope].token}` } },
      }));
    }
    const [reader, writer, otherWriter] = clients;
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

    await fill('#assistant-provider', 'chatCompletions', 'change');
    await click('#assistant-provider-save');
    const selected = await until(() => invoke('mcp_assistant_settings_get'), value => value.provider === 'chatCompletions' && value.ready);
    await click('#assistant-drawer-toggle');
    await fill('#assistant-draft', 'Create an API profile');
    await click('#local-assistant-ask');
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(finishingResponse);
    });
    const profiles = async () => {
      const state = await invoke('gateway_request', { request: { command: 'profile_list', clientId: 'api-assistant-acceptance' } });
      assert.equal(state.ok, true, state.error);
      return state.state.profiles.profiles;
    };
    assert.equal((await profiles()).filter(profile => profile.name === profileName).length, 1);
    finishingResponse.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
    finishingResponse.write('data: ' + JSON.stringify({ choices: [{ index: 0, delta: { content: 'API profile ' }, finish_reason: null }] }) + '\r\n\r\n');
    await until(() => page.evaluate("document.querySelector('#assistant-streaming-text')?.textContent === 'API profile '"));
    finishingResponse.end('data: ' + JSON.stringify({ choices: [{ index: 0, delta: { content: 'created.' }, finish_reason: 'stop' }] }) + '\r\n\r\ndata: [DONE]\r\n\r\n');
    await until(() => page.evaluate("document.querySelector('[aria-label=\"Assistant response\"] .answer')?.textContent === 'API profile created.'"));
    const receipt = await page.evaluate("document.querySelector('[aria-label=\"Native operations\"] li')?.textContent");
    assert.match(receipt, /profile_create\s*completed/);
    assert.ok(receipt.includes(operationId));
    assert.equal(chatRequests, 4);
    await click('#assistant-drawer-toggle');

    await page.evaluate("(() => { window.__apiFenceDone = false; void window.__TAURI_INTERNALS__.invoke('mcp_assistant_ask', " + JSON.stringify({
      requestId: randomUUID(), selectionRevision: selected.selectionRevision,
      expectedRevision: selected.connectionRevision, prompt: 'Fence this API turn', history: [],
    }) + ").then(() => { window.__apiFenceDone = true; }, () => { window.__apiFenceDone = true; }); })()");
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(lateResponse);
    });
    await fill('#assistant-provider', 'off', 'change');
    await click('#assistant-provider-save');
    await until(() => invoke('mcp_assistant_settings_get'), value => value.provider === 'off');
    await until(() => page.evaluate("!document.querySelector('#assistant-drawer-toggle')"));
    await until(() => page.evaluate('window.__apiFenceDone'), Boolean, 5000);
    assert.equal(lateResponse.writableEnded, false, 'Switching Off must settle the Ask before the provider responds.');
    completeTool(lateResponse, 'api_late_create', 'profile_create', { operationId: lateId, name: lateName });
    assert.equal((await profiles()).some(profile => profile.name === lateName), false, 'Switching Off must fence late API tool calls.');
    const activeProvider = () => reader.callTool({ name: 'assistant_provider_get', arguments: {} });
    const selection = (await activeProvider()).structuredContent.data;
    assert.equal(selection.provider, 'off');
    const selectArgs = { provider: 'chatCompletions', expectedRevision: selection.selectionRevision, operationId: randomUUID() };
    const select = (client, args) => client.callTool({ name: 'assistant_provider_select', arguments: args });
    await assert.rejects(() => select(reader, selectArgs), /does not permit changes/i);
    const selectedViaMcp = (await select(writer, selectArgs)).structuredContent.data;
    assert.deepEqual((await activeProvider()).structuredContent.data, selectedViaMcp);
    assert.equal(selectedViaMcp.provider, 'chatCompletions');
    assert.equal(selectedViaMcp.ready, true);
    assert.equal(chatRequests, 6);
    await click('#assistant-drawer-toggle');
    await fill('#assistant-draft', 'Review deletion of the API profile');
    await click('#local-assistant-ask');
    await until(() => page.evaluate(`document.querySelector('#assistant-pending-approval')?.textContent.includes(${JSON.stringify(profileName)})`));
    assert.ok((await profiles()).some(profile => profile.name === profileName));
    await click('dialog.approval-review button[value="decline"]');
    await until(() => page.evaluate(`Boolean(document.querySelector('[data-operation-id="${approvalId}"][data-phase="rejected"]'))`));
    assert.ok((await profiles()).some(profile => profile.name === profileName), 'Declining an API tool proposal must preserve the native profile.');
    assert.equal(chatRequests, 9);
    await click('#assistant-drawer-toggle');

    await select(writer, { provider: 'off', expectedRevision: selectedViaMcp.selectionRevision, operationId: randomUUID() });
    const off = (await activeProvider()).structuredContent.data;
    const ownedSelection = (await select(writer, { provider: 'chatCompletions', expectedRevision: off.selectionRevision, operationId: randomUUID() })).structuredContent.data;
    const startTurn = (client, args) => client.callTool({ name: 'assistant_turn_start', arguments: args });
    const turnStatus = (client, requestId, afterSequence) => client.callTool({
      name: 'assistant_turn_status', arguments: { requestId, ...(afterSequence === undefined ? {} : { afterSequence }) },
    });
    const stopTurn = (client, requestId) => client.callTool({ name: 'assistant_turn_stop', arguments: { requestId } });
    const ownedArgs = { operationId: randomUUID(), selectionRevision: ownedSelection.selectionRevision, expectedRevision: ownedSelection.connectionRevision, prompt: 'MCP owned answer' };
    await assert.rejects(() => startTurn(reader, ownedArgs), /does not permit changes/i);
    const started = await startTurn(writer, ownedArgs);
    assert.equal(started.structuredContent.data.requestId, ownedArgs.operationId);
    assert.equal(started.structuredContent.data.conversationId, ownedArgs.operationId, 'The first accepted turn establishes an owned conversation.');
    await until(() => { if (fixtureError) throw fixtureError; return !!ownedResponse; });
    const running = (await turnStatus(writer, ownedArgs.operationId)).structuredContent.data;
    assert.equal(running.state, 'running');
    assert.deepEqual(running.progress.events.map(event => event.kind), ['round-started', 'tool-started', 'tool-finished', 'round-started']);
    assert.equal(running.progress.events[2].tool, 'cockpit_tools');
    assert.equal(running.progress.events[2].state, 'completed');
    assert.equal((await turnStatus(otherWriter, ownedArgs.operationId, 0)).structuredContent.ok, false, 'Another MCP client must not inspect an owned turn.');
    assert.equal((await stopTurn(otherWriter, ownedArgs.operationId)).structuredContent.ok, false, 'Another MCP client must not stop an owned turn.');
    assert.equal((await startTurn(writer, ownedArgs)).structuredContent.data.requestId, ownedArgs.operationId);
    assert.equal(ownedRequests, 3, 'Replaying a running turn must not repeat inference.');
    let progress = running.progress;
    while (progress.hasMore) progress = (await turnStatus(writer, ownedArgs.operationId, progress.nextSequence)).structuredContent.data.progress;
    ownedResponse.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
    const ownedChunk = (content, finish = null) =>
      'data: ' + JSON.stringify({ choices: [{ index: 0, delta: { content }, finish_reason: finish }] }) + '\r\n\r\n';
    ownedResponse.write(ownedChunk('MCP owned '));
    const live = await until(() => turnStatus(writer, ownedArgs.operationId, progress.nextSequence),
      result => result.structuredContent.data?.progress?.events.some(event => event.text === 'MCP owned '));
    assert.equal(live.structuredContent.data.state, 'running');
    assert.deepEqual(live.structuredContent.data.progress.events.map(event => event.text), ['MCP owned ']);
    assert.equal(ownedResponse.writableEnded, false, 'MCP must expose partial text before the provider finishes.');
    ownedResponse.end(ownedChunk('answer complete.', 'stop') + 'data: [DONE]\r\n\r\n');
    const completed = await until(() => turnStatus(writer, ownedArgs.operationId), result => result.structuredContent.data.state === 'completed');
    assert.equal(completed.structuredContent.data.answer.text, 'MCP owned answer complete.');
    assert.ok(!JSON.stringify(completed).includes(fixtureKey));
    await startTurn(writer, ownedArgs);
    assert.equal(ownedRequests, 3, 'Replaying a completed turn must not repeat inference.');
    const stoppedArgs = { ...ownedArgs, conversationId: ownedArgs.operationId, operationId: randomUUID(), prompt: 'MCP owned stop' };
    await startTurn(writer, stoppedArgs);
    await until(() => { if (fixtureError) throw fixtureError; return !!ownedStoppedResponse; });
    await stopTurn(writer, stoppedArgs.operationId);
    await until(() => turnStatus(writer, stoppedArgs.operationId), result => result.structuredContent.data.state === 'cancelled', 5000);
    assert.equal(ownedStoppedResponse.writableEnded, false, 'MCP Stop must settle its owned turn before the provider replies.');
    completeText(ownedStoppedResponse, 'Late MCP reply.');
    assert.equal((await turnStatus(writer, stoppedArgs.operationId)).structuredContent.data.state, 'cancelled');
    assert.equal(ownedRequests, 4);
    const assertFixtureHealthy = () => { if (fixtureError) throw fixtureError; };
    await verifyOwnedConversation({ writer, otherWriter, reader, ownedArgs, stoppedRequestId: stoppedArgs.operationId, mutation, startTurn, turnStatus, assertFixtureHealthy,
      getClearResponse: () => until(() => { assertFixtureHealthy(); return ownedClearResponse; }),
      finishClearResponse: response => completeText(response, 'Late cleared reply.') });
    assert.ok((await profiles()).some(profile => profile.name === ownedName), 'Clearing conversation context must preserve the committed native profile.');

    const remove = (client, args) => client.callTool({ name: 'assistant_api_connection_remove', arguments: args });
    const removeArgs = { expectedRevision: saved.revision, operationId: randomUUID() };
    const operationState = operationId => writer.callTool({ name: 'operation_status', arguments: { operationId } });
    await assert.rejects(() => remove(reader, removeArgs), /does not permit changes/i);
    const staleRemoval = await remove(writer, { expectedRevision: saved.revision + 1, operationId: randomUUID() });
    assert.equal(staleRemoval.structuredContent.ok, false);
    assert.deepEqual(await settings(), saved);
    const declined = await remove(writer, removeArgs);
    assert.equal(declined.structuredContent.data.state, 'awaiting-approval');
    const removalSummary = await until(() => page.evaluate("document.querySelector('dialog.approval-review[open]')?.textContent"));
    assert.ok(removalSummary.includes(model), 'Provider removal must describe the saved model.');
    assert.ok(!removalSummary.includes(fixtureKey));
    assert.ok(!removalSummary.includes(endpoint));
    assert.deepEqual(await settings(), saved, 'A pending removal must preserve the saved API connection.');
    await click('dialog.approval-review button[value="decline"]');
    await until(() => operationState(removeArgs.operationId), result => result.structuredContent.data.state === 'rejected');
    assert.deepEqual(await settings(), saved, 'Declining provider removal must preserve its key and revision.');

    const approvedRemovalArgs = { ...removeArgs, operationId: randomUUID() };
    const approvedRemoval = await remove(writer, approvedRemovalArgs);
    assert.equal(approvedRemoval.structuredContent.data.state, 'awaiting-approval');
    await until(() => page.evaluate("Boolean(document.querySelector('dialog.approval-review[open]'))"));
    await click('dialog.approval-review button[value="approve"]');
    await until(() => operationState(approvedRemovalArgs.operationId), result => result.structuredContent.data.state === 'completed');
    assert.deepEqual(await until(settings, value => value.revision === 2), { revision: 2, provider: null });
    await until(() => page.evaluate("!document.querySelector('[aria-label=\"Saved API provider\"]') && document.querySelector('#assistant-drawer-toggle')?.textContent.includes('Setup required')"));
    await click('#assistant-drawer-toggle');
    assert.ok(await page.evaluate("document.querySelector('#assistant-drawer')?.textContent.includes('Save and test your API connection') && !document.querySelector('#local-assistant-ask')"));
    await click('#assistant-drawer-toggle');
    const stale = await probe(writer, { ...probeArgs, operationId: randomUUID() });
    assert.equal(stale.structuredContent.ok, false);
    assert.equal(attempts, 5, 'Removed credentials must not reach the provider.');

    const enroll = (client, args) => client.callTool({ name: 'assistant_api_connection_enroll', arguments: args });
    const enrollArgs = { expectedRevision: 2, endpoint, model, operationId: randomUUID() };
    await assert.rejects(() => enroll(reader, enrollArgs), /does not permit changes/i);
    const injected = await enroll(writer, { ...enrollArgs, apiKey: fixtureKey });
    assert.equal(injected.structuredContent.ok, false, 'MCP enrollment must reject an API key in tool arguments.');
    assert.equal(attempts, 5);
    assert.equal(await page.evaluate("Boolean(document.querySelector('dialog.approval-review[open]'))"), false);
    const declinedEnrollment = await enroll(writer, enrollArgs);
    assert.equal(declinedEnrollment.structuredContent.data.state, 'awaiting-approval');
    const enrollmentSummary = await until(() => page.evaluate("document.querySelector('dialog.approval-review[open]')?.textContent"));
    assert.ok(enrollmentSummary.includes(endpoint), 'Enrollment must display the exact provider endpoint.');
    assert.ok(enrollmentSummary.includes(model));
    assert.ok(!enrollmentSummary.includes(fixtureKey));
    assert.equal(attempts, 5, 'Enrollment must wait for trusted local key entry before contacting the provider.');
    await click('dialog.approval-review button[value="decline"]');
    await until(() => operationState(enrollArgs.operationId), result => result.structuredContent.data.state === 'rejected');
    assert.deepEqual(await settings(), { revision: 2, provider: null }, 'Declining enrollment must preserve the previous provider revision.');

    const approvedEnrollmentArgs = { ...enrollArgs, operationId: randomUUID() };
    const approvedEnrollment = await enroll(writer, approvedEnrollmentArgs);
    assert.equal(approvedEnrollment.structuredContent.data.state, 'awaiting-approval');
    assert.deepEqual((await enroll(writer, approvedEnrollmentArgs)).structuredContent, approvedEnrollment.structuredContent);
    await until(() => page.evaluate("Boolean(document.querySelector('dialog.approval-review[open] input[type=password]'))"));
    assert.equal(await page.evaluate("document.querySelector('dialog.approval-review button[value=approve]').disabled"), true);
    await fill('dialog.approval-review input[type=password]', fixtureKey);
    await click('dialog.approval-review button[value="approve"]');
    await until(() => {
      if (fixtureError) throw fixtureError;
      return Boolean(enrollmentResponse);
    });
    assert.equal(await page.evaluate("document.querySelector('dialog.approval-review input[type=password]')?.value ?? ''"), '');
    assert.deepEqual(await settings(), { revision: 2, provider: null }, 'Enrollment must commit only after the provider probe succeeds.');
    assert.equal((await operationState(approvedEnrollmentArgs.operationId)).structuredContent.data.state, 'executing');
    completeProbe(enrollmentResponse);
    const enrolledReceipt = await until(() => operationState(approvedEnrollmentArgs.operationId), result => result.structuredContent.data.state === 'completed');
    assert.ok(!JSON.stringify(enrolledReceipt).includes(fixtureKey), 'Enrollment receipts must exclude the trusted local API key.');
    const replacement = await until(settings, value => value.revision === 3);
    assert.deepEqual(replacement, { revision: 3, provider: { endpoint, model } });
    const replayedEnrollment = await enroll(writer, approvedEnrollmentArgs);
    assert.equal(replayedEnrollment.structuredContent.ok, true);
    assert.ok(!JSON.stringify(replayedEnrollment).includes(fixtureKey));
    assert.equal(attempts, 6, 'Replaying approved enrollment must not repeat provider usage.');
    const replayedRemoval = await remove(writer, approvedRemovalArgs);
    assert.equal(replayedRemoval.structuredContent.ok, true);
    assert.equal((await operationState(approvedRemovalArgs.operationId)).structuredContent.data.state, 'completed');
    assert.deepEqual(await settings(), replacement, 'Replaying approved removal must preserve a replacement provider.');
    assert.equal(await page.evaluate("Boolean(document.querySelector('dialog.approval-review[open]'))"), false);
    assert.ok((await writer.listTools()).tools.some(tool => tool.name === 'assistant_api_connection_probe_draft'), 'MCP must offer a trusted test for an unsaved API connection.');
    await verifyApiDraftProbe({ writer, reader, page, endpoint: new URL('/draft', endpoint).href, model: draftModel,
      fixtureKey: draftKey, settings, click, fill, attempts: () => attempts, operationState });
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
    assert.equal(attempts, 7, 'Recovering a damaged credential must not contact the provider.');
    assert.ifError(fixtureError);
  } finally {
    await Promise.allSettled(clients.map(client => client.close()));
    received?.end();
    enrollmentResponse?.end();
    finishingResponse?.end();
    lateResponse?.end();
    ownedResponse?.end();
    ownedStoppedResponse?.end();
    ownedClearResponse?.end();
    fixture.closeAllConnections();
    await new Promise(resolve => fixture.close(resolve));
    page?.close();
  }
});

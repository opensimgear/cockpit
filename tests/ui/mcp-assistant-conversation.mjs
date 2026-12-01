import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { until } from '../../scripts/reactive/cdp.mjs';

const getConversation = (client, args) => client.callTool({
  name: 'assistant_conversation_get', arguments: args,
});
const clearConversation = (client, args) => client.callTool({
  name: 'assistant_conversation_clear', arguments: args,
});

export function checkConversationProviderInput(body, prompt) {
  const expected = prompt === 'MCP owned fresh' ? [] : [
    { role: 'user', content: 'MCP owned answer' },
    { role: 'assistant', content: 'MCP owned answer complete.' },
  ];
  assert.deepEqual(body.messages.slice(1, -1), expected, 'Only completed plain-text pairs from this conversation may reach the provider.');
}

export function handleOwnedAnswer({ body, response, completeTool, toolResult, mutation, name }) {
  const previous = body.messages.findLast(message => message.role === 'tool')?.tool_call_id;
  if (!previous) {
    completeTool(response, 'owned_discover', 'cockpit_tools', { name: 'profile_create' });
    return false;
  }
  if (previous === 'owned_discover') {
    assert.equal(toolResult(body, previous).availableNextRound, 'profile_create');
    completeTool(response, 'owned_create', 'profile_create', { operationId: mutation, name });
    return false;
  }
  assert.equal(previous, 'owned_create');
  const created = toolResult(body, previous);
  assert.equal(created.ok, true);
  assert.equal(created.data.document.name, name);
  return true;
}

export async function verifyOwnedProgress({writer, turnStatus, request, mutation, response, profileName}) {
  const status = async after => (await turnStatus(writer, request, after)).structuredContent.data;
  const running = await status();
  assert.equal(running.state, 'running');
  assert.deepEqual(running.progress.events.map(event => event.kind),
    ['round-started', 'tool-started', 'tool-finished', 'round-started']);
  assert.equal(running.progress.events[2].tool, 'cockpit_tools');
  assert.equal(running.progress.events[2].state, 'completed');
  assert.equal(running.progress.events[2].operationId, undefined);
  let progress = running.progress;
  const events = [...progress.events];
  while (progress.hasMore) {
    progress = (await status(progress.nextSequence)).progress;
    events.push(...progress.events);
  }
  const finished = events.find(event => event.kind === 'tool-finished' && event.tool === 'profile_create');
  assert.equal(finished?.operationId, mutation, 'MCP progress identifies the owned receipt before the provider replies.');
  assert.equal(finished.state, 'completed');

  response.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
  const chunk = (content, finish = null) =>
    'data: ' + JSON.stringify({ choices: [{ index: 0, delta: { content }, finish_reason: finish }] }) + '\r\n\r\n';
  response.write(chunk('MCP owned '));
  const live = await until(() => status(progress.nextSequence),
    current => current.progress.events.some(event => event.text === 'MCP owned '));
  assert.equal(live.state, 'running');
  assert.deepEqual(live.progress.events.map(event => event.text), ['MCP owned ']);
  assert.equal(response.writableEnded, false, 'MCP must expose partial text before the provider finishes.');
  response.end(chunk('answer complete.', 'stop') + 'data: [DONE]\r\n\r\n');
  const completed = await until(() => status(), current => current.state === 'completed');
  assert.equal(completed.answer.text, 'MCP owned answer complete.');
  const receipt = completed.answer.operations.find(operation => operation.operationId === mutation);
  assert.ok(receipt?.profileId);
  const saved = await writer.callTool({ name: 'profile_get', arguments: { id: receipt.profileId } });
  assert.equal(saved.structuredContent.data.document.name, profileName);
  return completed;
}

export async function publishPartialReply(response, status) {
  response.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8' });
  response.write('data: ' + JSON.stringify({
    choices: [{ index: 0, delta: { content: 'Provider is still responding.' }, finish_reason: null }],
  }) + '\n\n');
  await until(status, result => result.structuredContent.data.progress.events.some(
    event => event.text === 'Provider is still responding.'));
}

export async function verifyOwnedConversation({
  writer,
  otherWriter,
  reader,
  ownedArgs,
  stoppedRequestId,
  mutation,
  startTurn,
  turnStatus,
  getClearResponse,
  finishClearResponse,
  assertFixtureHealthy,
}) {
  const conversationId = ownedArgs.operationId;
  const revision = {
    selectionRevision: ownedArgs.selectionRevision,
    expectedRevision: ownedArgs.expectedRevision,
    conversationId,
  };
  const existing = (await getConversation(writer, revision)).structuredContent;
  assert.equal(existing.ok, true);
  assert.equal(existing.data.conversationId, conversationId);
  assert.deepEqual(existing.data.turns.map(turn => [turn.requestId, turn.state]), [
    [ownedArgs.operationId, 'completed'],
    [stoppedRequestId, 'cancelled'],
  ]);
  assert.equal(existing.data.turns[0].text, 'MCP owned answer complete.');

  assert.equal((await getConversation(otherWriter, revision)).structuredContent.ok, false);
  assert.equal((await clearConversation(otherWriter, revision)).structuredContent.ok, false);
  assert.equal((await getConversation(writer, { ...revision, expectedRevision: revision.expectedRevision + 1 })).structuredContent.ok, false);
  await assert.rejects(() => clearConversation(reader, revision), /does not permit changes/i);
  const continuationId = randomUUID();
  const continuation = {
    ...ownedArgs,
    conversationId,
    operationId: continuationId,
    prompt: 'MCP owned clear',
  };
  const started = (await startTurn(writer, continuation)).structuredContent;
  assert.equal(started.ok, true);
  assert.equal(started.data.conversationId, conversationId);
  assert.equal((await getConversation(writer, revision)).structuredContent.data.turns.at(-1).state, 'running');
  assert.equal((await startTurn(otherWriter, { ...continuation, operationId: randomUUID() })).structuredContent.ok, false);
  const heldResponse = await getClearResponse();
  await assertFixtureHealthy();
  assert.equal(heldResponse.writableEnded, false);

  const clearResult = (await clearConversation(writer, revision)).structuredContent;
  assert.equal(clearResult.ok, true);
  assert.equal(clearResult.data.conversationId, conversationId);
  assert.equal(clearResult.data.state, 'cleared');
  assert.deepEqual(clearResult.data.receiptRequestIds, [ownedArgs.operationId, stoppedRequestId, continuationId]);
  assert.deepEqual((await clearConversation(writer, revision)).structuredContent, clearResult);

  const settled = await until(
    () => turnStatus(writer, continuationId),
    response => response.structuredContent.data.state === 'cancelled',
  );
  assert.equal(settled.structuredContent.data.conversationCleared, true);
  assert.deepEqual(settled.structuredContent.data.progress.events, []);
  assert.equal(heldResponse.writableEnded, false, 'Clear must settle the active turn before the provider replies.');
  await finishClearResponse(heldResponse);
  await assertFixtureHealthy();
  const finalStatus = (await turnStatus(writer, continuationId)).structuredContent.data;
  assert.equal(finalStatus.state, 'cancelled');
  assert.equal(finalStatus.conversationCleared, true);
  assert.deepEqual(finalStatus.progress.events, []);
  assert.equal((await getConversation(writer, revision)).structuredContent.ok, false);
  const cleared = (await turnStatus(writer, ownedArgs.operationId)).structuredContent.data;
  assert.equal(cleared.conversationCleared, true);
  assert.equal(cleared.answer.text, undefined);
  assert.ok(cleared.answer.operations.some(operation => operation.tool === 'profile_create'
    && operation.operationId === mutation && operation.state === 'completed'));
  assert.deepEqual(cleared.progress.events, []);
  assert.equal((await startTurn(writer, ownedArgs)).structuredContent.ok, false);
  assert.equal((await startTurn(writer, { ...continuation, operationId: randomUUID() })).structuredContent.ok, false);

  const freshArgs = {
    ...ownedArgs,
    operationId: randomUUID(),
    prompt: 'MCP owned fresh',
  };
  delete freshArgs.conversationId;
  const fresh = (await startTurn(writer, freshArgs)).structuredContent;
  assert.equal(fresh.ok, true);
  assert.notEqual(fresh.data.conversationId, conversationId);
  assert.equal(fresh.data.conversationId, freshArgs.operationId);
  const freshConversation = (await getConversation(writer, {
    ...revision,
    conversationId: fresh.data.conversationId,
  })).structuredContent.data;
  assert.deepEqual(freshConversation.turns.map(turn => turn.requestId), [freshArgs.operationId]);
  const finished = await until(() => turnStatus(writer, freshArgs.operationId),
    response => response.structuredContent.data.state === 'completed');
  assert.equal(finished.structuredContent.data.answer.text, 'Fresh conversation.');
}

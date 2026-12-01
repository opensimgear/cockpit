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

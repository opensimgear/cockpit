import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { until } from '../../scripts/reactive/cdp.mjs';

const decode = reply => reply.structuredContent
  ?? JSON.parse(reply.content.find(part => part.type === 'text').text);

export async function verifyExternalMcpReadWhileAssistantOff(client) {
  assert.ok((await client.listTools()).tools.some(tool => tool.name === 'profiles_list'));
  const reply = await client.callTool({ name: 'profiles_list', arguments: { limit: 1 } });
  assert.equal(reply.isError ?? false, false);
  assert.equal(decode(reply).ok, true);
}

export async function verifyExternalMcpRequiresApprovalUnderYolo({ invoke, client }) {
  const preferences = await invoke('persistence_ui_read');
  assert.equal(preferences.entries['assistant-permission-mode']?.value, 'yolo',
    'The persisted Assistant permission mode must be Yolo for this cross-path check.');
  const assistant = await invoke('mcp_assistant_settings_get');
  assert.ok(assistant.provider && assistant.provider !== 'off',
    'Keep a verified controlled Assistant provider active while testing the external client.');

  const clientId = 'external-mcp-yolo-approval-fixture';
  const created = await invoke('gateway_request', { request: {
    command: 'profile_create', clientId, name: `Yolo boundary ${randomUUID()}`,
  } });
  assert.equal(created.ok, true, JSON.stringify(created.error));
  const profile = created.state.profiles.document;
  const operationId = randomUUID();
  let pending = false;
  try {
    const request = {
      operationId, id: profile.id, expectedRevision: profile.revision,
    };
    const review = decode(await client.callTool({ name: 'profile_delete', arguments: request }));
    assert.equal(review.data?.state, 'awaiting-approval', JSON.stringify(review));
    pending = true;
    const nativeReview = await until(() => invoke('mcp_approval_review'),
      current => current?.proposalId === review.data.proposalId);
    assert.equal(nativeReview.proposalId, review.data.proposalId);

    const status = decode(await client.callTool({ name: 'operation_status', arguments: { operationId } }));
    assert.equal(status.data?.state, 'awaiting-approval', JSON.stringify(status));
    assert.equal(status.data?.proposalId, review.data.proposalId);
    const unchanged = await invoke('gateway_request', { request: {
      command: 'profile_get', clientId, id: profile.id,
    } });
    assert.equal(unchanged.ok, true, JSON.stringify(unchanged.error));
    assert.equal(unchanged.state.profiles.document.revision, profile.revision,
      'External MCP must not delete the profile under the Assistant Yolo setting.');

    const cancelled = decode(await client.callTool({ name: 'operation_cancel', arguments: { operationId } }));
    assert.equal(cancelled.data?.state, 'cancelled', JSON.stringify(cancelled));
    pending = false;
    const afterCancel = await invoke('gateway_request', { request: {
      command: 'profile_get', clientId, id: profile.id,
    } });
    assert.equal(afterCancel.ok, true, JSON.stringify(afterCancel.error));
    assert.equal(afterCancel.state.profiles.document.revision, profile.revision);
  } finally {
    if (pending) await client.callTool({ name: 'operation_cancel', arguments: { operationId } }).catch(() => {});
    await invoke('gateway_request', { request: {
      command: 'profile_delete', clientId, id: profile.id, expectedRevision: profile.revision,
    } }).catch(() => {});
  }
}

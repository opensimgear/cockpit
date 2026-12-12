import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { until } from '../../../scripts/reactive/cdp.mjs';

// Observe real per-target commits in a disposable process. The exact prefix
// depends on scheduling: a target already dispatched can still finish.
export async function verifyCancelledCleanup({ invoke, call, seed }) {
  const preferences = async (command, fields = {}) => {
    const reply = await invoke('gateway_request', {
      request:{ command, key:'remembered', clientId:'trusted-cancellation-fixture', ...fields },
    });
    assert.equal(reply.ok, true, reply.error);
    return reply.state.uiPreferences;
  };
  const read = () => preferences('ui_preferences_get');
  const initial = await read();
  const records = Array.from({ length:48 }, (_, index) => ({
    ...seed, id:'history:' + randomUUID(), name:'Offline cancellation fixture ' + index,
  }));
  await preferences('ui_preferences_save', {
    expectedRevision:initial.revision,
    value:{ ...initial.value, components:[...initial.value.components, ...records] },
  });
  const preview = await call('devices_cleanup_preview', {
    targets:records.map(({ id }) => ({ kind:'remembered', id })),
  });
  assert.equal(preview.ok, true, JSON.stringify(preview.error));
  assert.ok(preview.data.targets.every(item => item.eligible));
  const ids = preview.data.targets.map(item => item.id);
  const operation = { operationId:randomUUID() };
  const args = { ...operation, expectedActiveOwner:null, selectedIds:ids,
    previewId:preview.data.previewId, previewHash:preview.data.previewHash };
  const pending = await call('devices_cleanup_apply', args);
  assert.equal(pending.data?.state, 'awaiting-approval', JSON.stringify(pending.error));
  const review = await until(() => invoke('mcp_approval_review'),
    current => current?.proposalId === pending.data.proposalId);
  const status = () => call('operation_status', operation);
  const cancelAfterCommit = async () => {
    const deadline = Date.now() + 15000;
    while (Date.now() < deadline) {
      const current = await status();
      assert.ok(['awaiting-approval','executing'].includes(current.data?.state),
        'The batch finished before cancellation could be tested');
      if (!current.data.cleanup?.receipts.length) continue;
      assert.equal(current.data.cleanup.receipts[0].state, 'removed');
      const cancel = await call('operation_cancel', operation);
      assert.equal(cancel.data?.cleanup?.cancellationRequested, true);
      return;
    }
    assert.fail('No committed target was visible during execution');
  };
  await Promise.all([
    invoke('mcp_approval_respond', { proposalId:review.proposalId, approved:true, password:null }),
    cancelAfterCommit(),
  ]);
  const terminal = await until(status, row => row.data?.state !== 'executing');
  assert.equal(terminal.data.state, 'cancelled');
  const result = terminal.data.result;
  const count = result.data.removedCount;
  assert.ok(count > 0 && count < ids.length, 'Cancellation must retain a nonempty committed prefix and a pending suffix');
  assert.deepEqual(result.data.receipts, ids.map((id, index) => ({ id, state:index < count ? 'removed' : 'cancelled' })));
  assert.deepEqual(await call('devices_cleanup_apply', args), result);
  const checkInventory = async () => {
    const inventory = (await read()).value.components.map(item => item.id);
    assert.deepEqual(records.map(row => inventory.includes(row.id)), records.map((_, index) => index >= count));
  };
  await checkInventory();
  console.log(JSON.stringify({ cancelledCleanup:{ removed:count, cancelled:ids.length - count } }));
  return async restarted => {
    assert.deepEqual((await restarted('operation_status', operation)).data.result, result);
    assert.deepEqual(await restarted('devices_cleanup_apply', args), result);
    await checkInventory();
  };
}

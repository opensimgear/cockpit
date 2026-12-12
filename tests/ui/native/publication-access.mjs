import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {readFile} from 'node:fs/promises';
import {until} from '../../../scripts/reactive/cdp.mjs';

// Use a disposable paired peer. No controller, desktop input or production
// credential is needed to exercise the SDK, native desktop and saved host.
export async function verifyPublicationAccess({call, invoke, inventory, companionId}) {
  const path = new URL('../../../scripts/fixtures/compiled-flight-publication.json', import.meta.url);
  const fixture = JSON.parse(await readFile(path, 'utf8'));
  const bytes = Buffer.from(JSON.stringify(fixture));
  const upload = async () => {
    const begun = await call('companion_publish_begin', {size:bytes.length, operationId:randomUUID()});
    assert.equal(begun.ok, true, JSON.stringify(begun.error));
    const {uploadId} = begun.data;
    for (let offset=0; offset<bytes.length; offset+=8192) {
      const base64 = bytes.subarray(offset, offset+8192).toString('base64');
      const chunk = await call('companion_publish_chunk', {uploadId,offset,base64,operationId:randomUUID()});
      assert.equal(chunk.ok, true, JSON.stringify(chunk.error));
    }
    return uploadId;
  };
  const save = args => call('companion_publish_commit', args);
  const host = async () => (await inventory()).host;
  const select = async companionIds => ({
    operationId:randomUUID(), uploadId:await upload(), saveAsLatest:true,
    selection:{expectedHostToken:(await host()).snapshotToken,companionIds},
  });
  const decide = async (proposal, approved) => {
    const review = await until(() => invoke('mcp_approval_review'),
      current => current?.proposalId === proposal.proposalId);
    await invoke('mcp_approval_respond', {proposalId:review.proposalId,approved,password:null});
  };
  const review = async (args, approved) => {
    const before = await host();
    const pending = await save(args);
    assert.equal(pending.data?.state, 'awaiting-approval', JSON.stringify(pending.error));
    assert.deepEqual(await save(args), pending);
    assert.equal((await host()).snapshotToken, before.snapshotToken);
    assert.deepEqual((await host()).instances, before.instances);
    await decide(pending.data, approved);
    const completed = await until(() => call('operation_status', {operationId:args.operationId}),
      current => !['awaiting-approval','executing'].includes(current?.data?.state));
    if (!approved) {
      assert.equal((await save(args)).error?.code, 'approval_rejected');
      assert.equal((await host()).snapshotToken, before.snapshotToken);
      return;
    }
    assert.equal(completed.data?.state, 'completed', JSON.stringify(completed.error));
    const receipt = await save(args);
    assert.equal(receipt.data?.selectionCommitted, true, JSON.stringify(receipt.error));
    assert.deepEqual(receipt.data.host.instances, (await host()).instances);
    assert.deepEqual(await save(args), receipt);
  };
  const unchanged = async args => {
    const committed = await save(args);
    assert.equal(committed.data?.selectionCommitted, true, JSON.stringify(committed.error));
    assert.equal(committed.data.panelSaved.publicationHash, fixture.publicationHash);
    assert.deepEqual(committed.data.host.instances, (await host()).instances);
    assert.deepEqual(await save(args), committed);
  };

  await unchanged(await select([]));
  const directId = randomUUID();
  const direct = await call('companion_assign', {
    operationId:directId, companionId, instanceId:'publication-access-check',
    publicationHash:fixture.publicationHash, expectedHostToken:(await host()).snapshotToken,
  });
  assert.equal(direct.data?.state, 'awaiting-approval', JSON.stringify(direct.error));
  await decide(direct.data, false);
  await until(() => call('operation_status', {operationId:directId}),
    result => result?.data?.result?.error?.code === 'approval_rejected');
  const assigned = async () => (await host()).instances.some(row => row.companionId === companionId);
  assert.equal(await assigned(), false);
  const add = await select([companionId]);
  await review(add, false);
  assert.equal(await assigned(), false);
  await review({...add,operationId:randomUUID()}, true);
  assert.equal(await assigned(), true);
  await unchanged(await select([companionId]));
  await unchanged(await select(undefined));
  assert.equal(await assigned(), true);
  await review(await select([]), true);
  assert.equal(await assigned(), false);
}

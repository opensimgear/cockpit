import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { until } from '../../scripts/reactive/cdp.mjs';
import { loadModules } from '../../src/lib/test-module-loader.mjs';

// Use an output-free copy of Default and a mandatory, deliberately unassigned
// input. A genuine activation preflight must fail after the editor commits.
export async function verifyMountedActiveSave({ writer, reader, call, id, revision }) {
  const ok = async (client, tool, args = {}) => {
    const reply = await call(client, tool, args);
    assert.equal(reply.ok, true, tool + ': ' + JSON.stringify(reply.error));
    return reply.data;
  };
  const mutation = fields => ({ ...fields, operationId: randomUUID() });
  const current = async () => (await ok(reader, 'profile_status')).profileSession;
  const saved = async () => (await ok(reader, 'profile_get', { id })).document;
  assert.equal((await current()).owner, null);
  await ok(writer, 'profile_apply', mutation({ id, expectedRevision: revision, expectedActiveOwner: null }));
  try {
    const original = await until(current, session => session.owner?.profileId === id);
    assert.equal(original.owner.profileRevision, revision);
    const prepared = await ok(writer, 'profile_prepare_changes', {
      profileId: id, expectedRevision: revision, edits: [{ kind:'set_name', name:'Prepared active fixture' }],
    });
    assert.equal((await saved()).revision, revision);
    await ok(writer, 'profile_save_prepared', mutation({ draftId:prepared.draftId }));
    const persisted = await saved();
    assert.equal(persisted.revision, revision + 1);
    assert.equal(persisted.name, 'Prepared active fixture');
    assert.deepEqual((await current()).owner, original.owner);

    const editor = await ok(writer, 'profile_editor_begin', mutation({
      binding:'visible-editor', source:{ kind:'saved', profileId:id, expectedRevision:persisted.revision },
      expectedEditor:null,
    }));
    const { sessionId, editorId } = editor;
    const { processingTemplate } = (await loadModules(['./profile-processing'])).get('./profile-processing');
    const input = {
      id:'required-fixture', name:'Absent fixture source', kind:'device', required:true,
      ports:[{ id:'button', name:'Button', direction:'output', contract:processingTemplate('tap', 'fixture-tap').inputs[0].contract }],
    };
    const changed = await ok(writer, 'profile_editor_change', mutation({
      sessionId, expectedEditorRevision:editor.editorRevision, edits:[{ kind:'upsert_resource', resource:input }],
    }));
    const args = mutation({
      sessionId, editorId, expectedEditorRevision:changed.editorRevision,
      expectedSavedRevision:persisted.revision, expectedActiveOwner:original.owner, apply:'replace-own-active',
    });
    const committed = await ok(writer, 'profile_editor_save', args);
    assert.deepEqual(committed.effects, { saved:true, applied:false });
    assert.equal(committed.saveApplication.state, 'failed');
    assert.match(committed.saveApplication.error, /mandatory|unavailable|unassigned/i);
    assert.equal(committed.baseRevision, persisted.revision + 1);
    const failed = await saved();
    assert.equal(failed.revision, committed.baseRevision);
    assert.ok(failed.resources.some(row => row.id === input.id && row.required));
    assert.deepEqual((await current()).owner, original.owner);
    assert.deepEqual(await ok(writer, 'profile_editor_save', args), committed);
    assert.equal((await saved()).revision, committed.baseRevision);
    const afterFailure = await ok(reader, 'profile_editor_status');
    assert.equal(afterFailure.dirty, false);
    assert.equal(afterFailure.baseRevision, committed.baseRevision);
    assert.equal(afterFailure.editorId, editorId);

    // Saving a repaired draft must replace the old applied revision once.
    const repaired = await ok(writer, 'profile_editor_change', mutation({
      sessionId, expectedEditorRevision:afterFailure.editorRevision,
      document:{ ...persisted, revision:committed.baseRevision }, assignments:[],
    }));
    const replacement = await ok(writer, 'profile_editor_save', mutation({
      ...args, expectedEditorRevision:repaired.editorRevision, expectedSavedRevision:committed.baseRevision,
    }));
    assert.deepEqual(replacement.effects, { saved:true, applied:true });
    const active = await current();
    assert.equal(active.owner.profileRevision, replacement.baseRevision);
    assert.notEqual(active.owner.generation, original.owner.generation);
    assert.equal((await saved()).revision, replacement.baseRevision);
    console.log(JSON.stringify({ activeSave:{
      original:revision, prepared:persisted.revision, failedApplication:committed.baseRevision,
      preservedOwner:true, repaired:replacement.baseRevision,
    } }));
    await ok(writer, 'profile_editor_discard', mutation({
      sessionId, expectedEditorRevision:replacement.editorRevision,
    }));
  } finally {
    await ok(writer, 'profile_stop', mutation({}));
  }
  assert.equal((await current()).owner, null);
}

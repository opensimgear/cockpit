import assert from 'node:assert/strict';
import test from 'node:test';
import { loadModules } from './test-module-loader.mjs';

const { openProfileEditor } = await loadModules(['./profile-editor-open']).then(modules => modules.get('./profile-editor-open'));
const editor = { editorId: 'old-editor', editorRevision: 4 };
const snapshot = { editorId: 'new-editor', editorRevision: 1, profileId: 'profile-1', baseRevision: null, dirty: true, busy: false, readOnly: false, conflict: false, canUndo: false, canRedo: false };
const ticket = { requestId: 'request-1', source: { kind: 'blank', name: 'New profile' }, expectedEditor: editor };
const ready = () => ({ route: 'profiles/profile-1', visibleEditor: editor, protectedEditors: ['hidden-editor'], dirty: false, busy: false });
const confirmed = { profiles: [], readOnly: false };

test('confirms exact visible editor and hidden protected IDs before synchronous commit', async () => {
  const calls = [];
  const result = await openProfileEditor(ticket, {
    capture: ready,
    confirm: async value => { calls.push(value); return confirmed; },
    commit: (source, value) => { calls.push(['commit', source, value]); return snapshot; },
  });
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [{ requestId: 'request-1', visibleEditor: editor, protectedEditors: ['hidden-editor'] }, ['commit', ticket.source, confirmed]]);
  assert.equal(result.editorId, 'new-editor');
});

test('rejects dirty or busy hidden editor before native confirmation', async () => {
  for (const patch of [{ dirty: true }, { busy: true }]) {
    let confirmedCalls = 0;
    await assert.rejects(openProfileEditor(ticket, {
      capture: () => ({ ...ready(), ...patch }),
      confirm: async () => { confirmedCalls++; return confirmed; },
      commit: () => snapshot,
    }), /unsaved changes or is busy/);
    assert.equal(confirmedCalls, 0);
  }
});

test('rejects a changed route or editor after asynchronous confirmation without committing', async () => {
  let state = ready(), commits = 0;
  await assert.rejects(openProfileEditor(ticket, {
    capture: () => state,
    confirm: async () => { state = { ...ready(), route: 'games' }; return confirmed; },
    commit: () => { commits++; return snapshot; },
  }), /route or mounted profile editor changed/);
  assert.equal(commits, 0);
});

test('requires the exact expected visible editor and a metadata result for a fresh editor', async () => {
  await assert.rejects(openProfileEditor({ ...ticket, expectedEditor: { ...editor, editorRevision: 3 } }, {
    capture: ready, confirm: async () => confirmed, commit: () => snapshot,
  }), /observed profile editor has changed/);
  await assert.rejects(openProfileEditor({ ...ticket, expectedEditor: null }, {
    capture: () => ({ ...ready(), visibleEditor: null }), confirm: async () => confirmed, commit: () => ({ ...snapshot, draft: {} }),
  }), /without a draft/);
});

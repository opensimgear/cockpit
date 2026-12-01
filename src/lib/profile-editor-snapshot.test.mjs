import assert from 'node:assert/strict';
import test from 'node:test';
import { loadModules } from './test-module-loader.mjs';

const { createProfileEditorSnapshot, ProfileEditorSnapshotTracker } = (await loadModules(['./profile-editor-snapshot'])).get('./profile-editor-snapshot');
const state = {dirty:false, busy:false, readOnly:false, conflict:false, canUndo:false, canRedo:false};

const draft = (overrides = {}) => ({
  document: { id: 'profile-a', name: 'Profile A', revision: 1 },
  assignments: [{ resourceId: 'resource-1', sourceId: 'native:1' }],
  baseRevision: 1,
  ...overrides,
});

test('snapshot editor identity stays stable and revision ignores unrelated state', () => {
  let nextId = 0;
  const tracker = new ProfileEditorSnapshotTracker(() => `editor-${++nextId}`);
  const editor = draft();
  tracker.observe(editor, 1);
  const first = tracker.snapshot(state, null, true);
  tracker.observe(editor, 1);
  const same = tracker.snapshot({...state,busy:true}, first.editorId, true);
  assert.equal(first.editorId, 'editor-1');
  assert.equal(first.editorRevision, same.editorRevision);
  assert.equal(same.busy, true);
  assert.deepEqual(JSON.parse(JSON.stringify(first.draft)), {document:editor.document, assignments:editor.assignments});
  assert.equal(tracker.snapshot(state, 'other-editor', true), null);

  tracker.observe(draft({document:{...editor.document,name:'Renamed'}}), 1);
  const changed = tracker.snapshot({...state,dirty:true,canUndo:true}, null, false);
  assert.equal(changed.editorId, first.editorId);
  assert.equal(changed.editorRevision, first.editorRevision + 1);
  assert.equal('draft' in changed, false);
  tracker.observe(null, 1);
  assert.equal(tracker.snapshot(state, null, true), null);
  tracker.observe(draft(), 2);
  assert.equal(tracker.snapshot(state, null, false).editorId, 'editor-2');
});

test('snapshot revision observes assignment and base revision changes', () => {
  const tracker = new ProfileEditorSnapshotTracker(() => 'editor');
  const editor = draft();
  tracker.observe(editor, 1);
  const first = tracker.snapshot(state, null, true);
  tracker.observe(draft({assignments:[{resourceId:'resource-1',sourceId:'native:2'}]}), 1);
  const assignment = tracker.snapshot(state, null, true);
  tracker.observe(draft({baseRevision:2}), 1);
  const base = tracker.snapshot(state, null, true);
  assert.equal(assignment.editorRevision, first.editorRevision + 1);
  assert.equal(base.editorRevision, assignment.editorRevision + 1);
});

test('draft changes that revert between reads advance the revision and reopening the same profile changes the editor identity', () => {
  let nextId = 0;
  const tracker = new ProfileEditorSnapshotTracker(() => `editor-${++nextId}`);
  const initial = draft();
  tracker.observe(initial, 1);
  const first = tracker.snapshot(state, null, true);
  tracker.observe(draft({document:{...initial.document,name:'Transient edit'}}), 1);
  tracker.observe(initial, 1);
  assert.equal(tracker.snapshot(state, null, true).editorRevision, first.editorRevision + 2);
  tracker.observe(initial, 2);
  assert.equal(tracker.snapshot(state, null, true).editorId, 'editor-2');
});

test('shared snapshot creation returns the mounted draft with current history metadata', () => {
  const tracker = new ProfileEditorSnapshotTracker(() => 'editor');
  const editor = draft();
  const snapshot = createProfileEditorSnapshot(tracker, editor, 3, {...state,canUndo:true}, null, true);
  assert.equal(snapshot.editorId, 'editor');
  assert.equal(snapshot.editorRevision, 1);
  assert.equal(snapshot.canUndo, true);
  assert.deepEqual(JSON.parse(JSON.stringify(snapshot.draft)), {document:editor.document,assignments:editor.assignments});
});

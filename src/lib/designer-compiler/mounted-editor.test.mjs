import assert from 'node:assert/strict';
import test from 'node:test';
import { createSourceHistory, editSource, undoSource, redoSource } from '../generic-widget-editor.ts';
import { MountedEditor } from './mounted-editor.ts';

test('observing the mounted draft follows local edit, undo and redo with fresh revisions', () => {
  const saved = { id: 'existing', title: 'Saved' };
  let history = createSourceHistory(saved);
  const mounted = new MountedEditor('widget', () => ({
    draft: history.present, dirty: history.present.title !== saved.title,
    canUndo: history.past.length > 0, canRedo: history.future.length > 0, busy: false,
    history: [history],
  }));
  const initial = mounted.inspect(false);
  assert.equal(Object.hasOwn(initial, 'draft'), false);
  assert.equal(mounted.inspect(true).editorRevision, initial.editorRevision);
  history = editSource(history, { id: 'existing', title: 'Local unsaved' });
  const edited = mounted.inspect(true);
  assert.equal(edited.editorId, initial.editorId);
  assert.ok(edited.editorRevision > initial.editorRevision);
  assert.equal(edited.draft.title, 'Local unsaved');
  assert.equal(edited.dirty, true);
  assert.equal(edited.canUndo, true);
  edited.draft.title = 'Changed response';
  assert.equal(mounted.inspect(true).draft.title, 'Local unsaved');
  history = undoSource(history);
  const undone = mounted.inspect(true);
  assert.equal(undone.dirty, false);
  assert.equal(undone.draft.title, 'Saved');
  assert.equal(undone.canRedo, true);
  assert.ok(undone.editorRevision > edited.editorRevision);
  history = redoSource(history);
  assert.equal(mounted.inspect(true).draft.title, 'Local unsaved');
  assert.ok(mounted.inspect(true).editorRevision > undone.editorRevision);
});

test('panel history changes advance the revision even if the draft identity is restored', () => {
  const draft = { id: 'panel' };
  let past = [];
  const snapshot = () => ({draft, dirty: true, canUndo: !!past.length, canRedo: false, busy: false, history: [past]});
  const mounted = new MountedEditor('panel', snapshot);
  const first = mounted.inspect(false);
  past = [{ id: 'previous' }];
  const current = mounted.inspect(false);
  assert.ok(current.editorRevision > first.editorRevision);
  assert.notEqual(new MountedEditor('panel', snapshot).inspect(false).editorId, first.editorId);
});

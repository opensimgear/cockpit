import assert from 'node:assert/strict';
import test from 'node:test';
import { createSourceHistory, editSource, undoSource, redoSource, sourceIdentity } from '../generic-widget-editor.ts';
import { MountedEditor } from './mounted-editor.ts';
import { validateWidgetSource } from '../../../packages/widget-compiler/src/index.ts';
import { blankWidgetSource, newCompiledDraft, validateCompiledDraft } from '../compiled-companion-library.ts';

function editingFixture(kind = 'widget') {
  const saved = kind === 'widget' ? blankWidgetSource() : newCompiledDraft();
  let history = createSourceHistory(saved), busy = false, closed = false;
  const mounted = new MountedEditor(kind, () => ({
    draft: history.present, dirty: sourceIdentity(history.present) !== sourceIdentity(saved),
    canUndo: !!history.past.length, canRedo: !!history.future.length, busy, history: [history],
  }));
  const actions = {
    validate(input) {
      if (kind === 'panel') return validateCompiledDraft(input, []);
      const checked = validateWidgetSource(input);
      if (!checked.ok) throw new Error(checked.error);
      return checked.value;
    },
    replace(next) { history = editSource(history, next); },
    undo() { history = undoSource(history); }, redo() { history = redoSource(history); },
    discard() { closed = true; },
  };
  const ticket = edit => { const s = mounted.inspect(false); return { editorId: s.editorId, expectedEditorRevision: s.editorRevision, edit }; };
  return { mounted, actions, ticket, getHistory: () => history, setBusy: value => busy = value, get closed() { return closed; } };
}

for (const kind of ['widget', 'panel']) test(`discard closes only the fenced idle ${kind} and returns pre-close metadata`, () => {
  const f = editingFixture(kind), before = f.mounted.inspect(false), history = f.getHistory();
  const result = f.mounted.apply(f.ticket({kind: 'discard', approvedDirty: false}), {
    ...f.actions, discard() { f.actions.discard(); f.actions.replace({...history.present, title: 'Closed'}); },
  });
  assert.equal(f.closed, true);
  assert.deepEqual(result, before);
  assert.equal(Object.hasOwn(result, 'draft'), false);
});

test('dirty discard requires strict native approval and rejects stale, wrong and busy targets', () => {
  const f = editingFixture();
  f.actions.replace({...f.mounted.inspect(true).draft, title: 'Unsaved'});
  const request = f.ticket({kind: 'discard', approvedDirty: true}), history = f.getHistory();
  for (const approvedDirty of [false, undefined, 'true', 1]) {
    assert.throws(() => f.mounted.apply(f.ticket({kind: 'discard', approvedDirty}), f.actions), /approval/i);
    assert.equal(f.closed, false); assert.equal(f.getHistory(), history);
  }
  assert.throws(() => f.mounted.apply({...request, editorId: 'other'}, f.actions), /editor/i);
  f.setBusy(true); assert.throws(() => f.mounted.apply(request, f.actions), /busy/i); f.setBusy(false);
  f.actions.replace({...history.present, title: 'New local edit'});
  assert.throws(() => f.mounted.apply(request, f.actions), /revision/i);
  assert.equal(f.closed, false);
  const before = f.mounted.inspect(false);
  assert.deepEqual(f.mounted.apply(f.ticket({kind: 'discard', approvedDirty: true}), f.actions), before);
  assert.equal(f.closed, true);
});

for (const kind of ['widget', 'panel']) test(`remote replacement, undo and redo use the same mounted ${kind} history`, () => {
  const f = editingFixture(kind), initial = f.mounted.inspect(true);
  const replacement = { ...initial.draft, title: 'Remote unsaved' };
  const edited = f.mounted.apply(f.ticket({kind: 'replace', draft: replacement}), f.actions);
  assert.equal(edited.canUndo, true);
  assert.ok(edited.editorRevision > initial.editorRevision);
  assert.equal(Object.hasOwn(edited, 'draft'), false);
  assert.equal(f.mounted.inspect(true).draft.title, 'Remote unsaved');
  replacement.title = 'Changed request';
  assert.equal(f.mounted.inspect(true).draft.title, 'Remote unsaved');
  const undone = f.mounted.apply(f.ticket({kind: 'undo'}), f.actions);
  assert.equal(undone.canRedo, true);
  assert.equal(f.mounted.inspect(true).draft.title, initial.draft.title);
  f.mounted.apply(f.ticket({kind: 'redo'}), f.actions);
  assert.equal(f.mounted.inspect(true).draft.title, 'Remote unsaved');
});

test('remote edit fences reject replaced editors, stale local edits, busy work and unavailable history', () => {
  const f = editingFixture();
  const request = f.ticket({kind: 'replace', draft: {...f.mounted.inspect(true).draft, title: 'Remote'}});
  for (const [ticket, pattern] of [
    [{...request, editorId: crypto.randomUUID()}, /editor/i],
    [f.ticket({kind: 'undo'}), /undo/i], [f.ticket({kind: 'redo'}), /redo/i],
  ]) {
    const before = f.getHistory();
    assert.throws(() => f.mounted.apply(ticket, f.actions), pattern);
    assert.equal(f.getHistory(), before);
  }
  f.setBusy(true);
  assert.throws(() => f.mounted.apply(request, f.actions), /busy/i);
  f.setBusy(false);
  f.actions.replace({...f.mounted.inspect(true).draft, title: 'Local edit before delivery'});
  const before = f.getHistory();
  assert.throws(() => f.mounted.apply(request, f.actions), /revision/i);
  assert.equal(f.getHistory(), before);
});

test('invalid widget and panel replacements preserve draft and history including redo', () => {
  for (const kind of ['widget', 'panel']) {
    const f = editingFixture(kind), original = f.mounted.inspect(true).draft;
    f.actions.replace({...original, title: 'Temporary'});
    f.actions.undo();
    for (const draft of [{...original, id: 'another'}, {...original, unexpected: true},
      kind === 'widget' ? {...original, scene: [{kind: 'bad'}]} : {...original, widgets: [{
        id: 'placed', pageId: original.pages[0].id, label: 'Missing source', sourceId: 'missing',
        parameters: {}, bounds: {x: 0, y: 0, width: 0.5, height: 0.5},
      }]}]) {
      const before = f.getHistory(), revision = f.mounted.inspect(false).editorRevision;
      assert.throws(() => f.mounted.apply(f.ticket({kind: 'replace', draft}), f.actions), /same ID|field|primitive|unavailable/i);
      assert.equal(f.getHistory(), before);
      assert.equal(f.mounted.inspect(false).editorRevision, revision);
      assert.equal(f.mounted.inspect(false).canRedo, true);
    }
  }
});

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

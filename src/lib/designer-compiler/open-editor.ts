import type { CompiledWorkspace } from '../compiled-companion-library.ts';

export type EditorMetadata = {
  editorId: string;
  editorRevision: number;
  kind: 'widget' | 'panel';
  dirty: boolean;
  busy: boolean;
  canUndo?: boolean;
  canRedo?: boolean;
};
export type DesignerOpenTicket = {
  kind: 'widget' | 'panel';
  source: { kind: 'blank' } | { kind: 'saved'; id: string };
  expectedWorkspaceRevision: number;
  expectedLibraryRevision: number;
  expectedEditor?: { editorId: string; editorRevision: number };
};
export type OpenCapture = {
  route: unknown;
  editor?: EditorMetadata;
  protectedEditors?: EditorMetadata[];
};
export async function openDesignerDraft(ticket: DesignerOpenTicket, actions: {
  capture: () => OpenCapture;
  prepare: () => Promise<{ workspace: CompiledWorkspace; revision: number; libraryRevision: number }>;
  confirm: (protectedEditorIds: string[]) => Promise<boolean>;
  activate: (workspace: CompiledWorkspace) => string;
  rendered: () => Promise<EditorMetadata | undefined>;
}): Promise<EditorMetadata> {
  const before = actions.capture();
  const identity = JSON.stringify(before);
  const expected = ticket.expectedEditor;
  const check = () => {
    const current = actions.capture();
    const editor = current.editor;
    if (JSON.stringify(current) !== identity) {
      throw new Error('The route or mounted designer changed. Inspect it again.');
    }
    const matches = expected
      ? editor?.editorId === expected.editorId && editor.editorRevision === expected.editorRevision
      : !editor;
    if (!matches) {
      throw new Error('The observed editor has changed. Inspect it again.');
    }
    const editors = [editor, ...(current.protectedEditors ?? [])];
    if (editors.some(editor => editor && (editor.dirty || editor.busy))) {
      throw new Error('A mounted designer has unsaved changes or is busy. Save or close it first.');
    }
  };
  check();
  const prepared = await actions.prepare();
  check();
  if (prepared.revision !== ticket.expectedWorkspaceRevision
    || prepared.libraryRevision !== ticket.expectedLibraryRevision) {
    throw new Error('The saved designer workspace changed. Inspect it again.');
  }
  if (ticket.kind === 'panel' && ticket.source.kind === 'blank' && prepared.workspace.drafts.length >= 20) {
    throw new Error('The panel library already has 20 panels. Remove a saved panel before creating another.');
  }
  if (ticket.source.kind === 'saved') {
    const id = ticket.source.id;
    const items = ticket.kind === 'widget' ? prepared.workspace.sources : prepared.workspace.drafts;
    if (!items.some(item => item.id === id)) {
      throw new Error('The saved designer source no longer exists.');
    }
  }
  const protectedIds = (before.protectedEditors ?? []).map(editor => editor.editorId);
  if (!await actions.confirm(protectedIds)) {
    throw new Error('The designer open request expired or is no longer available.');
  }
  check();
  // No await from the last fence through route activation and draft selection.
  const id = actions.activate(prepared.workspace);
  const snapshot = await actions.rendered();
  if (!snapshot || snapshot.editorId !== id || snapshot.kind !== ticket.kind) {
    throw new Error('The requested designer is no longer visible.');
  }
  return snapshot;
}

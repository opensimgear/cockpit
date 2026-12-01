export type ProfileEditorSnapshotDraft = {
  document: unknown;
  assignments: readonly unknown[];
};

export type ProfileEditorSnapshot = {
  editorId: string;
  editorRevision: number;
  profileId: string;
  baseRevision: number | null;
  dirty: boolean;
  busy: boolean;
  readOnly: boolean;
  conflict: boolean;
  canUndo: boolean;
  canRedo: boolean;
  draft?: ProfileEditorSnapshotDraft;
};

export type ProfileEditorSnapshotState = Omit<ProfileEditorSnapshot, 'editorId' | 'editorRevision' | 'profileId' | 'baseRevision' | 'draft'>;
export type ProfileEditorSnapshotDraftSource = { document: { id: string }; assignments: readonly unknown[]; baseRevision: number | null };

export function createProfileEditorSnapshot(
  tracker: ProfileEditorSnapshotTracker,
  editor: ProfileEditorSnapshotDraftSource | null,
  mount: number,
  state: ProfileEditorSnapshotState,
  expectedEditorId: string | null,
  includeDraft: boolean,
): ProfileEditorSnapshot | null {
  tracker.observe(editor, mount);
  return tracker.snapshot(state, expectedEditorId, includeDraft);
}

/** Tracks a mounted editor's identity and content revision for desktop inspection. */
export class ProfileEditorSnapshotTracker {
  private current?: {
    editor: ProfileEditorSnapshotDraftSource;
    editorId: string;
    mount: number;
    signature: string;
    revision: number;
  };

  constructor(private readonly createEditorId: () => string = () => crypto.randomUUID()) {}

  observe(editor: ProfileEditorSnapshotDraftSource | null, mount: number): void {
    if (!editor) {
      this.current = undefined;
      return;
    }
    const previous = this.current;
    const sameMount = previous?.mount === mount && previous.editor.document.id === editor.document.id;
    if (sameMount && previous.editor === editor) return;
    const signature = JSON.stringify([editor.document, editor.assignments, editor.baseRevision]);
    this.current = sameMount
      ? {...previous, editor, signature, revision:previous.revision + Number(previous.signature !== signature)}
      : {editor, editorId:this.createEditorId(), mount, signature, revision:1};
  }

  snapshot(state: ProfileEditorSnapshotState, expectedEditorId: string | null, includeDraft: boolean): ProfileEditorSnapshot | null {
    const current = this.current;
    if (!current || (expectedEditorId !== null && expectedEditorId !== current.editorId)) return null;
    const {editor, editorId, revision} = current;
    return {
      editorId,
      editorRevision: revision,
      profileId: editor.document.id,
      baseRevision: editor.baseRevision,
      ...state,
      ...(includeDraft ? {draft:{document:editor.document, assignments:editor.assignments}} : {}),
    };
  }
}

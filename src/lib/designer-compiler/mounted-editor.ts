export type DesignerKind = 'panel' | 'widget';
export type DesignerEditTicket = {
  editorId: string;
  expectedEditorRevision: number;
  edit: { kind: 'replace'; draft: unknown } | { kind: 'undo' } | { kind: 'redo' }
    | { kind: 'discard'; approvedDirty: boolean };
};
type EditActions<T> = {
  validate: (input: unknown) => T;
  replace: (draft: T) => void;
  undo: () => void;
  redo: () => void;
  discard: () => void;
};

type MountedState<T> = {
  draft: T;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  history: readonly object[];
};

export class MountedEditor<T extends { id: string }> {
  private readonly id = crypto.randomUUID();
  private revision = 0;
  private previous?: MountedState<T>;
  private readonly kind: DesignerKind;
  private readonly snapshot: () => MountedState<T>;

  constructor(kind: DesignerKind, snapshot: () => MountedState<T>) {
    this.kind = kind;
    this.snapshot = snapshot;
  }

  apply(ticket: DesignerEditTicket, actions: EditActions<T>) {
    // Read again at delivery time: local edits may have happened since inspection.
    const current = this.inspect(false);
    if (ticket.editorId !== current.editorId) throw new Error('The mounted editor has changed. Inspect it again.');
    if (ticket.expectedEditorRevision !== current.editorRevision) throw new Error('The editor revision has changed. Inspect it again.');
    if (current.busy) throw new Error('The editor is busy. Wait before editing.');
    if (ticket.edit.kind === 'discard') {
      if (current.dirty && ticket.edit.approvedDirty !== true) throw new Error('Discarding dirty changes requires native approval.');
      actions.discard();
      // The exact editor may already be unmounted. Acknowledge the fenced pre-close state.
      return current;
    } else if (ticket.edit.kind === 'replace') {
      const next = actions.validate(ticket.edit.draft);
      if (next.id !== this.snapshot().draft.id) throw new Error('The replacement draft must keep the same ID.');
      actions.replace(next);
    } else if (ticket.edit.kind === 'undo') {
      if (!current.canUndo) throw new Error('Undo is unavailable.');
      actions.undo();
    } else {
      if (!current.canRedo) throw new Error('Redo is unavailable.');
      actions.redo();
    }
    return this.inspect(false);
  }

  inspect(includeDraft: boolean) {
    const { history, draft, ...flags } = this.snapshot();
    const previous = this.previous;
    if (previous && (previous.draft !== draft || previous.dirty !== flags.dirty
      || previous.history.length !== history.length
      || history.some((value, index) => previous.history[index] !== value))) {
      this.revision++;
    }
    this.previous = { history, draft, ...flags };
    return {
      ...flags, kind: this.kind, editorId: this.id, editorRevision: this.revision,
      ...(includeDraft ? { draft: structuredClone(draft) } : {}),
    };
  }
}

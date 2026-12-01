export type DesignerKind = 'panel' | 'widget';

type MountedState<T> = {
  draft: T;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  history: readonly object[];
};

export class MountedEditor<T> {
  private readonly id = crypto.randomUUID();
  private revision = 0;
  private previous?: MountedState<T>;
  private readonly kind: DesignerKind;
  private readonly snapshot: () => MountedState<T>;

  constructor(kind: DesignerKind, snapshot: () => MountedState<T>) {
    this.kind = kind;
    this.snapshot = snapshot;
  }

  inspect(includeDraft: boolean) {
    const { history, draft, ...flags } = this.snapshot();
    const previous = this.previous;
    if (previous && (previous.draft !== draft || previous.dirty !== flags.dirty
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

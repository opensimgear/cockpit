export type ProfileEditorOpenSource =
  | { kind: 'blank'; name: string }
  | { kind: 'copy' | 'saved'; profileId: string; expectedRevision: number };

export type ProfileEditorOpenTicket = {
  requestId: string;
  source: ProfileEditorOpenSource;
  expectedEditor: { editorId: string; editorRevision: number } | null;
};

export type ProfileEditorOpenSnapshot = {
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
};

export type ProfileEditorOpenConfirmation = {
  profiles: unknown[];
  readOnly: boolean;
  document?: unknown;
  assignments?: unknown[];
  error?: string;
};

export type ProfileEditorOpenCapture = {
  route: unknown;
  visibleEditor: { editorId: string; editorRevision: number } | null;
  protectedEditors: string[];
  dirty: boolean;
  busy: boolean;
};

function error(message: string): never { throw new Error(message); }

/** Fences native profile opens around confirmation, then performs a sync local commit. */
export async function openProfileEditor(
  ticket: ProfileEditorOpenTicket,
  actions: {
    capture: () => ProfileEditorOpenCapture;
    confirm: (request: { requestId: string; visibleEditor: ProfileEditorOpenCapture['visibleEditor']; protectedEditors: string[] }) => Promise<ProfileEditorOpenConfirmation | string | null>;
    commit: (source: ProfileEditorOpenSource, confirmation: ProfileEditorOpenConfirmation) => ProfileEditorOpenSnapshot | null;
  },
): Promise<ProfileEditorOpenSnapshot> {
  const before = actions.capture();
  const captured = JSON.stringify(before);
  const expected = ticket.expectedEditor;
  const matches = expected
    ? before.visibleEditor?.editorId === expected.editorId && before.visibleEditor.editorRevision === expected.editorRevision
    : before.visibleEditor === null;
  if (!matches) error('The observed profile editor has changed. Inspect it again.');
  if (before.dirty || before.busy) error('A mounted profile editor has unsaved changes or is busy. Save or close it first.');

  const confirmation = await actions.confirm({
    requestId: ticket.requestId,
    visibleEditor: before.visibleEditor,
    protectedEditors: [...before.protectedEditors],
  });
  if (!confirmation) error('The profile editor open request expired or is no longer available.');
  if (typeof confirmation === 'string') error(confirmation);
  if (confirmation.error) error(confirmation.error);

  const current = actions.capture();
  if (JSON.stringify(current) !== captured) error('The route or mounted profile editor changed. Request the open again.');
  if (current.dirty || current.busy) error('A mounted profile editor has unsaved changes or is busy. Save or close it first.');

  // Keep this commit synchronous: after the final capture fence, no await may
  // let a navigation or editor mutation interleave before the new editor exists.
  const snapshot = actions.commit(ticket.source, confirmation);
  if (!snapshot || 'draft' in snapshot || !snapshot.editorId || snapshot.editorId === expected?.editorId) {
    error('The profile editor did not return metadata for a fresh editor without a draft.');
  }
  return snapshot;
}

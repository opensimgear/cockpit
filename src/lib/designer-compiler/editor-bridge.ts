import { invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import type { DesignerEditTicket } from './mounted-editor';

type SnapshotRequest = { requestId: string; editorId: string | null; includeDraft: boolean };

export function connectDesignerEditor(
  inspect: (includeDraft: boolean) => { editorId: string } | undefined,
  apply: (ticket: DesignerEditTicket) => { editorId: string } | undefined,
): () => void {
  if (!isTauri()) return () => {};
  let disposed = false;
  const window = getCurrentWebviewWindow();
  const listener = window.listen<SnapshotRequest>('designer-editor-snapshot', ({ payload }) => {
    if (disposed) return;
    const metadata = inspect(false);
    const matched = metadata && (!payload.editorId || payload.editorId === metadata.editorId);
    const snapshot = matched ? (payload.includeDraft ? inspect(true) : metadata) : null;
    void invoke('designer_editor_snapshot', { requestId: payload.requestId, snapshot }).catch(() => {});
  });
  const edits = window.listen<{ requestId: string }>('designer-editor-edit', ({ payload }) => {
    if (disposed) return;
    void (async () => {
      const ticket = await invoke<DesignerEditTicket | null>('designer_editor_take_edit', { requestId: payload.requestId });
      if (!ticket) return;
      let snapshot: { editorId: string } | null = null, error: string | undefined;
      try {
        // No await between selecting the visible editor, checking its fence and editing it.
        snapshot = disposed ? null : apply(ticket) ?? null;
        if (!snapshot) error = 'The requested editor is no longer visible.';
      } catch (reason) {
        error = ((reason instanceof Error ? reason.message : String(reason)) || 'The editor rejected the edit.').slice(0, 512);
        snapshot = null;
      }
      await invoke('designer_editor_edit_result', { requestId: payload.requestId, snapshot, ...(error ? { error } : {}) });
    })().catch(() => {});
  });
  for (const pending of [listener, edits]) void pending.catch(() => {});
  return () => {
    disposed = true;
    for (const pending of [listener, edits]) void pending.then(unlisten => unlisten()).catch(() => {});
  };
}

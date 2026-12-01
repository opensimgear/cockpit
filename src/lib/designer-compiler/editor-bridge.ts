import { invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';

type SnapshotRequest = { requestId: string; editorId: string | null; includeDraft: boolean };

export function connectDesignerEditor(
  inspect: (includeDraft: boolean) => { editorId: string } | undefined,
): () => void {
  if (!isTauri()) return () => {};
  let disposed = false;
  const listener = getCurrentWebviewWindow().listen<SnapshotRequest>('designer-editor-snapshot', ({ payload }) => {
    if (disposed) return;
    const metadata = inspect(false);
    const matched = metadata && (!payload.editorId || payload.editorId === metadata.editorId);
    const snapshot = matched ? (payload.includeDraft ? inspect(true) : metadata) : null;
    void invoke('designer_editor_snapshot', { requestId: payload.requestId, snapshot }).catch(() => {});
  });
  void listener.catch(() => {});
  return () => {
    disposed = true;
    void listener.then(unlisten => unlisten()).catch(() => {});
  };
}

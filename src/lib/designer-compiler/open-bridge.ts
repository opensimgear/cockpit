import { invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import type { DesignerOpenTicket, EditorMetadata } from './open-editor.ts';

export function connectDesignerOpen(
  open: (ticket: DesignerOpenTicket, confirm: (ids: string[]) => Promise<boolean>) => Promise<EditorMetadata>,
  request: (command: string, args: Record<string, unknown>) => Promise<unknown> = invoke,
  listen?: (handler: (requestId: string) => void) => Promise<() => void>,
): () => void {
  if (!listen && !isTauri()) return () => {};
  let disposed = false;
  const subscribe = listen ?? (handler => getCurrentWebviewWindow().listen<{ requestId: string }>(
    'designer-editor-open', ({ payload }) => handler(payload.requestId),
  ));
  const listening = subscribe(requestId => {
    if (disposed) return;
    void (async () => {
      const ticket = await request('designer_editor_take_open', { requestId }) as DesignerOpenTicket | null;
      if (!ticket) return;
      let snapshot: EditorMetadata | null = null;
      let error: string | undefined;
      try {
        if (disposed) throw new Error('The cockpit is no longer mounted.');
        snapshot = await open(ticket, async protectedEditorIds => !disposed
          && await request('designer_editor_confirm_open', { requestId, protectedEditorIds }) === true);
      } catch (reason) {
        const message = reason instanceof Error ? reason.message : String(reason);
        error = (message || 'The designer rejected the open request.').slice(0, 512);
      }
      await request('designer_editor_open_result', { requestId, snapshot, ...(error ? { error } : {}) });
    })().catch(() => {});
  });
  void listening.catch(() => {});
  return () => {
    disposed = true;
    void listening.then(stop => stop()).catch(() => {});
  };
}

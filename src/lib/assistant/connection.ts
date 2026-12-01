import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type AssistantConnection = {
  revision: number;
  settings: { enabled: boolean; port: number; model: string };
};

/** Subscribe before reading so a settings commit cannot fall between them. */
export function observeAssistantConnection(update: (value: AssistantConnection | null) => void): () => void {
  if (!isTauri()) return () => {};
  let disposed = false;
  let readGeneration = 0;
  let unlisten: (() => void) | undefined;

  async function refresh() {
    const generation = ++readGeneration;
    try {
      const current = await invoke<AssistantConnection>('mcp_ollama_settings_get');
      if (!disposed && generation === readGeneration) update(current);
    } catch {
      if (!disposed && generation === readGeneration) update(null);
    }
  }

  void listen('assistant-ollama-settings-changed', () => { void refresh(); })
    .then(stop => {
      if (disposed) stop();
      else {
        unlisten = stop;
        void refresh();
      }
    })
    .catch(() => { if (!disposed) void refresh(); });

  return () => {
    disposed = true;
    unlisten?.();
  };
}

import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type AssistantProvider = 'off' | 'ollama' | 'chatCompletions';

export type AssistantConnection = {
  selectionRevision: number;
  provider: AssistantProvider;
  connectionRevision: number;
  model: string;
  ready: boolean;
  ollamaAvailable: boolean;
  apiAvailable: boolean;
};

const SETTINGS_EVENTS = [
  'assistant-selection-changed',
  'assistant-ollama-settings-changed',
  'assistant-chat-completions-settings-changed',
] as const;

/** Subscribe before reading so a settings commit cannot fall between them. */
export function observeAssistantConnection(update: (value: AssistantConnection | null) => void): () => void {
  if (!isTauri()) return () => {};
  let disposed = false;
  let readGeneration = 0;
  const unlisten: (() => void)[] = [];

  async function refresh() {
    const generation = ++readGeneration;
    try {
      const current = await invoke<AssistantConnection>('mcp_assistant_settings_get');
      if (!disposed && generation === readGeneration) update(current);
    } catch {
      if (!disposed && generation === readGeneration) update(null);
    }
  }

  for (const event of SETTINGS_EVENTS) {
    void listen(event, () => { void refresh(); })
      .then(stop => {
        if (disposed) stop();
        else {
          unlisten.push(stop);
          void refresh();
        }
      })
      .catch(() => { if (!disposed) void refresh(); });
  }

  return () => {
    disposed = true;
    for (const stop of unlisten) stop();
  };
}

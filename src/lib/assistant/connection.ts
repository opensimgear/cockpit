import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type AssistantProvider = 'off' | 'acpClaude' | 'acpCodex' | 'acpGemini' | 'acpOpenCode' | 'acpPi';

export type AssistantConnection = {
  selectionRevision: number;
  provider: AssistantProvider;
  connectionRevision: number;
  modelRevision: number;
  chatModel: string | null;
  autoModel: string | null;
  model: string;
  ready: boolean;
};

const SETTINGS_EVENTS = [
  'assistant-selection-changed',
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
      // The native run remains authoritative across a transient settings read failure.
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

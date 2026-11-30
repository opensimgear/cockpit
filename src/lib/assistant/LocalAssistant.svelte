<script lang="ts">
  import { onDestroy } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import Icon from '../Icon.svelte';

  type Operation = { tool: string; operationId: string | null; state: string };
  type Answer = { text: string; operations: Operation[] };
  const native = isTauri();
  let port = $state<number | undefined>(11434);
  let model = $state('');
  let prompt = $state('');
  let requestId = $state<string | null>(null);
  let stopping = $state(false);
  let stopped = $state(false);
  let answer = $state('');
  let operations = $state<Operation[]>([]);
  let error = $state('');
  let disposed = false;
  const portError = $derived(port === undefined || !Number.isInteger(port) || port < 1024 || port > 65535 ? 'Enter a port from 1024 to 65535.' : '');
  const canAsk = $derived(native && !requestId && !portError && !!model.trim() && !!prompt.trim());
  const errorMessage = (cause: unknown) => cause instanceof Error ? cause.message : String(cause);

  async function ask() {
    if (!canAsk) return;
    const id = crypto.randomUUID();
    requestId = id;
    stopping = false;
    stopped = false;
    answer = '';
    operations = [];
    error = '';
    try {
      const result = await invoke<Answer>('mcp_ollama_ask', { requestId: id, port, model: model.trim(), prompt: prompt.trim() });
      if (disposed || requestId !== id) return;
      answer = result.text;
      operations = result.operations;
    } catch (cause) {
      if (!disposed && requestId === id && !stopped) error = errorMessage(cause);
    } finally {
      if (!disposed && requestId === id) {
        requestId = null;
        stopping = false;
      }
    }
  }

  async function stop() {
    const id = requestId;
    if (!id || stopping) return;
    stopping = true;
    error = '';
    try {
      const cancelled = await invoke<boolean>('mcp_ollama_stop', { requestId: id });
      if (disposed || requestId !== id) return;
      stopped = cancelled;
      if (!cancelled) stopping = false;
    } catch (cause) {
      if (!disposed && requestId === id) {
        error = errorMessage(cause);
        stopping = false;
      }
    }
  }

  onDestroy(() => {
    disposed = true;
    if (requestId) void invoke('mcp_ollama_stop', { requestId }).catch(() => {});
  });
</script>

<section class="panel preferences-panel local-assistant" aria-label="Local assistant">
  <div class="panel-heading"><h2>Local assistant</h2><span class="quiet-tag">Ollama</span></div>
  <div class="preference-row"><p id="local-assistant-help">Use a model installed in Ollama on this computer. Requests connect to localhost and can use Cockpit tools.</p></div>
  {#if native}
    <form onsubmit={event => { event.preventDefault(); void ask(); }} aria-describedby="local-assistant-help">
      <div class="connection-fields">
        <label><span class="field-label">Port</span><input class="text-input" type="number" min="1024" max="65535" step="1" bind:value={port} disabled={!!requestId} aria-invalid={!!portError} aria-describedby={portError ? 'local-assistant-port-error' : undefined} />{#if portError}<span class="field-error" id="local-assistant-port-error">{portError}</span>{/if}</label>
        <label><span class="field-label">Model</span><input class="text-input" bind:value={model} placeholder="llama3.2" autocomplete="off" spellcheck="false" disabled={!!requestId} required /></label>
      </div>
      <label><span class="field-label">Prompt</span><textarea class="text-input" rows="4" bind:value={prompt} disabled={!!requestId} required></textarea></label>
      <div class="actions">
        <button class="primary-button" id="local-assistant-ask" type="submit" disabled={!canAsk}><Icon name="play" size={14} />Ask</button>
        <button class="secondary-button" id="local-assistant-stop" type="button" disabled={!requestId || stopping} onclick={() => { void stop(); }}><Icon name="stop" size={14} />Stop</button>
        <span class="request-status" role="status">{stopped ? 'Stopped.' : requestId ? stopping ? 'Stopping…' : 'Working…' : ''}</span>
      </div>
    </form>
    {#if error}<p class="result error" role="alert">{error}</p>{/if}
    {#if answer}<div class="result" aria-label="Assistant response"><h3>Response</h3><p class="answer">{answer}</p></div>{/if}
    {#if operations.length}
      <div class="result" aria-label="Native operations"><h3>Native operations</h3><ul>{#each operations as operation}<li><strong>{operation.tool}</strong><span>{operation.state}</span>{#if operation.operationId}<code>{operation.operationId}</code>{/if}</li>{/each}</ul></div>
    {/if}
  {:else}
    <div class="preference-row"><p>Open the Cockpit desktop app to use the local assistant.</p></div>
  {/if}
</section>

<style>
  .local-assistant { margin-top: var(--ui-section-gap); }
  .preference-row p { line-height: var(--ui-line-height); max-width: 620px; }
  form { display: grid; gap: 16px; padding: 0 var(--ui-panel-padding) var(--ui-panel-padding); }
  .connection-fields { display: grid; grid-template-columns: 130px minmax(0,1fr); gap: 12px; }
  label { display: grid; align-content: start; gap: 8px; min-width: 0; }
  input,textarea { width: 100%; min-width: 0; }
  textarea { resize: vertical; padding: 10px 11px; line-height: var(--ui-line-height); font-family: inherit; }
  .actions { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
  .request-status { color: var(--muted); font-size: var(--ui-text-size); }
  .result { margin: 0; padding: 0 var(--ui-panel-padding) var(--ui-panel-padding); overflow-wrap: anywhere; }
  .error,.field-error { color: var(--danger,#e5b19b); }
  h3 { margin: 0 0 10px; font-size: var(--ui-text-size); }
  .answer { white-space: pre-wrap; line-height: var(--ui-line-height); margin: 0; }
  ul { display: grid; gap: 10px; list-style: none; padding: 0; margin: 0; }
  li { display: flex; gap: 12px; flex-wrap: wrap; font-size: var(--ui-text-size); }
  li span,code { color: var(--muted); }
  @media(max-width:520px) { .connection-fields { grid-template-columns: 1fr; } }
</style>

<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import Icon from '../Icon.svelte';
  import { observeAssistantConnection, type AssistantConnection, type AssistantProvider } from './connection';

  const native = isTauri();
  let connection = $state<AssistantConnection | null>(null);
  let provider = $state<AssistantProvider>('off');
  let busy = $state(false);
  let error = $state('');
  let status = $state('');
  let disposed = false;
  let unobserve: (() => void) | undefined;

  const providerName = (value: AssistantProvider) => value === 'chatCompletions' ? 'API connection' : value === 'ollama' ? 'Ollama' : 'Off';
  const providerAvailable = $derived(provider === 'off'
    || (provider === 'ollama' ? !!connection?.ollamaAvailable : !!connection?.apiAvailable));
  const unavailable = $derived(provider === 'ollama'
    ? 'Set up and test Ollama below before selecting it.'
    : provider === 'chatCompletions'
      ? 'Save and test an API connection below before selecting it.'
      : '');

  function applyConnection(value: AssistantConnection | null) {
    connection = value;
    if (value) provider = value.provider;
  }

  async function selectProvider() {
    if (!native || busy || !connection || !providerAvailable) return;
    busy = true;
    error = '';
    status = '';
    try {
      const updated = await invoke<AssistantConnection>('mcp_assistant_settings_select', {
        expectedRevision: connection.selectionRevision,
        provider,
      });
      if (disposed) return;
      applyConnection(updated);
      status = updated.provider === 'off' ? 'Assistant turned off.' : providerName(updated.provider) + ' selected.';
    } catch (cause) {
      if (!disposed) error = typeof cause === 'string' ? cause : 'Assistant settings could not be saved.';
    } finally {
      if (!disposed) busy = false;
    }
  }

  onMount(() => {
    unobserve = observeAssistantConnection(applyConnection);
  });

  onDestroy(() => {
    disposed = true;
    unobserve?.();
  });
</script>

<section class="panel preferences-panel assistant-provider" aria-label="Assistant provider">
  <div class="panel-heading"><h2>Assistant provider</h2></div>
  {#if native}
    <div class="settings-form" aria-busy={busy || !connection}>
      <label for="assistant-provider"><span class="field-label">Use</span>
        <select id="assistant-provider" class="text-input" bind:value={provider} disabled={busy || !connection}>
          <option value="off">Off</option>
          <option value="ollama">Ollama</option>
          <option value="chatCompletions">API connection</option>
        </select>
      </label>
      {#if connection && provider !== 'off' && !providerAvailable}<p class="diagnostic-message" role="status">{unavailable}</p>{/if}
      <button id="assistant-provider-save" class="primary-button" type="button" disabled={busy || !connection || !providerAvailable || provider === connection?.provider} onclick={() => { void selectProvider(); }}>
        <Icon name="save" size={14} />{busy ? 'Saving…' : provider === 'off' ? 'Turn off' : 'Select'}
      </button>
      {#if status}<p role="status">{status}</p>{/if}
      {#if error}<p class="field-error" role="alert">{error}</p>{/if}
    </div>
  {:else}
    <div class="preference-row"><p>Open the Cockpit desktop app to choose an assistant provider.</p></div>
  {/if}
</section>

<style>
  .assistant-provider { margin-top: var(--ui-section-gap); }
  .preference-row p { line-height: var(--ui-line-height); max-width: 620px; }
  .settings-form { display: grid; gap: 12px; padding: 0 var(--ui-panel-padding) var(--ui-panel-padding); }
  label { display: grid; align-content: start; gap: 8px; min-width: 0; }
  select { width: 100%; }
  .diagnostic-message { color: var(--muted); font-size: var(--ui-text-size); }
  .field-error { color: var(--danger,#e5b19b); }
</style>

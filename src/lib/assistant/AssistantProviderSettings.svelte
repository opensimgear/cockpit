<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import Icon from '../Icon.svelte';
  import { observeAssistantConnection, type AssistantConnection, type AssistantProvider } from './connection';
  import { uiPreference, uiPreferences } from '../persistence/ui-preferences';

  type Agent = 'claude' | 'codex';
  type AgentStatus = { provider: Agent; installed: boolean; executable: string };

  const native = isTauri();
  const toolCalls = uiPreference('assistant-tool-calls');
  let connection = $state<AssistantConnection | null>(null);
  let provider = $state<AssistantProvider>('off');
  let agents = $state<AgentStatus[]>([]);
  let saving = $state(false);
  let testing = $state(false);
  let error = $state('');
  let message = $state('');
  let editing = false;
  let disposed = false;

  const agent = $derived(provider === 'acpClaude' ? 'claude' : provider === 'acpCodex' ? 'codex' : null);
  const adapter = $derived(agents.find(item => item.provider === agent));

  function applyConnection(value: AssistantConnection | null) {
    connection = value;
    if (value && !editing) provider = value.provider;
  }

  function failure(cause: unknown, fallback: string) {
    return typeof cause === 'string' ? cause : fallback;
  }

  async function loadAgents() {
    try {
      const current = await invoke<AgentStatus[]>('mcp_managed_acp_providers');
      if (!disposed) agents = current;
    } catch (cause) {
      if (!disposed) error = failure(cause, 'Cockpit could not inspect the installed ACP adapters.');
    }
  }

  function edit(event: Event & { currentTarget: HTMLSelectElement }) {
    editing = true;
    provider = event.currentTarget.value as AssistantProvider;
    error = '';
    message = '';
    if (provider !== 'off') void loadAgents();
  }

  async function selectProvider() {
    if (!connection || saving || testing) return;
    saving = true;
    error = '';
    message = '';
    try {
      const updated = await invoke<AssistantConnection>('mcp_assistant_settings_select', {
        expectedRevision: connection.selectionRevision, provider,
      });
      if (disposed) return;
      editing = false;
      applyConnection(updated);
      message = updated.provider === 'off' ? 'Assistant turned off.' : 'Assistant provider saved.';
    } catch (cause) {
      if (!disposed) error = failure(cause, 'Assistant settings could not be saved.');
    } finally {
      if (!disposed) saving = false;
    }
  }

  async function testAdapter() {
    if (!agent || !adapter?.installed || saving || testing) return;
    testing = true;
    error = '';
    message = '';
    try {
      await invoke('mcp_managed_acp_probe', { provider: agent });
      if (!disposed) message = 'Adapter connected.';
    } catch (cause) {
      if (!disposed) error = failure(cause, 'The ACP test failed.');
    } finally {
      if (!disposed) testing = false;
    }
  }

  async function setToolCalls() {
    try { await toolCalls.save(!$toolCalls.value); }
    catch { /* The preference store exposes save and refresh errors. */ }
  }

  onMount(() => {
    const stop = observeAssistantConnection(applyConnection);
    if (native) void loadAgents();
    return () => { disposed = true; stop(); };
  });
</script>

<section class="panel preferences-panel assistant-provider" aria-label="Assistant provider">
  <div class="panel-heading"><h2>Assistant provider</h2></div>
  {#if native}
    <div class="settings-form" aria-busy={saving || testing || !connection}>
      <label for="assistant-provider">
        <span class="field-label">Provider</span>
        <select id="assistant-provider" class="text-input" value={provider} onchange={edit} disabled={saving || testing || !connection}>
          <option value="off">Off</option>
          <option value="acpClaude">Claude via ACP</option>
          <option value="acpCodex">Codex via ACP</option>
        </select>
      </label>
      {#if adapter && !adapter.installed}
        <p class="diagnostic-message" role="status">Install the official adapter and make {adapter.executable} available on PATH.</p>
      {:else if adapter}
        <p class="diagnostic-message">Sign in through the installed adapter before sending a message.</p>
      {/if}
      <div class="actions">
        <button id="assistant-provider-save" class="primary-button" type="button" disabled={saving || testing || !connection || provider === connection?.provider} onclick={() => { void selectProvider(); }}>
          <Icon name="save" size={14} />{saving ? 'Saving…' : provider === 'off' ? 'Turn off' : 'Save'}
        </button>
        {#if adapter?.installed}
          <button type="button" class="secondary-button" disabled={saving || testing} onclick={testAdapter}><Icon name="check" size={14} />{testing ? 'Testing…' : 'Test'}</button>
        {:else if agent}
          <button type="button" class="secondary-button" onclick={loadAgents}><Icon name="refresh" size={14} />Check again</button>
        {/if}
      </div>
      <div class="preference-row tool-call-setting">
        <div><strong>Show tool calls</strong><p id="assistant-tool-calls-help">Show compact activity while the Assistant uses Cockpit tools.</p></div>
        <button id="assistant-tool-calls" class="toggle" class:on={$toolCalls.value} role="switch"
          aria-label="Show tool calls" aria-describedby="assistant-tool-calls-help" aria-checked={$toolCalls.value}
          disabled={!$toolCalls.ready || $toolCalls.busy} onclick={() => { void setToolCalls(); }}><span></span></button>
      </div>
      {#if !$toolCalls.ready}
        <p class="field-error" role="alert">{$toolCalls.error || 'Assistant display settings are unavailable.'}</p>
        <button class="secondary-button" type="button" onclick={() => { void uiPreferences.hydrate(['assistant-tool-calls']); }}><Icon name="refresh" size={14} />Retry</button>
      {/if}
      {#if message}<p class="diagnostic-message" role="status">{message}</p>{/if}
      {#if error}<p class="field-error" role="alert">{error}</p>{/if}
    </div>
  {:else}
    <div class="preference-row"><p>Open the Cockpit desktop app to choose an assistant provider.</p></div>
  {/if}
</section>

<style>
  .settings-form { display: grid; gap: 12px; padding: 0 var(--ui-panel-padding) var(--ui-panel-padding); }
  label { display: grid; align-content: start; gap: 8px; min-width: 0; }
  select { width: 100%; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .diagnostic-message { margin: 0; color: var(--muted); font-size: var(--ui-text-size); }
  .field-error { margin: 0; color: var(--danger, #e5b19b); }
  .tool-call-setting { padding: 10px 0 0; border-top: 1px solid var(--line); }
</style>

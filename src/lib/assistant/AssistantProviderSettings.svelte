<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import Icon from '../Icon.svelte';
  import { observeAssistantConnection, type AssistantConnection, type AssistantProvider } from './connection';
  import { uiPreference, uiPreferences } from '../persistence/ui-preferences';

  type Agent = 'claude' | 'codex' | 'gemini' | 'openCode' | 'pi';
  type AgentStatus = { provider: Agent; installed: boolean; executable: string };
  const providers: { value: AssistantProvider; agent: Agent; label: string }[] = [
    { value: 'acpClaude', agent: 'claude', label: 'Claude via ACP' },
    { value: 'acpCodex', agent: 'codex', label: 'Codex via ACP' },
    { value: 'acpGemini', agent: 'gemini', label: 'Gemini via ACP' },
    { value: 'acpOpenCode', agent: 'openCode', label: 'OpenCode via ACP' },
    { value: 'acpPi', agent: 'pi', label: 'Pi via ACP' },
  ];

  const native = isTauri();
  const toolCalls = uiPreference('assistant-tool-calls');
  let connection = $state<AssistantConnection | null>(null);
  let provider = $state<AssistantProvider>('off');
  let agents = $state<AgentStatus[]>([]);
  let agentsLoaded = $state(false);
  let saving = $state(false);
  let testing = $state(false);
  let error = $state('');
  let message = $state('');
  let editing = false;
  let disposed = false;

  const availableProviders = $derived(providers.filter(item => agents.some(status => status.provider === item.agent && status.installed)));
  const agent = $derived(providers.find(item => item.value === provider)?.agent ?? null);
  const adapter = $derived(agents.find(item => item.provider === agent));
  const unavailableSelection = $derived(agentsLoaded && connection?.provider !== 'off'
    && !!connection && !availableProviders.some(item => item.value === connection?.provider));

  function availableSelection(value: AssistantProvider): AssistantProvider {
    return !agentsLoaded || availableProviders.some(item => item.value === value) ? value : 'off';
  }

  function applyConnection(value: AssistantConnection | null) {
    connection = value;
    if (value && !editing) provider = availableSelection(value.provider);
  }

  function failure(cause: unknown, fallback: string) {
    return typeof cause === 'string' ? cause : fallback;
  }

  async function loadAgents() {
    try {
      const current = await invoke<AgentStatus[]>('mcp_managed_acp_providers');
      if (!disposed) {
        agents = current;
        agentsLoaded = true;
        provider = availableSelection(provider);
      }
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

  async function setToolCalls(expanded: boolean) {
    try { await toolCalls.save(expanded); }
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
    <div class="settings-form" aria-busy={saving || testing || !connection || !agentsLoaded}>
      <label for="assistant-provider">
        <span class="field-label">Provider</span>
        <select id="assistant-provider" class="text-input" value={provider} onchange={edit} disabled={saving || testing || !connection || !agentsLoaded}>
          <option value="off">Off</option>
          {#each providers as item (item.value)}
            {@const installed = availableProviders.includes(item)}
            <option value={item.value} disabled={!installed}>{item.label}{agentsLoaded && !installed ? ' (Not detected)' : ''}</option>
          {/each}
        </select>
      </label>
      {#if unavailableSelection}
        <p class="diagnostic-message" role="status">The saved agent is unavailable. Choose an installed agent or turn the Assistant off.</p>
      {:else if agentsLoaded && !availableProviders.length}
        <p class="diagnostic-message" role="status">No supported ACP agents are available on this system. Install an agent, then check again.</p>
      {:else if adapter}
        <p class="diagnostic-message">Sign in through the installed adapter before sending a message.</p>
      {/if}
      <div class="actions">
        <button id="assistant-provider-save" class="primary-button" type="button" disabled={saving || testing || !connection || !agentsLoaded || provider === connection?.provider} onclick={() => { void selectProvider(); }}>
          <Icon name="save" size={14} />{saving ? 'Saving…' : provider === 'off' ? 'Turn off' : 'Save'}
        </button>
        {#if adapter?.installed}
          <button type="button" class="secondary-button" disabled={saving || testing} onclick={testAdapter}><Icon name="check" size={14} />{testing ? 'Testing…' : 'Test'}</button>
        {/if}
        <button type="button" class="secondary-button" disabled={saving || testing} onclick={loadAgents}><Icon name="refresh" size={14} />Check again</button>
      </div>
      <div class="preference-row tool-call-setting">
        <div><strong>Tool calls</strong><p id="assistant-tool-calls-help">Choose how activity opens in the conversation. Expand any group to inspect its calls.</p></div>
        <select id="assistant-tool-calls" class="text-input" aria-label="Tool calls" aria-describedby="assistant-tool-calls-help"
          value={$toolCalls.value ? 'expanded' : 'collapsed'} disabled={!$toolCalls.ready || $toolCalls.busy}
          onchange={event => { void setToolCalls(event.currentTarget.value === 'expanded'); }}>
          <option value="collapsed">Collapsed</option>
          <option value="expanded">Expanded</option>
        </select>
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
  .tool-call-setting select { width: auto; min-width: 130px; }
</style>

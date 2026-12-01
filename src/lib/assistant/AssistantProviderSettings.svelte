<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import Icon from '../Icon.svelte';
  import { observeAssistantConnection, type AssistantConnection, type AssistantProvider } from './connection';
  import { notify } from '../notifications';
  import { uiPreference, uiPreferences } from '../persistence/ui-preferences';

  type Agent = 'claude' | 'codex' | 'gemini' | 'openCode' | 'pi';
  type AgentStatus = { provider: Agent; installed: boolean; connectionRevision: number };
  type ModelOption = { id: string; label: string };
  type ModelCatalog = { currentModel: string | null; options: ModelOption[]; canSwitch: boolean };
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
  let pendingProvider = $state<AssistantProvider | null>(null);
  let agents = $state<AgentStatus[]>([]);
  let agentsLoaded = $state(false);
  let testing = $state(false);
  let discoveryError = $state('');
  let modelCatalog = $state<ModelCatalog | null>(null);
  let modelError = $state('');
  let modelsLoading = $state(false);
  let modelsSaving = $state(false);
  let draftChatModel = $state('');
  let draftAutoModel = $state('');
  let modelLoadRevision = 0;
  let scanning = false;
  let disposed = false;

  const availableProviders = $derived(providers.filter(item => agents.some(status => status.provider === item.agent && status.installed)));
  const saving = $derived(pendingProvider !== null);
  const provider = $derived(pendingProvider ?? connection?.provider ?? 'off');
  const adapter = $derived(availableProviders.find(item => item.value === provider));
  const unavailableSelection = $derived(agentsLoaded && connection?.provider !== 'off'
    && !!connection && !availableProviders.some(item => item.value === connection?.provider));
  const modelProvider = $derived(availableProviders.find(item => item.value === connection?.provider));
  const modelControlsBusy = $derived(modelsLoading || modelsSaving || saving || testing);
  const modelConnection = $derived(modelProvider && connection?.ready
    ? `${connection.selectionRevision}:${connection.connectionRevision}` : null);
  const modelOptions = $derived(modelCatalog?.canSwitch ? modelCatalog.options : []);

  function applyConnection(value: AssistantConnection | null) {
    if (value && connection && value.selectionRevision < connection.selectionRevision) return;
    if (value && connection && value.selectionRevision === connection.selectionRevision
      && value.modelRevision < connection.modelRevision) return;
    if (!value || !connection || value.selectionRevision !== connection.selectionRevision
      || value.modelRevision !== connection.modelRevision || value.provider !== connection.provider) {
      draftChatModel = value?.chatModel ?? '';
      draftAutoModel = value?.autoModel ?? '';
      modelError = '';
    }
    if (!value || !connection || value.selectionRevision !== connection.selectionRevision
      || value.connectionRevision !== connection.connectionRevision || value.provider !== connection.provider) {
      modelCatalog = null;
    }
    connection = value;
  }

  function failure(cause: unknown, fallback: string) {
    return typeof cause === 'string' ? cause : cause instanceof Error ? cause.message : fallback;
  }

  async function loadAgents() {
    if (!native || scanning) return;
    scanning = true;
    try {
      const current = await invoke<AgentStatus[]>('mcp_managed_acp_providers');
      if (!disposed) {
        agents = current;
        agentsLoaded = true;
        discoveryError = '';
        const selected = providers.find(item => item.value === connection?.provider);
        const detectedRevision = current.find(item => item.provider === selected?.agent)?.connectionRevision;
        if (selected && detectedRevision !== undefined && detectedRevision !== connection?.connectionRevision) {
          const latest = await invoke<AssistantConnection>('mcp_assistant_settings_get');
          if (!disposed) applyConnection(latest);
        }
      }
    } catch (cause) {
      if (!disposed && !agentsLoaded) discoveryError = failure(cause, 'Cockpit could not inspect the installed ACP adapters.');
    } finally {
      scanning = false;
    }
  }

  async function loadModels() {
    const snapshot = connection;
    if (!native || !snapshot?.ready || !modelProvider || modelsLoading) return;
    const request = ++modelLoadRevision;
    modelsLoading = true;
    modelError = '';
    try {
      const catalog = await invoke<ModelCatalog>('mcp_assistant_models', {
        selectionRevision: snapshot.selectionRevision,
        connectionRevision: snapshot.connectionRevision,
      });
      if (disposed || request !== modelLoadRevision) return;
      if (connection?.selectionRevision !== snapshot.selectionRevision
        || connection?.connectionRevision !== snapshot.connectionRevision
        || connection?.provider !== snapshot.provider) return;
      modelCatalog = catalog;
    } catch (cause) {
      if (!disposed && request === modelLoadRevision) {
        modelError = failure(cause, 'Available models could not be loaded.');
      }
    } finally {
      if (!disposed && request === modelLoadRevision) modelsLoading = false;
    }
  }

  async function saveModels(chatModel: string, autoModel: string) {
    const snapshot = connection;
    if (!snapshot || modelControlsBusy) return;
    modelsSaving = true;
    modelError = '';
    try {
      const updated = await invoke<AssistantConnection>('mcp_assistant_models_save', {
        selectionRevision: snapshot.selectionRevision,
        modelRevision: snapshot.modelRevision,
        models: { chatModel: chatModel || null, autoModel: autoModel || null },
      });
      if (!disposed) {
        const stillCurrent = connection?.selectionRevision === snapshot.selectionRevision
          && connection?.provider === snapshot.provider;
        applyConnection(updated);
        if (stillCurrent) notify('Assistant models saved.');
      }
    } catch (cause) {
      if (!disposed && connection?.selectionRevision === snapshot.selectionRevision
        && connection?.modelRevision === snapshot.modelRevision) {
        modelError = failure(cause, 'Assistant models could not be saved.');
        draftChatModel = connection?.chatModel ?? '';
        draftAutoModel = connection?.autoModel ?? '';
        notify(modelError, 'error');
      }
    } finally {
      if (!disposed) modelsSaving = false;
    }
  }

  function changeModel(kind: 'chatModel' | 'autoModel', event: Event & { currentTarget: HTMLSelectElement }) {
    const value = event.currentTarget.value;
    if (kind === 'chatModel') {
      draftChatModel = value;
      void saveModels(value, draftAutoModel);
    } else {
      draftAutoModel = value;
      void saveModels(draftChatModel, value);
    }
  }

  async function selectProvider(event: Event & { currentTarget: HTMLSelectElement }) {
    if (!connection || saving || testing) return;
    const selected = event.currentTarget.value as AssistantProvider;
    if (selected === connection.provider) return;
    pendingProvider = selected;
    try {
      const updated = await invoke<AssistantConnection>('mcp_assistant_settings_select', {
        expectedRevision: connection.selectionRevision, provider: selected,
      });
      if (!disposed) applyConnection(updated);
      notify(updated.provider === 'off' ? 'Assistant turned off.' : 'Assistant provider saved.');
    } catch (cause) {
      notify(failure(cause, 'Assistant settings could not be saved.'), 'error');
      if (!disposed) {
        void loadAgents();
        const latest = await invoke<AssistantConnection>('mcp_assistant_settings_get').catch(() => null);
        if (latest && !disposed) applyConnection(latest);
      }
    } finally {
      if (!disposed) pendingProvider = null;
    }
  }

  async function testAdapter() {
    if (!adapter || saving || testing) return;
    const { agent, label } = adapter;
    testing = true;
    try {
      await invoke('mcp_managed_acp_probe', { provider: agent });
      notify(`${label} passed the connection test.`);
    } catch (cause) {
      notify(`${label} failed the connection test. ${failure(cause, 'The adapter could not connect.')}`, 'error');
      if (!disposed) void loadAgents();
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

  $effect(() => {
    const ready = modelConnection !== null;
    untrack(() => {
      modelLoadRevision++;
      modelsLoading = false;
      modelCatalog = null;
      modelError = '';
      if (ready) void loadModels();
    });
  });
</script>

<svelte:window onfocus={loadAgents} />

<section class="panel preferences-panel assistant-provider" aria-label="Assistant provider">
  <div class="panel-heading"><h2>Assistant provider</h2></div>
  {#if native}
    <div class="settings-form" aria-busy={saving || testing || !connection || !agentsLoaded}>
      <label for="assistant-provider" class="field-label">Provider</label>
      <div class="provider-row">
        <select id="assistant-provider" class="text-input" value={provider} onchange={selectProvider} disabled={saving || testing || !connection || !agentsLoaded}>
          <option value="off">Off</option>
          {#each providers as item (item.value)}
            {@const installed = availableProviders.includes(item)}
            <option value={item.value} disabled={!installed}>{item.label}{agentsLoaded && !installed ? ' (Not detected)' : ''}</option>
          {/each}
        </select>
        {#if adapter}
          <button id="assistant-provider-test" type="button" class="secondary-button" disabled={saving || testing} aria-busy={testing} onclick={testAdapter}>
            {#if testing}<span class="test-spinner" aria-hidden="true"></span>{:else}<Icon name="check" size={14} />{/if}
            {testing ? 'Testing…' : 'Test'}
          </button>
        {/if}
      </div>
      {#if unavailableSelection}
        <p class="diagnostic-message" role="status">The saved agent is unavailable. Choose an installed agent or turn the Assistant off.</p>
      {:else if agentsLoaded && !availableProviders.length}
        <p class="diagnostic-message" role="status">No ACP adapters detected. Install a supported adapter, then return to Cockpit.</p>
      {:else if adapter}
        <p class="diagnostic-message">Sign in through the installed adapter before sending a message.</p>
      {/if}
      {#if modelProvider}
        <div class="model-settings" aria-busy={modelsLoading || modelsSaving}>
          <label for="assistant-chat-model" class="field-label">Model</label>
          <select id="assistant-chat-model" class="text-input" value={draftChatModel}
            disabled={modelControlsBusy || (!modelOptions.length && !draftChatModel)}
            onchange={event => changeModel('chatModel', event)}>
            <option value="">Default{modelCatalog?.currentModel ? ` (${modelCatalog.currentModel})` : ''}</option>
            {#if draftChatModel && !modelOptions.some(option => option.id === draftChatModel)}
              <option value={draftChatModel} disabled>{draftChatModel} (saved, unavailable)</option>
            {/if}
            {#each modelOptions as option (option.id)}
              <option value={option.id}>{option.label}</option>
            {/each}
          </select>
          <label for="assistant-auto-model" class="field-label">Auto validation model</label>
          <select id="assistant-auto-model" class="text-input" value={draftAutoModel}
            disabled={modelControlsBusy || (!modelOptions.length && !draftAutoModel)}
            onchange={event => changeModel('autoModel', event)}>
            <option value="">Default (lightweight)</option>
            {#if draftAutoModel && !modelOptions.some(option => option.id === draftAutoModel)}
              <option value={draftAutoModel} disabled>{draftAutoModel} (saved, unavailable)</option>
            {/if}
            {#each modelOptions as option (option.id)}
              <option value={option.id}>{option.label}</option>
            {/each}
          </select>
          {#if modelsLoading}
            <p class="diagnostic-message" role="status">Loading available models…</p>
          {:else if modelCatalog && !modelCatalog.canSwitch}
            <p class="diagnostic-message">This adapter does not allow model switching.</p>
          {/if}
          {#if modelError}
            <p class="field-error" role="alert">{modelError}</p>
            <button class="secondary-button" type="button" disabled={modelControlsBusy} onclick={() => { void loadModels(); }}><Icon name="refresh" size={14} />Retry</button>
          {/if}
        </div>
      {/if}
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
      {#if discoveryError}<p class="field-error" role="alert">{discoveryError}</p>{/if}
    </div>
  {:else}
    <div class="preference-row"><p>Open the Cockpit desktop app to choose an assistant provider.</p></div>
  {/if}
</section>

<style>
  .settings-form { display: grid; gap: 12px; padding: 0 var(--ui-panel-padding) var(--ui-panel-padding); }
  .panel-heading { border-bottom: 0; }
  .provider-row { display: flex; align-items: center; gap: 8px; }
  .provider-row select { flex: 1; min-width: 0; }
  .provider-row button { min-width: 94px; justify-content: center; white-space: nowrap; }
  .test-spinner { width: 14px; height: 14px; flex: none; border: 2px solid var(--line); border-top-color: var(--accent); border-radius: 50%; animation: test-spin .8s linear infinite; }
  @keyframes test-spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .test-spinner { animation: none; } }
  .diagnostic-message { margin: 0; color: var(--muted); font-size: var(--ui-text-size); }
  .model-settings { display: grid; gap: 8px; padding-top: 10px; }
  .field-error { margin: 0; color: var(--danger, #e5b19b); }
  .tool-call-setting { padding: 10px 0 0; border: 0; }
  .tool-call-setting select { width: auto; min-width: 130px; }
</style>

<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import Icon from '../Icon.svelte';

  type Settings = { enabled: boolean; port: number; model: string };
  type StoredSettings = { revision: number; settings: Settings };
  const native = isTauri();
  let port = $state<number | undefined>(11434);
  let enabled = $state(false);
  let saved = $state<StoredSettings | null>(null);
  let loadingSettings = $state(true);
  let savingSettings = $state(false);
  let settingsError = $state('');
  let model = $state('');
  let discoveredModels = $state<string[]>([]);
  let findingModels = $state(false);
  let modelLookupMessage = $state('');
  let testingModel = $state(false);
  let modelTestMessage = $state('');
  let modelTestError = $state('');
  let testedConnection = $state('');
  let diagnosticRevision = 0;
  let disposed = false;
  const portError = $derived(port === undefined || !Number.isInteger(port) || port < 1024 || port > 65535 ? 'Enter a port from 1024 to 65535.' : '');
  const draftSettings = $derived<Settings>({ enabled, port: port ?? 0, model: model.trim() });
  const hasUnsavedSettings = $derived(!saved || saved.settings.enabled !== draftSettings.enabled || saved.settings.port !== draftSettings.port || saved.settings.model !== draftSettings.model);
  const requiresModelTest = $derived(enabled && (!saved?.settings.enabled || saved.settings.port !== draftSettings.port || saved.settings.model !== draftSettings.model));
  const testMatchesDraft = $derived(!!testedConnection && testedConnection === `${port}:${model.trim()}`);
  const canSave = $derived(native && !!saved && hasUnsavedSettings && !loadingSettings && !savingSettings && !portError && (!requiresModelTest || testMatchesDraft));
  const errorMessage = (cause: unknown) => cause instanceof Error ? cause.message : String(cause);

  function invalidateDiagnostics() {
    diagnosticRevision += 1;
    findingModels = false;
    testingModel = false;
    modelLookupMessage = '';
    modelTestMessage = '';
    modelTestError = '';
    testedConnection = '';
  }

  function applyStoredSettings(result: StoredSettings) {
    saved = result;
    enabled = result.settings.enabled;
    port = result.settings.port;
    model = result.settings.model;
    invalidateDiagnostics();
    discoveredModels = [];
  }

  async function reloadSettings(): Promise<boolean> {
    if (!native) return false;
    loadingSettings = true;
    settingsError = '';
    try {
      const result = await invoke<StoredSettings>('mcp_ollama_settings_get', {});
      if (!disposed) applyStoredSettings(result);
      return true;
    } catch (cause) {
      if (!disposed) settingsError = errorMessage(cause);
      return false;
    } finally {
      if (!disposed) loadingSettings = false;
    }
  }

  async function saveSettings() {
    if (!canSave || !saved) return;
    savingSettings = true;
    settingsError = '';
    try {
      const result = await invoke<StoredSettings>('mcp_ollama_settings_save', {
        settings: { expectedRevision: saved.revision, ...draftSettings }
      });
      if (!disposed) applyStoredSettings(result);
    } catch (cause) {
      if (!disposed) {
        const saveError = errorMessage(cause);
        const reloaded = await reloadSettings();
        if (!disposed) settingsError = reloaded ? `${saveError} Settings were reloaded; review the current values and try again.` : `${saveError} Reload the saved settings before trying again.`;
      }
    } finally {
      if (!disposed) savingSettings = false;
    }
  }

  onMount(() => { void reloadSettings(); });

  function onPortEdit() {
    invalidateDiagnostics();
    discoveredModels = [];
  }

  async function findModels() {
    if (!native || portError || findingModels) return;
    const revision = diagnosticRevision;
    const requestedPort = port;
    findingModels = true;
    modelLookupMessage = '';
    try {
      const { models } = await invoke<{ models: string[] }>('mcp_ollama_models', { port: requestedPort });
      if (disposed || revision !== diagnosticRevision) return;
      discoveredModels = models;
      modelLookupMessage = models.length ? `${models.length} model${models.length === 1 ? '' : 's'} found.` : 'No models found.';
    } catch (cause) {
      if (!disposed && revision === diagnosticRevision) modelLookupMessage = errorMessage(cause);
    } finally {
      if (!disposed && revision === diagnosticRevision) findingModels = false;
    }
  }

  async function testModel() {
    const requestedModel = model.trim();
    if (!native || portError || !requestedModel || testingModel) return;
    const revision = diagnosticRevision;
    const requestedPort = port;
    testingModel = true;
    modelTestMessage = '';
    modelTestError = '';
    testedConnection = '';
    try {
      const result = await invoke<{ model: string; streaming: boolean; tools: boolean }>('mcp_ollama_probe', { port: requestedPort, model: requestedModel });
      if (disposed || revision !== diagnosticRevision) return;
      if (result.streaming && result.tools) {
        modelTestMessage = `${result.model} is ready for streaming and Cockpit tools.`;
        testedConnection = `${requestedPort}:${requestedModel}`;
      }
      else modelTestError = `${result.model} is missing ${[!result.streaming && 'streaming', !result.tools && 'Cockpit tools'].filter(Boolean).join(' and ')} support.`;
    } catch (cause) {
      if (!disposed && revision === diagnosticRevision) modelTestError = errorMessage(cause);
    } finally {
      if (!disposed && revision === diagnosticRevision) testingModel = false;
    }
  }

  onDestroy(() => { disposed = true; });
</script>

<section class="panel preferences-panel local-assistant" aria-label="Local assistant">
  <div class="panel-heading"><h2>Local assistant</h2><span class="quiet-tag">Ollama</span></div>
  <div class="preference-row"><p id="local-assistant-help">Choose a model installed in Ollama on this computer. After you enable and save the connection, open the assistant from the bottom bar.</p></div>
  {#if native}
    <div class="settings-form" aria-busy={loadingSettings || savingSettings}>
      <label class="enabled-toggle"><input id="local-assistant-enabled" type="checkbox" bind:checked={enabled} disabled={loadingSettings || savingSettings} /><span>Enable local assistant</span></label>
      <div class="connection-fields">
        <label><span class="field-label">Port</span><input class="text-input" type="number" min="1024" max="65535" step="1" bind:value={port} oninput={onPortEdit} disabled={loadingSettings || savingSettings} aria-invalid={!!portError} aria-describedby={portError ? 'local-assistant-port-error' : undefined} />{#if portError}<span class="field-error" id="local-assistant-port-error">{portError}</span>{/if}</label>
        <label for="local-assistant-model"><span class="field-label">Model</span><input class="text-input" id="local-assistant-model" bind:value={model} oninput={invalidateDiagnostics} placeholder="llama3.2" autocomplete="off" spellcheck="false" disabled={loadingSettings || savingSettings} /></label>
      </div>
      <div class="model-actions">
        <button class="secondary-button" id="local-assistant-find-models" type="button" onclick={() => { void findModels(); }} disabled={loadingSettings || !!portError || findingModels || testingModel}><Icon name="search" size={14} />Find models</button>
        <button class="secondary-button" id="local-assistant-test-model" type="button" onclick={() => { void testModel(); }} disabled={loadingSettings || !!portError || !model.trim() || findingModels || testingModel}><Icon name="check" size={14} />Test model</button>
        <button class="primary-button" id="local-assistant-save" type="button" onclick={() => { void saveSettings(); }} disabled={!canSave}><Icon name="save" size={14} />Save</button>
      </div>
      {#if modelLookupMessage}<span class="diagnostic-message" role="status">{modelLookupMessage}</span>{/if}
      {#if modelTestMessage}<span class="diagnostic-message" id="local-assistant-model-test-result" role="status">{modelTestMessage}</span>{/if}
      {#if modelTestError}<span class="field-error" id="local-assistant-model-test-error" role="alert">{modelTestError}</span>{/if}
      {#if loadingSettings}<span class="diagnostic-message" role="status">Loading saved connection…</span>{/if}
      {#if settingsError}<div class="settings-error" role="alert"><span>{settingsError}</span><button class="secondary-button" type="button" onclick={() => { void reloadSettings(); }} disabled={loadingSettings}><Icon name="refresh" size={14} />Reload</button></div>{/if}
      {#if discoveredModels.length}<label class="model-picker"><span class="field-label">Discovered models</span><select class="text-input" id="local-assistant-discovered-models" value="" disabled={loadingSettings} onchange={event => { const selected = event.currentTarget.value; if (selected) { model = selected; invalidateDiagnostics(); } }}><option value="">Choose a discovered model</option>{#each discoveredModels as discoveredModel (discoveredModel)}<option value={discoveredModel}>{discoveredModel}</option>{/each}</select></label>{/if}
    </div>
  {:else}
    <div class="preference-row"><p>Open the Cockpit desktop app to use the local assistant.</p></div>
  {/if}
</section>

<style>
  .local-assistant { margin-top: var(--ui-section-gap); }
  .preference-row p { line-height: var(--ui-line-height); max-width: 620px; }
  .settings-form { display: grid; gap: 12px; padding: 0 var(--ui-panel-padding) var(--ui-panel-padding); }
  .enabled-toggle { display: flex; align-items: center; gap: 9px; }
  .enabled-toggle input { width: auto; }
  .settings-error { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; color: var(--danger,#e5b19b); }
  .connection-fields { display: grid; grid-template-columns: 130px minmax(0,1fr); gap: 12px; }
  label { display: grid; align-content: start; gap: 8px; min-width: 0; }
  .model-actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .model-picker { margin-top: 2px; }
  .diagnostic-message { color: var(--muted); font-size: var(--ui-text-size); }
  input { width: 100%; min-width: 0; }
  .field-error { color: var(--danger,#e5b19b); }
  @media(max-width:520px) { .connection-fields { grid-template-columns: 1fr; } }
</style>

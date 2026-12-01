<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import Icon from '../Icon.svelte';

  type ProbeResult = { model: string; streaming: boolean; tools: boolean };
  type Provider = { endpoint: string; model: string };
  type Snapshot = { revision: number; provider: Provider | null; unavailable?: boolean };
  const native = isTauri();
  let endpoint = $state('https://api.openai.com/v1');
  let model = $state('');
  let apiKey = $state('');
  let busy = $state(false);
  let loading = $state(true);
  let saved = $state<Snapshot>({ revision: 0, provider: null });
  let message = $state('');
  let error = $state('');
  let revision = 0;
  let draftRevision = 0;
  let settingsReadGeneration = 0;
  let disposed = false;
  let unlistenSettings: (() => void) | undefined;

  const byteLength = (value: string) => new TextEncoder().encode(value).length;
  const endpointError = $derived(validateEndpoint(endpoint));
  const modelError = $derived(!model.trim() ? 'Enter a model name.' : byteLength(model.trim()) > 128 ? 'Model names can contain up to 128 bytes.' : '');
  const keyError = $derived(!apiKey ? 'Enter an API key.' : byteLength(apiKey) > 4096 ? 'API keys can contain up to 4,096 bytes.' : '');

  function validateEndpoint(value: string): string {
    const trimmed = value.trim();
    if (!trimmed) return 'Enter an endpoint URL.';
    if (byteLength(trimmed) > 2048) return 'Endpoint URLs can contain up to 2,048 bytes.';
    if (/[\\?#]/.test(trimmed)) return 'Remove backslashes, query parameters, and fragments from the endpoint.';
    try {
      const url = new URL(trimmed);
      const authority = trimmed.match(/^[a-z][a-z\d+.-]*:\/\/([^/]+)/i)?.[1] ?? '';
      if (!authority) return 'Enter a complete endpoint URL.';
      if (authority.includes('@')) return 'Remove credentials from the endpoint URL.';
      const octets = url.hostname.split('.');
      const ipv4 = octets.map(Number);
      const isIpv4Literal = ipv4.length === 4 && ipv4.every((part, index) =>
        Number.isInteger(part) && part >= 0 && part <= 255 && String(part) === octets[index]);
      const loopback = (isIpv4Literal && ipv4[0] === 127) || url.hostname === '[::1]';
      if (url.protocol !== 'https:' && !(url.protocol === 'http:' && loopback)) return 'Use HTTPS or HTTP on a literal loopback address.';
      if (!url.hostname) return 'Enter a valid endpoint host.';
      return '';
    } catch {
      return 'Enter a valid endpoint URL.';
    }
  }

  function edited() {
    revision += 1;
    message = '';
    error = '';
  }

  function editedDraft() {
    draftRevision += 1;
    edited();
  }

  function applySettings(snapshot: Snapshot, replaceDraft = false) {
    if (snapshot.revision < saved.revision) return;
    saved = snapshot;
    if (replaceDraft || draftRevision === 0) {
      endpoint = snapshot.provider?.endpoint ?? 'https://api.openai.com/v1';
      model = snapshot.provider?.model ?? '';
    }
  }

  async function loadSettings() {
    loading = true;
    const generation = ++settingsReadGeneration;
    try {
      const snapshot = await invoke<Snapshot>('mcp_chat_completions_settings_get', {});
      if (!disposed && generation === settingsReadGeneration) applySettings(snapshot);
    } catch (cause) {
      if (!disposed && generation === settingsReadGeneration) error = safeFailure(cause, '');
    } finally {
      if (!disposed && generation === settingsReadGeneration) loading = false;
    }
  }

  function safeFailure(cause: unknown, key: string): string {
    if (typeof cause !== 'string' || cause.length > 500) return 'The connection test failed. Check the endpoint, model, and API key, then try again.';
    const clean = cause.replace(/[\u0000-\u001f\u007f]/g, ' ').trim();
    if (!clean || (key && clean.includes(key))) return 'The connection test failed. Check the endpoint, model, and API key, then try again.';
    return clean;
  }

  async function testConnection() {
    const requestedEndpoint = endpoint.trim();
    const requestedModel = model.trim();
    const key = apiKey;
    if (!native || busy || endpointError || modelError || keyError) return;
    const requestRevision = revision;
    apiKey = '';
    message = '';
    error = '';
    busy = true;
    try {
      const result = await invoke<ProbeResult>('mcp_chat_completions_probe', {
        endpoint: requestedEndpoint,
        model: requestedModel,
        apiKey: key,
      });
      if (disposed || requestRevision !== revision) return;
      if (result.streaming && result.tools) {
        message = `${requestedModel} supports streaming and Cockpit tools.`;
      } else {
        error = `${requestedModel} is missing ${[!result.streaming && 'streaming', !result.tools && 'Cockpit tools'].filter(Boolean).join(' and ')} support.`;
      }
    } catch (cause) {
      if (!disposed && requestRevision === revision) error = safeFailure(cause, key);
    } finally {
      if (!disposed) busy = false;
    }
  }

  async function saveProvider() {
    const requestedEndpoint = endpoint.trim();
    const requestedModel = model.trim();
    const key = apiKey;
    if (!native || busy || loading || saved.unavailable || endpointError || modelError || keyError) return;
    const requestRevision = revision;
    settingsReadGeneration += 1;
    apiKey = '';
    message = '';
    error = '';
    busy = true;
    try {
      const snapshot = await invoke<Snapshot>('mcp_chat_completions_settings_save', {
        expectedRevision: saved.revision,
        endpoint: requestedEndpoint,
        model: requestedModel,
        apiKey: key,
      });
      if (disposed || requestRevision !== revision) return;
      applySettings(snapshot, true);
      message = requestedModel + ' was tested and saved.';
    } catch (cause) {
      if (!disposed && requestRevision === revision) error = safeFailure(cause, key);
    } finally {
      if (!disposed) busy = false;
    }
  }

  async function testSavedProvider() {
    if (!native || busy || loading || !saved.provider) return;
    const requestRevision = revision;
    message = '';
    error = '';
    busy = true;
    try {
      const result = await invoke<ProbeResult>('mcp_chat_completions_settings_probe', {
        expectedRevision: saved.revision,
      });
      if (disposed || requestRevision !== revision) return;
      message = result.model + ' supports streaming and Cockpit tools.';
    } catch (cause) {
      if (!disposed && requestRevision !== revision) return;
      if (!disposed) error = safeFailure(cause, '');
      if (!disposed && typeof cause === 'string' && /changed|stale|revision/i.test(cause)) void loadSettings();
    } finally {
      if (!disposed) busy = false;
    }
  }

  async function removeProvider() {
    if (!native || busy || loading || (!saved.provider && !saved.unavailable)) return;
    const requestRevision = revision;
    settingsReadGeneration += 1;
    message = '';
    error = '';
    busy = true;
    try {
      const snapshot = await invoke<Snapshot>('mcp_chat_completions_settings_remove', {
        expectedRevision: saved.revision,
      });
      if (disposed || requestRevision !== revision) return;
      applySettings(snapshot, true);
      message = 'Saved API connection removed.';
    } catch (cause) {
      if (!disposed && requestRevision === revision) error = safeFailure(cause, '');
      if (!disposed && typeof cause === 'string' && /changed|stale|revision/i.test(cause)) void loadSettings();
    } finally {
      if (!disposed) busy = false;
    }
  }

  onMount(() => {
    let active = true;
    void listen<number>('assistant-chat-completions-settings-changed', () => {
      if (!disposed) void loadSettings();
    }).then(unlisten => {
      if (!active || disposed) unlisten();
      else {
        unlistenSettings = unlisten;
        void loadSettings();
      }
    }).catch(() => { if (!disposed) void loadSettings(); });
    return () => { active = false; };
  });

  onDestroy(() => {
    disposed = true;
    revision += 1;
    settingsReadGeneration += 1;
    unlistenSettings?.();
    apiKey = '';
  });
</script>

<section class="panel preferences-panel api-connection" aria-label="API connection">
  <div class="panel-heading"><h2>API connection</h2><span class="quiet-tag">OpenAI compatible</span></div>
  <div class="preference-row"><p id="api-connection-help">Configure an API-key-backed Chat Completions provider. Its key is protected by the operating system and never shown again.</p></div>
  {#if native}
    {#if loading}<div class="preference-row"><p role="status">Loading saved provider settings…</p></div>{/if}
    {#if saved.provider || saved.unavailable}<div class="preference-row saved-provider" aria-label="Saved API provider"><div>{#if saved.unavailable}<strong>Saved API connection unavailable</strong><p class="field-hint">The protected connection cannot be read. Remove it to configure another provider.</p>{:else}<strong>Saved provider</strong><p>{saved.provider?.model} · {saved.provider?.endpoint}</p><p class="field-hint">API key is protected on this device.</p>{/if}</div><div class="probe-actions">{#if saved.provider}<button id="api-connection-test-saved" class="secondary-button" type="button" disabled={busy || loading} onclick={testSavedProvider}><Icon name="refresh" size={14} />Test</button>{/if}<button id="api-connection-remove" class="secondary-button" type="button" disabled={busy || loading} onclick={removeProvider}><Icon name="trash" size={14} />Remove</button></div></div>{/if}
    <form class="probe-form" aria-busy={busy} onsubmit={event => { event.preventDefault(); void testConnection(); }}>
      <label for="api-connection-endpoint"><span class="field-label">Endpoint</span><input id="api-connection-endpoint" class="text-input" type="url" maxlength="2048" bind:value={endpoint} oninput={editedDraft} autocomplete="url" spellcheck="false" disabled={busy || loading} aria-describedby={endpointError ? 'api-connection-endpoint-error api-connection-transport-help' : 'api-connection-transport-help'} aria-invalid={!!endpointError} /><span id="api-connection-transport-help" class="field-hint">Use HTTPS, or HTTP on a literal IPv4 or IPv6 loopback address.</span>{#if endpointError}<span class="field-error" id="api-connection-endpoint-error">{endpointError}</span>{/if}</label>
      <label for="api-connection-model"><span class="field-label">Model</span><input id="api-connection-model" class="text-input" maxlength="128" bind:value={model} oninput={editedDraft} autocomplete="off" spellcheck="false" disabled={busy || loading} aria-invalid={!!modelError} aria-describedby={modelError ? 'api-connection-model-error' : undefined} />{#if modelError}<span class="field-error" id="api-connection-model-error">{modelError}</span>{/if}</label>
      <label for="api-connection-key"><span class="field-label">API key</span><input id="api-connection-key" class="text-input" type="password" maxlength="4096" bind:value={apiKey} oninput={edited} autocomplete="off" spellcheck="false" disabled={busy} aria-invalid={!busy && !!keyError} aria-describedby={!busy && keyError ? 'api-connection-key-error' : undefined} />{#if !busy && keyError}<span class="field-error" id="api-connection-key-error">{keyError}</span>{/if}</label>
      <div class="probe-actions"><button class="secondary-button" type="submit" disabled={busy || loading || !!endpointError || !!modelError || !!keyError}><Icon name="check" size={14} />{busy ? 'Testing…' : 'Test connection'}</button><button id="api-connection-save" class="secondary-button" type="button" disabled={busy || loading || !!saved.unavailable || !!endpointError || !!modelError || !!keyError} onclick={saveProvider}><Icon name="save" size={14} />Save</button></div>
      {#if message}<p class="diagnostic-message" role="status">{message}</p>{/if}
      {#if error}<p class="field-error" role="alert">{error}</p>{/if}
    </form>
  {:else}
    <div class="preference-row"><p>Open the Cockpit desktop app to test an API connection.</p></div>
  {/if}
</section>

<style>
  .api-connection { margin-top: var(--ui-section-gap); }
  .saved-provider { align-items: center; flex-wrap: wrap; }
  .saved-provider > div:first-child { min-width: 0; overflow-wrap: anywhere; }
  .preference-row p { line-height: var(--ui-line-height); max-width: 620px; }
  .probe-form { display: grid; gap: 12px; padding: 0 var(--ui-panel-padding) var(--ui-panel-padding); }
  label { display: grid; align-content: start; gap: 8px; min-width: 0; }
  input { width: 100%; min-width: 0; }
  .field-hint, .diagnostic-message { color: var(--muted); font-size: var(--ui-text-size); }
  .field-error { color: var(--danger,#e5b19b); }
  .probe-actions { display: flex; flex-wrap: wrap; gap: 8px; }
</style>

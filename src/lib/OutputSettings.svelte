<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import OptionalDependencies, { driverSetupActive } from './OptionalDependencies.svelte';
  import Icon from './Icon.svelte';
  import { gatewayRequest } from './gateway';
  import {guardUiSettings} from './ui-settings-guard';
  import { desktopStatus, type DesktopStatus } from './profile-desktop-runtime';
  import type { WireFrame } from './streams/protocol';
  import type { VisibilityStatus } from './visibility';
  import type { NativeSystemInventory } from './system-inventory-providers';
  import { SharedObservations, type ObservationState } from './streams/shared';
  import { visibleObservation } from './visible-observation';
  import { outputInventory, outputDrivers, type OutputInventory } from './output-inventory';

  const settingsRequest=guardUiSettings(gatewayRequest);
  let visibility = $state.raw<VisibilityStatus | null>(null);
  type DesktopSettings = { enabled: boolean; qualified: boolean; scope: DesktopStatus['scope']; reason: string; error: string | null };
  let desktop = $state.raw<DesktopSettings | null>(null);
  let inventory = $state.raw<OutputInventory | null>(null);
  let inventoryPending = $state(false), inventoryError = $state('');
  let driverSnapshot = $state.raw<NativeSystemInventory['drivers'] & { observationError?: string }>();
  let driverPending = $state(false), driverError = $state('');
  let busy = $state(''), error = $state('');
  let disposed = false;
  let visibleEpoch = 0;
  let visibilityRequest = 0;
  const nativeApp = isTauri();
  const drivers = $derived(driverSnapshot);
  const vjoyDriver = $derived(drivers?.vjoy);
  const hidHideDriver = $derived(drivers?.hidhide);
  const virtualIssue = $derived(vjoyDriver?.error || inventory?.diagnostics.find(message => /virtual|vjoy/i.test(message)));
  const virtualSlots = $derived(inventory?.virtualDevices ?? []);
  const virtualEnabled = $derived(vjoyDriver?.installed === true && !virtualIssue && virtualSlots.length > 0);
  const hidingSetupIssue = $derived(hidHideDriver?.installed === true && visibility?.selfAccess?.ready === false ? visibility.selfAccess.message : '');
  const hidingIssue = $derived(visibility?.settingsError || hidHideDriver?.error || hidingSetupIssue);
  const hidingEnabled = $derived(hidHideDriver?.installed === true && visibility?.enabled && visibility.qualified && !hidingIssue);

  function desktopSettings(frame: WireFrame): DesktopSettings {
    const value = frame.payload;
    if (frame.topic !== 'settings.desktop' || frame.source !== 'desktop-settings' || !['snapshot', 'change'].includes(frame.kind)
      || !value || typeof value !== 'object' || Array.isArray(value)) {
      throw new Error('Keyboard and mouse settings observation is malformed.');
    }
    const payload = value as Record<string, unknown>;
    const scope = payload.scope as Record<string, unknown> | null;
    if (Object.keys(payload).length !== 5 || typeof payload.enabled !== 'boolean'
      || typeof payload.qualified !== 'boolean' || !scope || Array.isArray(scope)
      || Object.keys(scope).length !== 1 || !['application', 'desktop-wide'].includes(String(scope.kind))
      || typeof payload.reason !== 'string' || !(payload.error === null || typeof payload.error === 'string')) {
      throw new Error('Keyboard and mouse settings observation is malformed.');
    }
    return { enabled: payload.enabled, qualified: payload.qualified, scope: payload.scope as DesktopSettings['scope'],
      reason: payload.reason, error: payload.error as string | null };
  }

  function observeDesktopSettings(state: ObservationState) {
    if (state.status !== 'ready' || !state.frame) {
      desktop = null;
      return;
    }
    try { desktop = desktopSettings(state.frame); }
    catch (reason) {
      desktop = null;
      if (!disposed) error = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function changeEnablement(event: Event, current: () => boolean, save: (enabled: boolean) => Promise<void>) {
    const input = event.currentTarget as HTMLInputElement;
    await save(input.checked);
    input.checked = current();
  }

  async function loadInventory(inspect = false) {
    const result = await gatewayRequest({ command: 'system_inventory', ...(inspect ? { refresh: true } : {}) });
    if (!result.systemInventory) throw new Error('Virtual controller inspection is unavailable.');
  }
  function observeInventory(state: ObservationState) {
    const current = outputInventory(state);
    inventory = current?.ready ? current : null;
    inventoryPending = state.status === 'connecting' || current?.ready === false;
    inventoryError = !current && state.status !== 'connecting' ? state.error ?? 'Virtual controller inventory observation is unavailable.' : '';
  }
  async function loadVisibility() {
    const request = ++visibilityRequest;
    try {
      const result = await gatewayRequest({ command: 'controller_visibility_status' });
      if (disposed || request !== visibilityRequest) return;
      if (!result.controllers?.visibility) throw new Error('Device hiding settings are unavailable.');
      visibility = result.controllers.visibility;
    } catch (reason) {
      if (!disposed && request === visibilityRequest) throw reason;
    }
  }
  async function refresh(inspect = true) {
    if (busy) return;
    const epoch = visibleEpoch;
    busy = 'refresh'; error = '';
    const results = await Promise.allSettled([
      loadInventory(inspect),
      loadVisibility(),
    ]);
    if (!disposed && epoch === visibleEpoch) {
      error = results.filter((result): result is PromiseRejectedResult => result.status === 'rejected').map(result => String(result.reason instanceof Error ? result.reason.message : result.reason)).join(' ');
      busy = '';
    }
  }
  async function enableDesktop(enabled: boolean) {
    if (busy || !desktop) return;
    busy = 'desktop'; error = '';
    try {
      const current = desktop;
      const latest = desktopStatus((await settingsRequest({ command: 'profile_desktop_status' })).desktop);
      if (!latest.qualified || latest.error) throw new Error(latest.error ?? latest.reason ?? 'Keyboard and mouse output is unavailable.');
      if (!desktop || desktop.enabled !== latest.enabled || desktop.scope.kind !== latest.scope.kind
        || current.enabled !== desktop.enabled || current.scope.kind !== desktop.scope.kind
        || current.qualified !== desktop.qualified || current.error !== desktop.error) {
        throw new Error('Keyboard and mouse settings changed. Wait for the current settings observation before changing them.');
      }
      await settingsRequest({ command: 'profile_desktop_configure', enabled, scope: latest.scope });
    } catch (reason) { if (!disposed) error = reason instanceof Error ? reason.message : String(reason); }
    finally { if (!disposed) busy = ''; }
  }
  async function manageDriver(command: 'open_hidhide' | 'open_vjoy') {
    busy = command; error = '';
    try { await invoke(command); }
    catch (reason) { if (!disposed) error = reason instanceof Error ? reason.message : String(reason); }
    finally { if (!disposed) busy = ''; }
  }
  onMount(() => {
    const observations = new SharedObservations();
    const showError = (reason: unknown) => { if (!disposed && !document.hidden) error = String(reason); };
    const readOnCommit = (
      topic: string, load: () => Promise<void>, retire: () => void,
    ) => {
      let started = false;
      return visibleObservation(observations, topic, state => {
        const unavailable = state.status === 'error' || state.status === 'lost';
        if (state.status === 'ready' || (unavailable && !started)) {
          started = true;
          const epoch = visibleEpoch;
          void load().catch(reason => { if (epoch === visibleEpoch) showError(reason); });
        }
      }, () => {
        started = false;
        retire();
      });
    };
    const driversReader = visibleObservation(observations, 'system.inventory.drivers', state => {
      const payload = state.frame?.payload;
      const current = state.status === 'ready' && state.frame?.source === 'system-inventory' && outputDrivers(payload) ? payload : undefined;
      const pending = state.status === 'connecting' || (state.status === 'ready' && state.frame?.source === 'system-inventory'
        && !!payload && typeof payload === 'object' && !Array.isArray(payload) && Object.keys(payload).length === 0);
      driverSnapshot = current;
      driverPending = pending;
      driverError = !current && !pending ? state.error ?? 'Driver inspection observation is unavailable.' : '';
    }, () => { driverSnapshot = undefined; driverPending = false; driverError = ''; });
    const readers = [
      visibleObservation(observations, 'system.inventory.vjoy', () => {}),
      visibleObservation(observations, 'settings.desktop', observeDesktopSettings, () => { desktop = null; }),
      driversReader,
      visibleObservation(observations, 'system.inventory', observeInventory, () => {
        visibleEpoch++;
        inventory = null; inventoryPending = false; inventoryError = ''; error = '';
        if (busy === 'refresh') busy = '';
      }),
      readOnCommit('controllers.visibility', loadVisibility, () => { visibilityRequest++; visibility = null; }),
    ];
    for (const reader of readers) reader.setVisible(true);
    return () => {
      disposed = true;
      for (const reader of readers) reader.close();
      observations.close();
    };
  });
</script>

<section class="output-settings" aria-label="Controller and desktop output settings">
  <header class="output-header">
    <div><h2>Device management</h2><p>Set up this computer once. Choose mappings and device hiding in Profiles.</p></div>
    <button class="secondary-button" disabled={!!busy} onclick={() => refresh(true)}><Icon name="refresh" size={14} />{busy === 'refresh' ? 'Refreshing…' : 'Refresh'}</button>
  </header>
  {#if error}<p class="setup-error" role="alert"><Icon name="alert" size={16} /><span>{error}</span></p>{/if}
  {#if inventoryError}<p class="setup-error" role="alert"><Icon name="alert" size={16} /><span>{inventoryError}</span></p>{/if}
  {#if driverError}<p class="setup-error" role="alert"><Icon name="alert" size={16} /><span>{driverError}</span></p>{/if}
  {#if driverSnapshot?.observationError}<p class="status-note">{driverSnapshot.observationError}</p>{/if}
  <section class="panel output-card" aria-label="Virtual controllers">
    <div class="card-heading">
      <span class="output-icon"><Icon name="gamepad" size={21} /></span>
      <div class="card-title"><h3>Virtual controllers</h3><span>vJoy{#if vjoyDriver?.installed && vjoyDriver.version}<span class="driver-version">{' · '}{vjoyDriver.version}</span>{/if}</span></div>
      <span class="setup-status" class:enabled={virtualEnabled} class:attention={!!virtualIssue} role="status">{inventory && drivers ? vjoyDriver?.installed === false ? 'Not installed' : virtualIssue ? 'Needs attention' : virtualEnabled ? 'Enabled' : 'Not configured' : busy === 'refresh' || inventoryPending || driverPending ? 'Checking…' : 'Not inspected'}</span>
    </div>
    <div class="card-body">
      <p>Publish virtual controller inputs on Windows. Configure a layout here, then add a virtual controller block to a profile.</p>
      {#if virtualIssue}<p class="status-note">{virtualIssue}</p>{/if}
      {#if inventory && drivers && vjoyDriver?.installed !== false && virtualSlots.length}
        <ul class="virtual-slots" aria-label="Configured virtual controllers">{#each virtualSlots as slot (slot.id)}<li><strong>{slot.name}</strong><span>{slot.status}{slot.owner ? ` · ${slot.owner}` : ''}</span></li>{/each}</ul>
      {:else if inventory && drivers && vjoyDriver?.installed !== false}<p class="status-note">No configured vJoy controllers detected. Configure a controller layout in the vJoy app.</p>{/if}
    </div>
    {#if nativeApp && drivers?.supported && (vjoyDriver?.installed === false || driverSetupActive('vjoy'))}<div class="card-footer"><OptionalDependencies only="vjoy" disabled={!!busy} /></div>
    {:else if nativeApp}<div class="card-footer"><span>Open the vJoy configuration app. Windows may ask for administrator approval.</span><button class="secondary-button" disabled={!!busy} onclick={() => manageDriver('open_vjoy')}><Icon name="settings" size={14} />Manage</button></div>{/if}
  </section>
  <section class="panel output-card" aria-label="Device hiding">
    <div class="card-heading">
      <span class="output-icon"><Icon name="eye-off" size={21} /></span>
      <div class="card-title"><h3>Device hiding</h3><span>HidHide{#if hidHideDriver?.installed && hidHideDriver.version}<span class="driver-version">{' · '}{hidHideDriver.version}</span>{/if}</span></div>
      <span class="setup-status" class:enabled={hidingEnabled} class:attention={!!hidingIssue} role="status">{!drivers ? busy === 'refresh' || driverPending ? 'Checking…' : 'Not inspected' : hidHideDriver?.installed === false ? 'Not installed' : hidingIssue ? 'Needs attention' : visibility ? !visibility.qualified ? 'Unavailable' : hidingEnabled ? 'Enabled' : 'Not configured' : busy === 'refresh' ? 'Checking…' : 'Not inspected'}</span>
    </div>
    <div class="card-body">
      <p id="device-hiding-help">Allow profiles to hide their physical controllers while running. Saved device policies remain in each controller’s visibility settings.</p>
      {#if visibility && !visibility.qualified}<p class="status-note">{visibility.reason}</p>{/if}
      {#if visibility?.settingsError}<p class="setup-error" role="alert"><Icon name="alert" size={14} /><span>{visibility.settingsError}</span></p>{/if}
      {#if hidHideDriver?.error}<p class="status-note">{hidHideDriver.error}</p>{/if}
      {#if hidingSetupIssue}<p class="status-note">{hidingSetupIssue}</p>{/if}
    </div>
    {#if nativeApp && drivers?.supported && (hidHideDriver?.installed === false || driverSetupActive('hidhide'))}<div class="card-footer"><OptionalDependencies only="hidhide" disabled={!!busy} /></div>
    {:else if nativeApp}<div class="card-footer"><span>Inspect driver setup and existing device rules.</span><button class="secondary-button" disabled={!!busy} onclick={() => manageDriver('open_hidhide')}><Icon name="settings" size={14} />Manage</button></div>{/if}
  </section>
  <section class="panel output-card" aria-label="Keyboard and mouse">
    <div class="card-heading">
      <span class="output-icon"><Icon name="keyboard" size={21} /></span>
      <div class="card-title"><h3>Keyboard and mouse</h3><span>Desktop output</span></div>
      <label class="output-toggle"><span class="visually-hidden">Enable desktop output on this computer</span><input type="checkbox" role="switch" aria-describedby="desktop-output-help" checked={desktop?.enabled ?? false} disabled={!!busy || !desktop || !desktop.qualified || !!desktop.error} onchange={event => changeEnablement(event, () => desktop?.enabled ?? false, enableDesktop)} /><span class="toggle" class:on={desktop?.enabled ?? false} aria-hidden="true"><span></span></span></label>
    </div>
    <div class="card-body">
      <p id="desktop-output-help">Allow profiles to send keyboard shortcuts, mouse buttons and pointer movement. Choose the application scope in each profile’s keyboard and mouse block.</p>
      {#if desktop && !desktop.qualified}<p class="status-note">{desktop.reason}</p>{/if}
      {#if desktop?.error}<p class="setup-error" role="alert"><Icon name="alert" size={14} /><span>{desktop.error}</span></p>{/if}
    </div>
  </section>
  {#if !nativeApp}<p class="browser-note"><Icon name="info" size={14} /><span>Driver installers and configuration apps open from the native Cockpit desktop app.</span></p>{/if}
</section>

<style>
  .output-settings { display: grid; gap: var(--ui-section-gap); margin-bottom: var(--ui-section-gap); }
  .output-header { display: flex; align-items: flex-start; justify-content: space-between; gap: var(--ui-section-gap); }
  h2 { font-size: var(--ui-heading-size); font-weight: 570; margin: 0 0 8px; }
  .output-header p, .card-body p { color: var(--muted); font-size: var(--ui-text-size); line-height: var(--ui-line-height); }
  .output-header button { flex-shrink: 0; }
  .card-heading { display: flex; align-items: center; gap: 12px; padding: var(--ui-panel-padding) var(--ui-panel-padding) 14px; }
  .output-icon { display: grid; place-items: center; width: 36px; height: 36px; flex-shrink: 0; border: 1px solid var(--line); border-radius: 8px; color: var(--accent); background: var(--input-bg); }
  .card-title { flex: 1; min-width: 0; }
  h3 { font-size: var(--ui-heading-size); font-weight: 550; margin: 0 0 5px; }
  .card-title > span { color: var(--muted); font-size: var(--ui-text-size); }
  .driver-version { color: var(--soft); }
  .setup-status { display: inline-flex; align-items: center; gap: 6px; padding: 5px 8px; border: 1px solid var(--line); border-radius: 4px; color: var(--muted); background: var(--input-bg); font-size: 9px; white-space: nowrap; }
  .setup-status.enabled { color: var(--accent); border-color: var(--accent); background: var(--accent-bg); }
  .setup-status.attention { color: #d3a078; }
  .card-body { padding: 0 var(--ui-panel-padding) var(--ui-panel-padding); }
  .card-body .status-note { margin-top: 12px; color: var(--soft); }
  .virtual-slots { list-style: none; margin: 16px 0 0; padding: 0; border: 1px solid var(--line); border-radius: 5px; background: var(--input-bg); }
  .virtual-slots li { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 12px; font-size: var(--ui-text-size); line-height: var(--ui-line-height); overflow-wrap: anywhere; }
  .virtual-slots li + li { border-top: 1px solid var(--line); }
  .virtual-slots strong { font-weight: 500; color: var(--soft); }
  .virtual-slots li > span { color: var(--muted); text-align: right; }
  .card-footer { display: flex; align-items: center; justify-content: space-between; gap: 16px; padding: 14px var(--ui-panel-padding); border-top: 1px solid var(--line); }
  .card-footer > span { color: var(--muted); font-size: var(--ui-text-size); line-height: var(--ui-line-height); }
  .card-footer button { flex-shrink: 0; }
  .output-toggle { display: grid; position: relative; place-items: center; width: 32px; height: 32px; flex-shrink: 0; cursor: pointer; }
  .output-toggle input { position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; opacity: 0; cursor: pointer; }
  .output-toggle .toggle { pointer-events: none; }
  .output-toggle input:focus-visible + .toggle { outline: 2px solid var(--accent); outline-offset: 4px; }
  .output-toggle input:disabled { cursor: not-allowed; }
  .output-toggle:has(input:disabled) .toggle { opacity: .45; }
  .visually-hidden { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  .setup-error, .browser-note { display: flex; align-items: flex-start; gap: 9px; font-size: var(--ui-text-size); line-height: var(--ui-line-height); overflow-wrap: anywhere; }
  .setup-error { color: #d3a078; }
  .card-body .setup-error { margin-top: 12px; }
  .setup-error :global(svg), .browser-note :global(svg) { margin-top: 2px; flex-shrink: 0; }
  .browser-note { color: var(--muted); }
  @media(max-width:520px) { .output-header { flex-wrap: wrap; gap: 12px; } .card-heading { padding: 18px 16px 14px; gap: 9px; flex-wrap: wrap; } .output-icon { width: 30px; height: 30px; } .card-title { flex-basis: calc(100% - 48px); } .card-heading > .setup-status { margin-left: 39px; } .output-toggle { margin-left: auto; } .card-body { padding: 0 16px 18px; } .card-footer { flex-wrap: wrap; padding: 14px 16px; } .card-footer button { margin-left: auto; } .virtual-slots li { align-items: flex-start; flex-direction: column; gap: 4px; } .virtual-slots li > span { text-align: left; } }
</style>

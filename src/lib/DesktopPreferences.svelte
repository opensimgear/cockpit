<script lang="ts">
  import Icon from './Icon.svelte';
  import { uiPreference, uiPreferences } from './persistence/ui-preferences';
  const tray = uiPreference('tray');
  import Notification from './Notification.svelte';
  import { onMount, tick } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import { SharedObservations } from './streams/shared';
  import { desktopBehavior, type DesktopBehavior } from './desktop-behavior';

  type Preferences = {
    autostartObserved: boolean;
    autostartEnabled: boolean;
    autostartRegistrationHash: string | null;
    autostartError: string | null;
  };
  let { active }: { active: boolean } = $props();
  let preferences = $state<DesktopBehavior>();
  let fallbackAutostart = $state<Autostart>();
  let observationRetry = $state(0);
  let desktop = $state(false);
  let documentVisible = $state(false);
  let loading = $state(true);
  let busy = $state(false);
  let error = $state('');
  let behaviorError = $state('');
  let message = $state('');
  const visible = $derived(desktop && active && documentVisible);
  let windowStateError = $state<string | null>(null);
  type Autostart = { enabled: boolean | null; registrationHash: string | null; error: string | null };
  let observedAutostart = $state<Autostart>();
  const autostartEnabled = $derived(preferences?.autostartObserved ? observedAutostart?.enabled : fallbackAutostart?.enabled);
  const autostartRegistrationHash = $derived(preferences?.autostartObserved ? observedAutostart?.registrationHash : fallbackAutostart?.registrationHash);
  const autostartError = $derived(preferences?.autostartObserved ? observedAutostart?.error
    : fallbackAutostart?.error ?? (preferences?.autostartSupported ? 'The auto-start observation is unavailable.' : null));
  let readEpoch = 0;

  async function load() {
    if (!visible || busy) return;
    busy = true;
    error = '';
    observationRetry++;
    await tick();
    if (!visible) { busy = false; return; }
    const epoch = ++readEpoch;
    try {
      const current = await invoke<Preferences>('desktop_preferences');
      if (epoch === readEpoch && !current.autostartObserved) {
        fallbackAutostart = { enabled: current.autostartEnabled, registrationHash: current.autostartRegistrationHash, error: current.autostartError };
      }
    } catch (e) {
      if (epoch === readEpoch) error = String(e);
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    desktop = isTauri();
    if (!desktop) {
      loading = false;
      return;
    }
    const syncVisibility = () => { documentVisible = !document.hidden; };
    syncVisibility();
    document.addEventListener('visibilitychange', syncVisibility);
    return () => {
      documentVisible = false;
      readEpoch++;
      document.removeEventListener('visibilitychange', syncVisibility);
    };
  });

  $effect(() => {
    if (!visible) return;
    observationRetry;
    const observations = new SharedObservations();
    observations.subscribe('settings.desktop-behavior', state => {
      const current = desktopBehavior(state);
      preferences = current;
      loading = state.status === 'connecting';
      behaviorError = !current && state.status !== 'connecting' ? state.error ?? 'Desktop behavior status is unavailable.' : '';
    });
    return () => {
      observations.close();
      readEpoch++;
      preferences = undefined;
      behaviorError = '';
      fallbackAutostart = undefined;
      loading = true;
    };
  });

  $effect(() => {
    if (!visible) return;
    const observations = new SharedObservations();
    observations.subscribe('settings.window-state', state => {
      const payload = state.frame?.payload as {error?: unknown} | undefined;
      windowStateError = state.status === 'ready' && state.frame?.source === 'window-persistence'
        && typeof payload?.error === 'string' ? payload.error : null;
    });
    return () => { observations.close(); windowStateError = null; };
  });

  $effect(() => {
    if (!visible || !preferences?.autostartObserved) return;
    const observations = new SharedObservations();
    observations.subscribe('settings.autostart', state => {
      if (state.status === 'connecting') return;
      const payload = state.frame?.payload as Partial<Autostart> | undefined;
      if (state.status === 'ready' && state.frame?.source === 'desktop-autostart' && payload
          && (typeof payload.enabled === 'boolean' || payload.enabled === null)
          && (payload.registrationHash === null || (typeof payload.registrationHash === 'string'
            && /^sha256:[a-f0-9]{64}$/.test(payload.registrationHash)))
          && (typeof payload.error === 'string' || payload.error === null)) {
        observedAutostart = { enabled: payload.enabled, registrationHash: payload.registrationHash, error: payload.error };
      } else {
        observedAutostart = { enabled: null, registrationHash: null, error: state.error ?? 'The auto-start observation is unavailable.' };
      }
    });
    return () => { observations.close(); observedAutostart = undefined; };
  });

  async function toggle(key: 'closeToTray' | 'minimizeToTray' | 'autostartEnabled') {
    const current = preferences;
    if (!visible || !current || busy) return;
    const epoch = readEpoch;
    busy = true;
    error = ''; message = '';
    try {
      if (key === 'autostartEnabled') {
        if (autostartEnabled == null || !autostartRegistrationHash) return;
        const enabled = !autostartEnabled;
        const applied = await invoke<{ supported: boolean; enabled: boolean; registrationHash: string }>('set_autostart', {
          enabled, expectedRegistrationHash: autostartRegistrationHash,
        });
        if (!current.autostartObserved && preferences === current) {
          fallbackAutostart = { enabled: applied.enabled, registrationHash: applied.registrationHash, error: null };
        }
        if (applied.enabled !== enabled) throw new Error('The operating system did not apply the auto-start change.');
      } else {
        const next = { ...$tray.value, [key]: !$tray.value[key] };
        await tray.save(next);
      }
      if (epoch === readEpoch) message = 'Preference saved.';
    } catch (e) {
      if (epoch === readEpoch) error = String(e);
      if (key === 'autostartEnabled' && !current.autostartObserved && preferences === current) {
        fallbackAutostart = { enabled: null, registrationHash: null, error: 'Retry to read the current auto-start status.' };
      }
    }
    finally {
      busy = false;
    }
  }
</script>

<section class="panel preferences-panel desktop-preferences" aria-label="Desktop behavior">
  <div class="panel-heading"><h2>Desktop behavior</h2></div>
  {#if !desktop && !loading}
    <div class="preference-row"><p>Tray and auto-start settings are available in the Cockpit desktop app.</p></div>
  {:else if loading}
    <div class="preference-row"><p role="status">Loading desktop preferences…</p></div>
  {:else if preferences}
    <div class="preference-row">
      <div><strong>Close to tray</strong><p>Keep Cockpit and your connections running when you close the window. Use the tray menu to open Cockpit or quit.</p></div>
      <button class="toggle" class:on={$tray.value.closeToTray} role="switch" aria-label="Close to tray" aria-checked={$tray.value.closeToTray} disabled={busy || $tray.busy || !$tray.ready || !preferences.trayAvailable} onclick={() => toggle('closeToTray')}><span></span></button>
    </div>
    <div class="preference-row">
      <div><strong>Minimize to tray</strong><p>Hide the window in the system tray when minimized. Open it again from the tray menu.</p></div>
      <button class="toggle" class:on={$tray.value.minimizeToTray} role="switch" aria-label="Minimize to tray" aria-checked={$tray.value.minimizeToTray} disabled={busy || $tray.busy || !$tray.ready || !preferences.trayAvailable} onclick={() => toggle('minimizeToTray')}><span></span></button>
    </div>
    <div class="preference-row">
      <div><strong>Start Cockpit when I sign in</strong><p>{preferences.autostartSupported ? 'Automatically launch Cockpit when you sign in to this computer.' : 'Auto-start is not supported on this platform.'}</p></div>
      <button class="toggle" class:on={autostartEnabled === true} role="switch" aria-label="Start Cockpit when I sign in" aria-checked={autostartEnabled ?? false} disabled={busy || !preferences.autostartSupported || autostartEnabled == null || !autostartRegistrationHash} onclick={() => toggle('autostartEnabled')}><span></span></button>
    </div>
    {#if windowStateError}
      <div class="preference-row"><p class="geometry-error" role="status">Window geometry could not be saved or restored: {windowStateError}</p></div>
    {/if}
    {#if preferences.trayError}<Notification message={'The system tray is unavailable: ' + String(preferences.trayError)} kind="error" />{/if}
    {#if autostartError}<div class="preference-row"><Notification message={'Auto-start status could not be read: ' + autostartError} kind="error" /><button class="secondary-button" disabled={busy} onclick={load}><Icon name="refresh" size={14} />Retry</button></div>{/if}
  {/if}
  {#if $tray.error}<div class="preference-row"><Notification message={$tray.error} kind="error" /><button class="secondary-button" onclick={() => { void uiPreferences.hydrate(); }}><Icon name="refresh" size={14} />Retry</button></div>{/if}
  {#if behaviorError}<div class="preference-row"><Notification message={behaviorError} kind="error" /><button class="secondary-button" disabled={busy} onclick={load}><Icon name="refresh" size={14} />Retry</button></div>{/if}
  {#if error}<div class="preference-row"><Notification message={String(error)} kind="error" />{#if !preferences}<button class="secondary-button" onclick={load}><Icon name="refresh" size={14} />Retry</button>{/if}</div>{/if}
  {#if message}<Notification message={String(message)} />{/if}
</section>

<style>
  .desktop-preferences { margin-top: var(--ui-section-gap); }
  .preference-row p { line-height: var(--ui-line-height); max-width: 620px; }
  .geometry-error { color: var(--danger, #e5b19b); }
  .toggle:disabled { opacity: .45; cursor: not-allowed; }
</style>

<script lang="ts">
  import { inventoryStorage } from './persistence/inventory-storage';
  import { uiPreference } from './persistence/ui-preferences';
  const devicesMode = uiPreference('devices-mode');
  const rememberedInventory = uiPreference('remembered');
  import PageHeader from './PageHeader.svelte';

  import { onMount, tick, untrack, type Snippet } from 'svelte';
  import { companionObservations } from './companion-observations';
  import { SharedObservations } from './streams/shared';
  import { visibleObservation } from './visible-observation';
  import { observeProfileResources } from './profile-resources-shared';
  import { slide } from 'svelte/transition';
  import Icon from './Icon.svelte';
  import { systemDeviceIcon } from './system-device-icons';
  import Notification from './Notification.svelte';
  import SystemTopology from './SystemTopology.svelte';
  import SystemDeviceFilters from './SystemDeviceFilters.svelte';
  import HostControllers from './HostControllers.svelte';
  import SystemUsbDetails from './SystemUsbDetails.svelte';
  import { gatewayRequest } from './gateway';
  import type { GatewayEntry } from './gateway-workspace';
  import type { GameId } from './games';
  import { SystemInventoryController, integrationGameId } from './system-inventory-providers';
  import { emptySystemFilters, filterSystem, isVisibleSystemComponent, presenceLabels, systemDeviceSubtext, systemStateLabel, systemTypeLabels, type SystemComponent, type SystemSnapshot } from './system-inventory';
  let { active, entries, gatewayError = '', openModule, openCompanions, openIntegration, gatewayDetails, oninventory, onNavigate }: {
    active: boolean; entries: GatewayEntry[]; openModule: (gatewayId: string, moduleId: string) => void;
    gatewayError?: string;
    openCompanions: (companionId: string) => void; openIntegration: (gameId: GameId) => void;
    gatewayDetails: Snippet<[string]>; oninventory: (snapshot: SystemSnapshot) => void;
    onNavigate?: (componentId: string | null) => void;
  } = $props();
  let snapshot = $state.raw<SystemSnapshot>({ components: [], diagnostics: [], observedAt: 0 });
  const mode = $derived($devicesMode.value);
  let search = $state(''), selectedId = $state('');
  let filters = $state(emptySystemFilters()), filtersOpen = $state(false), reducedMotion = $state(false);
  const filterPanelId = $props.id();
  const filterCount = $derived(Object.values(filters).reduce((sum, values) => sum + values.length, 0));
  let detailsOpen = $state(false);
  let inventoryElement: HTMLDivElement | undefined;
  let busy = $state(false), error = $state(''), confirmation = $state<SystemComponent[]>([]);
  let cleanupSelection = $state<string[]>([]), cleanupRunning = $state(false);
  let cleanupCurrentId = $state(''), cleanupCancelling = $state(false);
  let cleanupAbort: AbortController | undefined;
  let refreshTask: Promise<SystemSnapshot> | undefined;
  let refreshEpoch = 0, sourceEpoch = 0;
  let vjoyDemand = $state.raw<ReturnType<typeof visibleObservation>>();
  let controller: SystemInventoryController;
  let reviewEpoch = 0;
  const visible = $derived(filterSystem(snapshot.components, search, filters));
  const components = $derived(snapshot.components.filter(isVisibleSystemComponent));
  const selected = $derived(components.find(c => c.id === selectedId));
  const showingDetails = $derived(detailsOpen && !!selected && active);
  const eligible = $derived(visible.filter(canCleanup));
  const cleanupAvailable = $derived(confirmation.filter(canCleanup));
  const cleanupSelected = $derived(cleanupAvailable.filter(c => cleanupSelection.includes(c.id)));
  const cleanupAllSelected = $derived(cleanupAvailable.length > 0 && cleanupSelected.length === cleanupAvailable.length);
  const cleanupPartSelected = $derived(cleanupSelected.length > 0 && !cleanupAllSelected);
  const captureLabels: Record<SystemComponent['capture'], string> = { ready: 'Ready', waiting: 'Waiting', unavailable: 'Unavailable', unknown: 'Unknown' };
  $effect(() => { vjoyDemand?.setVisible(active && (!showingDetails || selected?.type === 'virtual')); });
  const date = (timestamp: number) => timestamp ? new Date(timestamp).toLocaleString() : 'Never observed connected';
  function select(id: string) { selectedId = id; detailsOpen = true; onNavigate?.(id); }
  export function showInventory() { detailsOpen = false; onNavigate?.(null); }
  export function getNavigation(): string | null { return detailsOpen ? selectedId || null : null; }
  export function restoreNavigation(componentId: string | null): void { selectedId = componentId ?? selectedId; detailsOpen = componentId !== null; }
  async function backToDevices() {
    showInventory();
    await tick();
    const target = mode === 'topology' ? '.topology-viewport' : `[data-component-id="${CSS.escape(selectedId)}"]`;
    inventoryElement?.querySelector<HTMLElement>(target)?.focus();
  }
  async function refresh(inspect = false) {
    if (!controller || busy) return;
    const epoch = refreshEpoch, source = sourceEpoch;
    busy = true;
    const task = (async () => {
      if (inspect) await gatewayRequest({ command: 'system_inventory', refresh: true, limit: 1 });
      return controller.refresh();
    })();
    refreshTask = task;
    const current = () => epoch === refreshEpoch && refreshTask === task;
    try { await task; if (current() && source === sourceEpoch) error = ''; }
    catch (e) { if (current() && source === sourceEpoch) error = String(e); }
    finally { if (current()) { refreshTask = undefined; busy = false; } }
  }
  function retireRefresh() { refreshEpoch++; if (refreshTask) { refreshTask = undefined; busy = false; error = ''; } }
  $effect(() => { if (!active) untrack(retireRefresh); });
  $effect(() => {
    void entries;
    void gatewayError;
    untrack(() => {
      void controller?.workspaceChanged().catch(reason => { error = String(reason); });
    });
  });
  function setMode(value: string) { if(value === 'list' || value === 'topology') void devicesMode.save(value).catch(reason => { error = String(reason); }); }
  function canCleanup(component: SystemComponent) {
    const current = snapshot.components.find(item => item.id === component.id);
    return component.forget.allowed && !!current?.forget.allowed && current.presence !== 'connected' && !current.owner && !current.hidden;
  }
  function selectCleanup(id: string, checked: boolean) {
    cleanupSelection = checked ? [...new Set([...cleanupSelection, id])] : cleanupSelection.filter(item => item !== id);
  }
  function closeCleanup() {
    if (cleanupRunning) { cleanupCancelling = true; cleanupAbort?.abort(); return; }
    reviewEpoch++; confirmation = []; cleanupSelection = [];
  }
  async function reviewForget(items: SystemComponent[]) {
    if (busy) return;
    const epoch = ++reviewEpoch;
    busy = true; confirmation = items; cleanupSelection = [];
    try {
      await refreshTask?.catch(() => undefined);
      if (epoch !== reviewEpoch) return;
      const reviewed = await controller.reviewForget(items.map(c => c.id));
      if (epoch === reviewEpoch) {
        confirmation = reviewed;
        cleanupSelection = cleanupSelection.filter(id => reviewed.some(item => item.id === id));
      }
    }
    catch (e) { if (epoch === reviewEpoch) { error = String(e); closeCleanup(); } }
    finally { busy = false; }
  }
  async function forget() {
    const items = [...cleanupSelected];
    if (busy || !items.length) return;
    busy = true; cleanupRunning = true; cleanupCancelling = false;
    const abort = new AbortController(); cleanupAbort = abort; const failures: string[] = [];
    await refreshTask?.catch(() => undefined);
    for (const c of items) {
      if (abort.signal.aborted) break;
      if (!snapshot.components.some(current => current.id === c.id)) continue;
      cleanupCurrentId = c.id;
      try {
        await controller.forget(c.id, abort.signal);
        confirmation = confirmation.filter(item => item.id !== c.id && snapshot.components.some(current => current.id === item.id));
        cleanupSelection = cleanupSelection.filter(id => confirmation.some(item => item.id === id));
        if (selectedId === c.id) { selectedId = ''; detailsOpen = false; onNavigate?.(null); }
      }
      catch (e) { if (!abort.signal.aborted) failures.push(`${c.name}: ${String(e)}`); }
    }
    cleanupCurrentId = ''; cleanupRunning = false; cleanupCancelling = false; cleanupAbort = undefined; error = failures.join('\n'); busy = false;
    await refresh();
    if (failures.length) error = failures.join('\n');
  }
  function dialog(node: HTMLDialogElement) { node.showModal(); node.querySelector<HTMLButtonElement>('[data-cleanup-cancel]')?.focus(); return { destroy: () => node.close() }; }
  onMount(() => {
    const retireHidden = () => { if (document.hidden) retireRefresh(); };
    document.addEventListener('visibilitychange', retireHidden);
    const motion = window.matchMedia('(prefers-reduced-motion: reduce)');
    const updateMotion = () => { reducedMotion = motion.matches; };
    updateMotion(); motion.addEventListener('change', updateMotion);
    controller = new SystemInventoryController({ request: gatewayRequest, gateways: () => entries, gatewayError: () => gatewayError, storage: inventoryStorage, onChange: next => { snapshot = next; oninventory(next); } });
    let rememberedRevision = rememberedInventory.get().revision;
    const stopRemembered = rememberedInventory.subscribe(entry => {
      if (!entry.ready || entry.revision <= rememberedRevision) return;
      rememberedRevision = entry.revision;
      void controller.rememberedChanged().catch(reason => { error = String(reason); });
    });
    const stopResources = observeProfileResources((page, error) => { void controller.observeResources(page?.resources ?? null, error); });
    const refreshCompanions = () => { void controller.refreshCompanions().catch(reason => { error = String(reason); }); };
    const observations = companionObservations();
    const stopCompanions = observations.subscribe('companion.presence', state => {
      if (state.status === 'ready') refreshCompanions();
      if (state.status === 'lost' || state.status === 'error') controller.loseCompanions(state.error);
    });
    const stopListener = observations.subscribe('companion.listener', state => {
      if (state.status === 'ready') refreshCompanions();
    });
    snapshot = controller.snapshot;
    void refresh();
    const inventoryObservations = new SharedObservations();
    vjoyDemand = visibleObservation(inventoryObservations, 'system.inventory.vjoy', () => {});
    inventoryObservations.subscribe('usb.inventory', state => {
      if (state.status === 'ready') void controller.refreshUsb().catch(reason => { error = String(reason); });
      if (state.status === 'lost' || state.status === 'error') controller.loseUsb(state.error);
    });
    inventoryObservations.subscribe('system.inventory', state => {
      sourceEpoch++;
      void controller.observeNative(state);
    });
    return () => { retireRefresh(); document.removeEventListener('visibilitychange', retireHidden); reviewEpoch++; cleanupAbort?.abort(); stopResources(); stopCompanions(); stopListener(); stopRemembered(); vjoyDemand?.close(); vjoyDemand = undefined; inventoryObservations.close(); controller.dispose(); motion.removeEventListener('change', updateMotion); };
  });
</script>

{#snippet refreshButton()}
  <button class="secondary-button" disabled={busy} onclick={() => refresh(true)}><Icon name="refresh" size={14}/>Refresh</button>
{/snippet}

<section aria-label="System devices">
{#if error}<Notification message={error} kind="error" />{/if}
<div class="system-inventory" bind:this={inventoryElement} hidden={showingDetails}>
<PageHeader title="Devices" eyebrow="YOUR CONNECTED SYSTEM" subtitle="Every known component, its current state, and how it connects.">{#snippet actions()}{@render refreshButton()}<button class="secondary-button cleanup-button" disabled={busy || !eligible.length} onclick={() => reviewForget(eligible)}><Icon name="trash" size={14}/>Cleanup ({eligible.length})</button>{/snippet}</PageHeader>
<div class="system-toolbar">
  <label class="search-field"><Icon name="search" size={16} /><input aria-label="Search components" placeholder="Find a component…" bind:value={search} /></label>
  <button class="secondary-button filter-button" class:active={filtersOpen || filterCount > 0} aria-expanded={filtersOpen} aria-controls={filterPanelId} aria-label="Filter" title={filterCount ? `Filter (${filterCount} selected)` : 'Filter devices'} onclick={() => { filtersOpen = !filtersOpen; }}><Icon name="sliders" size={17} /></button>
  <div class="mode-switch" role="group" aria-label="Devices presentation"><button disabled={$devicesMode.busy || !$devicesMode.ready} aria-label="List" title="List" class:chosen={mode === 'list'} aria-pressed={mode === 'list'} onclick={() => setMode('list')}><Icon name="grid" size={18} /></button><button disabled={$devicesMode.busy || !$devicesMode.ready} aria-label="Topology" title="Topology" class:chosen={mode === 'topology'} aria-pressed={mode === 'topology'} onclick={() => setMode('topology')}><Icon name="network" size={18} /></button></div>
</div>
{#if filtersOpen}<div id={filterPanelId} role="region" aria-label="Device filters" transition:slide={{ duration: reducedMotion ? 0 : 180 }}><SystemDeviceFilters bind:filters /></div>{/if}
{#if snapshot.diagnostics.length}<details class="provider-diagnostics"><summary>Inventory diagnostics ({snapshot.diagnostics.length})</summary>{#each snapshot.diagnostics as diagnostic}<p>{diagnostic}</p>{/each}</details>{/if}
{#if mode === 'topology'}
  <SystemTopology components={visible} context={snapshot.components} {selectedId} onselect={select} />
{:else}
  <div class="system-list" aria-label="System components">
    {#each visible as c (c.id)}
      <button class="system-card component-tile" data-component-id={c.id} class:chosen={selectedId === c.id} class:offline={c.presence === 'offline'} aria-pressed={selectedId === c.id} aria-label={`${c.name} · ${systemTypeLabels[c.type]} · ${c.role} · ${systemStateLabel(c)} · ${[...new Set(c.connections.map(x => x.transport))].join(', ') || 'Connection unknown'}`} title={systemStateLabel(c)} onclick={() => select(c.id)}>
        <div class="component-heading"><span class="component-icon"><Icon name={systemDeviceIcon(c)} size={24} /></span><div class="component-copy"><strong>{c.name}</strong><span>{systemTypeLabels[c.type]}{c.role ? ` · ${c.role}` : ''}</span></div></div>
        {#if systemDeviceSubtext(c)}<div class="component-subtext">{systemDeviceSubtext(c)}</div>{/if}
        <div class="component-transports">{#each [...new Set(c.connections.map(x => x.transport))] as transport}<span class="quiet-tag">{transport === 'software' ? 'Virtual' : transport === 'network' ? 'Network' : transport === 'unknown' ? 'Connection unknown' : transport.toUpperCase()}</span>{:else}<span class="quiet-tag">Connection unknown</span>{/each}</div>
      </button>
    {:else}<div class="empty-state"><strong>{components.length ? 'No matching components' : busy ? 'Loading known components…' : 'No known components'}</strong><p>Connected, offline and unavailable components appear here when their providers report them.</p><button class="text-button" onclick={() => { search = ''; filters = emptySystemFilters(); }}><Icon name="close" size={13} />Clear filters</button></div>{/each}
  </div>
{/if}
</div>
{#if selected && showingDetails}
  {@const companionId = selected.targets.find(target => target.kind === 'companion')?.id}
  <section class="component-details" aria-label="Component details">
    <PageHeader title={selected.name} eyebrow="DEVICE DETAILS" subtitle={`${systemTypeLabels[selected.type]}${selected.role ? ` · ${selected.role}` : ''}`} onback={backToDevices} backLabel="Back to Devices" focusBack>
      {#snippet leading()}<span class="detail-icon" class:disconnected={selected.presence !== 'connected'}><Icon name={systemDeviceIcon(selected)} size={26} /></span>{/snippet}
      {#snippet actions()}{@render refreshButton()}<span class="connection-badge"><span class="status-dot" class:offline={selected.presence !== 'connected'}></span>{presenceLabels[selected.presence]}</span>
    {/snippet}
    </PageHeader>
    <div class="component-actions">
      {#each selected.targets.filter(t => t.kind === 'module') as t}<button class="primary-button" onclick={() => openModule(t.gatewayId!, t.id)}><Icon name="settings" size={14} />Configure device</button>{/each}
      {#if selected.type === 'companion' && companionId}<button class="secondary-button" onclick={() => openCompanions(companionId)}><Icon name="mobile" size={14} />Manage companion</button>{/if}
      {#if integrationGameId(selected)}<button class="secondary-button" onclick={() => openIntegration(integrationGameId(selected)!)}><Icon name="settings" size={14} />Integration settings</button>{/if}
    </div>
    <div class="detail-summary">
      <section class="panel" aria-label="Device status">
        <div class="panel-heading"><h2>Status</h2>{#if selected.stale}<span class="quiet-tag">Refresh needed</span>{/if}</div>
        <div class="detail-body">
          <p class="status-summary">{systemStateLabel(selected)}</p>
          <dl class="detail-metadata">
            <div><dt>Input capture</dt><dd>{captureLabels[selected.capture] ?? 'Unknown'}</dd></div>
            <div><dt>Owner</dt><dd>{selected.owner ?? 'None observed'}</dd></div>
            {#if selected.type === 'osg'}
              <div><dt>Input owner</dt><dd>{selected.inputOwner ?? 'None confirmed'}</dd></div>
              <div><dt>Configuration writer</dt><dd>{selected.configurationOwner ?? 'None observed'}</dd></div>
              <div><dt>Configuration route</dt><dd>{selected.configurationRoute ?? 'None observed'}</dd></div>
            {/if}
          </dl>
          {#if !selected.forget.allowed}<p class="detail-help">{selected.forget.reason}</p>{/if}
        </div>
      </section>
      <section class="panel" aria-label="Device connections">
        <div class="panel-heading"><h2>Connections</h2><span class="quiet-tag">{selected.connections.length} {selected.connections.length === 1 ? 'route' : 'routes'}</span></div>
        <ul class="connection-list">
          {#each selected.connections as edge (edge.id)}
            <li><span class="connection-icon"><Icon name={edge.transport === 'usb' ? 'usb' : edge.transport === 'can' || edge.transport === 'network' ? 'network' : 'link'} size={18} /></span><div><strong>{edge.transport === 'software' ? 'Virtual' : edge.transport.toUpperCase()} · {snapshot.components.find(c => c.id === edge.from)?.name ?? edge.from}</strong>{#if edge.endpoint}<code>{edge.endpoint}</code>{/if}<p>{edge.current ? 'Current connection' : edge.observed === false ? 'Configured connection (unconfirmed)' : 'Last-known connection'}</p></div></li>
          {:else}<li><span class="connection-icon"><Icon name="link" size={18} /></span><div><strong>Connection unknown</strong><p>No connection has been observed for this device.</p></div></li>{/each}
        </ul>
      </section>
    </div>
    {#if selected.diagnostics.length}<section class="panel" aria-label="Device diagnostics"><div class="panel-heading"><h2>Diagnostics</h2></div><ul class="diagnostic-list">{#each selected.diagnostics as diagnostic}<li>{diagnostic}</li>{/each}</ul></section>{/if}
    {#each selected.targets.filter(t => t.kind === 'gateway') as t}{@render gatewayDetails(t.id)}{/each}
    {#each selected.targets.filter(t => t.kind === 'controller') as t (t.id)}{#key t.id}<HostControllers initialSourceId={t.id} detailsOnly />{/key}{/each}
    {#each selected.targets.filter(t => t.kind === 'usb') as t (t.id)}{#key t.id}<SystemUsbDetails endpointKey={t.id} />{/key}{/each}
    <details class="panel identity-details">
      <summary>Identity and evidence</summary>
      <div class="detail-body"><dl class="detail-metadata">
        <div><dt>Stable identity</dt><dd><code>{selected.id}</code></dd></div>
        <div><dt>First seen</dt><dd>{date(selected.firstSeen)}</dd></div>
        <div><dt>Last connected</dt><dd>{date(selected.lastSeen)}</dd></div>
        <div><dt>Observed by</dt><dd>{selected.provider}</dd></div>
        <div><dt>Last observation</dt><dd>{date(selected.observedAt)}{selected.stale ? ' · Observation stale' : ''}</dd></div>
      </dl>{#if selected.evidence.length}<ul class="evidence-list">{#each selected.evidence as evidence}<li><code>{evidence}</code></li>{/each}</ul>{/if}</div>
    </details>
  </section>
{/if}
{#if confirmation.length}
  <dialog class="cleanup-dialog" use:dialog oncancel={event => { event.preventDefault(); closeCleanup(); }} aria-labelledby="cleanup-title" aria-describedby="cleanup-help">
    <header class="cleanup-heading"><h2 id="cleanup-title">Cleanup devices</h2><p id="cleanup-help">Select the devices to forget. Review what will be removed before confirming.</p></header>
    <div class="cleanup-body">
      <p class="cleanup-summary" role="status">{#if busy}<span class="cleanup-spinner" aria-hidden="true"></span>{/if}{cleanupCancelling ? 'Cancelling after the current device finishes…' : cleanupRunning ? 'Cleaning up selected devices…' : busy ? 'Checking stored references…' : `${cleanupSelected.length} of ${confirmation.length} selected`}</p>
      <div class="cleanup-table-wrap">
        <table class="cleanup-table" aria-label="Devices to clean up">
          <colgroup><col class="cleanup-select-column" /><col class="cleanup-name-column" /><col /></colgroup>
          <thead><tr><th scope="col" class="cleanup-checkbox"><label><input type="checkbox" aria-label="Select all" checked={cleanupAllSelected} indeterminate={cleanupPartSelected} disabled={busy || !cleanupAvailable.length} onchange={event => cleanupSelection = event.currentTarget.checked ? cleanupAvailable.map(item => item.id) : []} /><span>Select all</span></label></th><th scope="col">Name</th><th scope="col">Description</th></tr></thead>
          <tbody>{#each confirmation as c (c.id)}
            <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions (The native checkbox provides keyboard interaction; the row expands its pointer target.) -->
            <tr class:cleanup-unavailable={!canCleanup(c)} class:cleanup-selectable={!busy && canCleanup(c)} onclick={event => { if (!busy && canCleanup(c) && !(event.target instanceof HTMLInputElement)) selectCleanup(c.id, !cleanupSelection.includes(c.id)); }}>
              <td class="cleanup-checkbox"><input type="checkbox" aria-label={`Select ${c.name}`} checked={cleanupSelected.some(item => item.id === c.id)} disabled={busy || !canCleanup(c)} onchange={event => selectCleanup(c.id, event.currentTarget.checked)} /></td>
              <th scope="row">{#if cleanupCurrentId === c.id}<span class="cleanup-spinner" role="status" aria-label={`Cleaning up ${c.name}`}></span>{/if}{c.name}</th>
              <td><p>{c.forget.effect}</p>{#each c.diagnostics.filter(d => d.startsWith('Affected stored references')) as diagnostic}<p class="cleanup-reference">{diagnostic}</p>{/each}{#if c.references.length}<p class="cleanup-reference"><strong>Used in profiles — cleanup blocked:</strong> {c.references.map(r => r.name).join(', ')}</p>{/if}{#if !canCleanup(c)}<p class="cleanup-reference">{!c.forget.allowed ? c.forget.reason : snapshot.components.find(item => item.id === c.id)?.forget.reason || 'This device is no longer eligible for cleanup.'}</p>{/if}</td>
            </tr>
          {/each}</tbody>
        </table>
      </div>
    </div>
    <footer class="cleanup-actions"><button class="secondary-button destructive-button" disabled={busy || !cleanupSelected.length} onclick={forget}><Icon name="check" size={14} />Confirm</button><button class="secondary-button" data-cleanup-cancel disabled={cleanupCancelling} onclick={closeCleanup}><Icon name="close" size={14} />{cleanupCancelling ? 'Cancelling…' : 'Cancel'}</button></footer>
  </dialog>
{/if}

</section>

<style>
  .cleanup-spinner {display:inline-block;width:14px;height:14px;margin-right:8px;border:2px solid var(--line);border-top-color:var(--accent);border-radius:50%;animation:cleanup-spin .8s linear infinite;vertical-align:middle}
  @keyframes cleanup-spin {to {transform:rotate(360deg)}}
  .system-inventory[hidden] {display:none}
  .cleanup-button {flex-shrink:0}

  .system-toolbar,.component-actions { display:flex;align-items:center;flex-wrap:wrap;gap:12px;margin-bottom:18px; }
  .mode-switch {display:flex;flex-shrink:0;height:var(--ui-control-height);margin-left:auto;border:1px solid var(--line);border-radius:6px;overflow:hidden}
  .filter-button.active { border-color: var(--accent); color: var(--accent); background: var(--accent-bg); }
  .filter-button { display: grid; place-items: center; width: var(--ui-control-height); height: var(--ui-control-height); padding: 0; flex-shrink: 0; }
  .mode-switch button {display:grid;place-items:center;width:var(--ui-control-height);height:100%;padding:0;background:var(--surface);color:var(--soft);border:0;cursor:pointer}.mode-switch .chosen {background:var(--accent-bg);color:var(--accent)}
  .system-toolbar .search-field {height:var(--ui-control-height)}
  .search-field {flex:1;min-width:180px}
  .system-list {display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,248px),1fr));gap:14px;align-items:stretch}
  .system-card {display:flex;flex-direction:column;align-items:stretch;gap:18px;min-width:0;min-height:184px;padding:var(--ui-panel-padding);background:var(--surface);color:var(--text);border:1px solid var(--line);border-radius:12px;text-align:left;cursor:pointer;transition:background .15s,border-color .15s}
  .system-card:hover {background:var(--surface-raised);border-color:var(--muted)}
  .component-heading {display:flex;align-items:flex-start;gap:12px;min-width:0}.component-heading > :global(svg) {flex-shrink:0;margin-top:11px;color:var(--soft)}
  .component-icon {display:grid;place-items:center;flex-shrink:0;width:40px;height:40px;border-radius:9px;background:var(--accent-bg);color:var(--accent)}
  .component-copy {flex:1;display:flex;flex-direction:column;gap:6px;min-width:0}.component-copy strong {font-size: var(--ui-heading-size);line-height:1.4;overflow-wrap:anywhere}.component-copy span {font-size: var(--ui-text-size);line-height: var(--ui-line-height);color:var(--soft);overflow-wrap:anywhere}
  .component-subtext {font-size: var(--ui-text-size);line-height: var(--ui-line-height);color:var(--soft);overflow-wrap:anywhere}
  .component-transports {display:flex;flex-wrap:wrap;gap:5px;margin-top:auto;padding-top:12px;border-top:1px solid var(--faint-line)}
  .system-card.offline {background:var(--subtle);border-color:var(--faint-line)}.system-card.offline .component-copy strong {color:var(--soft)}.system-card.offline .component-icon {background:var(--surface);color:var(--muted)}
  .system-card.offline:hover {background:var(--surface);border-color:var(--muted)}
  .system-card.chosen {border-color:var(--accent);box-shadow:inset 0 0 0 1px var(--accent)}.system-card:focus-visible {outline-offset:3px}
  .component-details { display: grid; gap: var(--ui-section-gap); min-width: 0; }
  .component-details > * { min-width: 0; }




  .detail-icon { display: grid; place-items: center; flex-shrink: 0; width: 52px; height: 52px; border: 1px solid var(--line); border-radius: 10px; color: var(--accent); background: var(--accent-bg); }
  .detail-icon.disconnected { color: var(--muted); background: transparent; border-color: transparent; }

  .component-details > .component-actions { margin: 0; gap: 10px; }
  .detail-summary { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--ui-section-gap); }
  .detail-summary > .panel { min-width: 0; }
  .detail-body { padding: var(--ui-panel-padding); }
  .status-summary { color: var(--soft); font-size: var(--ui-text-size); line-height: var(--ui-line-height); margin-bottom: 18px; overflow-wrap: anywhere; }
  .detail-metadata { display: grid; gap: 12px; margin: 0; }
  .detail-metadata > div { display: grid; grid-template-columns: minmax(100px, .4fr) minmax(0, 1fr); gap: 16px; font-size: var(--ui-text-size); line-height: var(--ui-line-height); }
  .detail-metadata dt { color: var(--muted); }
  .detail-metadata dd { margin: 0; color: var(--soft); overflow-wrap: anywhere; }
  .detail-help { color: var(--muted); font-size: var(--ui-text-size); line-height: var(--ui-line-height); margin-top: 18px; }
  .connection-list { list-style: none; margin: 0; padding: 0; }
  .connection-list li { display: flex; align-items: flex-start; gap: 12px; padding: var(--ui-panel-padding); border-bottom: 1px solid var(--line); }
  .connection-list li:last-child { border-bottom: 0; }
  .connection-list li > div { min-width: 0; }
  .connection-icon { display: grid; place-items: center; width: 30px; height: 30px; flex-shrink: 0; border-radius: 5px; color: var(--accent); background: var(--accent-bg); }
  .connection-list strong { font-size: var(--ui-text-size); font-weight: 550; color: var(--soft); overflow-wrap: anywhere; }
  .connection-list code { display: block; margin-top: 7px; }
  .connection-list p { margin-top: 7px; color: var(--muted); font-size: var(--ui-text-size); line-height: var(--ui-line-height); }
  .component-details code { font-size: var(--ui-text-size); color: var(--soft); line-height: var(--ui-line-height); overflow-wrap: anywhere; }
  .diagnostic-list { margin: 0; padding: var(--ui-panel-padding) var(--ui-panel-padding) var(--ui-panel-padding) 36px; font-size: var(--ui-text-size); line-height: var(--ui-line-height); color: var(--soft); overflow-wrap: anywhere; }
  .identity-details > summary { padding: var(--ui-panel-padding); color: var(--soft); font-size: var(--ui-text-size); font-weight: 550; cursor: pointer; }
  .identity-details[open] > summary { border-bottom: 1px solid var(--line); }
  .identity-details > summary:focus-visible { outline: 2px solid var(--accent); outline-offset: -3px; }
  .evidence-list { margin: 18px 0 0; padding-left: 16px; }
  .provider-diagnostics {margin:16px 0}.provider-diagnostics p {font-size: var(--ui-text-size)}
  .cleanup-dialog {width:min(920px,calc(100vw - 48px));max-width:none;max-height:80dvh;margin:auto;padding:0;overflow:hidden;background:var(--surface);color:var(--text);border:1px solid var(--line);border-radius:12px;box-shadow:0 24px 80px #0006}
  .cleanup-dialog[open] {display:flex;flex-direction:column}.cleanup-dialog::backdrop {background:#0009}
  .cleanup-heading {padding:24px;flex-shrink:0}.cleanup-heading h2 {font-size:var(--ui-section-title-size);font-weight:600;letter-spacing:-.35px;line-height:1.35}.cleanup-heading p {margin-top:8px;font-size: var(--ui-text-size);line-height: var(--ui-line-height);color:var(--muted)}
  .cleanup-body {display:flex;flex-direction:column;gap:12px;min-height:0;padding:0 24px 24px}.cleanup-summary {flex-shrink:0;font-size: var(--ui-text-size);line-height: var(--ui-line-height);color:var(--soft)}.cleanup-table-wrap {min-height:0;overflow:auto;border:1px solid var(--line);border-radius:8px}
  .cleanup-table {width:100%;min-width:560px;table-layout:fixed;border-collapse:collapse;text-align:left}.cleanup-select-column {width:108px}.cleanup-name-column {width:24%}.cleanup-table th,.cleanup-table td {padding:16px 12px;vertical-align:top;border-bottom:1px solid var(--line);overflow-wrap:anywhere}.cleanup-table thead th {position:sticky;top:0;background:var(--surface-raised);font-size: var(--ui-text-size);font-weight:600;color:var(--soft);z-index:1}.cleanup-table tbody th {font-size: var(--ui-heading-size);font-weight:600;line-height: var(--ui-line-height);color:var(--text)}.cleanup-table tbody tr:last-child>* {border-bottom:0}
  .cleanup-table .cleanup-checkbox {text-align:left}.cleanup-checkbox label {display:inline-flex;align-items:center;gap:8px;white-space:nowrap;cursor:pointer}.cleanup-checkbox input {width:16px;height:16px;margin:0;vertical-align:middle;accent-color:var(--accent);cursor:pointer}.cleanup-checkbox input:disabled {cursor:not-allowed;opacity:.45}.cleanup-table td>p {font-size: var(--ui-text-size);line-height: var(--ui-line-height);color:var(--soft);margin:0}.cleanup-table td>p+p {margin-top:10px}.cleanup-table td>.cleanup-reference {font-size: var(--ui-text-size);color:var(--muted)}.cleanup-reference strong {font-weight:600}.cleanup-table .cleanup-unavailable th,.cleanup-table .cleanup-unavailable td {color:var(--muted)}
  .cleanup-selectable {cursor:pointer}.cleanup-selectable:hover {background:var(--surface-raised)}
  .cleanup-actions {display:flex;justify-content:flex-end;align-items:center;gap:12px;padding:24px;border-top:1px solid var(--line);flex-shrink:0}.cleanup-actions button {min-width:86px}.cleanup-actions .destructive-button {background:#b32b38;border-color:#cd4552;color:#fff}.cleanup-actions .destructive-button:hover:enabled {background:#98232e;border-color:#e35d69;color:#fff}
  @media(max-width:700px){.cleanup-dialog {width:calc(100vw - 32px)}.cleanup-heading {padding:var(--ui-panel-padding)}.cleanup-body {padding:0 20px 20px}.cleanup-actions {padding:var(--ui-panel-padding)}}
  @media(max-width:1000px){.detail-summary {grid-template-columns:minmax(0,1fr)}}
  @media(max-width:700px){.system-list {gap:12px}.system-card {padding:16px;min-height:172px}}
  @media(max-width:520px){.detail-icon {width:40px;height:40px}.detail-body {padding:17px 15px}.connection-list li {padding:17px 15px}.detail-metadata > div {grid-template-columns:1fr;gap:3px}.identity-details > summary {padding:17px 15px}}
</style>

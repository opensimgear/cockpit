<script lang="ts">
  import { tick } from 'svelte';
  import Icon from '../lib/Icon.svelte';
  import Notice from '../lib/Notice.svelte';
  import Button from '../lib/Button.svelte';
  import PageHeader from '../lib/PageHeader.svelte';
  import CompanionMessage from '../lib/CompanionMessage.svelte';
  import { notify } from '../lib/notifications';
  import GameIntegrationBadge from '../lib/GameIntegrationBadge.svelte';
  import SystemDeviceFilters from '../lib/SystemDeviceFilters.svelte';
  import ActivityFilters from '../lib/activity/ActivityFilters.svelte';
  import GameListFilters from '../lib/GameListFilters.svelte';
  import GameTagInput from '../lib/GameTagInput.svelte';
  import GameTagsDialog from '../lib/GameTagsDialog.svelte';
  import { emptyGameListFilters, filterGameList, UNTAGGED_TAG_FILTER, type Game, type GameTags } from '../lib/games';
  import AssistantMarkdown from '../lib/assistant/AssistantMarkdown.svelte';
  import AssistantToolCalls from '../lib/assistant/AssistantToolCalls.svelte';
  import AssistantComposer from '../lib/assistant/AssistantComposer.svelte';

  let { story, preview }: { story: string; preview: boolean } = $props();

  let section = $state('Devices');
  const messages = [
    { kind: 'info', label: 'Connected', message: 'Connected to the wheel base.' },
    { kind: 'warning', label: 'Reconnect', message: 'Reconnect to apply layout changes.' },
    { kind: 'error', label: 'Offline', message: 'The controller is offline.' },
  ] as const;
  const games: Game[] = [
    { id: 'ac', name: 'Assetto Corsa', source: 'steam', provider: 'assetto-corsa', tagIds: ['race'], installed: true, launchSupported: true },
    { id: 'xp', name: 'X-Plane', source: 'disk', provider: 'x-plane', tagIds: ['flight'], installed: true, launchSupported: true },
    { id: 'kart', name: 'Kart practice', source: 'epic', tagIds: ['race', 'practice'], installed: true, launchSupported: true },
  ];
  let tags = $state<GameTags>({ race: 'Racing', flight: 'Flight', practice: 'Practice' });
  let selected = $state(['race']);
  let filters = $state(emptyGameListFilters());
  let filterGroup = $state('Games');
  let managing = $state(false);
  let trigger: HTMLElement | null = null;
  let tab = $state('Setup');
  let draft = $state('');
  let prompt = $state('');
  let permissionMode = $state<'ask' | 'auto' | 'yolo'>('ask');

  function manageTags() {
    trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    managing = true;
  }
  async function close() {
    managing = false;
    await tick();
    trigger?.focus();
  }
</script>

{#if story === 'status'}
  <div class={preview ? '' : 'examples'}>
    {#if !preview}
      <div class="example">
        <span class="example-label">Connection & integration</span>
        <div class="example-row">
          <span class="connection-badge"><span class="status-dot"></span>Online</span>
          <span class="connection-badge"><span class="status-dot offline"></span>Offline</span>
          <span class="quiet-tag"><span class="source-number-badge">1</span> Wheel</span>
          <span>Assetto Corsa<GameIntegrationBadge available /></span>
        </div>
      </div>
    {/if}
    <div class={preview ? '' : 'example'}>
      {#if !preview}<span class="example-label">Message tooltips</span>{/if}
      <div class={preview ? 'states' : 'example-row'}>
        {#each messages as item (item.kind)}
          <div class="message"><CompanionMessage kind={item.kind} message={item.message} />{item.label}</div>
        {/each}
      </div>
    </div>
  </div>
{:else if story === 'notifications'}
  <div class={preview ? 'toasts' : 'examples'}>
    <div class={preview ? '' : 'example'}>
      {#if !preview}<span class="example-label">Show a toast</span>{/if}
      <div class="example-row">
        {#each messages as item (item.kind)}
          <Button variant={preview ? 'icon' : 'secondary'} icon={item.kind === 'warning' ? 'alert' : item.kind} iconSize={18}
            title={'Show ' + item.kind} aria-label={'Show ' + item.kind} onclick={() => notify(item.message, item.kind)}>
            {#if !preview}{item.kind[0].toUpperCase() + item.kind.slice(1)}{/if}
          </Button>
        {/each}
      </div>
    </div>
    {#if !preview}
      <div class="example">
        <span class="example-label">Persistent notices</span>
        <Notice>Hold the pointer over a toast to pause its countdown.</Notice>
        <Notice variant="warning" title="Device is offline">Reconnect the module to configure it.</Notice>
        <Notice variant="banner" icon="usb" title="Controller layout changes pending">
          Reconnect to apply the new layout.
          {#snippet actions()}<Button icon="refresh" onclick={() => notify('Demo controller reconnected.')}>Reconnect</Button>{/snippet}
        </Notice>
      </div>
    {/if}
  </div>
{:else if story === 'dialogs' || story === 'filters'}
  {#if story === 'filters'}
    <div class="inspector-tabs groups">
      {#each ['Games', 'Devices', 'Activity'] as group (group)}
        <Button variant="tab" aria-pressed={filterGroup === group} onclick={() => filterGroup = group}>{group}</Button>
      {/each}
    </div>
    {#if filterGroup === 'Devices'}
      <SystemDeviceFilters />
    {:else if filterGroup === 'Activity'}
      <ActivityFilters page={{ events: [], total: 0, throughId: 0, categories: ['game', 'profile', 'device'],
        levels: ['info', 'warning', 'error'], eventTypes: ['connected', 'disconnected', 'profile_applied'] }} />
    {:else}
      <GameListFilters {games} {tags} bind:filters {manageTags} />
      <div class="example">
        <span class="example-label">Matching games</span>
        <div class="example-row" role="status">
          {#each filterGameList(games, filters, [{ isDefault: false, gameIds: ['ac'] }]) as game (game.id)}
            <span>{game.name}<GameIntegrationBadge available={!!game.provider} /></span>
          {:else}<p class="example-note">No matching games</p>{/each}
        </div>
      </div>
    {/if}
  {:else}
    <div class={preview ? 'short' : 'example examples'}>
      <GameTagInput {tags} values={selected} label="Game tags" onchange={ids => { selected = ids; }} />
      <div><Button variant="text" icon="pencil" onclick={manageTags}>Manage tags</Button></div>
    </div>
  {/if}
  {#if managing}
    <GameTagsDialog {tags} {games} {close} request={async request => ({ catalogue: games, tags: request.tags })}
      saved={result => {
        tags = result.tags ?? {};
        selected = selected.filter(id => id in tags);
        filters.tags = filters.tags.filter(id => id in tags || id === UNTAGGED_TAG_FILTER);
        void close();
        notify('Demo tags saved.');
      }} />
  {/if}
{:else if story === 'navigation'}
  <div class={preview ? 'short' : 'examples'}>
    {#if !preview}
      <div class="example">
        <span class="example-label">Sidebar</span>
        <nav class="demo-navigation" aria-label="Example navigation">
          {#each [['Devices', 'devices'], ['Profiles', 'sliders'], ['Settings', 'settings']] as [name, icon] (name)}
            <Button variant="nav" {icon} iconSize={19} aria-current={section === name ? 'page' : undefined} onclick={() => section = name}>{name}</Button>
          {/each}
        </nav>
        <div class="breadcrumb"><a href="#overview">Library</a><Icon name="chevron" size={12} /><strong>{section}</strong></div>
      </div>
      <div class="example">
        <PageHeader title="Steering wheel" level={2} eyebrow="Device workspace" subtitle="USB controller · 12 inputs"
          backLabel="Back to library" onback={() => window.location.hash = 'overview'}>
          {#snippet leading()}<Icon name="wheel" size={32} />{/snippet}
          {#snippet actions()}<Button icon="refresh" onclick={() => notify('Device list refreshed.')}>Refresh</Button>{/snippet}
        </PageHeader>
      </div>
    {/if}
    <div class="panel">
      <div class="inspector-tabs">
        {#each ['Setup', 'Details'] as name (name)}
          <Button variant="tab" aria-pressed={tab === name} onclick={() => tab = name}>{name}</Button>
        {/each}
      </div>
      <div class="panel-heading">{#if tab === 'Setup'}<h2>Controller settings</h2>{:else}<span class="quiet-tag"><Icon name="usb" size={16} />USB · Connected</span>{/if}</div>
    </div>
    {#if !preview}
      <div class="empty-state"><Icon name="search" size={24} /><strong>No matching devices</strong><p>Try a different name or clear the current filters.</p></div>
    {/if}
  </div>
{:else if story === 'assistant'}
  <div class={preview ? 'short' : 'panel'}>
    {#if !preview}
      <div class="example">
        {#if prompt}<p class="user-message">{prompt}</p>{/if}
        <AssistantMarkdown text={prompt ? '**Demo reply**\n\nYour message stayed in this preview.' : '**Wheel setup**\n\nThe `Shift up` and `Shift down` inputs are assigned to your GT3 profile.'} />
        <AssistantToolCalls operations={[{ tool: 'profile_list', operationId: 'demo', state: 'completed' }]} />
      </div>
    {/if}
    <AssistantComposer bind:draft {permissionMode} permissionReady changePermissionMode={mode => permissionMode = mode}
      active={false} canSend={!!draft.trim()} canStop={false} promptError="" status=""
      send={() => { prompt = draft; draft = ''; if (preview) notify('Message kept in preview.'); }} stop={() => {}} />
  </div>
{/if}

<style>
  .demo-navigation { max-width: 220px; margin-bottom: 12px; }
  .groups { margin-bottom: 20px; }
  .short { width: min(290px, 100%); }
  .states { display: grid; gap: 8px; }
  .message { display: flex; align-items: center; gap: 8px; }
  .toasts :global(button) { padding: 10px; background: var(--input-bg); border: 1px solid var(--line); }
  .user-message { padding: 12px; background: var(--accent-bg); margin-bottom: 16px; overflow-wrap: anywhere; }
</style>

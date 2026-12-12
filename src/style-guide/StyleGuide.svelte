<script lang="ts">
  import { tick } from 'svelte';
  import { get } from 'svelte/store';
  import Button from '../lib/Button.svelte';
  import Icon from '../lib/Icon.svelte';
  import Notifications from '../lib/Notifications.svelte';
  import { notifications, dismissNotification } from '../lib/notifications';
  import PageHeader from '../lib/PageHeader.svelte';
  import SearchField from '../lib/SearchField.svelte';
  import { groups, stories, matchingStories } from './catalogue';
  import Examples from './Examples.svelte';

  let light = $state(false);
  let query = $state('');
  let hash = $state(window.location.hash);
  let revision = $state(0);
  let menu = $state(false);
  let search: HTMLDivElement;
  let main: HTMLElement;
  const current = $derived(stories.find(story => '#' + story.id === hash));
  const results = $derived(matchingStories(query));

  function reset() {
    for (const item of get(notifications)) dismissNotification(item.id);
    revision++;
  }

  async function navigate() {
    hash = window.location.hash;
    query = '';
    menu = false;
    reset();
    await tick();
    main.scrollTop = 0;
    main.focus({ preventScroll: true });
  }

  function selectResult(event: KeyboardEvent) {
    if (event.key !== 'Enter' || !results.length) return;
    if (results[0] === current) void navigate();
    else window.location.hash = results[0].id;
  }

  async function shortcuts(event: KeyboardEvent) {
    if (event.defaultPrevented || document.querySelector('dialog[open]')) return;
    if (event.key === 'Escape' && (menu || query)) {
      query = '';
      menu = false;
    }
    if (event.key !== '/' || event.metaKey || event.ctrlKey || event.altKey ||
        document.activeElement?.matches('input, textarea, select, [contenteditable]')) return;
    event.preventDefault();
    menu = window.matchMedia('(max-width: 900px)').matches;
    await tick();
    search.querySelector('input')?.focus();
  }
</script>

<svelte:head><title>{current?.title ?? 'Component library'} · Cockpit style guide</title></svelte:head>
<svelte:window onhashchange={navigate} onkeydown={shortcuts} />

<div class={['cockpit guide', { light }]}>
  <Notifications />
  <aside class={{ open: menu }} id="guide-index">
    <a class="brand" href="#overview" onclick={() => { menu = false; query = ''; }}>
      <img src={light ? '/logo-light.svg' : '/logo-dark.svg'} alt="" />
      <span><strong>Open</strong>SimGear<small>COCKPIT</small></span>
    </a>
    <div class="guide-search" bind:this={search}>
      <SearchField label="Find components" placeholder="Find components" clearLabel="Clear search" bind:value={query}
        onkeydown={selectResult} />
      {#if !query}<kbd>/</kbd>{/if}
    </div>
    <nav aria-label="Component library">
      <a href="#overview" class={{ current: !current }} aria-current={!current ? 'page' : undefined}
        onclick={() => { menu = false; query = ''; }}>
        <Icon name="grid" size={16}/>All components <span class="nav-count">{stories.length}</span>
      </a>
      {#each groups as group (group)}
        {@const matches = results.filter(story => story.group === group)}
        {#if matches.length}
          <h2>{group}</h2>
          {#each matches as story (story.id)}
            <a href={'#' + story.id} class={{ current: story === current }} aria-current={story === current ? 'page' : undefined}
              onclick={() => { menu = false; query = ''; }}>
              <Icon name={story.icon} size={16}/>{story.title}
            </a>
          {/each}
        {/if}
      {/each}
      {#if !results.length}<p class="example-note">No matching components</p>{/if}
    </nav>
  </aside>
  <div class="workspace">
    <header class="toolbar">
      <div class="breadcrumb">
        <div class="mobile-menu">
          <Button variant="icon" aria-label="Browse components" aria-controls="guide-index" aria-expanded={menu}
            icon={menu ? 'close' : 'grid'} iconSize={18} onclick={() => menu = !menu} />
        </div>
        <a href="#overview" onclick={() => { menu = false; query = ''; }}>Style guide</a>
        <Icon name="chevron" size={13} />
        <strong>{current?.group ?? 'Overview'}</strong>
      </div>
      <div class="example-row tools">
        <Button variant="text" icon="refresh" aria-label="Reset demo" title="Reset demo" onclick={reset}><span>Reset demo</span></Button>
        <span class="divider"></span>
        <Button variant="icon" icon={light ? 'moon' : 'sun'} iconSize={18} aria-label={light ? 'Use dark theme' : 'Use light theme'}
          title={light ? 'Use dark theme' : 'Use light theme'} onclick={() => light = !light} />
      </div>
    </header>
    <main bind:this={main} tabindex="-1">
      <div class="guide-content">
        {#if current}
          <PageHeader title={current.title} subtitle={current.description} />
          <div class="sources">
            {#each current.parts as part (part)}<code>{part}</code>{/each}
          </div>
        {:else}
          <PageHeader title="Component library" subtitle="Try the controls here or open an example to explore its variants." />
        {/if}
        {#key revision}
          {#if current}
            <Examples story={current.id} {light} />
          {:else if results.length}
            <div class="component-grid">
              {#each results as story (story.id)}
                <section class="specimen" aria-label={story.title}>
                  <div class="preview"><Examples story={story.id} {light} preview /></div>
                  <a class="caption" href={'#' + story.id}>{story.title}<Icon name="arrow" size={16}/></a>
                </section>
              {/each}
            </div>
          {:else}
            <div class="empty-state"><strong>No components match “{query}”</strong>
              <Button variant="text" onclick={() => query = ''}>Clear search</Button>
            </div>
          {/if}
        {/key}
      </div>
    </main>
  </div>
</div>

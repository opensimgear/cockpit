<script lang="ts">
  import Icon, { iconNames } from '../lib/Icon.svelte';
  import SearchField from '../lib/SearchField.svelte';
  import { notify } from '../lib/notifications';

  let { story, light, preview }: { story: string; light: boolean; preview: boolean } = $props();

  const colors = ['bg', 'sidebar', 'surface', 'surface-raised', 'subtle', 'input-bg', 'line', 'faint-line',
    'text', 'soft', 'muted', 'accent', 'accent-bg', 'accent-text', 'danger', 'warning', 'transform', 'widget-preview-bg', 'shadow'];
  const sizes = ['title', 'section-title', 'heading', 'text', 'action', 'caption', 'small', 'micro'];
  const dimensions = ['section-gap', 'panel-padding', 'control-height', 'compact-height', 'input-cell-height', 'input-cell-min-width',
    'input-cell-gap', 'analog-gap', 'analog-padding', 'axis-height', 'hat-gap', 'hat-size', 'hat-icon-size'];
  const favorites = ['wheel', 'gamepad', 'pedals', 'joystick', 'usb', 'bluetooth', 'network', 'devices', 'activity', 'settings'];
  let query = $state('');
  let size = $state(22);
  const icons = $derived(preview ? favorites : iconNames.filter(name => name.includes(query.toLowerCase().trim())));

  function token(name: string) {
    return (node: HTMLElement) => {
      node.textContent = getComputedStyle(node).getPropertyValue('--' + name).trim();
    };
  }
  async function copy(name: string) {
    try {
      await navigator.clipboard.writeText(name);
      notify('Copied “' + name + '”');
    } catch {
      notify('Clipboard unavailable. Select the icon name to copy it.', 'warning');
    }
  }
</script>

{#if story === 'icons'}
  <div class={preview ? 'mini' : 'example examples'}>
    {#if !preview}
      <div class="example-row">
        <SearchField label="Find icons" placeholder="Find icons" clearLabel="Clear icon search" bind:value={query} />
        <select aria-label="Icon size" bind:value={size}>
          {#each [14, 16, 20, 22, 32] as px (px)}<option value={px}>{px} px</option>{/each}
        </select>
      </div>
    {/if}
    <div class="glyphs">
      {#each icons as name (name)}
        <button type="button" aria-label={'Copy ' + name} title={'Copy ' + name} onclick={() => copy(name)}>
          <Icon {name} {size} />
          {#if !preview}<code>{name}</code>{/if}
        </button>
      {:else}<p class="example-note">No icons found</p>{/each}
    </div>
  </div>
{:else if story === 'colors'}
  {#if preview}
    <div class="palette" aria-label="Theme palette">
      {#each ['input-bg', 'line', 'muted', 'soft', 'text', 'accent', 'accent-bg'] as name (name)}
        <span style:background={'var(--' + name + ')'} title={'--' + name}></span>
      {/each}
    </div>
  {:else}
    {#key light}
      <div class="swatches">
        {#each colors as name (name)}
          <div class="example">
            <div class="swatch" style:background={'var(--' + name + ')'}></div>
            <code>--{name}</code>
            <code class="example-note" {@attach token(name)}></code>
          </div>
        {/each}
      </div>
    {/key}
  {/if}
{:else if preview}
  <div class="letters">{#each sizes as name (name)}<span style:font-size={'var(--ui-' + name + '-size)'}>Aa</span>{/each}</div>
{:else}
  <div class="examples">
    <div class="example">
      <span class="example-label">Typography</span>
      {#each sizes as name (name)}
        {@const variable = 'ui-' + name + '-size'}
        <div class="measure">
          <span style:font-size={'var(--' + variable + ')'}>OpenSimGear</span>
          <code>--{variable}</code><code class="example-note" {@attach token(variable)}></code>
        </div>
      {/each}
      <div class="measure"><span>Line height</span><code>--ui-line-height</code><code class="example-note" {@attach token('ui-line-height')}></code></div>
    </div>
    <div class="example">
      <span class="example-label">Layout & controls</span>
      {#each dimensions as name (name)}
        {@const variable = 'ui-' + name}
        <div class="measure">
          <span class="bar" style:width={'var(--' + variable + ')'}></span>
          <code>--{variable}</code><code class="example-note" {@attach token(variable)}></code>
        </div>
      {/each}
    </div>
  </div>
{/if}

<style>
  .palette, .letters { display: flex; width: min(100%, 260px); justify-content: space-between; align-items: baseline; }
  .letters { font-weight: 550; }
  .palette { height: 66px; overflow: hidden; border-radius: 6px; align-items: stretch; border: 1px solid var(--line); }
  .palette span { flex: 1; }
  .swatches, .glyphs { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 180px), 1fr)); gap: 14px; }
  .swatches .example { display: grid; gap: 6px; padding: 14px; }
  .swatch { height: 68px; margin-bottom: 8px; border-radius: 4px; border: 1px solid var(--line); }
  .measure { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; padding: 12px 0; }
  .measure + .measure { border-top: 1px solid var(--line); }
  .measure span { margin-right: auto; }
  .measure code { overflow-wrap: anywhere; }
  .measure .example-note { min-width: 5ch; text-align: right; }
  .bar { background: var(--accent); height: 9px; border-radius: 2px; }
  .glyphs { grid-template-columns: repeat(auto-fill, minmax(102px, 1fr)); gap: 6px; }
  button { display: grid; justify-items: center; align-content: center; gap: 10px; min-height: 92px; border-radius: 6px; background: transparent; color: var(--soft); }
  button:hover { color: var(--accent); background: var(--accent-bg); }
  button code { font-size: var(--ui-caption-size); overflow-wrap: anywhere; max-width: 100%; }
  .mini { width: min(260px, 100%); }
  .mini .glyphs { grid-template-columns: repeat(5, 1fr); }
  .mini button { min-height: 42px; }
  @media (max-width: 560px) {
    .measure { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 5px; }
    .measure span { grid-column: 1 / -1; }
  }
</style>

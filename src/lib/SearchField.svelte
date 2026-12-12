<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  type Props = Omit<HTMLInputAttributes, 'type' | 'value'> & {
    label: string;
    value?: string;
    type?: 'text' | 'search';
    clearLabel?: string;
    compact?: boolean;
  };
  let { label, value = $bindable(''), type = 'text', clearLabel, compact = false, ...inputProps }: Props = $props();
  let input: HTMLInputElement;

  function clear() {
    value = '';
    input.focus();
  }
</script>

<div class={['search-field', { compact }]}>
  <Icon name="search" size={compact ? 14 : 16} />
  <input {...inputProps} {type} aria-label={label} bind:this={input} bind:value />
  {#if clearLabel && value && !inputProps.disabled && !inputProps.readonly}
    <Button variant="icon" icon="close" iconSize={13} aria-label={clearLabel} title={clearLabel} onclick={clear} />
  {/if}
</div>

<style>
  .search-field {
    display: flex;
    align-items: center;
    flex: 1;
    gap: 8px;
    min-width: 0;
    min-height: var(--ui-control-height);
    padding: 0 11px;
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--muted);
    background: var(--input-bg);
  }
  .compact { min-height: 30px; gap: 6px; padding: 0 7px; }
  .search-field:focus-within { outline: 2px solid var(--accent); outline-offset: 2px; }
  input { flex: 1; min-width: 0; align-self: stretch; background: transparent; padding: 0; border: 0; outline: none; color: var(--text); font: inherit; font-size: var(--ui-text-size); }
  input:focus-visible { outline: none; }
  input:has(+ :global(button))::-webkit-search-cancel-button { display: none; }
  .search-field :global(.icon-button) { flex: 0 0 22px; outline-offset: 1px; }
</style>

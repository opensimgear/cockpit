<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  let { variant = 'info', title, icon, role, children, actions }: {
    variant?: 'info' | 'warning' | 'banner';
    title?: string;
    icon?: string;
    role?: 'alert' | 'status';
    children: Snippet;
    actions?: Snippet;
  } = $props();
</script>

<div class={variant === 'banner' ? 'reconnect-notice' : ['notice', { 'amber-notice': variant === 'warning' }]} {role}>
  <Icon name={icon ?? (variant === 'info' ? 'info' : 'alert')} size={variant === 'banner' ? 19 : 17} />
  <div>
    {#if title}<strong>{title}</strong>{/if}
    <p>{@render children()}</p>
    {#if variant !== 'banner'}{@render actions?.()}{/if}
  </div>
  {#if variant === 'banner'}{@render actions?.()}{/if}
</div>

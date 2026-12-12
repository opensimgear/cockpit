<script lang="ts">
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import Icon from './Icon.svelte';

  const variants = {
    primary: 'primary-button',
    secondary: 'secondary-button',
    danger: 'secondary-button destructive-button',
    text: 'text-button',
    icon: 'icon-button',
    tab: 'tab-button',
    nav: 'nav-button',
    chip: 'transform-chip',
  };

  type Props = HTMLButtonAttributes & {
    compact?: boolean;
    icon?: string;
    iconSize?: number;
    variant?: keyof typeof variants;
  };

  let {
    variant = 'secondary', compact = false, icon, iconSize = 14, type = 'button',
    class: extra, children, ...attributes
  }: Props = $props();
</script>

<button {...attributes} {type} class={[
  variants[variant],
  { 'compact-button': compact, current: variant === 'nav' && attributes['aria-current'] === 'page' },
  extra,
]}>
  {#if icon}<Icon name={icon} size={iconSize} />{/if}
  {@render children?.()}
</button>

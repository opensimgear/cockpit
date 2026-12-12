<script lang="ts">
  let { label, checked, disabled = false, onclick, title, 'aria-describedby': describedBy }: {
    label: string;
    checked: boolean;
    disabled?: boolean;
    onclick: () => void;
    title?: string;
    'aria-describedby'?: string;
  } = $props();
</script>

<button
  type="button"
  class={['toggle', { on: checked }]}
  role="switch"
  aria-label={label}
  aria-checked={checked}
  aria-describedby={describedBy}
  {title}
  {disabled}
  {onclick}
><span></span></button>

<style>
  .toggle:disabled { opacity: .45; }
</style>

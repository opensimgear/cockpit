<script lang="ts">
  import type { Snippet } from 'svelte';
  import Button from '../Button.svelte';

  let { label, count, onclear, children, description = "Select multiple options in each group. An empty group includes all." }: {
    label: string;
    description?: string;
    count: number;
    onclear: () => void;
    children: Snippet;
  } = $props();
</script>

<section class="panel filters" aria-label={label}>
  <div class="filters-heading">
    <div>
      <h2>Filters</h2>
      <p>{description}</p>
    </div>
    <Button variant="text" icon="close" iconSize={13} disabled={!count} onclick={onclear}>Clear</Button>
  </div>
  {@render children()}
</section>

<style>
  .filters { padding: var(--ui-panel-padding); margin-bottom: var(--ui-section-gap); overflow: visible; }
  .filters-heading { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; margin-bottom: var(--ui-panel-padding); }
  h2 { margin-bottom: 7px; }
  p { color: var(--muted); }
  @media (max-width: 800px) {
    .filters { padding: 16px; }
    .filters-heading { flex-wrap: wrap; }
  }
</style>

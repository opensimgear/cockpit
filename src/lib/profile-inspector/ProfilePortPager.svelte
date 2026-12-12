<script lang="ts">
  import Button from '../Button.svelte';

  let { label, page, pages, offset, count, total, change }: {
    label: string;
    page: number;
    pages: number;
    offset: number;
    count: number;
    total: number;
    change: (page: number) => void;
  } = $props();
</script>

{#if pages > 1}
  <div class="paging">
    <span>{offset + 1}–{offset + count} / {total}</span>
    <div>
      <Button variant="icon" icon="chevron" aria-label={`Previous ${label}`} disabled={page === 0}
        onclick={() => change(page - 1)} />
      <Button variant="icon" icon="chevron" aria-label={`Next ${label}`} disabled={page + 1 >= pages}
        onclick={() => change(page + 1)} />
    </div>
  </div>
{/if}

<style>
  .paging{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:8px;color:var(--muted);font-size:var(--ui-text-size)}
  .paging>div{display:flex;gap:4px}
  .paging :global(button){width:26px;height:26px;border:1px solid var(--line)}
  .paging :global(button:first-child svg){transform:rotate(180deg)}
</style>

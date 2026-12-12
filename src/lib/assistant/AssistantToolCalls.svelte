<script lang="ts">
  import Button from '../Button.svelte';
  import Icon from '../Icon.svelte';
  import { operationLabel } from './approval-state';

  type Operation = { tool: string; state: string; operationId: string | null; profileId?: string };
  let { operations, showCalls = false, openProfile, openingProfile = false }: {
    operations: Operation[];
    showCalls?: boolean;
    openProfile?: (profileId: string) => void;
    openingProfile?: boolean;
  } = $props();
  const needsAttention = (operation: Operation) => operation.state !== 'completed' && operation.state !== 'running';
  let expanded = $state(false);
  $effect(() => { expanded = showCalls; });
  const attention = $derived(operations.filter(operation => operation.profileId || needsAttention(operation)));
  const running = $derived(operations.filter(operation => operation.state === 'running').length);
</script>

{#snippet rows(items: Operation[])}
  <ul class="tool-calls" aria-label="Native operations">
    {#each items as operation, index (index)}
      <li data-operation-id={operation.operationId} data-phase={operation.state}>
        {#if expanded || needsAttention(operation)}
          <span class="tool-state" class:working={operation.state === 'running'}><Icon name={operation.state === 'completed' ? 'check' : operation.state === 'running' ? 'refresh' : 'info'} size={12} /></span>
          <span class="tool-name" title={operation.tool}>{operation.tool.replaceAll('_', ' ')}</span>
          <span class="phase">{operationLabel(operation.state, operation.state)}</span>
        {/if}
        {#if operation.profileId && openProfile}
          <Button icon="folder" iconSize={12} variant="text" disabled={openingProfile} onclick={() => openProfile?.(operation.profileId!)}>Open profile</Button>
        {/if}
      </li>
    {/each}
  </ul>
{/snippet}

{#if operations.length}
  <div class="tool-activity">
    <details bind:open={expanded}>
      <summary aria-label="Tool calls">
        <span class="disclosure" class:expanded><Icon name="chevron" size={12} /></span>
        <Icon name="command" size={12} />
        <span>{operations.length} tool {operations.length === 1 ? 'call' : 'calls'}</span>
        {#if running}<span class="activity-status">{running} running</span>{/if}
      </summary>
      {#if expanded}{@render rows(operations)}{/if}
    </details>
    {#if !expanded && attention.length}{@render rows(attention)}{/if}
  </div>
{/if}

<style>
  .tool-activity { display: grid; gap: 3px; }
  summary { display: flex; align-items: center; gap: 5px; width: fit-content; max-width: 100%; padding: 2px 0; color: var(--muted); font-size: var(--ui-action-size); cursor: pointer; list-style: none; }
  summary::-webkit-details-marker { display: none; }
  summary:hover { color: var(--text); }
  summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 3px; border-radius: 2px; }
  .disclosure { display: inline-flex; transition: transform 120ms ease; }
  .disclosure.expanded { transform: rotate(90deg); }
  .activity-status { margin-left: 4px; color: var(--soft); }
  details[open] > .tool-calls { margin-top: 3px; }
  .tool-calls { display: grid; gap: 3px; padding: 0; margin: 0; list-style: none; }
  li { display: flex; align-items: center; gap: 6px; min-height: 23px; padding: 2px 6px; border-left: 2px solid var(--line); font-size: var(--ui-action-size); color: var(--muted); }
  .tool-state { display: inline-flex; flex: 0 0 auto; color: var(--accent); }
  .tool-state.working { color: var(--muted); }
  .tool-name { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .phase { margin-left: auto; flex-shrink: 0; }
  li :global(.text-button) { padding: 0; min-height: 20px; flex-shrink: 0; }
  @media (prefers-reduced-motion: reduce) { .disclosure { transition: none; } }
</style>

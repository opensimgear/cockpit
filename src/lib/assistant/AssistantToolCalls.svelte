<script lang="ts">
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
  const visible = $derived(operations.filter(operation => showCalls || operation.profileId || needsAttention(operation)));
</script>

{#if visible.length}
  <ul class="tool-calls" aria-label="Native operations">
    {#each visible as operation}
      <li data-operation-id={operation.operationId} data-phase={operation.state}>
        {#if showCalls || needsAttention(operation)}
          <span class="tool-state" class:working={operation.state === 'running'}><Icon name={operation.state === 'completed' ? 'check' : operation.state === 'running' ? 'refresh' : 'info'} size={12} /></span>
          <span class="tool-name" title={operation.tool}>{operation.tool.replaceAll('_', ' ')}</span>
          <span class="phase">{operationLabel(operation.state, operation.state)}</span>
        {/if}
        {#if operation.profileId && openProfile}
          <button class="text-button" type="button" disabled={openingProfile} onclick={() => openProfile?.(operation.profileId!)}><Icon name="folder" size={12} />Open profile</button>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .tool-calls { display: grid; gap: 3px; padding: 0; margin: 0; list-style: none; }
  li { display: flex; align-items: center; gap: 6px; min-height: 23px; padding: 2px 6px; border-left: 2px solid var(--line); font-size: 11px; color: var(--muted); }
  .tool-state { display: inline-flex; flex: 0 0 auto; color: var(--accent); }
  .tool-state.working { color: var(--muted); }
  .tool-name { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .phase { margin-left: auto; flex-shrink: 0; }
  .text-button { padding: 0; min-height: 20px; font-size: 11px; gap: 4px; flex-shrink: 0; }
</style>

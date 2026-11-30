<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import SystemControllerInputs from './SystemControllerInputs.svelte';
  import ControlConnectionBadge from './profile-inspector/ControlConnectionBadge.svelte';
  import { controllerSourceId,profileControllerPreview } from './controller-inputs';
  import { observeControllerPreview } from './controller-observations';
  import type { ControllerControl } from './controllers';
  import type { DeepReadonly,ProfilePort,ProfileLocalAssignment } from './profiles';
  import type { ResourceSummary } from './profile-inventory';

  let { resource,nodeId='',ports=[],assignment,active = true }: { resource?: DeepReadonly<ResourceSummary>;nodeId?:string;ports?:readonly DeepReadonly<ProfilePort>[];assignment?:DeepReadonly<ProfileLocalAssignment>; active?: boolean } = $props();
  let mounted = $state(false), controls = $state.raw<readonly ControllerControl[]>([]), error = $state(''), ready = $state(false);
  const sourceId = $derived(controllerSourceId(resource));
  let observedOnline = $state<boolean | undefined>();
  const online = $derived(observedOnline ?? resource?.availability === 'online');
  const generation = $derived(resource?.generation);
  const preview=$derived(online&&ready?controls:controls.length?controls.map(control=>({...control,value:null})):profileControllerPreview(ports,assignment));
  onMount(() => { mounted = true; });
  $effect(() => {
    const id = sourceId;
    void generation;
    controls = []; error = ''; ready = false; observedOnline = undefined;
    if (!mounted || !active || !id) return;
    return untrack(() => observeControllerPreview(id, state => {
      if (state.detail?.source) {
        observedOnline = state.detail.source.online;
        controls = state.detail.controls ?? [];
        ready = state.detail.source.baselineReady;
      } else {
        controls = controls.map(control => ({ ...control, value: null }));
        ready = false;
      }
      error = state.status === 'error' || state.status === 'lost'
        ? state.error ?? 'Input values are unavailable.' : '';
    }));
  });
</script>

<section class="controller-inputs" aria-label="Live inputs" data-controller-source-id={sourceId}>
  <h4>Inputs</h4>
  {#if error}<p role="status">{error}</p>
  {:else if online&&sourceId&&!ready}<p>Waiting for input values…</p>{/if}
  {#snippet controlConnections(id:string)}<ControlConnectionBadge nodeId={nodeId||assignment?.resourceId||''} controlId={id} inline={preview.find(control=>control.capability.id===id)?.capability.kind!=='button'}/>{/snippet}
  <SystemControllerInputs controls={preview} {online} simple {controlConnections}/>
</section>

<style>
  .controller-inputs { padding-top: 16px; border-top: 1px solid var(--line); min-width: 0; }
  h4 { margin: 0 0 12px; font-size: var(--ui-heading-size); font-weight: 570; color: var(--soft); }
  p { margin: 0; color: var(--muted); font-size: var(--ui-text-size); line-height: var(--ui-line-height); }
</style>

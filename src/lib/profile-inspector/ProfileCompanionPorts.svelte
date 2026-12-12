<script lang="ts">
  import Button from '../Button.svelte';
  import type {Snippet} from 'svelte';
  import ProfilePortTile from './ProfilePortTile.svelte';
  import ProfilePortPager from './ProfilePortPager.svelte';
  import SearchField from '../SearchField.svelte';
  import {integrationPortPage,integrationPortTypeLabel,portContractLabel} from '../profile-canvas';
  import type {DeepReadonly,ProfilePort} from '../profiles';

  let {nodeId,ports,direction,readOnly=false,removePort,connections}: {
    nodeId:string;ports:readonly DeepReadonly<ProfilePort>[];direction:'input'|'output';readOnly?:boolean;
    removePort?:(nodeId:string,portId:string)=>void;connections?:Snippet<[string]>;
  }=$props();
  let query=$state(''),page=$state(0);
  const label=$derived(direction==='input'?'Inputs':'Outputs');
  const results=$derived(integrationPortPage(ports,query,page,10,direction));
  function filter(value:string){query=value;page=0;}
</script>

<section class="companion-ports" aria-label={`Companion ${label.toLowerCase()}`}>
  <div class="heading"><h4>{label}</h4><span>{results.total}</span></div>
  <SearchField compact label="Filter {direction}s" placeholder="Filter {direction}s…" clearLabel="Clear {direction} filter" bind:value={() => query, filter} />
  <div class="port-list" aria-label={direction==='input'?'Feedback inputs':'Control outputs'}>
    {#each results.rows as port (port.id)}
      <ProfilePortTile name={port.name} type={integrationPortTypeLabel(port.contract)} id={port.id} title={`${port.name} · ${port.id} · ${portContractLabel(port.contract)}`}>
        {@render connections?.(port.id)}
        {#if removePort}<Button variant="icon" icon="trash" class="remove" aria-label={`Remove ${port.name} port and routes`} title={`Remove ${port.name} port and routes`} disabled={readOnly} onclick={()=>removePort?.(nodeId,port.id)} />{/if}
      </ProfilePortTile>
    {:else}<p class="status">{query.trim()?`No matching ${label.toLowerCase()}.`:`No ${label.toLowerCase()} selected.`}</p>{/each}
  </div>
  <ProfilePortPager label={label.toLowerCase()} page={results.page} pages={results.pages}
    offset={results.offset} count={results.rows.length} total={results.total} change={value=>page=value}/>
</section>

<style>
  .companion-ports{display:grid;grid-template-columns:minmax(0,1fr);gap:8px;min-width:0;padding-top:16px;border-top:1px solid var(--line)}
  .heading{display:flex;align-items:center;justify-content:space-between;gap:8px;color:var(--muted);font-size:var(--ui-text-size)}
  h4{margin:0;color:var(--soft);font-size:var(--ui-heading-size);font-weight:570}.companion-ports :global(.remove){flex:0 0 22px;height:24px;padding:0}.companion-ports :global(.remove:hover:enabled){color:var(--danger)}
  .port-list{display:grid;grid-template-columns:minmax(0,1fr);gap:var(--ui-input-cell-gap);min-width:0}
  .status{margin:0;color:var(--muted);font-size:var(--ui-text-size);line-height:var(--ui-line-height)}
</style>

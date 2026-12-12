<script lang="ts">
  import Button from './Button.svelte';
  import FilterPanel from './filters/FilterPanel.svelte';
  import SearchField from './SearchField.svelte';
  import GameTagInput from './GameTagInput.svelte';
  import MultiSelectFilter from './filters/MultiSelectFilter.svelte';
  import {emptyGameListFilters,gameListLibraries,UNTAGGED_TAG_FILTER,type Game,type GameTags,type GameListFilterState} from './games';
  let {games,tags,filters=$bindable<GameListFilterState>(emptyGameListFilters()),busy=false,manageTags,onclear=()=>{}}:{games:Game[];tags:GameTags;filters?:GameListFilterState;busy?:boolean;manageTags:()=>void;onclear?:()=>void}=$props();
  const count=$derived(Number(!!filters.name.trim())+filters.tags.length+filters.libraries.length+filters.integrations.length+filters.profiles.length);
  const tagOptions=$derived({...tags,[UNTAGGED_TAG_FILTER]:'Untagged'});
  const libraries=$derived(gameListLibraries(games));
  const searchId=$props.id();
  const integrations:{value:GameListFilterState['integrations'][number];label:string}[]=[{value:'available',label:'Available'},{value:'unavailable',label:'Not available'}];
  const profiles:{value:GameListFilterState['profiles'][number];label:string}[]=[{value:'yes',label:'Yes'},{value:'no',label:'No'}];
</script>

<FilterPanel label="Game filters" {count} onclear={() => { filters = emptyGameListFilters(); onclear(); }}>
  <div class="filter-groups primary-filters">
    <div class="name-filter">
      <label for={searchId}>Name</label>
      <SearchField id={searchId} label="Name" type="search" placeholder="Search games…" bind:value={filters.name} />
    </div>
    <div class="tag-filter">
      <GameTagInput label="Tags" tags={tagOptions} values={filters.tags} disabled={busy} onchange={values=>{filters={...filters,tags:values};}}/>
      <Button variant="text" class="manage-tags" icon="settings" iconSize={13} disabled={busy} aria-label="Manage tags" onclick={manageTags}>Manage</Button>
    </div>
  </div>
  <div class="filter-groups secondary-filters">
    <MultiSelectFilter label="Library" options={libraries} bind:values={filters.libraries}/>
    <MultiSelectFilter label="Integration available" options={integrations} bind:values={filters.integrations}/>
    <MultiSelectFilter label="Has profile" options={profiles} bind:values={filters.profiles}/>
  </div>
</FilterPanel>

<style>
  .filter-groups{display:grid;gap:22px 28px}.primary-filters{grid-template-columns:repeat(2,minmax(0,1fr))}.secondary-filters{display:flex;flex-wrap:wrap;align-items:flex-start;justify-content:flex-start;margin-top:22px}
  .name-filter{min-width:0}.name-filter>label{display:block;font-size:var(--ui-text-size);font-weight:570;color:var(--soft);margin-bottom:10px}
  .tag-filter{position:relative;min-width:0}.tag-filter :global(.manage-tags){position:absolute;top:0;right:0;padding:0;line-height:13px}
  @media(max-width:800px){.filter-groups{grid-template-columns:1fr}.secondary-filters{flex-direction:column}}
</style>

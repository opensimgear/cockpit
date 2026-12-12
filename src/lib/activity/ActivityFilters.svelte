<script lang="ts">
  import FilterPanel from '../filters/FilterPanel.svelte';
  import MultiSelectFilter from '../filters/MultiSelectFilter.svelte';
  import { activityFilterCount, activityLabel, emptyActivityFilters, type ActivityFilters, type ActivityPage } from './model';
  let { filters = $bindable<ActivityFilters>(emptyActivityFilters()), page }: { filters?: ActivityFilters; page: ActivityPage | null } = $props();
  const options = (values: string[]) => values.map(value => ({ value, label: activityLabel(value) }));
</script>

<FilterPanel label="Activity filters" count={activityFilterCount(filters)} onclear={() => filters = emptyActivityFilters()}>
  <div class="time-filters">
    <label><span>Time</span><select aria-label="Activity time" bind:value={filters.time}><option value="all">All retained activity</option><option value="hour">Last hour</option><option value="today">Today</option><option value="day">Last 24 hours</option><option value="week">Last 7 days</option><option value="custom">Custom range</option></select></label>
    {#if filters.time === 'custom'}<label><span>From</span><input class="text-input" aria-label="Activity from" type="datetime-local" bind:value={filters.from}/></label><label><span>Until</span><input class="text-input" aria-label="Activity until" type="datetime-local" bind:value={filters.until}/></label>{/if}
    <label class="entity-filter"><span>Entity ID</span><input class="text-input" aria-label="Activity entity ID" placeholder="Exact game, profile, or device ID" bind:value={filters.entityId}/></label>
  </div>
  <div class="filter-groups">
    <MultiSelectFilter label="Category" options={options(page?.categories ?? [])} bind:values={filters.categories}/>
    <MultiSelectFilter label="Severity" options={options(page?.levels ?? [])} bind:values={filters.levels}/>
    <MultiSelectFilter label="Type" options={options(page?.eventTypes ?? [])} bind:values={filters.eventTypes}/>
  </div>
</FilterPanel>

<style>
  .time-filters { display: flex; flex-wrap: wrap; gap: 18px; margin-bottom: var(--ui-section-gap); }
  label { display: grid; gap: 10px; font-size: var(--ui-text-size); color: var(--soft); }
  .entity-filter { flex: 1; min-width: 220px; }
  .filter-groups { display: grid; gap: var(--ui-section-gap); }
  @media (max-width: 620px) { .time-filters > label { width: 100%; min-width: 0; } }
</style>

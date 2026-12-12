<script lang="ts">
  import FilterPanel from './filters/FilterPanel.svelte';
  import MultiSelectFilter from './filters/MultiSelectFilter.svelte';
  import { emptySystemFilters, presenceLabels, systemTypeLabels, type SystemFilters, type SystemType, type SystemPresence, type SystemConnection } from './system-inventory';
  let { filters = $bindable<SystemFilters>(emptySystemFilters()) }: { filters?: SystemFilters } = $props();
  const count = $derived(Object.values(filters).reduce((sum, values) => sum + values.length, 0));
  const types = (Object.entries(systemTypeLabels) as [SystemType, string][]).filter(([type]) => type !== 'host').map(([value, label]) => ({ value, label }));
  const presence = (Object.entries(presenceLabels) as [SystemPresence, string][]).map(([value, label]) => ({ value, label }));
  const connections: { value: SystemConnection['transport']; label: string }[] = [
    { value: 'usb', label: 'USB' }, { value: 'can', label: 'CAN' }, { value: 'network', label: 'Network' },
    { value: 'bluetooth', label: 'Bluetooth' }, { value: 'software', label: 'Virtual' }, { value: 'unknown', label: 'Unknown' },
  ];
  const visibility: { value: SystemFilters['visibility'][number]; label: string }[] = [
    { value: 'hidden', label: 'Hidden' }, { value: 'visible', label: 'Visible' }, { value: 'unknown', label: 'Unknown' },
  ];
</script>

<FilterPanel label="Device filters" {count} onclear={() => filters = emptySystemFilters()}>
  <div class="filter-groups">
    <MultiSelectFilter label="Type" options={types} bind:values={filters.types} />
    <MultiSelectFilter label="Connection type" options={connections} bind:values={filters.connections} />
    <MultiSelectFilter label="Status" options={presence} bind:values={filters.presence} />
    <MultiSelectFilter label="Visibility" options={visibility} bind:values={filters.visibility} />
  </div>
</FilterPanel>

<style>
  .filter-groups { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--ui-section-gap); }
  @media(max-width:700px) { .filter-groups { grid-template-columns: minmax(0, 1fr); } }
</style>

<script lang="ts">
  import { tick } from 'svelte';
  import Icon from './Icon.svelte';
  import ProfileVirtualInputs from './ProfileVirtualInputs.svelte';
  import ProfileVirtualSlot from './ProfileVirtualSlot.svelte';
  import { graphVirtualPorts } from './profile-graph';
  import type { DeepReadonly, ProfileControllerLayout, ProfileVirtualOutput } from './profiles';
  let { output, change, remove, profileId = '', revision = 0, active = true, disabled = false }: {
    output: DeepReadonly<ProfileVirtualOutput>; change: (output: Omit<ProfileVirtualOutput, 'ports'>) => void | boolean;
    remove?: () => void; profileId?: string; revision?: number; active?: boolean; disabled?: boolean;
  } = $props();
  type ControlKind = 'buttons' | 'axes' | 'hats';
  const kinds: { key: ControlKind; label: string; limit: number }[] = [
    { key: 'buttons', label: 'Buttons', limit: 128 }, { key: 'axes', label: 'Axes', limit: 16 }, { key: 'hats', label: 'Hats', limit: 4 },
  ];
  let layoutError = $state('');
  const copyLayout = (): ProfileControllerLayout => JSON.parse(JSON.stringify(output.layout));
  function update(patch: { name?: string; required?: boolean; layout?: ProfileControllerLayout }) {
    return change({ id: output.id, name: output.name, required: output.required,
      layout: JSON.parse(JSON.stringify(output.layout)), ...patch });
  }
  function limit(kind: ControlKind, maximum: number) {
    return Math.min(maximum, 128 - kinds.filter(item => item.key !== kind).reduce((sum, item) => sum + output.layout[item.key].length, 0));
  }
  function commitLayout(layout: ProfileControllerLayout, restore: () => void) {
    try {
      graphVirtualPorts(layout);
      if (update({ layout }) === false) throw new Error('This layout change could not be applied.');
      layoutError = '';
    } catch (error) { layoutError = error instanceof Error ? error.message : String(error); }
    void tick().then(restore);
  }
  function resize(kind: ControlKind, input: HTMLInputElement) {
    const count = Number(input.value), maximum = limit(kind, kinds.find(item => item.key === kind)!.limit);
    if (!input.value.trim() || !Number.isInteger(count) || count < 0 || count > maximum) {
      layoutError = `Choose a whole number from 0 to ${maximum}.`; input.value = String(output.layout[kind].length); return;
    }
    const layout = copyLayout(), used = new Set([...layout.buttons, ...layout.axes.map(axis => axis.portId), ...layout.hats]);
    const fresh = (prefix: string) => { let index = 1; while (used.has(`${prefix}-${index}`)) index++; const id = `${prefix}-${index}`; used.add(id); return id; };
    if (kind === 'axes') layout.axes = Array.from({ length: count }, (_, index) => layout.axes[index] ?? { portId: fresh('axis'), range: 'bipolar', fallback: 0 });
    else layout[kind] = Array.from({ length: count }, (_, index) => layout[kind][index] ?? fresh(kind === 'buttons' ? 'button' : 'hat'));
    commitLayout(layout, () => { input.value = String(output.layout[kind].length); });
  }
  function axis(index: number, field: 'range' | 'fallback', input: HTMLInputElement | HTMLSelectElement) {
    const layout = copyLayout(), item = layout.axes[index];
    if (!item) return;
    if (field === 'range') { item.range = input.value === 'unipolar' ? 'unipolar' : 'bipolar'; item.fallback = Math.max(item.range === 'bipolar' ? -32768 : 0, item.fallback); }
    else {
      const value = Number(input.value), minimum = item.range === 'bipolar' ? -32768 : 0;
      if (!input.value.trim() || !Number.isInteger(value) || value < minimum || value > 32767) {
        layoutError = `Choose a whole number from ${minimum} to 32767.`; input.value = String(item.fallback); return;
      }
      item.fallback = value;
    }
    commitLayout(layout, () => { input.value = String(output.layout.axes[index]?.[field] ?? ''); });
  }
</script>
<section class="virtual-editor" aria-label="Virtual controller layout editor">
  <label>Label<input maxlength="80" value={output.name} onchange={event => update({ name: event.currentTarget.value })}/></label>
  <label class="check"><input type="checkbox" checked={output.required} onchange={event => update({ required: event.currentTarget.checked })}/> Required</label>
  <ProfileVirtualSlot {output} {profileId} {revision} {disabled} {active} changeLayout={layout=>update({layout})}/>
  <div class="counts">{#each kinds as kind}<label>{kind.label}<input aria-label={kind.label} type="number" min="0" max={limit(kind.key, kind.limit)} step="1" value={output.layout[kind.key].length} onchange={event => resize(kind.key, event.currentTarget)}/></label>{/each}</div>
  {#each output.layout.axes as item, index (item.portId)}<div class="axis-settings">
    <span>Axis {index + 1}</span>
    <label>Range<select aria-label={`Axis ${index + 1} range`} value={item.range} onchange={event => axis(index, 'range', event.currentTarget)}><option value="bipolar">−32768…32767</option><option value="unipolar">0…32767</option></select></label>
    <label>Neutral<input aria-label={`Axis ${index + 1} neutral`} type="number" min={item.range === 'bipolar' ? -32768 : 0} max="32767" step="1" value={item.fallback} onchange={event => axis(index, 'fallback', event.currentTarget)}/></label>
  </div>{/each}
  {#if layoutError}<p class="layout-error" role="alert">{layoutError}</p>{/if}
  <ProfileVirtualInputs {output} {profileId} {revision} {active}/>
  {#if remove}<button type="button" class="secondary-button remove-button" onclick={remove}><Icon name="trash" size={14}/>Remove</button>{/if}
</section>
<style>
  .virtual-editor { min-width: 0; }
  label { display: grid; gap: 7px; margin: 12px 0; color: var(--muted); font-size: var(--ui-text-size); }
  input:not([type="checkbox"]), select { width: 100%; min-width: 0; min-height: var(--ui-control-height); box-sizing: border-box; background: var(--input-bg); border: 1px solid var(--line); border-radius: 5px; padding: 8px; color: var(--text); font-size: var(--ui-text-size); }
  .check { display: flex; align-items: center; gap: 8px; }
  .counts { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; }
  .axis-settings { display: grid; grid-template-columns: auto minmax(0, 1fr) minmax(0, 1fr); gap: 8px; align-items: center; }
  .axis-settings span { color: var(--soft); font-size: var(--ui-text-size); }
  .axis-settings label { margin: 6px 0; }
  .layout-error { color: var(--danger, #e67979); font-size: var(--ui-text-size); }
  .remove-button { margin-top: 18px; border: 1px solid var(--danger, #e67979); color: var(--danger, #e67979); background: transparent; font-size: var(--ui-action-size); }
  .remove-button:hover:enabled { background: color-mix(in srgb, var(--danger, #e67979) 12%, transparent); }
</style>

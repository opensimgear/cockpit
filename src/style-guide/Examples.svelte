<script lang="ts">
  import type { Story } from './catalogue';
  import type { ProfileScalarSchema, ProfileValue } from '../lib/profiles';
  import Button from '../lib/Button.svelte';
  import Switch from '../lib/Switch.svelte';
  import SearchField from '../lib/SearchField.svelte';
  import Icon from '../lib/Icon.svelte';
  import GameInstallationSelect from '../lib/GameInstallationSelect.svelte';
  import ProfileValueEditor from '../lib/ProfileValueEditor.svelte';
  import Axis from '../lib/input-visuals/Axis.svelte';
  import DeviceIllustration from '../lib/DeviceIllustration.svelte';
  import CanvasViewControls from '../lib/CanvasViewControls.svelte';
  import ProfilePortCombobox from '../lib/ProfilePortCombobox.svelte';
  import SourcePresentation from '../lib/SourcePresentation.svelte';
  import { createToggleSource } from '../../packages/widget-compiler/src/seeds';
  import { notify } from '../lib/notifications';
  import Foundations from './Foundations.svelte';
  import DeviceStories from './DeviceStories.svelte';
  import WorkspaceStories from './WorkspaceStories.svelte';
  import Patterns from './Patterns.svelte';
  import RuntimeStory from './RuntimeStory.svelte';

  let { story, light, preview = false }: { story: Story['id']; light: boolean; preview?: boolean } = $props();

  let disabled = $state(false);
  let compact = $state(false);
  let withIcons = $state(true);
  let steering = $state(-32);
  let brake = $state(72);
  let zoom = $state(1);
  let port = $state('up');
  let brightness = $state(65);
  let name = $state('GT3 wheel');
  let installation = $state('steam');
  let search = $state('');
  const settings = $state([
    { title: 'Auto-connect', help: 'Reconnect when a known device returns.', enabled: true },
    { title: 'Close to tray', help: 'Keep Cockpit running when the window closes.', enabled: false },
    { title: 'Start on sign-in', help: 'Unavailable while desktop settings load.', enabled: true, disabled: true },
  ]);
  const fields = $state<{ label: string; schema: ProfileScalarSchema; value: ProfileValue }[]>([
    { label: 'Enabled', schema: { type: 'boolean' }, value: true },
    { label: 'Display color', schema: { type: 'rgb' }, value: 'a0d9ab' },
    { label: 'Direction', schema: { type: 'enum', values: ['Normal', 'Inverted'] }, value: 'Normal' },
    { label: 'Wheel label', schema: { type: 'text', encoding: 'utf8', maxBytes: 16 }, value: 'Wheel 1' },
    { label: 'Delay', schema: { type: 'integer', min: 0, max: 500, unit: 'ms' }, value: 120 },
    { label: 'Gain', schema: { type: 'number', min: 0, max: 2, unit: null }, value: null },
  ]);
</script>

{#if story === 'icons' || story === 'colors' || story === 'type'}
  <Foundations {story} {light} {preview} />
{:else if story === 'buttons'}
  <div class={preview ? 'button-sample' : 'examples'}>
    {#if !preview}
      <div class="example-row">
        <Switch label="Show icons" checked={withIcons} onclick={() => withIcons = !withIcons} /> Show icons
        <Switch label="Compact buttons" checked={compact} onclick={() => compact = !compact} /> Compact
        <Switch label="Disable buttons" checked={disabled} onclick={() => disabled = !disabled} /> Disabled
      </div>
    {/if}
    <div class={preview ? 'example-row' : 'example'}>
      {#if !preview}<span class="example-label">Action hierarchy</span>{/if}
      <div class="example-row">
        <Button {compact} variant="primary" icon={withIcons ? 'plus' : undefined} {disabled} onclick={() => notify('Demo profile added.')}>Add profile</Button>
        <Button {compact} icon={withIcons ? 'upload' : undefined} {disabled} onclick={() => notify('Demo profile imported.')}>Import</Button>
        {#if !preview}
          <Button {compact} variant="danger" icon={withIcons ? 'trash' : undefined} {disabled} onclick={() => notify('Demo profile removed.')}>Delete</Button>
          <Button variant="text" {disabled} onclick={() => notify('Changes discarded.')}>Discard</Button>
        {/if}
      </div>
    </div>
    {#if !preview}
      <div class="example">
        <span class="example-label">Icon actions</span>
        <div class="example-row">
          {#each [['pencil', 'Rename'], ['copy', 'Duplicate'], ['trash', 'Remove']] as [icon, label] (icon)}
            <Button variant="icon" {icon} iconSize={18} aria-label={label} title={label} {disabled} onclick={() => notify(label + ' selected.')} />
          {/each}
        </div>
      </div>
    {/if}
  </div>
{:else if story === 'switches'}
  <div class={preview ? 'compact-list' : 'panel preferences-panel'}>
    {#each settings as item (item.title)}
      <div class="preference-row">
        <div><strong>{item.title}</strong>{#if !preview}<p>{item.help}</p>{/if}</div>
        <Switch label={item.title} checked={item.enabled} disabled={item.disabled} onclick={() => item.enabled = !item.enabled} />
      </div>
    {/each}
  </div>
{:else if story === 'fields' || (preview && story === 'actions')}
  <div class={preview ? 'sample' : 'examples'}>
    <div class={preview ? '' : 'example'}>
      {#if story === 'fields'}
        <label><span class="field-label">Device name</span><input class="text-input" maxlength="24" bind:value={name} /></label>
      {/if}
      {#if !preview || story === 'actions'}
        <label><span class="setting-heading">Brightness <span>{brightness}%</span></span>
          <input type="range" min="0" max="100" bind:value={brightness} /></label>
      {/if}
      {#if story === 'actions'}<Button icon="check" onclick={() => notify('Demo brightness set to ' + brightness + '%.')}>Apply</Button>{/if}
    </div>
    {#if !preview}
      <div class="example">
        <label><span class="field-label">Recording file</span><input type="file" accept="application/json,.json" /></label>
      </div>
      <div class="example">
        <span class="example-label">Installation picker</span>
        <GameInstallationSelect installations={[
          { id: 'steam', installPath: 'C:/Steam/Assetto Corsa', source: 'steam', available: true, executableCandidates: [] },
          { id: 'local', installPath: 'D:/Games/Assetto Corsa', source: 'local', available: true, executableCandidates: [] },
        ]} value={installation} onselect={id => installation = id} />
      </div>
      <div class="example">
        <span class="example-label">Profile values</span>
        <div class="fields">
          {#each fields as field (field.label)}
            <ProfileValueEditor label={field.label} schema={field.schema} value={field.value} allowUnknown={field.label === 'Gain'}
              change={value => field.value = value} />
          {/each}
        </div>
      </div>
    {/if}
  </div>
{:else if story === 'inputs' || story === 'illustrations' || story === 'actions'}
  {#if !preview}<DeviceStories {story} />
  {:else if story === 'inputs'}
    <div class="sample">
      <Axis label="Steering" value={steering} min={-100} max={100} interactive change={value => steering = value} />
      <Axis label="Brake" value={brake} min={0} max={100} interactive change={value => brake = value} />
    </div>
  {:else}
    <div class="wheel"><DeviceIllustration kind="wheel" compact /></div>
  {/if}
{:else if story === 'ports' || story === 'canvas' || story === 'widgets'}
  {#if !preview}<WorkspaceStories {story} />
  {:else if story === 'ports'}
    <div class="sample">
      <ProfilePortCombobox label="Assign input" options={[{ value: 'up', label: 'Shift up' }, { value: 'down', label: 'Shift down' }]} bind:value={port} />
    </div>
  {:else if story === 'canvas'}
    <div><CanvasViewControls {zoom} readOnly onfit={() => zoom = 1} onlayout={() => {}} onzoom={factor => zoom = Math.min(3, Math.max(.25, zoom * factor))} /></div>
  {:else}
    <div class="widget"><SourcePresentation source={createToggleSource()} fit="contain" /></div>
  {/if}
{:else if story === 'runtime'}
  <RuntimeStory {preview} />
{:else if preview && story === 'filters'}
  <div class="sample">
    <SearchField label="Find devices" placeholder="Find devices" clearLabel="Clear device search" bind:value={search} />
    <div class="example-row">
      {#each ['Wheel', 'Pedals', 'Shifter'].filter(item => item.toLowerCase().includes(search.trim().toLowerCase())) as item (item)}
        <span class="quiet-tag"><Icon name={item === 'Shifter' ? 'joystick' : item.toLowerCase()} size={16} />{item}</span>
      {:else}<p class="example-note">No matching devices</p>{/each}
    </div>
  </div>
{:else}
  <Patterns {story} {preview} />
{/if}

<style>
  .button-sample .example-row { justify-content: center; }
  .compact-list { width: min(230px, 100%); }
  .compact-list .preference-row { padding: 8px 0; }
  .sample { display: grid; width: min(100%, 290px); gap: 9px; }
  .sample :global(.secondary-button) { justify-self: end; }
  .field-label { margin-bottom: 6px; }
  .setting-heading { margin-top: 16px; }
  .fields { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 250px), 1fr)); gap: 12px 24px; }
  .wheel { width: 100%; height: 140px; background: radial-gradient(var(--line) 1px, transparent 1px) center / 14px 14px; }
  .widget { width: min(200px, 95%); height: 110px; }
</style>

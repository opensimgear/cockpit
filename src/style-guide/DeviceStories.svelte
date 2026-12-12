<script lang="ts">
  import ActionControl from '../lib/ActionControl.svelte';
  import DebugControllerControls from '../lib/DebugControllerControls.svelte';
  import DeviceIllustration from '../lib/DeviceIllustration.svelte';
  import RuntimeEditor from '../lib/RuntimeEditor.svelte';
  import SystemControllerInputs from '../lib/SystemControllerInputs.svelte';
  import Axis from '../lib/input-visuals/Axis.svelte';
  import Frame from '../lib/input-visuals/Frame.svelte';
  import Hat from '../lib/input-visuals/Hat.svelte';
  import type { ActionValue, DeviceAction, DeviceActions } from '../lib/device-actions';
  import type { DebugControllerLayout } from '../lib/profile-debug-controller';
  import type { ControllerControl } from '../lib/controllers';
  import type { GatewayCommand } from '../lib/gateway';
  import { cloneConfig, type RuntimeConfig, type RuntimeSnapshot } from '../lib/runtime-config';

  let { story }: { story: string } = $props();

  const devices = ['wheel', 'pedals', 'shifter', 'handbrake', 'panel', 'gateway'] as const;
  let compact = $state(false);

  const layout: DebugControllerLayout = {
    axes: [
      { portId: 'steering', range: 'bipolar', fallback: 0 },
      { portId: 'brake', range: 'unipolar', fallback: 0 },
    ],
    hats: ['pov'],
    buttons: ['shiftUp', 'shiftDown', 'radio', 'pitLimiter'],
  };
  const values = $state<Record<string, number | boolean>>({ steering: -7200, brake: 18000, pov: 1 });
  const pressed = $derived(layout.buttons.filter(id => values[id]).length);
  const buttons = $derived(layout.buttons.map((id, index): ControllerControl => {
    const state = Number(!!values[id]);
    return {
      capability: {
        id, kind: 'button', usagePage: 9, usage: index + 1, reportId: 1, collection: 1,
        dataIndex: index, bits: 1, min: 0, max: 1, hasNull: false,
      },
      value: { native: state, normalized: state },
    };
  }));

  const lights: DeviceAction = {
    id: 'led.set', label: 'Shift lights', endpoint: 'led', semantics: 'setter', readable: true,
    parameters: [
      { id: 'enabled', label: 'Enabled', type: 'boolean' },
      { id: 'level', label: 'Brightness (%)', type: 'integer', minimum: 0, maximum: 100 },
      { id: 'color', label: 'Color', type: 'rgb' },
    ],
  };
  const display: DeviceAction = {
    id: 'display.flash', label: 'Flash message', endpoint: 'display', semantics: 'oneShot', readable: false,
    parameters: [
      { id: 'line', label: 'Position', type: 'enum', options: ['Top', 'Bottom'] },
      { id: 'text', label: 'Message', type: 'string', maxBytes: 16 },
    ],
  };
  let ready = $state(true);
  const snapshot = $state<DeviceActions>({
    boot: 1, status: 'ready', actions: [lights, display],
    states: [{ id: lights.id, values: [true, 75, 'A0D9AB'] }],
  });
  let lastMessage = $state('');

  async function invoke(action: DeviceAction, args: ActionValue[]) {
    if (action.id === lights.id) snapshot.states = [{ id: action.id, values: args }];
    else lastMessage = `${args[0]} row · ${args[1] || 'Blank'}`;
    return true;
  }

  const defaults: RuntimeConfig = {
    name: 'Wheel panel', expanderMask: 0, buttons: [[0, 0, 0], [1, 0, 0]], axes: [], hats: [], encoders: [], selectors: [],
  };
  let draft = $state(cloneConfig(defaults));
  const runtime = $state<RuntimeSnapshot>({
    generation: 1, savedGeneration: 1, owner: 0, claimExpiresMs: 0, dirty: false, pendingApply: false,
    valid: true, view: 'active', config: cloneConfig(defaults), layout: null, descriptorHex: '',
  });
  async function simulate(command: GatewayCommand, config?: RuntimeConfig) {
    if (command === 'config_discard') draft = cloneConfig(runtime.config);
    if (command === 'config_reset') draft = cloneConfig(defaults);
    if (config && (command === 'config_apply' || command === 'config_apply_save')) {
      runtime.config = cloneConfig(config);
      runtime.generation++;
    }
    if (command === 'config_save' || command === 'config_apply_save') runtime.savedGeneration = runtime.generation;
    return true;
  }
</script>

{#if story === 'illustrations'}
  <div class="examples">
    <label class="example-row"><input type="checkbox" bind:checked={compact} /> Compact thumbnails</label>
    <div class={['examples gallery', { compact }]}>
      {#each devices as kind (kind)}
        <div class="example">
          <span class="example-label">{kind}</span>
          <div class="art"><DeviceIllustration {kind} {compact} /></div>
        </div>
      {/each}
    </div>
  </div>
{:else if story === 'inputs'}
  <div class="examples columns">
    <div class="example">
      <span class="example-label">Interactive controller</span>
      <DebugControllerControls {layout} {values} active change={changes => {
        for (const { portId, value } of changes) values[portId] = value;
      }} />
    </div>
    <div class="examples">
      <div class="example">
        <span class="example-label">Live readout</span>
        <div class="readouts">
          <Axis label="Steering" value={Number(values.steering)} min={-32768} max={32767} />
          <Axis label="Brake" value={Number(values.brake)} min={0} max={32767} />
          <Hat label="View direction" value={Number(values.pov)} />
          <Frame label="Buttons" valueText={`${pressed} / ${layout.buttons.length} pressed`}>
            <SystemControllerInputs controls={buttons} online simple />
          </Frame>
        </div>
      </div>
      <div class="example">
        <span class="example-label">Waiting, unknown and neutral</span>
        <div class="readouts">
          <Axis label="Throttle" value={undefined} min={0} max={32767} />
          <Axis label="Clutch" value={null} min={0} max={32767} />
          <Hat label="Camera" value={null} />
        </div>
      </div>
    </div>
  </div>
{:else if story === 'actions'}
  <div class="examples">
    <label class="example-row"><input type="checkbox" bind:checked={ready} /> Simulate connected device</label>
    <div class="examples columns">
      <div class="example">
        <span class="example-label">Output with readback</span>
        <ActionControl action={lights} {snapshot} {ready} busy={false} {invoke} />
        <p class="example-note">Apply changes to update the simulated output. Brightness ranges from 0 to 100.</p>
      </div>
      <div class="example">
        <span class="example-label">One-shot action</span>
        <ActionControl action={display} {snapshot} {ready} busy={false} {invoke} />
        <p class="example-note" role="status">{lastMessage || 'Run the action to preview the message here.'}</p>
      </div>
    </div>
    <div class="example runtime">
      <span class="example-label">Runtime editor</span>
      <p class="example-note">Apply, save and discard affect this preview only. No hardware descriptor is generated.</p>
      <RuntimeEditor bind:config={draft} snapshot={runtime} editing={ready} busy={false} request={simulate} />
    </div>
  </div>
{/if}

<style>
  .gallery { grid-template-columns: repeat(auto-fit, minmax(min(100%, 240px), 1fr)); }
  .gallery.compact { grid-template-columns: repeat(auto-fit, minmax(min(100%, 150px), 1fr)); }
  .art { aspect-ratio: 400 / 230; }
  .compact .art { width: min(100%, 80px); margin: auto; }
  .columns { grid-template-columns: repeat(auto-fit, minmax(min(100%, 310px), 1fr)); align-items: start; }
  .readouts { display: grid; gap: 10px; }
  .runtime :global(.module-counts) { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 120px), 1fr)); gap: 12px; margin-top: 12px; }
  .runtime :global(.save-actions) { flex-wrap: wrap; }
</style>

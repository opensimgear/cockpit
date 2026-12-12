<script lang="ts">
  import { setContext } from 'svelte';
  import Button from '../lib/Button.svelte';
  import CanvasViewControls from '../lib/CanvasViewControls.svelte';
  import ProfilePortCombobox from '../lib/ProfilePortCombobox.svelte';
  import ProfilePortPager from '../lib/profile-inspector/ProfilePortPager.svelte';
  import ProfilePortTile from '../lib/profile-inspector/ProfilePortTile.svelte';
  import ControlConnectionBadge from '../lib/profile-inspector/ControlConnectionBadge.svelte';
  import { CONTROL_CONNECTION_CONTEXT, type ControlConnectionContext } from '../lib/profile-control-connections';
  import CompiledWidget from '../../packages/companion-ui/src/CompiledWidget.svelte';
  import SourcePresentation from '../lib/SourcePresentation.svelte';
  import GenericExpression from '../lib/GenericExpression.svelte';
  import { evaluateExpression, type Expression } from '../../packages/widget-runtime/src/behavior';
  import {
    createToggleSource, createLinearGaugeFixture, createRadialGaugeFixture, createThreeStateFixture,
  } from '../../packages/widget-compiler/src/seeds';

  let { story }: { story: string } = $props();

  const options = ['Shift up', 'Shift down', 'Pit limiter', 'Radio', 'Headlights', 'Wipers'].map((label, index) => ({
    label, value: `button-${index + 1}`, description: `Wheel · Button ${index + 1}`, sourceNumber: 1, sourceName: 'Wheel',
  }));
  const pageSize = 3;
  let page = $state(0);
  const offset = $derived(page * pageSize);
  const visible = $derived(options.slice(offset, offset + pageSize));
  let value = $state(options[0].value);
  const selected = $derived(options.find(option => option.value === value));
  const destination = { nodeId: 'virtual', nodeLabel: 'Virtual controller', portId: 'button-1', portLabel: 'Button 1' };

  function connect(next: string) {
    value = next;
    const index = options.findIndex(item => item.value === next);
    if (index >= 0) page = Math.floor(index / pageSize);
  }

  setContext<ControlConnectionContext>(CONTROL_CONNECTION_CONTEXT, {
    lookup(nodeId, portId) {
      if (!selected) return;
      if (nodeId === destination.nodeId && portId === destination.portId) {
        return { to: [], from: [{ nodeId: 'wheel', nodeLabel: 'Wheel', portId: selected.value, portLabel: selected.label }] };
      }
      if (nodeId === 'wheel' && portId === selected.value) return { to: [destination], from: [] };
    },
  });

  let width = $state(540);
  let selectedTransform = $state('Scale');
  let arranged = $state(false);
  let scale = $state<number>();
  const zoom = $derived(scale ?? Math.min(1, width / 540));
  const shift = $derived(arranged ? 0 : 44);

  const toggle = createToggleSource();
  let label = $state('PIT LIMITER');
  let playing = $state(false);
  let requested = $state(false);
  async function compileToggle(title: string, color: string) {
    const { compileWidget } = await import('../../packages/widget-compiler/src/compiler');
    return compileWidget(toggle, { parameters: { label: title, accent: color }, audio: false });
  }
  let accent = $state('#a0d9ab');
  let position = $state('middle');
  let rpm = $state(5200);
  let expression = $state<Expression>({ op: 'gte', left: { ref: 'rpm' }, right: { literal: 7000 } });
  const result = $derived.by(() => {
    try {
      return String(evaluateExpression(expression, {
        values: { rpm, position }, regions: { alarm: rpm >= 7000 ? 'redline' : 'normal' },
      }));
    } catch (error) {
      return error instanceof Error ? error.message : 'Invalid expression';
    }
  });
  // SourcePresentation renders initial values, so each preview gets its own fresh source.
  function preview(create: typeof createToggleSource, id: string, initial: string | number) {
    const source = create();
    const signal = source.behavior.signals.find(item => item.id === id);
    if (signal) signal.initial = initial;
    return source;
  }
</script>

{#snippet output()}
  <ProfilePortTile name={destination.portLabel} type="Boolean" title={destination.nodeLabel}>
    <ControlConnectionBadge nodeId={destination.nodeId} controlId={destination.portId} inline />
  </ProfilePortTile>
{/snippet}

{#if story === 'ports'}
  <div class="examples columns">
    <div class="example">
      <span class="example-label">Wheel inputs</span>
      <div class="ports">
        {#each visible as port (port.value)}
          <div class="port">
            <ProfilePortTile name={port.label} title={port.description} type="Boolean" action={() => connect(port.value)} />
            <ControlConnectionBadge nodeId="wheel" controlId={port.value} />
          </div>
        {/each}
        <ProfilePortPager label="wheel inputs" {page} pages={Math.ceil(options.length / pageSize)}
          {offset} count={visible.length} total={options.length} change={next => page = next} />
        <ProfilePortTile name="Clutch" type="Axis" title="Incompatible input" unavailable>
          {#snippet details()}<p class="example-note">Button 1 requires a Boolean input.</p>{/snippet}
        </ProfilePortTile>
      </div>
    </div>
    <div class="example">
      <span class="example-label">Virtual controller</span>
      <div class="ports">
        {@render output()}
        <ProfilePortCombobox label="Source for button 1" {options} {value} allowEmpty onselect={connect} />
        <p class="example-note" role="status">{selected ? `${selected.label} is connected to Button 1.` : 'No input assigned.'}</p>
      </div>
    </div>
  </div>
{:else if story === 'canvas'}
  <div class="example">
    <div class="example-row">
      <Button variant="text" onclick={() => { arranged = false; scale = undefined; }}>Reset layout</Button>
      <CanvasViewControls {zoom} onfit={() => scale = undefined}
        onlayout={() => { arranged = true; scale = undefined; }}
        onzoom={factor => scale = Math.min(2, Math.max(0.25, zoom * factor))} />
    </div>
    <div class="canvas" bind:clientWidth={width}>
      <div class="flow" style:zoom>
        {#if selected}
          <svg width="100" height="160" viewBox="0 0 100 160" aria-hidden="true">
            <path d={`M0 ${80 - shift} C60 ${80 - shift} 40 ${80 + shift} 100 ${80 + shift}`} fill="none" stroke="var(--accent)" stroke-width="2" />
          </svg>
        {/if}
        <div class="node" style:transform={`translateY(${-shift}px)`}>
          <strong>Wheel</strong>
          <ProfilePortCombobox compact label="Wheel input" {options} {value} onselect={connect} />
        </div>
        <div class="node" style:transform={`translateY(${shift}px)`}>
          <strong>{destination.nodeLabel}</strong>
          {@render output()}
        </div>
      </div>
    </div>
    <div class="example-row">
      <span class="example-label">Transformations</span>
      {#each ['Scale', 'Deadzone', 'Invert'] as transform (transform)}
        <Button variant="chip" aria-pressed={selectedTransform === transform} onclick={() => selectedTransform = transform}><strong>{transform}</strong></Button>
      {/each}
    </div>
    <p class="example-note">Select a wheel input, zoom in or use auto-layout to align the two blocks.</p>
  </div>
{:else if story === 'widgets'}
  <div class="examples columns">
    <div class="example">
      <span class="example-label">Toggle</span>
      {#if playing}
        <div class="screen">
          {#await compileToggle(label, accent)}
            <p role="status">Compiling widget…</p>
          {:then bundle}
            <div class="player">
              <CompiledWidget {bundle} name={label || 'Toggle'} muted onoutput={item => requested = !!item.value} />
            </div>
          {:catch error}
            <p role="alert">{error instanceof Error ? error.message : 'Widget compilation failed.'}</p>
          {/await}
        </div>
        <div class="example-row">
          <Button icon="pencil" onclick={() => playing = false}>Edit</Button>
          <output>Requested · {requested ? 'On' : 'Off'}</output>
        </div>
      {:else}
        <div class="screen"><SourcePresentation source={toggle} parameters={{ label, accent }} fit="contain" /></div>
        <div class="example-row">
          <input aria-label="Toggle title" class="text-input" maxlength="14" bind:value={label} />
          <input aria-label="Thumb color" type="color" bind:value={accent} />
          <Button icon="play" onclick={() => { requested = false; playing = true; }}>Try toggle</Button>
        </div>
      {/if}
    </div>
    <div class="example">
      <span class="example-label">Three positions</span>
      <div class="screen"><SourcePresentation source={preview(createThreeStateFixture, 'position', position)} fit="contain" /></div>
      <select aria-label="Position" class="text-input" bind:value={position}>
        <option value="low">Low</option><option value="middle">Middle</option><option value="high">High</option>
      </select>
    </div>
    <div class="example gauges">
      <span class="example-label">Radial and linear gauges</span>
      <div class="screen">
        <SourcePresentation source={preview(createRadialGaugeFixture, 'rpm', rpm)} fit="contain" />
        <SourcePresentation source={preview(createLinearGaugeFixture, 'rpm', rpm)} parameters={{ accent }} fit="contain" />
      </div>
      <label class="example-row"><input type="range" min="0" max="8000" step="100" bind:value={rpm} /> {rpm} RPM</label>
      <p class="example-note">Both gauges show the sample value. “RPM unknown” indicates that no live data is available.</p>
    </div>
    <div class="example expression">
      <span class="example-label">Expression editor</span>
      <p class="example-note">Adjust the RPM or position above to test the expression.</p>
      <div class="editor">
        <GenericExpression value={expression} references={['rpm', 'position']} regions={['alarm']} onchange={next => expression = next} />
      </div>
      <output>Result · {result}</output>
    </div>
  </div>
{/if}

<style>
  .columns { grid-template-columns: repeat(auto-fit, minmax(min(100%, max(300px, 45%)), 1fr)); }
  .ports { display: grid; gap: 10px; }
  .port { position: relative; }
  .canvas { display: grid; place-items: safe center; height: 360px; overflow: auto; margin: 18px 0; border: 1px solid var(--line); border-radius: 6px; background: radial-gradient(var(--line) 1px, transparent 1px) center / 16px 16px var(--bg); }
  .flow { display: flex; align-items: center; gap: 100px; width: 500px; height: 220px; position: relative; }
  .flow svg { position: absolute; left: 200px; top: 46px; }
  .node { display: grid; align-content: center; gap: 8px; width: 200px; padding: 14px; background: var(--surface); border: 1px solid var(--line); border-radius: 8px; }
  .node strong { color: var(--soft); }
  .screen { display: flex; gap: 12px; height: 185px; padding: 16px; background: #10161c; border-radius: 6px; margin-bottom: 16px; }
  .player { width: min(100%, 255px); aspect-ratio: 5 / 3; margin: auto; }
  .screen { color: #e8eef6; }
  .screen :global(svg) { min-width: 0; }
  .text-input { width: auto; min-width: 0; flex: 1; }
  .gauges, .expression { grid-column: 1 / -1; }
  .editor { background: #10161c; border-radius: 6px; margin: 12px 0; padding: 12px; }
  output { overflow-wrap: anywhere; }
  .gauges input { flex: 1; min-width: 0; accent-color: var(--accent); }
</style>

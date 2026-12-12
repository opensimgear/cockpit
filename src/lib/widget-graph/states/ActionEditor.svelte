<script lang="ts">
  import Button from '../../Button.svelte';
  import GenericExpression from '../../GenericExpression.svelte';
  import type {WidgetSource} from '../../../../packages/widget-compiler/src/types.ts';
  import type {BehaviorAction} from '../../../../packages/widget-runtime/src/behavior.ts';
  import {writableSignals,writableOutputs} from './authoring';
  let {source,actions,onchange}:{source:WidgetSource;actions:BehaviorAction[];onchange:(actions:BehaviorAction[])=>void}=$props();
  const references=$derived([...source.parameters.map(p=>p.id),...source.behavior.signals.map(s=>s.id),...(source.design?.nodes.map(n=>n.id)??[])]);
  const regions=$derived(source.behavior.regions.map(r=>r.id));
  function patch(index:number,action:BehaviorAction){onchange(actions.map((a,i)=>i===index?action:a));}
  function move(index:number,offset:number){const next=[...actions];[next[index],next[index+offset]]=[next[index+offset],next[index]];onchange(next);}
</script>
<p class="hint">Guards and action expressions read the same event snapshot. A set action does not change values read by another action during this event.</p>
{#each actions as action,i}
  <fieldset><legend>{i+1} · {action.type}</legend>
    <div class="tools"><Button variant="icon" icon="upload" iconSize={13} aria-label="Move earlier" title="Move earlier" disabled={i===0} onclick={()=>move(i,-1)} /><Button variant="icon" icon="download" iconSize={13} aria-label="Move later" title="Move later" disabled={i===actions.length-1} onclick={()=>move(i,1)} /><Button variant="icon" icon="trash" iconSize={13} aria-label="Remove action" title="Remove action" onclick={()=>onchange(actions.filter((_,j)=>i!==j))} /></div>
    {#if action.type==='set'}
      <label>Signal<select value={action.signal} onchange={e=>{const s=writableSignals(source).find(s=>s.id===e.currentTarget.value)!;patch(i,{...action,signal:s.id,value:{literal:s.initial}});}}>{#each writableSignals(source) as s}<option value={s.id}>{s.id}</option>{/each}</select></label>
      {#if !writableSignals(source).some(s=>s.id===action.signal)}<p class="error">This signal has a state owner or is external. Remove this explicit write.</p>{/if}
      <GenericExpression value={action.value} {references} {regions} label="Value" onchange={value=>patch(i,{...action,value})}/>
    {:else if action.type==='emit'}
      <label>Output<select value={action.port} onchange={e=>{const p=writableOutputs(source).find(p=>p.id===e.currentTarget.value)!;patch(i,{...action,port:p.id,value:{literal:p.neutral}});}}>{#each writableOutputs(source) as p}<option value={p.id}>{p.id}</option>{/each}</select></label>
      {#if !writableOutputs(source).some(p=>p.id===action.port)}<p class="error">This output has a state owner. Remove this explicit write.</p>{/if}
      <GenericExpression value={action.value} {references} {regions} label="Value" onchange={value=>patch(i,{...action,value})}/>
    {:else if action.type==='cue'}<label>Cue<input list="behavior-cues" value={action.cue} onchange={e=>patch(i,{...action,cue:e.currentTarget.value})}/></label>
    {:else}<label>Timer<select value={action.timer} onchange={e=>patch(i,{...action,timer:e.currentTarget.value})}>{#each source.behavior.timers??[] as t}<option value={t.id}>{t.id}</option>{/each}</select></label>{/if}
  </fieldset>
{/each}
<datalist id="behavior-cues">{#each source.sounds??[] as sound}<option value={sound.cue}></option>{/each}</datalist>
<style>
  fieldset{border:1px solid var(--line);border-radius:5px;margin:8px 0;padding:8px;min-width:0}legend{color:var(--soft);font-size:var(--ui-text-size)}.tools{display:flex;gap:4px;justify-content:flex-end}label{display:grid;gap:4px;color:var(--soft);font-size:var(--ui-text-size);margin:5px 0}input,select{width:100%}.hint{font-size:var(--ui-text-size);color:var(--muted);line-height:var(--ui-line-height)}.error{font-size:var(--ui-text-size);color:var(--danger)}
</style>

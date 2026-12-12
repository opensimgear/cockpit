<script lang="ts">
  import Button from './Button.svelte';
  import PageHeader from './PageHeader.svelte';
  import {onDestroy,onMount,untrack} from 'svelte';
  import ProfileLiveInspector from './ProfileLiveInspector.svelte';
  import ProfilePathActivity from './ProfilePathActivity.svelte';
  import ProfileDesktopPreview from './ProfileDesktopPreview.svelte';
  import ProfileRetiredRecovery from './ProfileRetiredRecovery.svelte';
  import ProfileRuntimeControls from './ProfileRuntimeControls.svelte';
  import GameTelemetryInspector from './GameTelemetryInspector.svelte';
  import DebugHidInspector from './DebugHidInspector.svelte';
  import {gatewayRequest} from './gateway';
  import {SharedObservations} from './streams/shared';
  import {companionObservations} from './companion-observations';
  import {graphInventorySignature} from './profile-graph';
  import type {ProfileDraft} from './profile-editor';
  import type {DeepReadonly,ProfileDocument,ProfileLocalAssignment,ProfileResult,ProfileSummary} from './profiles';
  import type {ResourceSummary} from './profile-inventory';
  import type {CompilationSummary,CompileDiagnostic,ProfileCompilerClient} from './profile-compilation';
  import type {ProfileRuntimeController,RuntimeControlState} from './profile-runtime-controller';
  import type {ProfileInspectionController} from './profile-inspection-controller';
  import type {ProfileActivityController} from './profile-activity-controller';

  let {editor=null,profiles,inventory,inventoryRevision,compiler,runtimeState,runtime,onRuntimeState,inspection,activity,selectedId='',profileName,active=true,loadProfile,close,locate}: {
    editor?:DeepReadonly<ProfileDraft>|null; profiles:readonly DeepReadonly<ProfileSummary>[]; inventory:readonly DeepReadonly<ResourceSummary>[];
    inventoryRevision:number; compiler:Pick<ProfileCompilerClient,'compile'|'inspect'>; runtimeState:DeepReadonly<RuntimeControlState>;
    runtime?:ProfileRuntimeController;onRuntimeState?:(state:DeepReadonly<RuntimeControlState>)=>void;
    inspection:ProfileInspectionController; activity:ProfileActivityController; selectedId?:string;profileName?:string;active?:boolean;
    loadProfile:(id:string)=>Promise<ProfileResult>;close?:()=>void;locate?:(id:string)=>void;
  }=$props();
  let source=$state(untrack(()=>editor?'draft':runtimeState.status?.owner?.profileId??profiles[0]?.id??''));
  let saved=$state.raw<{document:ProfileDocument;assignments:ProfileLocalAssignment[]}|null>(null),loading=$state(false),error=$state(''),epoch=0;
  let preview=$state.raw<DeepReadonly<CompilationSummary>|null>(null),signature=$state(''),environment=$state(''),busy=$state(false);
  let diagnostics=$state.raw<readonly DeepReadonly<CompileDiagnostic>[]>([]),offset=$state(0),offsets=$state([0]);
  let desktop=$state.raw<unknown>(null),desktopReadiness=$state.raw<{state:'stopped'|'active'|'paused'|'waiting'|'faulted'|'recovery-needed'}|null>(null);
  let desktopDetailsOpen=$state(false);
  let companions=$state.raw<unknown>(null),companionDetailsOpen=$state(false),companionLoading=false,companionQueued=false,companionEpoch=0;
  const debugId=$props.id();
  const sections=[{id:'telemetry',label:'Incoming telemetry'},{id:'hid',label:'HID interfaces'},{id:'profile',label:'Profile inspection'},{id:'runtime',label:'Runtime & recovery'}] as const;
  let section=$state<'telemetry'|'hid'|'profile'|'runtime'>('telemetry'),mounted=$state(false);
  const draft=$derived(source==='draft'?editor:saved);
  const graphSignature=$derived(JSON.stringify(draft?{document:draft.document,assignments:draft.assignments}:null));
  const inventorySignature=$derived(`${inventoryRevision}/${graphInventorySignature(inventory)}`);
  const savedCurrent=$derived(source==='draft'||profiles.find(profile=>profile.id===source)?.revision===saved?.document.revision);
  const current=$derived(!!preview&&signature===graphSignature&&environment===inventorySignature&&savedCurrent);
  const owner=$derived(runtimeState.stale?null:runtimeState.status?.owner??null);
  const requirements=$derived(preview?.requirements?[preview.requirements.desktopInput?'keyboard and mouse':'',preview.requirements.virtualDevices?'virtual controllers':'',preview.requirements.visibility?'device visibility':''].filter(Boolean):[]);
  onMount(()=>{mounted=true;return()=>{mounted=false;};});
  onDestroy(()=>{epoch++;});
  $effect(()=>{if(!source&&profiles.length)source=runtimeState.status?.owner?.profileId??profiles[0].id;});
  $effect(()=>{if(mounted&&active&&section==='profile'&&source&&source!=='draft'&&!saved&&!loading&&!error)untrack(()=>void read());});
  $effect(()=>{
    if(!mounted||!active||section!=='runtime'||!desktopDetailsOpen){desktopReadiness=null;return;}
    let observations:SharedObservations|undefined;
    const stop=()=>{observations?.close();observations=undefined;desktopReadiness=null;};
    const syncVisibility=()=>{
      if(document.hidden){stop();return;}
      if(observations)return;
      const current=new SharedObservations();observations=current;
      current.subscribe('profiles.desktop',state=>{
        if(observations!==current)return;
        untrack(()=>{
          if(state.status!=='ready'||state.frame?.source!=='profiles'){desktopReadiness=null;return;}
          const payload=state.frame.payload as {state?:unknown}|null;
          const values=['stopped','active','paused','waiting','faulted','recovery-needed'];
          desktopReadiness=typeof payload?.state==='string'&&values.includes(payload.state)
            ?{state:payload.state as 'stopped'|'active'|'paused'|'waiting'|'faulted'|'recovery-needed'}:null;
        });
      });
    };
    syncVisibility();document.addEventListener('visibilitychange',syncVisibility);
    return()=>{document.removeEventListener('visibilitychange',syncVisibility);stop();};
  });
  $effect(()=>{
    if(!mounted||!active||section!=='runtime'||!companionDetailsOpen)return;
    let stops: (() => void)[] = [];
    const stop = () => {
      companionEpoch++;
      companionQueued = false;
      companions = null;
      stops.forEach(dispose => dispose());
      stops = [];
    };
    const syncVisibility = () => {
      if (document.hidden) { stop(); return; }
      if (stops.length) return;
      const observations = companionObservations();
      const topics = ['companion.presence', 'companion.listener', 'companion.firmware', 'companion.firmware-releases'];
      const ready = new Set<string>();
      stops = topics.map(topic =>
        observations.subscribe(topic,state=>{
          if (state.status === 'ready') {
            ready.add(topic);
            if (ready.size === topics.length) untrack(() => { void readCompanions(); });
          } else if (ready.delete(topic)) {
            companionEpoch++;
            companionQueued = false;
            companions = null;
          }
        }));
    };
    syncVisibility();
    document.addEventListener('visibilitychange',syncVisibility);
    return()=>{
      stop();
      document.removeEventListener('visibilitychange',syncVisibility);
    };
  });
  function sectionKey(event:KeyboardEvent){const index=sections.findIndex(item=>item.id===section);let next=index;if(event.key==='ArrowRight')next=(index+1)%sections.length;else if(event.key==='ArrowLeft')next=(index+sections.length-1)%sections.length;else if(event.key==='Home')next=0;else if(event.key==='End')next=sections.length-1;else return;event.preventDefault();section=sections[next].id;document.getElementById(`${debugId}-${section}-tab`)?.focus();}
  async function read(){const captured=++epoch;preview=null;error='';saved=null;if(source==='draft')return;loading=true;try{const result=await loadProfile(source);if(captured!==epoch)return;if(!result.document||!result.assignments)throw Error('The saved profile and its assignments are unavailable.');saved={document:result.document,assignments:result.assignments};}catch(reason){if(captured===epoch)error=reason instanceof Error?reason.message:String(reason);}finally{if(captured===epoch)loading=false;}}
  async function readDesktop(){try{desktop=(await gatewayRequest({command:'profile_desktop_status'})).desktop;}catch(reason){desktop={error:reason instanceof Error?reason.message:String(reason)};}}
  async function readCompanions(){
    if(!mounted||!active||section!=='runtime'||!companionDetailsOpen||document.hidden)return;
    if(companionLoading){companionQueued=true;return;}
    companionLoading=true;
    companionQueued=false;
    const captured = companionEpoch;
    try {
      const status = (await gatewayRequest({command:'companion_status'})).companions;
      if (captured === companionEpoch) companions = status;
    } catch (reason) {
      if (captured === companionEpoch) companions = {error:reason instanceof Error?reason.message:String(reason)};
    }
    finally{
      companionLoading=false;
      if(companionQueued)void readCompanions();
    }
  }
  async function compile(){if(!draft||busy||loading)return;if(source!=='draft'){await read();if(!draft||error)return;}const captured=++epoch,graph=JSON.parse(JSON.stringify(draft)),key=graphSignature,env=inventorySignature;busy=true;error='';try{const result=await compiler.compile(graph.document,graph.assignments);if(captured!==epoch)return;preview=result;signature=key;environment=env;diagnostics=result.diagnostics;offset=0;offsets=[0];}catch(reason){if(captured===epoch)error=reason instanceof Error?reason.message:String(reason);}finally{if(captured===epoch)busy=false;}}
  async function page(direction:'next'|'previous'){if(!preview||busy)return;const next=direction==='next'?offset+diagnostics.length:offsets[offsets.length-2];if(next===undefined)return;const captured=++epoch;busy=true;try{const result=await compiler.inspect(preview,'diagnostics',next,32);if(captured!==epoch)return;diagnostics=result.items;offset=result.offset;offsets=direction==='next'?[...offsets,offset]:offsets.slice(0,-1);}catch(reason){if(captured===epoch)error=reason instanceof Error?reason.message:String(reason);}finally{if(captured===epoch)busy=false;}}
</script>

<section class="profile-debug" aria-label="Profile debug">
  <PageHeader title="Debug" eyebrow="DIAGNOSTICS" subtitle="Watch incoming game telemetry, inspect profiles, and investigate output recovery." onback={close} backLabel={`Back to ${editor?'profile':'Profiles'}`}/>
  <div class="debug-sections inspector-tabs" role="tablist" aria-label="Debug sections">{#each sections as item (item.id)}<Button variant="tab" id={`${debugId}-${item.id}-tab`} role="tab" aria-selected={section===item.id} aria-controls={`${debugId}-${item.id}-panel`} tabindex={section===item.id?0:-1} onclick={()=>section=item.id} onkeydown={sectionKey}>{item.label}</Button>{/each}</div>
  <div id={`${debugId}-telemetry-panel`} role="tabpanel" aria-labelledby={`${debugId}-telemetry-tab`} hidden={section!=='telemetry'}><GameTelemetryInspector active={active&&section==='telemetry'}/></div>
  <div id={`${debugId}-hid-panel`} role="tabpanel" aria-labelledby={`${debugId}-hid-tab`} hidden={section!=='hid'}><DebugHidInspector active={active&&section==='hid'}/></div>
  <div id={`${debugId}-profile-panel`} role="tabpanel" aria-labelledby={`${debugId}-profile-tab`} hidden={section!=='profile'}>
  <section class="panel preflight" aria-label="Native graph preflight">
    <div class="debug-toolbar"><label>Profile to inspect<select class="text-input" aria-label="Debug profile" bind:value={source} onchange={read} disabled={busy||loading}>{#if editor}<option value="draft">Current editor draft · {editor.document.name}</option>{/if}{#each profiles as profile (profile.id)}<option value={profile.id}>{profile.name}</option>{/each}</select></label><Button disabled={!draft||busy||loading} onclick={compile}>{busy?'Inspecting…':preview?'Refresh preflight':'Inspect draft preflight'}</Button></div>
    <p>Preflight checks this profile and its local assignments without saving or starting it.</p>
    {#if loading}<p role="status">Loading saved profile…</p>{/if}
    {#if error}<p class="debug-error" role="alert">{error}</p>{/if}
    {#if preview}<p role="status">Readiness: <strong>{preview.readiness}</strong>{#if !current} · Profile or inventory changed; refresh preflight.{/if}</p>
      {#if preview.budgets}<p>{preview.budgets.usedSources}/16 source resources · {preview.budgets.virtualTargets}/8 virtual controllers · {preview.budgets.bindings}/512 routes · {preview.budgets.timerCapacity} timers</p>{/if}
      <ul class="diagnostics">{#each diagnostics as diagnostic,index (`${offset}/${index}`)}<li><strong>{diagnostic.code}</strong> · {diagnostic.message}{#if current&&locate&&draft?.document.id===editor?.document.id&&(diagnostic.location.nodeId||diagnostic.location.resourceId)} <Button variant="text" onclick={()=>locate?.(diagnostic.location.nodeId??diagnostic.location.resourceId!)}>Show block in editor</Button>{/if}</li>{:else}<li>No diagnostics in this captured page.</li>{/each}</ul>
      {#if preview.sectionTotals.diagnostics>diagnostics.length}<div class="debug-toolbar"><Button variant="text" disabled={busy||offset===0} onclick={()=>page('previous')}>Previous diagnostics</Button><span>{offset+1}–{offset+diagnostics.length} / {preview.sectionTotals.diagnostics}</span><Button variant="text" disabled={busy||offset+diagnostics.length>=preview.sectionTotals.diagnostics} onclick={()=>page('next')}>Next diagnostics</Button></div>{/if}
      <p aria-label="Captured output requirements">Output requirements: {requirements.join(' · ')||'none'}</p>
    {/if}
  </section>
  {#if preview&&draft?.document.desktopOutputs?.length}<ProfileDesktopPreview {preview} {compiler} {current}/>{/if}
  <ProfileLiveInspector controller={inspection} {owner} active={active&&section==='profile'} {selectedId} editorProfileId={editor?.document.id} editorRevision={editor?.document.revision} editorDirty={!!editor&&(JSON.stringify(editor.document)!==JSON.stringify(editor.baseDocument)||JSON.stringify(editor.assignments)!==JSON.stringify(editor.baseAssignments))} {profileName}/>
  <ProfilePathActivity controller={activity} {owner} active={active&&section==='profile'} {selectedId} editorProfileId={editor?.document.id}/>
  </div>
  <div id={`${debugId}-runtime-panel`} role="tabpanel" aria-labelledby={`${debugId}-runtime-tab`} hidden={section!=='runtime'}>
  {#if runtime}<ProfileRuntimeControls controller={runtime} {profiles} active={active&&section==='runtime'} onState={onRuntimeState}/>{/if}
  <details class="panel native-details" ontoggle={event=>desktopDetailsOpen=event.currentTarget.open}><summary>Native runtime and desktop output details</summary><p>Desktop readiness: <strong>{desktopReadiness?.state??'Unavailable'}</strong></p><Button variant="text" onclick={readDesktop}>Refresh desktop details</Button><pre>{JSON.stringify({profile:runtimeState.status,desktop},null,2)}</pre></details>
  <details class="panel native-details" ontoggle={event=>companionDetailsOpen=event.currentTarget.open}><summary>Companion loading and image cache details</summary><Button variant="text" onclick={readCompanions}>Refresh companion details</Button><pre>{JSON.stringify(companions,null,2)}</pre></details>
  <ProfileRetiredRecovery active={active&&section==='runtime'}/>
  </div>
</section>

<style>
  .preflight p{font-size:var(--ui-text-size);color:var(--muted);line-height:var(--ui-line-height)}.debug-sections{margin-bottom:var(--ui-section-gap);overflow:auto}[role=tabpanel][hidden]{display:none}.preflight,.native-details{padding:var(--ui-panel-padding);margin-bottom:var(--ui-section-gap)}.debug-toolbar{display:flex;align-items:end;gap:14px;flex-wrap:wrap}.debug-toolbar label{display:grid;gap:8px;font-size:var(--ui-text-size);color:var(--muted)}select{min-width:220px;max-width:100%}.debug-error{color:var(--danger)!important}.diagnostics{font-size:var(--ui-text-size);line-height:var(--ui-line-height);padding-left:20px}.diagnostics li{margin:10px 0}.native-details summary{font-size:var(--ui-text-size);cursor:pointer}.native-details :global(button){margin-top:16px}pre{max-height:420px;overflow:auto;font-size:var(--ui-text-size);line-height:var(--ui-line-height);white-space:pre-wrap;overflow-wrap:anywhere}
</style>

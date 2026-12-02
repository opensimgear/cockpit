<script lang="ts">
  import {observeProfileLibrary,observeProfileRuntime} from './profile-read-models/shared';
  import {onDestroy,onMount,untrack} from 'svelte';
  import {gatewayRequest} from './gateway';
  import {guardUiSettings} from './ui-settings-guard';
  import {notify} from './notifications';
  import {GameProfileContextClient,type GameProfileCandidates} from './game-profile-context';
  import type {ProfileSummary} from './profiles';
  import {ProfileAutomaticClient,type ProfileGameRule} from './profile-automatic';
  import {ProfileAutomaticController,type ProfileAutomaticState} from './profile-automatic-controller';
  import type {DeepReadonly} from './profiles';
  import type {Game} from './games';
  import Icon from './Icon.svelte';
  let{game,active=true,busy=false,client:suppliedClient}:{game:Game;active?:boolean;busy?:boolean;client?:GameProfileContextClient}=$props();
  const settingsRequest=guardUiSettings(gatewayRequest);
  const automaticController=new ProfileAutomaticController(new ProfileAutomaticClient(async request=>{const result=await settingsRequest(request);if(!result.profiles)throw new Error('Native automatic profile selection is unavailable.');return result.profiles;}));
  let automatic=$state.raw<DeepReadonly<ProfileAutomaticState>>(automaticController.state);
  let ruleProfileId=$state(''),rulePriority=$state('0'),ruleEnabled=$state(false),ruleError=$state(''),rulePending=$state(false);
  let observedRuleKey='',ruleGuardKey='';
  const stopAutomatic=automaticController.subscribe(state=>{automatic=state;rulePending=!!state.pending;if(state.error)ruleError=state.error;});
  const client=untrack(()=>suppliedClient)??new GameProfileContextClient(async request=>{const result=(await settingsRequest(request)).profiles;if(!result)throw new Error('Matching profiles are unavailable.');return result;});
  let candidates=$state.raw<DeepReadonly<GameProfileCandidates>|null>(null),allProfiles=$state.raw<DeepReadonly<ProfileSummary[]>>([]),profileId=$state(''),loading=$state(false),pending=$state(false),error=$state(''),mounted=$state(false),stale=$state(true);
  let shown=$state(true),awaitingCandidates=$state(false);
  let libraryEpoch=0,refreshQueued=false,libraryReady=false,runtimeReady=false;
  let libraryWritable=$state(false),runtimeWritable=$state(false);
  let epoch=0,disposed=false,contextId=untrack(()=>game.id);
  const scopeId=$derived(game.id);
  const savedId=$derived(candidates?.preferredProfileId??'');
  const ruleOptions=$derived(allProfiles.filter(profile=>!profile.gameIds?.length||profile.gameIds.includes(game.id)));
  const dirty=$derived(!!candidates&&profileId!==savedId);
  const ready=$derived(active&&shown&&!busy&&!pending&&!stale&&!awaitingCandidates&&libraryWritable&&runtimeWritable&&!!candidates);
  function syncGame(){if(scopeId===contextId)return;contextId=scopeId;epoch++;candidates=null;profileId='';loading=false;pending=false;error='';}
  $effect(syncGame);
  function accept(value:DeepReadonly<GameProfileCandidates>,preserveDraft=false){const edited=dirty;candidates=value;if(!preserveDraft||!edited)profileId=value.preferredProfileId??'';if(!ruleProfileId&&value.profiles.length)ruleProfileId=value.profiles[0].id;}
  async function refresh(){
    if(disposed||!active||!shown||stale)return;
    if(loading||pending){refreshQueued=true;return;}
    refreshQueued=false;const requestEpoch=++epoch,sourceEpoch=libraryEpoch,gameId=game.id;loading=true;
    try{const value=await client.candidates(gameId);if(disposed||epoch!==requestEpoch||game.id!==gameId||!active||!shown||stale||sourceEpoch!==libraryEpoch)return;accept(value,true);awaitingCandidates=false;error='';}
    catch(cause){if(!disposed&&epoch===requestEpoch&&game.id===gameId&&shown&&!stale&&sourceEpoch===libraryEpoch)error=cause instanceof Error?cause.message:String(cause);}
    finally{if(!disposed&&epoch===requestEpoch){loading=false;if(refreshQueued)void refresh();}}
  }
  async function chooseProfile(value:string){
    if(disposed||!ready||value===savedId||value&&!candidates!.profiles.some(profile=>profile.id===value))return;
    const requestEpoch=++epoch,gameId=game.id;profileId=value;loading=false;pending=true;error='';
    try{const result=value?await client.savePreference(gameId,value):await client.removePreference(gameId);if(disposed||epoch!==requestEpoch||game.id!==gameId)return;accept(result);notify(value?'Auto selection saved':'Auto selection cleared');}
    catch(cause){if(!disposed&&epoch===requestEpoch&&game.id===gameId){profileId=savedId;error=cause instanceof Error?cause.message:String(cause);}}
    finally{if(!disposed&&epoch===requestEpoch){pending=false;if(refreshQueued)void refresh();}}
  }
  function mountProfiles(){
    const syncVisibility=()=>{shown=!document.hidden;};
    syncVisibility();
    document.addEventListener('visibilitychange',syncVisibility);
    mounted=true;
    return()=>{mounted=false;epoch++;document.removeEventListener('visibilitychange',syncVisibility);};
  }
  onMount(mountProfiles);onDestroy(()=>{disposed=true;epoch++;stopAutomatic();automaticController.dispose();settingsRequest.retireGameRule();});
  function currentRule(status:DeepReadonly<ProfileAutomaticState>['status'],gameId:string):ProfileGameRule|null{return status?.rules.find(rule=>rule.identity.gameId===gameId)??null;}
  function observeRule(value:Parameters<typeof automaticController.observe>[0]){
    automaticController.observe(value);
    if(value.status!=='ready'||!value.value){settingsRequest.retireGameRule();observedRuleKey='';ruleGuardKey='';return;}
    if(automaticController.state.pending)return;
    const gameId=game.id,rule=currentRule(value.value.automatic,gameId),owner=value.value.profileSession.owner;
    const signature=JSON.stringify([gameId,rule,owner,value.value.readOnly,value.value.automatic.readOnly]);
    if(signature===observedRuleKey)return;
    observedRuleKey=signature;ruleGuardKey=signature;
    if(rule){ruleProfileId=rule.profileId;rulePriority=String(rule.priority);ruleEnabled=rule.enabled;}
    else{ruleProfileId=candidates?.profiles[0]?.id??'';rulePriority='0';ruleEnabled=false;}
    void settingsRequest.observeGameRule(gameId,rule,owner).catch(cause=>{if(ruleGuardKey===signature)ruleError=cause instanceof Error?cause.message:String(cause);});
  }
  async function saveGameRule(){
    const status=automatic.status,gameId=game.id,priority=Number(rulePriority);
    if(disposed||!ready||!status||automatic.stale||status.readOnly||automaticController.state.pending||!ruleOptions.some(profile=>profile.id===ruleProfileId)||rulePriority.trim()===''||!Number.isInteger(priority)||priority< -32768||priority>32767)return;
    ruleError='';rulePending=true;
    try{
      const saved=await automaticController.saveRule(gameId,ruleProfileId,priority,ruleEnabled);
      if(!saved)throw new Error(automaticController.state.error||'The game rule was not saved.');
      const rule=currentRule(automaticController.state.status,gameId);
      if(rule){ruleProfileId=rule.profileId;rulePriority=String(rule.priority);ruleEnabled=rule.enabled;}
      ruleError='';notify('Automatic game rule saved');
    }catch(cause){ruleError=cause instanceof Error?cause.message:String(cause);}
    finally{rulePending=false;}
  }
  async function removeGameRule(){
    const gameId=game.id;if(disposed||!ready||!currentRule(automatic.status,gameId)||automatic.stale||automatic.status?.readOnly||automaticController.state.pending)return;
    ruleError='';rulePending=true;
    try{if(!await automaticController.removeRule(gameId))throw new Error(automaticController.state.error||'The game rule was not removed.');ruleProfileId=candidates?.profiles[0]?.id??'';rulePriority='0';ruleEnabled=false;ruleError='';observedRuleKey='';notify('Automatic game rule removed');}
    catch(cause){ruleError=cause instanceof Error?cause.message:String(cause);}
    finally{rulePending=false;}
  }
  function watchProfiles(){
    syncGame();if(!mounted||!active||!shown)return;
    return untrack(()=>{
    const gameId=game.id;
    libraryReady=false;runtimeReady=false;stale=true;awaitingCandidates=true;let selectedPreference='',matchingProfiles='';
    const changed=(message?:string)=>{
      libraryEpoch++;stale=!libraryReady||!runtimeReady;
      if(stale){error=message??'Waiting for current saved profiles.';return;}
      untrack(()=>void refresh());
    };
    const stopLibrary=observeProfileLibrary(state=>{
      const streamReady=state.status==='ready';
      allProfiles=state.value?.profiles??[];
      const matches=streamReady?JSON.stringify(state.value?.profiles.filter(profile=>profile.gameIds?.includes(gameId))??[]):'';
      const different=streamReady!==libraryReady||matches!==matchingProfiles;
      libraryReady=streamReady;libraryWritable=state.value?.readOnly===false;matchingProfiles=matches;
      if(different)changed(state.error);
    });
    const stopRuntime=observeProfileRuntime(state=>{
      const streamReady=state.status==='ready',preference=state.value?.preferredProfiles[gameId]??'';
      observeRule(state);
      const different=streamReady!==runtimeReady||preference!==selectedPreference;
      runtimeReady=streamReady;runtimeWritable=state.value?.readOnly===false;selectedPreference=preference;
      if(different)changed(state.error);
    });
    return()=>{
      libraryEpoch++;refreshQueued=false;stale=true;
      if(loading){epoch++;loading=false;}
      stopLibrary();stopRuntime();
    };
    });
  }
  $effect(watchProfiles);
</script>
<section class="game-profile-rule panel" aria-label="Matching profiles">
  <div class="rule-heading">
    <h2><Icon name="network" size={18}/>Matching profiles</h2>
    {#if candidates&&(candidates.profiles.length>1||savedId)}<div class="preference-choice"><label><span class="rule-label"><Icon name="zap" size={14}/>Auto select{#if pending}<span class="choice-saving" role="status"><Icon name="refresh" size={14}/>Saving…</span>{/if}</span><select aria-label="Auto select" value={profileId} onchange={event=>chooseProfile(event.currentTarget.value)} disabled={!ready}><option value="">Ask me each time</option>{#each candidates.profiles as profile (profile.id)}<option value={profile.id}>{profile.name}</option>{/each}</select></label></div>{/if}
  </div>
  {#if candidates}
    {#if candidates.profiles.length}<ul class="matching-profiles" aria-label={`Profiles for ${game.name}`}>
      {#each candidates.profiles as profile (profile.id)}<li class="profile-tile" class:remembered={profile.id===savedId}><span class="profile-mark"><Icon name="network" size={18}/></span><div class="profile-copy"><span class="profile-name" title={profile.name}>{profile.name}</span>{#if profile.id===savedId}<span class="choice-badge"><Icon name="check" size={14}/>Auto select</span>{:else if candidates.profiles.length===1}<span class="choice-badge"><Icon name="zap" size={14}/>Automatic</span>{/if}</div></li>{/each}
    </ul>{:else}<p class="rule-help">No matching profiles. Launch uses Default for hardware only. Set a profile’s game context in the profile editor to add it here.</p>{/if}
  {:else}<p class="rule-help rule-status" role="status"><Icon name={loading?'refresh':'info'} size={14}/><span>{loading?'Loading matching profiles…':'Matching profiles will appear here.'}</span></p>{/if}
  {#if error}<p class="rule-warning" role="alert"><Icon name="alert" size={14}/><span>{error}</span><button class="text-button" disabled={loading||pending} onclick={refresh}><Icon name="refresh" size={14}/>Retry</button></p>{/if}
  <div class="automatic-rule" aria-label="Automatic activation rule">
    <h3><Icon name="zap" size={16}/>Automatic activation rule</h3>
    {#if !currentRule(automatic.status,game.id)}<p class="rule-help">Without a saved rule, Automatic uses matching profile associations at priority 0.</p>{/if}
    <label class="rule-enabled"><input type="checkbox" aria-label="Enable automatic activation" bind:checked={ruleEnabled} disabled={!ready||automatic.stale||automatic.status?.readOnly||!ruleOptions.length||rulePending}/><span>Enable automatic activation</span></label>
    <div class="rule-fields">
      <label><span>Profile</span><select aria-label="Automatic rule profile" bind:value={ruleProfileId} disabled={!ready||automatic.stale||automatic.status?.readOnly||!ruleOptions.length||rulePending}><option value="">Choose a matching profile</option>{#each ruleOptions as profile (profile.id)}<option value={profile.id}>{profile.name}</option>{/each}</select></label>
      <label><span>Priority</span><input aria-label="Automatic rule priority" type="number" min="-32768" max="32767" step="1" value={rulePriority} oninput={event=>rulePriority=event.currentTarget.value} disabled={!ready||automatic.stale||automatic.status?.readOnly||rulePending}/></label>
    </div>
    <div class="rule-actions"><button class="primary-button" disabled={!ready||automatic.stale||automatic.status?.readOnly||rulePending||!ruleOptions.some(profile=>profile.id===ruleProfileId)||rulePriority.trim()===''||!Number.isInteger(Number(rulePriority))||Number(rulePriority)< -32768||Number(rulePriority)>32767} onclick={saveGameRule}><Icon name={rulePending?'refresh':'check'} size={14}/>{rulePending?'Saving…':'Save'}</button>{#if currentRule(automatic.status,game.id)}<button class="text-button" disabled={!ready||automatic.stale||automatic.status?.readOnly||rulePending} onclick={removeGameRule}><Icon name="trash" size={14}/>Remove</button>{/if}</div>
    {#if automatic.stale}<p class="rule-help" role="status">Waiting for current automatic-profile status.</p>{/if}
    {#if ruleError}<p class="rule-warning" role="alert"><Icon name="alert" size={14}/><span>{ruleError}</span></p>{/if}
  </div>
</section>
<style>
  .game-profile-rule{padding:20px;margin-bottom:20px;min-width:0;font-size:var(--game-detail-text-size,12px);line-height:var(--game-detail-line-height,1.6)}
  .rule-heading{display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:16px}
  .game-profile-rule h2{display:flex;align-items:center;gap:10px;font-size:var(--game-detail-heading-size,14px);font-weight:600;line-height:var(--game-detail-line-height,1.6)}
  .automatic-rule{margin-top:20px;padding-top:16px;border-top:1px solid var(--line)}
  .automatic-rule h3{display:flex;align-items:center;gap:8px;margin:0;font-size:var(--game-detail-text-size,12px);font-weight:600}
  .rule-enabled{display:flex;align-items:center;gap:8px;margin-top:12px}
  .rule-fields{display:grid;grid-template-columns:minmax(0,1fr) minmax(100px,160px);gap:12px;margin-top:12px}
  .rule-fields label{display:grid;gap:5px;color:var(--muted)}
  .rule-fields select,.rule-fields input{width:100%;min-width:0;font-size:var(--game-detail-text-size,12px);line-height:var(--game-detail-line-height,1.6)}
  .rule-actions{display:flex;align-items:center;gap:8px;margin-top:12px}
  .game-profile-rule>p,.rule-help{font-size:var(--game-detail-text-size,12px);color:var(--muted);line-height:var(--game-detail-line-height,1.6);margin:12px 0;overflow-wrap:anywhere}
  .matching-profiles{list-style:none;padding:0;margin:16px 0 0;display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,180px),1fr));gap:10px}
  .profile-tile{display:flex;align-items:center;gap:10px;min-height:66px;padding:10px 12px;border:1px solid var(--line);border-radius:6px;background:var(--bg);font-size:var(--game-detail-text-size,12px);min-width:0}
  .profile-tile.remembered{border-color:var(--accent);background:var(--accent-bg)}
  .profile-mark{display:grid;place-items:center;flex-shrink:0;width:30px;height:30px;border-radius:5px;background:var(--surface-raised);color:var(--muted)}
  .remembered .profile-mark{color:var(--accent)}
  .profile-copy{display:flex;flex-direction:column;gap:3px;min-width:0}
  .profile-name{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .choice-badge{display:inline-flex;align-items:center;gap:6px;font-size:var(--game-detail-text-size,12px);color:var(--accent);white-space:nowrap}
  .preference-choice{display:grid;width:400px;max-width:100%;margin-left:auto}
  .preference-choice label{display:grid;grid-template-columns:auto minmax(0,1fr);align-items:center;gap:10px;min-width:0;font-size:var(--game-detail-text-size,12px);color:var(--muted)}
  .preference-choice select{width:100%;min-width:0;font-size:var(--game-detail-text-size,12px);line-height:var(--game-detail-line-height,1.6)}
  .rule-label,.rule-status{display:flex;align-items:center;gap:7px}
  .rule-label{white-space:nowrap}
  .rule-status{align-items:flex-start}
  .choice-saving{display:inline-flex;align-items:center;gap:5px;margin-left:auto;color:var(--soft)}
  .rule-warning button{display:inline-flex;align-items:center;justify-content:center;gap:7px;font-size:var(--game-detail-text-size,12px);line-height:var(--game-detail-line-height,1.6)}
  .rule-warning{display:flex;align-items:flex-start;flex-wrap:wrap;gap:8px;font-size:var(--game-detail-text-size,12px);line-height:var(--game-detail-line-height,1.6);color:#c9ab7b!important;padding:10px;border:1px solid #ad875440;border-radius:5px}
  .rule-warning>span{flex:1;min-width:0;overflow-wrap:anywhere}
  .game-profile-rule :global(svg){flex-shrink:0}
</style>

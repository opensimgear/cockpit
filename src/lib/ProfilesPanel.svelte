<script lang="ts">
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
  import { observeProfileLibrary, observeProfileRuntime } from './profile-read-models/shared';
  import { observeProfileResources } from './profile-resources-shared';
  import PageHeader from './PageHeader.svelte';
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import Icon from './Icon.svelte';
  import { notify } from './notifications';
  import ProfileRoutingEditor from './ProfileRoutingEditor.svelte';
  import ProfileComponentPalette from './ProfileComponentPalette.svelte';
  import ProfileVehicleConflicts from './ProfileVehicleConflicts.svelte';
  import ProfileRuntimeControls from './ProfileRuntimeControls.svelte';
  import ProfileLibraryTools from './ProfileLibraryTools.svelte';
  import type{ProfileSummary}from'./profiles';
  import type{ProfileLibraryClient}from'./profile-library';
  import { gatewayRequest } from './gateway';
  import { gameIntegrationSourceStatus } from './profile-game-source';
  import { DEFAULT_PROFILE_ID, ProfilesClient, profileDocumentError, type ProfileDocument, type ProfileLocalAssignment } from './profiles';
  import { ProfileInventoryClient, type ResourceSummary } from './profile-inventory';
  import { ProfileEditorStore, ProfileNavigationGuard, addProfileResources, profileEditorDirty } from './profile-editor';
  import type { ProfileEditorOpenConfirmation, ProfileEditorOpenSource, ProfileEditorOpenCapture, ProfileEditorOpenSnapshot } from './profile-editor-open';
  import { createProfileEditorSnapshot, ProfileEditorSnapshotTracker, type ProfileEditorSnapshot } from './profile-editor-snapshot';
  import {profileBrokenResourceError} from './profile-resource-state';
  import {ProfileEditorUndo}from'./profile-graph-history';
  import {profilePaletteCanAdd,profilePalettePanelReason,profilePlaceComponent,type ProfilePaletteComponent,type ProfilePaletteDrag}from'./profile-palette';
  import {ProfileCompanionAuthoringClient,graphCaptureCompanionPanel,latestCompanionPanels,type ProfileCompanionCatalogue}from'./profile-companion-authoring';
  import {type DesktopBlockKind} from './profile-desktop-blocks';
  import type {CanvasPoint}from'./profile-canvas';
  import {profileGameContext,profileGameContextNeedsSync,profileSyncGameContext,profileGameName,profileSetGameContext,profileAddVehicleIntegration,profileReconcileDcsVehicleCatalogue}from'./profile-game-context';
  import {profileAddVehicleTab,profileTabNodeIds}from'./profile-vehicle-tabs';
  import {ProfileCompilerClient}from'./profile-compilation';
  import {ProfileRuntimeClient,nativeProfileStatus}from'./profile-runtime';
  import {ProfileRuntimeController,type RuntimeControlState}from'./profile-runtime-controller';
  import {ProfileLearningClient}from'./profile-learning';
  import type {DeepReadonly} from './profiles';
  import { gameCatalogue as registeredGames, isGameId, gameHasIntegration, type Game, type GameId } from './games';
  import { observeGamesState, observeGameDetails, type GameModelState, type GamesSummaryState } from './game-read-models/shared';
  let { editorStore: suppliedStore, resourceClient: suppliedResources, runtimeClient: suppliedRuntime, libraryClient:suppliedLibrary, companionClient:suppliedCompanion, openGameSettings, active=true, onNavigate }: { editorStore?: ProfileEditorStore; resourceClient?: ProfileInventoryClient; runtimeClient?: ProfileRuntimeClient;libraryClient?:ProfileLibraryClient;companionClient?:Pick<ProfileCompanionAuthoringClient,'catalogue'|'inspect'>; openGameSettings?: (gameId: GameId, returnState?: unknown) => void; active?:boolean; onNavigate?: (profileId:string|null)=>void } = $props();
  type ProfileEditorMutation={editorId:string;expectedEditorRevision:number;action:{kind:'replace';document:ProfileDocument;assignments:ProfileLocalAssignment[]}|{kind:'undo'|'redo'|'save'}|{kind:'discard';allowDirty:boolean}};
  const supplied = untrack(() => suppliedStore);
  const resources = untrack(() => suppliedResources) ?? new ProfileInventoryClient(async request => { const result=(await gatewayRequest(request)).profileResources;if(!result)throw new Error('Resource inventory is unavailable. Reconnect the native service.');return result; });
  const profiles = new ProfilesClient(async request => { const result=(await gatewayRequest(request)).profiles;if(!result)throw new Error('Profiles are unavailable. Reconnect the native service.');return result; });
  const companionAuthoring=untrack(()=>suppliedCompanion)??new ProfileCompanionAuthoringClient(async request=>(await gatewayRequest(request)).profileCompanionAuthoring);
  const store = supplied ?? new ProfileEditorStore(profiles,resources);
  let libraryTools=$state.raw<{askDelete:(row:DeepReadonly<ProfileSummary>)=>void;askImport:()=>void;askExport:(row:DeepReadonly<ProfileSummary>)=>Promise<void>}>(),libraryBusy=$state(false);
  let libraryContext=0;
  const compiler=new ProfileCompilerClient(async request=>{const result=(await gatewayRequest(request)).profileCompilation;if(!result)throw new Error('Native compilation is unavailable. Reconnect the service.');return result;});
  const runtime=new ProfileRuntimeController(untrack(()=>suppliedRuntime)??new ProfileRuntimeClient(async request=>{const result=await gatewayRequest(request);return request.command==='profile_activation_status'||request.command==='profile_activation_cancel'?result.profileActivation:nativeProfileStatus(result.profiles?.profileSession);}));
  let runtimeState=$state.raw<DeepReadonly<RuntimeControlState>>(runtime.state);
  const learningClient=new ProfileLearningClient(async request=>{const result=(await gatewayRequest(request)).profileLearning;if(!result)throw new Error('Native input learning is unavailable. Reconnect the service.');return result;});
  let routingSelection=$state('');
  const navigationGuard = new ProfileNavigationGuard(store);
  let navigationCancelled:(()=>void)|undefined;
  let workspace = $state.raw(store.state);
  const history=new ProfileEditorUndo(store);
  const snapshotTracker=new ProfileEditorSnapshotTracker();
  let notice = $state(''), leaveDialog = $state(false);
  const profileWaitNotice='Wait for the current profile operation to finish before leaving.';
  const libraryWaitNotice='Wait for the current library operation before leaving.';
  let routingEditor=$state.raw<{addVirtual:(position?:CanvasPoint)=>void;addDebug:(position?:CanvasPoint)=>void;addDesktop:(position?:CanvasPoint,kind?:DesktopBlockKind)=>void;addGroup:()=>string|undefined;focusGroup:(id:string)=>void;renameGroup:(id:string,name:string)=>void;deleteGroup:(id:string)=>void}>();
  let paletteDrag=$state.raw<ProfilePaletteDrag|null>(null);
  let companionCatalogue=$state.raw<DeepReadonly<ProfileCompanionCatalogue>|null>(null),companionPanelsBusy=$state(false),companionPanelsError=$state(''),companionDropBusy=$state(false),companionCatalogueEpoch=0,companionDropEpoch=0;
  let editingName = $state(false), nameDraft = $state('');
  let nativeOpenNameEditing = false;
  let gameState=$state.raw<GameModelState<GamesSummaryState>>({status:'connecting'}),gameDetailState=$state.raw<GameModelState<{gameId:string;scope:string;value:Game}>>({status:'connecting'}),integrationDropBusy=$state(false);
  let dcsCatalogues=$state.raw<Record<string,DeepReadonly<ResourceSummary>>>({}),dcsCatalogueBusy=$state(false),dcsCatalogueError=$state(''),dcsCatalogueRevision=$state(0);
  let requestedDcsCatalogue='',dcsCatalogueScope='',dcsCatalogueEpoch=0;
  const editor = $derived(workspace.editor);
  const editorInventory=$derived([...workspace.inventory,...Object.values(dcsCatalogues).filter(source=>!workspace.inventory.some(current=>current.id===source.id))]);
  const selectedGame=$derived(editor?profileGameContext(editor.document):'');
  const gameContextChoices=$derived($registeredGames.map(game=>({game,status:gameHasIntegration(game)?gameIntegrationSourceStatus(game,workspace.inventory):''})));
  const summaryGame=$derived(gameState.value?.catalogue.find(game=>game.id===selectedGame));
  const contextDetailReady=$derived(gameState.status==='ready'&&!!summaryGame?.detailsRevision&&gameDetailState.status==='ready'&&gameDetailState.value?.gameId===selectedGame&&gameDetailState.value.scope===summaryGame.detailsRevision);
  const contextGame=$derived.by(()=>{const registered=$registeredGames.find(game=>game.id===selectedGame);if(gameDetailState.value?.gameId===selectedGame)return gameDetailState.value.value as Game;return registered;});
  const vehicleTabs=$derived(editor?.document.vehicleTabs??[]);
  const integrationsEnabled=$derived(!!selectedGame&&contextDetailReady&&gameHasIntegration(contextGame)&&(contextGame?.vehicleSupport?.supported??true));
  const routingInventory=$derived(editorInventory);
  const inventoryRevision=$derived.by(()=>{void workspace;return store.inventoryRevision+dcsCatalogueRevision;});
  const vehicleChoices=$derived.by(()=>{const choices=new Map<string,{id:string;name:string}>();for(const vehicle of (contextDetailReady?contextGame?.vehicleSupport?.vehicles:[])??[])choices.set(vehicle.id,vehicle);for(const tab of vehicleTabs)choices.set(tab.vehicleId,{id:tab.vehicleId,name:tab.vehicleName});if(contextDetailReady&&contextGame?.currentVehicle)choices.set(contextGame.currentVehicle.id,contextGame.currentVehicle);return [...choices.values()].sort((a,b)=>a.name.localeCompare(b.name));});
  const editorIdentity=$derived(editor?.document.id??'');
  const canRename = $derived(!!editor && editor.document.id!==DEFAULT_PROFILE_ID && !workspace.readOnly && !workspace.busy && !libraryBusy);
  const nameChanged = $derived(!!editor && editingName && nameDraft.trim()!==editor.document.name);
  const dirty = $derived(editor ? profileEditorDirty(editor)||nameChanged : false);
  const error = $derived(editor ? profileDocumentError(editingName?{...editor.document,name:nameDraft.trim()}:editor.document)||profileBrokenResourceError(editor.document,editor.assignments,editorInventory,workspace.inventoryLoaded) : '');
  const activeProfileId=$derived(runtimeState.stale?undefined:runtimeState.status?.owner?.profileId);
  const rows = $derived([...workspace.profiles].sort((a,b)=>Number(b.id===activeProfileId)-Number(a.id===activeProfileId)||Number(b.isDefault)-Number(a.isDefault)||a.name.localeCompare(b.name)));
  const assignedIds = $derived(new Set(editor?.assignments.map(assignment=>assignment.sourceId)??[]));
  const capturedCompanionIds=$derived.by(()=>{const selected=new Set(editor?.document.companionAssignments.map(panel=>editor.assignments.find(assignment=>assignment.resourceId===panel.resourceId)?.sourceId).filter((id):id is string=>!!id)??[]),identities=new Set(workspace.inventory.filter(source=>selected.has(source.id)).map(source=>source.attributes.companionId).filter(Boolean));return new Set([...selected,...workspace.inventory.filter(source=>!!source.attributes.companionId&&identities.has(source.attributes.companionId)).map(source=>source.id)]);});
  const appliedSnapshot=$derived(runtimeState.status?.owner&&!runtimeState.stale?runtimeState.status.appliedSnapshot:null);
  const learningIdle=$derived(!!runtimeState.status&&!runtimeState.stale&&runtimeState.status.owner===null&&!['transitioning','recovery-needed'].includes(runtimeState.status.state));
  const editorContext=$derived.by(()=>{void workspace;return `${editorIdentity}/${store.editorEpoch}`;});
  const dcsProvider=$derived(summaryGame?.integrationSetup);
  const dcsSourceScope=$derived(active&&selectedGame==='dcs'&&dcsProvider?.providerSetupRevision
    ? JSON.stringify([editorContext,gameState.session,dcsProvider.providerSetupRevision,dcsProvider.catalogueGeneration])
    : '');
  const dcsCatalogueKey=$derived(dcsSourceScope&&vehicleTabs.length
    ? JSON.stringify([dcsSourceScope,vehicleTabs.map(tab=>[tab.id,tab.vehicleId])])
    : '');
  const historyStatus=$derived.by(()=>{void workspace;return history.status;});
  onMount(() => {
    const native=isTauri();
    const stop=store.subscribe(next=>{
      workspace=next;
      if(native)snapshotTracker.observe(next.view==='editor'?next.editor:null,store.editorMount);
    });
    const stopSaved=store.subscribeSaveNotifications(({message,kind})=>notify(message,kind));
    const stopLibrary=observeProfileLibrary(state=>store.observeLibrary(state));
    const stopRuntime=observeProfileRuntime(state=>store.observeRuntime(state));
    const stopGames=observeGamesState(state=>gameState=state);
    return()=>{stopRuntime();stopLibrary();stopGames();stop();stopSaved();};
  });
  onDestroy(() => { dcsCatalogueEpoch++;companionCatalogueEpoch++;companionDropEpoch++;navigationCancelled?.();runtime.dispose();if(!supplied)store.dispose(); });
  $effect(()=>{
    if(!isTauri())return;
    let disposed=false;
    const snapshotFor=(current:typeof store.state,expectedEditorId:string|null,includeDraft:boolean):ProfileEditorSnapshot|null=>{
      if(!active)return null;
      const currentEditor=current.view==='editor'?current.editor:null;
      const summary=currentEditor?current.profiles.find(row=>row.id===currentEditor.document.id):undefined;
      const {canUndo,canRedo}=history.status;
      return createProfileEditorSnapshot(snapshotTracker,currentEditor,store.editorMount,{
        dirty:currentEditor?profileEditorDirty(currentEditor)||editingName&&nameDraft.trim()!==currentEditor.document.name:false,
        busy:current.busy||libraryBusy||leaveDialog||companionDropBusy||integrationDropBusy||editingName||paletteDrag!==null,
        readOnly:current.readOnly,
        conflict:!!currentEditor&&currentEditor.baseRevision!==null&&current.profiles.length>0&&summary?.revision!==currentEditor.baseRevision,
        canUndo,
        canRedo,
      },expectedEditorId,includeDraft);
    };
    const dispatchProfileMutation=async(requestId:string)=>{
      const finish=(snapshot:ProfileEditorSnapshot|null,error?:string)=>invoke('profile_editor_mutation_result',{requestId,snapshot,...(error?{error}:{})}).catch(()=>{});
      let claimed:ProfileEditorMutation|null;
      try{claimed=await invoke<ProfileEditorMutation|null>('profile_editor_take_mutation',{requestId});}
      catch(error){await finish(null,error instanceof Error?error.message:String(error));return;}
      if(!claimed)return;
      try{
        if(disposed)throw new Error('The profile editor was unmounted before the request could be applied.');
        const current=store.state,snapshot=snapshotFor(current,claimed.editorId,false);
        if(!current.editor||!snapshot||snapshot.editorRevision!==claimed.expectedEditorRevision)throw new Error('The mounted profile editor changed before the request could be applied.');
        if(snapshot.busy)throw new Error('The profile editor is busy.');
        const action=claimed.action;
        if(action.kind==='discard'){
          if(snapshot.dirty&&!action.allowDirty)throw new Error('Discarding this unsaved Profiles draft requires desktop approval.');
          cancel();
          if(getNavigation()!==null)throw new Error('The Profiles draft is still open.');
          await finish(null);
          return;
        }
        if(snapshot.readOnly)throw new Error('The profile library is read-only.');
        if(action.kind==='replace'){
          if(!action.document||action.document.id!==current.editor.document.id||action.document.revision!==current.editor.document.revision||!Array.isArray(action.assignments))throw new Error('The replacement draft does not match the mounted profile.');
          report(()=>history.edit(action.document,action.assignments,'Edit profile graph'));
        }else if(action.kind==='undo'||action.kind==='redo'){
          const step=action.kind;
          report(()=>{if(!history.step(step))throw new Error(`Profile history has no available ${step} step.`);});
        }else if(action.kind==='save'){
          if(!snapshot.dirty||snapshot.conflict)throw new Error('Save requires a changed Profiles draft without a saved revision conflict.');
          notice='';
          await store.save((document,revision,assignments)=>profiles.editorSave(document,revision,assignments,
            ()=>invoke('profile_editor_commit_save',{requestId})));
          if(store.state.error)throw new Error(store.state.error);
        }else throw new Error('The profile mutation action is invalid.');
        if(notice)throw new Error(notice);
        const updated=snapshotFor(store.state,claimed.editorId,false);
        if(!updated)throw new Error('The edited profile is no longer visible.');
        await finish(updated);
      }catch(error){await finish(null,error instanceof Error?error.message:String(error));}
    };
    const listening=getCurrentWebviewWindow().listen<{requestId:string;editorId:string|null;includeDraft:boolean}>('profile-editor-snapshot',({payload})=>{
      if(disposed||typeof payload?.requestId!=='string')return;
      const snapshot=snapshotFor(store.state,payload.editorId,payload.includeDraft);
      void invoke('profile_editor_snapshot',{requestId:payload.requestId,snapshot}).catch(()=>{});
    });
    void listening.catch(()=>{});
    const mutations=getCurrentWebviewWindow().listen<{requestId:string}>('profile-editor-mutate',({payload})=>{
      if(disposed||typeof payload?.requestId!=='string')return;
      void dispatchProfileMutation(payload.requestId);
    });
    void mutations.catch(()=>{});
    return()=>{disposed=true;void listening.then(stop=>stop()).catch(()=>{});void mutations.then(stop=>stop()).catch(()=>{});};
  });
  $effect(()=>{
    if(notice===profileWaitNotice&&!workspace.busy||notice===libraryWaitNotice&&!libraryBusy)notice='';
  });
  $effect(()=>{void editorIdentity;routingSelection='';});
  $effect(()=>{const gameId=selectedGame;gameDetailState={status:'connecting'};if(!active||!gameId)return;return observeGameDetails(gameId,state=>gameDetailState=state);});
  $effect(()=>{void editorContext;const current=untrack(()=>editor),nativeOpen=nativeOpenNameEditing;nativeOpenNameEditing=false;editingName=!!current&&current.baseRevision===null&&!nativeOpen;nameDraft=current?.document.name??'';});
  $effect(()=>{void editorContext;paletteDrag=null;});
  $effect(()=>{void editorContext;companionDropEpoch++;companionDropBusy=false;});
  $effect(()=>{if(active&&editor&&!workspace.busy&&!workspace.readOnly&&!libraryBusy&&profileGameContextNeedsSync(editor,editorInventory))untrack(()=>{const next=profileSyncGameContext(editor,editorInventory);change(next.document,next.assignments,'Select integration catalogue');});});
  $effect(()=>{
    const scope=dcsSourceScope,key=dcsCatalogueKey;
    if(dcsCatalogueScope!==scope){dcsCatalogueScope=scope;dcsCatalogues={};}
    if(requestedDcsCatalogue===key)return;
    requestedDcsCatalogue=key;
    dcsCatalogueEpoch++;
    dcsCatalogueBusy=false;
    dcsCatalogueError='';
    if(key)untrack(()=>void loadDcsVehicleCatalogue());
  });
  $effect(()=>{if(paletteDrag&&(!active||!canDropComponent(paletteDrag.component)))paletteDrag=null;});
  $effect(()=>{
    if(!active)return;
    return observeProfileResources((page,error)=>store.observeInventory(page,error));
  });
  function report(operation:()=>void) { notice='';const previous=getNavigation();try{operation();workspace=store.state;if(getNavigation()!==previous)onNavigate?.(getNavigation());}catch(error){notice=error instanceof Error?error.message:String(error);} }
  export function getNavigation():string|null { const current=store.state;return current.view==='editor'?current.editor?.document.id??null:null; }
  export function getAssistantProfile() {
    const id = workspace.view === 'editor' ? workspace.editor?.document.id : undefined;
    return id ? { id, name: workspace.profiles.find(profile => profile.id === id)?.name } : null;
  }
  export async function restoreNavigation(profileId:string|null):Promise<void> {
    if(getNavigation()===profileId)return;
    if(profileId===null){store.back(true);workspace=store.state;return;}
    await store.open(profileId);
    if(getNavigation()!==profileId)store.back(true);
    workspace=store.state;
  }
  async function openProfile(profileId:string) { await store.open(profileId);workspace=store.state;if(getNavigation()===profileId)onNavigate?.(profileId); }
  function add() { notice='';report(()=>store.beginBlank([])); }
  function showConfirmation(node:HTMLDialogElement) { node.showModal();return()=>node.close(); }
  function change(document:ProfileDocument,assignments?:ProfileLocalAssignment[],label='Edit profile graph') { report(()=>history.edit(document,assignments,label)); }
  async function loadDcsVehicleCatalogue(){
    const current=store.state.editor,profileId=current?.document.id;if(!current||selectedGame!=='dcs')return;
    const key=dcsCatalogueKey,editorEpoch=store.editorEpoch;
    const scopes=[...(current.document.vehicleTabs??[])],epoch=++dcsCatalogueEpoch,failures:string[]=[];dcsCatalogueBusy=true;dcsCatalogueError='';
    const currentRequest=()=>epoch===dcsCatalogueEpoch&&key===dcsCatalogueKey&&editorEpoch===store.editorEpoch;
    try{for(const scope of scopes){try{
      const source=await resources.dcsVehicle(scope.vehicleId);if(!currentRequest())return;
      dcsCatalogues={...dcsCatalogues,[source.id]:source};dcsCatalogueRevision++;
      let latest=store.state.editor;if(!latest||latest.document.id!==profileId)return;
      if(!workspace.readOnly&&!workspace.busy&&!libraryBusy){
        const configured=latest.document.resources.some(node=>node.kind==='game'&&scope.nodeIds.includes(node.id)&&node.ports.length&&latest!.assignments.find(pin=>pin.resourceId===node.id)?.sourceId!==source.id);
        const ports=configured?(await resources.inspectAll(source.id)).ports:[];if(!currentRequest())return;
        latest=store.state.editor;if(!latest||latest.document.id!==profileId)return;
        if(workspace.readOnly||workspace.busy||libraryBusy)continue;
        const next=profileReconcileDcsVehicleCatalogue(latest,scope.id,source,ports,editorInventory);if(JSON.stringify(next.assignments)!==JSON.stringify(latest.assignments))change(next.document,next.assignments,'Select integration catalogue');
      }
    }catch(error){if(!currentRequest())return;failures.push(`${scope.vehicleName}: ${error instanceof Error?error.message:String(error)}`);}}}
    finally{if(currentRequest()){dcsCatalogueBusy=false;dcsCatalogueError=failures.join(' ');}}
  }
  async function addIntegration(vehicle:{id:string;name:string},position?:CanvasPoint){
    const current=store.state.editor,gameId=selectedGame;if(!current||!gameId||!contextDetailReady||!canDropComponent({kind:'integration',gameId,vehicleId:vehicle.id,vehicleName:vehicle.name}))return;
    const context=editorContext,epoch=store.editorEpoch,sourceScope=dcsSourceScope;integrationDropBusy=true;notice='';
    try{
      let source:DeepReadonly<ResourceSummary>|undefined;
      if(gameId==='dcs'&&vehicle.id)source=await resources.dcsVehicle(vehicle.id);
      if(context!==editorContext||epoch!==store.editorEpoch||sourceScope!==dcsSourceScope||!active)return;
      if(source){dcsCatalogues={...dcsCatalogues,[source.id]:source};dcsCatalogueRevision++;}
      const latest=store.state.editor;if(!latest||selectedGame!==gameId||workspace.readOnly||workspace.busy||libraryBusy)return;
      const before=latest.document,existing=new Set(before.resources.map(node=>node.id));let next;
      if(!vehicle.id)next=profileSetGameContext(latest,gameId,editorInventory);
      else{const scope=before.vehicleTabs?.find(scope=>scope.vehicleId===vehicle.id);const created=scope?{document:JSON.parse(JSON.stringify(before)) as ProfileDocument,tabId:scope.id}:profileAddVehicleTab(before,gameId,vehicle);next=profileAddVehicleIntegration({document:created.document,assignments:JSON.parse(JSON.stringify(latest.assignments))},created.tabId,editorInventory);}
      const node=next.document.resources.find(node=>!existing.has(node.id));if(!node)return;
      if(vehicle.id)node.name=vehicle.name;
      const bottom=Math.max(0,...before.editor.positions.map(point=>point.y+280));
      next.document=profilePlaceComponent(before,next.document,node.id,position??{x:48,y:bottom+48});change(next.document,next.assignments,'Add integration');
    }catch(error){if(context===editorContext)notice=error instanceof Error?error.message:String(error);}
    finally{integrationDropBusy=false;}
  }
  function name(value:string) { if(!editor)return;const next=JSON.parse(JSON.stringify(editor.document)) as ProfileDocument;next.name=value;change(next,undefined,'Rename profile'); }
  function editName() { if(!canRename||!editor)return;nameDraft=editor.document.name;editingName=true; }
  function focusName(node:HTMLInputElement) { node.focus();node.select(); }
  function finishName() { if(!editingName)return;editingName=false;const title=nameDraft.trim();if(canRename&&title!==editor?.document.name)name(title); }
  function historyStep(direction:'undo'|'redo'){report(()=>{history.step(direction);});}
  function setGameContext(gameId:GameId|'') { if(!editor||workspace.busy||workspace.readOnly||libraryBusy)return;report(()=>{const next=profileSetGameContext(editor,gameId,editorInventory);change(next.document,next.assignments,'Change game context');}); }
  export function canNavigateCleanly():boolean { return !dirty&&!workspace.busy&&!libraryBusy&&!leaveDialog; }
  export function captureOpenState(visible:boolean,route:unknown):ProfileEditorOpenCapture {
    const current=store.state,currentEditor=current.view==='editor'?current.editor:null;
    const busy=current.busy||libraryBusy||leaveDialog||companionDropBusy||integrationDropBusy||editingName||paletteDrag!==null;
    snapshotTracker.observe(currentEditor,store.editorMount);
    const snapshot=snapshotTracker.snapshot({
      dirty:currentEditor?profileEditorDirty(currentEditor)||editingName&&nameDraft.trim()!==currentEditor.document.name:false,
      busy,
      readOnly:current.readOnly,
      conflict:!!currentEditor&&currentEditor.baseRevision!==null&&current.profiles.length>0&&current.profiles.find(row=>row.id===currentEditor.document.id)?.revision!==currentEditor.baseRevision,
      canUndo:history.status.canUndo,
      canRedo:history.status.canRedo,
    },null,false);
    return {
      route,
      visibleEditor:visible&&snapshot?{editorId:snapshot.editorId,editorRevision:snapshot.editorRevision}:null,
      protectedEditors:snapshot?[snapshot.editorId]:[],
      dirty:!!snapshot?.dirty,
      busy:busy||!!snapshot?.busy,
    };
  }
  export function commitNativeOpen(source:ProfileEditorOpenSource,confirmation:ProfileEditorOpenConfirmation):ProfileEditorOpenSnapshot {
    store.openConfirmed(source,confirmation);workspace=store.state;
    nativeOpenNameEditing=true;
    const current=store.state.editor;if(!current)throw new Error('The confirmed profile editor did not open.');
    snapshotTracker.observe(current,store.editorMount);
    const snapshot=snapshotTracker.snapshot({dirty:profileEditorDirty(current),busy:store.state.busy,readOnly:store.state.readOnly,conflict:false,canUndo:history.status.canUndo,canRedo:history.status.canRedo},null,false);
    if(!snapshot)throw new Error('The confirmed profile editor metadata is unavailable.');
    return snapshot;
  }
  export function requestNavigation(continueNavigation:()=>void,cancelNavigation?:()=>void,preserveCleanEditor=false):void {
    finishName();
    notice='';
    navigationCancelled?.();navigationCancelled=undefined;navigationGuard.keepEditing();
    if(libraryBusy){notice=libraryWaitNotice;cancelNavigation?.();return;}
    const current=store.state;
    if(preserveCleanEditor&&!current.busy&&current.editor&&!profileEditorDirty(current.editor)){leaveDialog=false;continueNavigation();return;}
    navigationCancelled=cancelNavigation;
    const result=navigationGuard.request(()=>{navigationCancelled=undefined;continueNavigation();});
    leaveDialog=result==='confirm';
    if(result==='busy'){notice=profileWaitNotice;navigationCancelled=undefined;cancelNavigation?.();}
    workspace=store.state;
  }
  function back() { requestNavigation(()=>onNavigate?.(null)); }
  function keepEditing() { navigationGuard.keepEditing();leaveDialog=false;const cancelNavigation=navigationCancelled;navigationCancelled=undefined;cancelNavigation?.(); }
  async function save(backAfter = false) {
    finishName();
    notice = '';
    if (backAfter) {
      await navigationGuard.save();
      leaveDialog = navigationGuard.awaitingChoice;
    } else {
      await store.save();
    }
    workspace = store.state;
  }
  function cancel() { const pending=navigationGuard.awaitingChoice;if(!navigationGuard.discard())return;workspace=store.state;notice='';leaveDialog=false;if(!pending)onNavigate?.(null); }
  function duplicate() { if(!savedEditor||workspace.busy||workspace.readOnly||libraryBusy||rows.length>=32)return;const id=savedEditor.id;requestNavigation(()=>void duplicateSaved(id)); }
  async function duplicateSaved(id:string) { notice='';try{await store.beginCopy(id);}catch(error){notice=error instanceof Error?error.message:String(error);}workspace=store.state;onNavigate?.(getNavigation()); }
  function canDropComponent(component:ProfilePaletteComponent):boolean {
    return !!editor&&!workspace.busy&&!workspace.readOnly&&!libraryBusy&&!companionDropBusy&&!integrationDropBusy&&(component.kind!=='integration'||contextDetailReady)&&profilePaletteCanAdd(component,editor.document,editor.assignments,workspace.inventory)&&(component.kind!=='companion-panel'||!!companionCatalogue?.panels.some(panel=>panel.publicationHash===component.publicationHash&&!profilePalettePanelReason(panel,workspace.inventory.find(source=>source.id===component.sourceId)!)));
  }
  async function refreshCompanionPanels(){
    if(!active||companionPanelsBusy)return;const epoch=++companionCatalogueEpoch;companionPanelsBusy=true;companionPanelsError='';
    try{const next=await companionAuthoring.catalogue();if(epoch===companionCatalogueEpoch)companionCatalogue=next;}
    catch(error){if(epoch===companionCatalogueEpoch)companionPanelsError=error instanceof Error?error.message:String(error);}
    finally{if(epoch===companionCatalogueEpoch)companionPanelsBusy=false;}
  }
  async function addCompanionPanel(sourceId:string,publicationHash:string,position?:CanvasPoint){
    const component:ProfilePaletteComponent={kind:'companion-panel',sourceId,publicationHash};if(!editor||!canDropComponent(component))return;
    const epoch=++companionDropEpoch,context=editorContext,editorEpoch=store.editorEpoch,profileId=editor.document.id,originalSource=workspace.inventory.find(source=>source.id===sourceId)!;companionDropBusy=true;notice='';
    try{
      const catalogue=await companionAuthoring.catalogue(),panel=latestCompanionPanels(catalogue.panels).find(panel=>panel.publicationHash===publicationHash);
      if(!panel)throw new Error('This saved panel changed while dragging. Refresh panels and drop its current version.');
      const reason=profilePalettePanelReason(panel,originalSource);if(reason)throw new Error(reason);
      const page=await companionAuthoring.inspect(sourceId,publicationHash,0,32);
      if(page.capabilityFingerprint!==panel.capabilityFingerprint)throw new Error('This panel’s declared ports changed. Refresh saved panels before dropping it.');
      if(epoch!==companionDropEpoch||context!==editorContext||editorEpoch!==store.editorEpoch||profileId!==store.state.editor?.document.id||!active)return;
      const current=store.state.editor,source=store.state.inventory.find(source=>source.id===sourceId);
      if(!current||!source||source.generation!==originalSource.generation||source.capabilityRevision!==originalSource.capabilityRevision||JSON.stringify(source.attributes)!==JSON.stringify(originalSource.attributes)||workspace.readOnly||workspace.busy||libraryBusy||!profilePaletteCanAdd(component,current.document,current.assignments,store.state.inventory))throw new Error('The profile or paired companion changed. Drop the panel again after refreshing.');
      const previous=new Set(current.document.resources.map(resource=>resource.id)),added=addProfileResources(JSON.parse(JSON.stringify(current.document)),JSON.parse(JSON.stringify(current.assignments)),[source]),node=added.document.resources.find(resource=>!previous.has(resource.id))!;
      node.name=[...panel.title].slice(0,80).join('');const captured=graphCaptureCompanionPanel(added,node.id,panel);
      captured.document=profilePlaceComponent(current.document,captured.document,node.id,position);companionCatalogue=catalogue;change(captured.document,captured.assignments,'Add companion panel');
    }catch(error){if(epoch===companionDropEpoch)notice=error instanceof Error?error.message:String(error);}
    finally{if(epoch===companionDropEpoch)companionDropBusy=false;}
  }
  function addResource(resource:DeepReadonly<ResourceSummary>,position?:CanvasPoint) {
    if(!editor||!canDropComponent({kind:'resource',sourceId:resource.id}))return;
    report(()=>{const before=editor!.document,previous=new Set(before.resources.map(resource=>resource.id));const next=addProfileResources(JSON.parse(JSON.stringify(before)),JSON.parse(JSON.stringify(editor!.assignments)),[resource]);const nodeId=next.document.resources.find(resource=>!previous.has(resource.id))!.id;change(profilePlaceComponent(before,next.document,nodeId,position),next.assignments,'Add component');});
  }
  function dropComponent(component:ProfilePaletteComponent,position:CanvasPoint){
    if(!canDropComponent(component))return;
    if(component.kind==='integration')void addIntegration({id:component.vehicleId,name:component.vehicleName},position);
    else if(component.kind==='virtual')routingEditor?.addVirtual(position);
    else if(component.kind==='debug-controller')routingEditor?.addDebug(position);
    else if(component.kind==='desktop')routingEditor?.addDesktop(position,component.device);
    else if(component.kind==='companion-panel')void addCompanionPanel(component.sourceId,component.publicationHash,position);
    else{const resource=workspace.inventory.find(resource=>resource.id===component.sourceId);if(resource)addResource(resource,position);}
  }
  function startPaletteDrag(drag:ProfilePaletteDrag){
    if(canDropComponent(drag.component))paletteDrag=drag;
  }
  function endPaletteDrag(){paletteDrag=null;}
  function gameSettings(gameId:GameId,returnState?:unknown) { openGameSettings?.(gameId,{editorStore:store,profileId:editor?.document.id,selection:returnState}); }
  function prepareLibrary(next:()=>void){requestNavigation(()=>{onNavigate?.(null);libraryContext=store.editorEpoch;next();});}
  async function libraryDeleted(){if(store.editorEpoch!==libraryContext||store.state.view!=='list')return;await store.refresh();workspace=store.state;}
  async function libraryImported(document:ProfileDocument){if(store.editorEpoch!==libraryContext||store.state.view!=='list')return;await store.refresh();workspace=store.state;await openProfile(document.id);}
  const savedEditor=$derived(editor?workspace.profiles.find(row=>row.id===editor.document.id):undefined);
  function activationDisabled(profile:DeepReadonly<ProfileSummary>):boolean {
    const status=runtimeState.status;
    return workspace.busy||workspace.readOnly||libraryBusy||!status||runtimeState.stale||runtimeState.readOnly||!!runtimeState.pending||!!runtimeState.activationConfirmation||['recovery-needed','transitioning','awaiting-game'].includes(status.state)||status.owner?.profileId===profile.id;
  }
  async function activateProfile(profile:DeepReadonly<ProfileSummary>) {
    if(activationDisabled(profile))return;
    const gameId=isGameId(profile.gameIds?.[0])?profile.gameIds[0]:undefined;
    await runtime.apply({id:profile.id,revision:profile.revision,baseRevision:profile.revision,dirty:false,readOnly:workspace.readOnly},gameId);
  }
</script>

{#snippet runtimeTools()}
  <ProfileRuntimeControls controller={runtime} profiles={workspace.profiles} compact {active} onState={next=>runtimeState=next}/>
{/snippet}

<section class="profiles-workspace" aria-label="Profiles">
  <div class="profile-content">
  {#if workspace.view==='list'}
    <PageHeader title="Profiles" eyebrow="YOUR OPERATING SETUPS" subtitle="Edit Default or create an independent profile for your rig.">{#snippet actions()}<div class="page-actions"><button class="secondary-button" disabled={workspace.busy||libraryBusy||workspace.readOnly||rows.length>=32} onclick={()=>libraryTools?.askImport()}><Icon name="upload" size={14}/>Import</button><button class="primary-button" disabled={workspace.busy||libraryBusy||workspace.readOnly} onclick={add}><Icon name="plus" size={14}/> Add</button></div>{/snippet}</PageHeader>
  {:else if editor}
    <PageHeader title={editor.document.name||'Untitled profile'} eyebrow={editor.baseRevision===null?'NEW PROFILE DRAFT':'PROFILE EDITOR'} subtitle={`${dirty?'Unsaved changes. ':''}${appliedSnapshot?.profileId===editor.document.id?'Saving updates this active profile.':'Activate this profile when ready.'}`} onback={back} backLabel="Back to Profiles" backDisabled={workspace.busy}>
      {#snippet titleContent()}{#if editingName}<input class="profile-name-input" aria-label="Profile name" maxlength="80" bind:value={nameDraft} use:focusName onblur={finishName} onkeydown={event=>{if(event.key==='Enter'){event.preventDefault();finishName();}else if(event.key==='Escape'){event.preventDefault();editingName=false;}}}/>{:else if editor.document.id!==DEFAULT_PROFILE_ID}<button class="profile-title-button" aria-label="Edit profile name" title="Edit profile name" disabled={!canRename} onclick={editName}><span>{editor.document.name||'Untitled profile'}</span><Icon name="pencil" size={18}/></button>{:else}{editor.document.name}{/if}{/snippet}
      {#snippet actions()}<div class="editor-save-actions">
        <div class="history-tools" role="group" aria-label="Edit history">
          <button class="icon-button" aria-label="Undo" title={historyStatus.undoLabel?`Undo ${historyStatus.undoLabel}`:'Undo'} disabled={workspace.busy||workspace.readOnly||libraryBusy||!historyStatus.canUndo} onclick={()=>historyStep('undo')}><Icon name="undo" size={18}/></button>
          <button class="icon-button" aria-label="Redo" title={historyStatus.redoLabel?`Redo ${historyStatus.redoLabel}`:'Redo'} disabled={workspace.busy||workspace.readOnly||libraryBusy||!historyStatus.canRedo} onclick={()=>historyStep('redo')}><Icon name="redo" size={18}/></button>
        </div>
        {#if savedEditor}<button class="secondary-button" disabled={workspace.busy||libraryBusy||workspace.readOnly||rows.length>=32} onclick={duplicate}><Icon name="copy" size={14}/>Duplicate</button>{/if}
        {#if editor.baseRevision!==null}<button class="secondary-button" aria-label="Export saved profile" title="Export saved profile" disabled={workspace.busy||libraryBusy||!savedEditor} onclick={()=>savedEditor&&libraryTools?.askExport(savedEditor)}><Icon name="download" size={14}/>Export</button>{/if}
        <button class="primary-button" disabled={workspace.busy||workspace.readOnly||!dirty||!!error} onclick={()=>save()}><Icon name="save" size={14}/> {workspace.busy?'Saving…':'Save'}</button>
        {#if editor.baseRevision===null}<button class="secondary-button destructive-button" disabled={workspace.busy} onclick={cancel}><Icon name="close" size={14}/>Cancel</button>{/if}
        {#if savedEditor&&!savedEditor.isDefault}<button class="secondary-button destructive-button" aria-label="Delete saved profile" disabled={workspace.busy||libraryBusy||workspace.readOnly} onclick={()=>libraryTools?.askDelete(savedEditor!)}><Icon name="trash" size={14}/>Delete</button>{/if}
      </div>
    {/snippet}
    </PageHeader>
  {/if}
  {@render runtimeTools()}
  {#if workspace.diagnostics.length}<div class="profile-diagnostics" role="status">{#each workspace.diagnostics as diagnostic,index (index)}<p>{diagnostic}</p>{/each}</div>{/if}
  {#if workspace.readOnly}<p class="workspace-error" role="status">This library is read-only. Resolve its diagnostics before making changes.</p>{/if}
  {#if notice||workspace.error}<p class="workspace-error" role="alert">{notice||workspace.error}</p>{/if}
  {#if workspace.view==='list'}
    <div class="list-tools"><span>{rows.length} {rows.length===1?'profile':'profiles'}</span></div>
    <ul class="profile-list" aria-label="Saved profiles">{#each rows as profile (profile.id)}<li class="profile-tile" class:profile-active={activeProfileId===profile.id} class:profile-muted={!!activeProfileId&&activeProfileId!==profile.id}><button class="profile-row" disabled={workspace.busy||libraryBusy} onclick={()=>openProfile(profile.id)} title={profile.name} aria-label={`Edit ${profile.name}`}><span class="profile-tile-heading"><span class="profile-mark"><Icon name="network" size={22}/></span><span class="profile-badges">{#each profile.gameIds??[] as gameId (gameId)}<span class="profile-game-badge" title={`Game context: ${profileGameName(gameId)}`}><Icon name="gamepad" size={12}/>{profileGameName(gameId)}</span>{/each}{#if activeProfileId===profile.id}<span>Active</span>{/if}</span></span><span class="profile-copy"><strong>{profile.name}</strong>{#if profile.isDefault}<span class="built-in-badge">Built-in</span>{/if}</span></button><div class="profile-row-actions"><button class="secondary-button activate-profile" title={runtimeState.status?.owner?.profileId===profile.id?'Deactivate profile':profile.gameIds?.length?'Activate saved profile for its game context':'Activate saved profile (hardware only)'} aria-label={runtimeState.status?.owner?.profileId===profile.id?`Deactivate ${profile.name}`:`Activate ${profile.name}`} disabled={runtimeState.status?.owner?.profileId===profile.id?runtimeState.pending==='stop':activationDisabled(profile)} onclick={()=>runtimeState.status?.owner?.profileId===profile.id?runtime.stop():activateProfile(profile)}><Icon name={runtimeState.status?.owner?.profileId===profile.id?'stop':'play'} size={14}/>{runtimeState.status?.owner?.profileId===profile.id?'Deactivate':'Activate'}</button><button class="icon-button" title="Export profile" aria-label={`Export ${profile.name}`} disabled={workspace.busy||libraryBusy} onclick={()=>libraryTools?.askExport(profile)}><Icon name="download" size={16}/></button>{#if !profile.isDefault}<button class="icon-button delete-profile" title="Delete profile" aria-label={`Delete ${profile.name}`} disabled={workspace.busy||libraryBusy||workspace.readOnly} onclick={()=>libraryTools?.askDelete(profile)}><Icon name="trash" size={16}/></button>{/if}</div></li>{:else}<li class="empty-profiles">{workspace.busy?'Loading profiles…':'No saved profiles are available.'}</li>{/each}</ul>
    {#if workspace.inventoryError}<p class="workspace-error" role="status">{workspace.inventoryError}</p><button class="secondary-button" disabled={workspace.inventoryBusy} onclick={()=>store.refreshInventory()}>Refresh resource inventory</button>{/if}
  {:else if editor}
    {#if error}<p class="workspace-error" role="alert">{error}</p>{/if}
    <div class="profile-authoring">
      <div class="profile-components-column">
      <label class="game-context" title="Saved with the profile. Selecting a context makes this profile available for that game. Integrated games also add their telemetry block.">Game context<select aria-label="Game context" value={gameContextChoices.some(choice=>choice.game.id===selectedGame)?selectedGame:''} disabled={workspace.busy||workspace.readOnly||libraryBusy} onchange={event=>setGameContext(event.currentTarget.value as GameId|'')}><option value="">None</option>{#each gameContextChoices as choice (choice.game.id)}<option value={choice.game.id}>{choice.game.name}{choice.status?` · ${choice.status}`:''}</option>{/each}</select></label>
      {#if selectedGame&&gameState.status!=='ready'}<p class="workspace-error" role="status">{gameState.error||'Loading current game catalogue…'} Integration editing is paused until the game catalogue is current.</p>{:else if selectedGame&&!contextDetailReady}<p class="workspace-error" role="status">{gameDetailState.error||(!summaryGame?.detailsRevision?'Waiting for the current integration detail revision…':'Loading current integration details…')} Integration editing is paused until the selected game details match the current catalogue.</p>{/if}
      <ProfileComponentPalette integrationGameId={integrationsEnabled?selectedGame:undefined} integrationGameName={contextGame?.name} integrationVehicles={vehicleChoices} addedIntegrationVehicles={new Set(editor.document.resources.filter(node=>node.kind==='game').map(node=>vehicleTabs.find(scope=>scope.nodeIds.includes(node.id))?.vehicleId??''))} addIntegration={vehicle=>void addIntegration(vehicle)} inventory={workspace.inventory} {assignedIds} editorGroups={editor.document.editor.groups??[]} addGroup={()=>routingEditor?.addGroup()} focusGroup={id=>routingEditor?.focusGroup(id)} renameGroup={(id,name)=>routingEditor?.renameGroup(id,name)} deleteGroup={id=>routingEditor?.deleteGroup(id)} resourceCount={editor.document.resources.length} virtualCount={editor.document.virtualOutputs.length} keyboardAdded={!canDropComponent({kind:'desktop',device:'keyboard'})} mouseAdded={!canDropComponent({kind:'desktop',device:'mouse'})}
        processingCount={editor.document.processingNodes.length+(editor.document.desktopOutputs??[]).reduce((count,node)=>count+node.actions.length,0)}
        {capturedCompanionIds} companionPanelCount={editor.document.companionAssignments.length} companionPanels={companionCatalogue?.panels??[]} companionPanelsLoaded={!!companionCatalogue} companionPanelsBusy={companionPanelsBusy||companionDropBusy||integrationDropBusy} {companionPanelsError} refreshPanels={()=>void refreshCompanionPanels()} addCompanionPanel={(sourceId,publicationHash)=>void addCompanionPanel(sourceId,publicationHash)}
        disabled={workspace.readOnly||workspace.busy||libraryBusy||companionDropBusy||integrationDropBusy} refreshing={workspace.inventoryBusy} error={workspace.inventoryError} refresh={()=>{void store.refreshInventory();if(companionCatalogue)void refreshCompanionPanels();}} addResource={resource=>addResource(resource)} addVirtual={()=>{if(canDropComponent({kind:'virtual'}))routingEditor?.addVirtual();}} addDebug={()=>{if(canDropComponent({kind:'debug-controller'}))routingEditor?.addDebug();}} addDesktop={kind=>{if(canDropComponent({kind:'desktop',device:kind}))routingEditor?.addDesktop(undefined,kind);}} startDrag={startPaletteDrag} endDrag={endPaletteDrag}/>
      </div>
      <div class="profile-canvas-workspace">
        {#if integrationsEnabled}<ProfileVehicleConflicts document={editor.document} assignments={editor.assignments} {compiler} {inventoryRevision} {active}/>{/if}
        {#if dcsCatalogueError}<p class="workspace-error" role="status">{dcsCatalogueError}<button type="button" class="text-button" onclick={()=>void loadDcsVehicleCatalogue()}><Icon name="refresh" size={14}/>Retry</button></p>{/if}
        <ProfileRoutingEditor inventoryLoaded={workspace.inventoryLoaded} bind:this={routingEditor} document={editor.document} assignments={editor.assignments} inventory={routingInventory} activeVehicleId={contextGame?.currentVehicle?.id??''} games={$registeredGames} inventoryClient={resources} companionClient={companionAuthoring} compilerClient={compiler} {learningClient} {editorContext} {paletteDrag} {canDropComponent} {dropComponent} {endPaletteDrag} {active} runtimeIdle={learningIdle} {inventoryRevision} readOnly={workspace.readOnly||workspace.busy||libraryBusy||companionDropBusy||integrationDropBusy} bind:selectedId={routingSelection} change={(draft,label)=>change(draft.document,draft.assignments,label)} openGameSettings={openGameSettings?gameSettings:undefined} undo={()=>historyStep('undo')} redo={()=>historyStep('redo')}/>
      </div>
    </div>
  {/if}
  </div>
  <ProfileLibraryTools bind:this={libraryTools} client={suppliedLibrary??profiles} profileCount={rows.length} readOnly={workspace.readOnly} busy={workspace.busy} prepare={prepareLibrary} resolveProfile={id=>workspace.profiles.find(row=>row.id===id)} onDeleted={libraryDeleted} onImported={libraryImported} onBusy={value=>libraryBusy=value}/>
  {#if runtimeState.activationConfirmation}<dialog class="editor-confirmation" aria-label="Switch active profile?" oncancel={event=>{event.preventDefault();runtime.cancelActivation();}} {@attach showConfirmation}><h2>Switch active profile?</h2><p>Deactivate {workspace.profiles.find(profile=>profile.id===runtimeState.activationConfirmation?.previousOwner.profileId)?.name??'the active profile'} and activate {workspace.profiles.find(profile=>profile.id===runtimeState.activationConfirmation?.target.id)?.name??'the new profile'}?</p><div><button class="secondary-button" onclick={()=>runtime.cancelActivation()}>Cancel</button><button class="primary-button" disabled={!!runtimeState.pending||runtimeState.stale||runtimeState.readOnly} onclick={()=>runtime.confirmActivation()}>Switch profile</button></div></dialog>{/if}
  {#if leaveDialog}<dialog class="editor-confirmation" role="alertdialog" aria-modal="true" aria-labelledby="leave-profile-title" oncancel={event=>{event.preventDefault();keepEditing();}} {@attach showConfirmation}><h2 id="leave-profile-title">Keep your unsaved changes?</h2><p>Save this profile before leaving, or discard your changes. Saving updates it immediately if it is active.</p>{#if workspace.error}<p class="workspace-error" role="alert">{workspace.error}</p>{/if}<div><button class="secondary-button" onclick={keepEditing}>Keep editing</button><button class="secondary-button" disabled={workspace.busy} onclick={cancel}>Discard and continue</button><button class="primary-button" disabled={!!error||workspace.readOnly||workspace.busy} onclick={()=>save(true)}>Save and continue</button></div></dialog>{/if}
</section>

<style>
  .history-tools{display:flex;align-items:center;gap:4px;padding-right:12px;border-right:1px solid var(--line)}.history-tools button{display:grid;place-items:center;width:34px;height:34px;padding:0;background:transparent;color:var(--muted);border:1px solid var(--line);border-radius:5px}.history-tools button:hover:enabled{color:var(--text);background:var(--surface-raised)}.history-tools button:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
  .profile-game-badge{display:inline-flex;align-items:center;gap:5px;min-width:0;max-width:100%;box-sizing:border-box;overflow-wrap:anywhere;overflow:hidden}.profile-game-badge :global(svg){flex-shrink:0}
  .profile-components-column{position:sticky;top:12px;align-self:start;display:flex;flex-direction:column;gap:12px;min-width:0}.profile-components-column :global(.component-palette){position:static;max-height:calc(100dvh - 230px)}.game-context{display:grid;gap:8px;padding:14px;border:1px solid var(--line);border-radius:8px;background:var(--surface);font-size:var(--ui-text-size);color:var(--muted)}.game-context select{width:100%;min-width:0;padding:9px 12px;font-size:var(--ui-text-size);background:var(--input-bg);color:var(--text);border:1px solid var(--line);border-radius:5px;min-height:var(--ui-control-height);box-sizing:border-box}
  .profile-authoring{display:grid;grid-template-columns:236px minmax(0,1fr);align-items:start;gap:var(--ui-section-gap)}.profile-canvas-workspace{min-width:0}@media(max-width:1050px){.profile-authoring{grid-template-columns:minmax(0,1fr)}}
  .profile-title-button{display:inline-flex;align-items:center;gap:10px;max-width:100%;padding:0;background:transparent;color:inherit;font:inherit;letter-spacing:inherit;text-align:left}.profile-title-button span{min-width:0;overflow-wrap:anywhere}.profile-title-button :global(svg){flex-shrink:0;color:var(--muted);opacity:0;transition:opacity .15s}.profile-title-button:hover:enabled :global(svg),.profile-title-button:focus-visible :global(svg){opacity:1}.profile-name-input{width:100%;min-width:0;margin:0;padding:0 6px;font:inherit;letter-spacing:inherit;line-height:inherit;background:var(--input-bg);border:1px solid var(--line);border-radius:4px}.editor-save-actions{flex-shrink:0}@media(hover:none){.profile-title-button:enabled :global(svg){opacity:1}}
  .page-actions{display:flex;align-items:center;justify-content:flex-end;gap:18px;flex-wrap:wrap}.profile-tile.profile-active{border-color:var(--accent);background:var(--surface-raised)}.profile-tile.profile-muted{filter:grayscale(1);opacity:.6}.profile-tile.profile-muted:hover,.profile-tile.profile-muted:focus-within{filter:none;opacity:1}
  .profile-row-actions{position:relative;z-index:1;display:flex;align-items:center;justify-content:end;gap:6px;padding:0 16px 12px;}.profile-row-actions button{width:34px;height:34px;padding:0;border:1px solid var(--line);border-radius:5px;}.profile-row-actions button:hover:enabled{border-color:var(--accent);background:var(--surface-raised);}.profile-row-actions .activate-profile{width:auto;height:var(--ui-control-height);min-height:var(--ui-control-height);margin-right:auto;padding:0 10px;font-size:var(--ui-action-size);color:var(--accent);}.profile-row-actions .delete-profile{color:var(--danger,#e67979);}.profile-row-actions button:focus-visible{outline:2px solid var(--accent);outline-offset:2px;}

  h2{font-size:var(--ui-heading-size);}.editor-save-actions button{display:inline-flex;align-items:center;gap:8px;white-space:nowrap;font-size:var(--ui-action-size);}.list-tools{display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap;font-size:var(--ui-text-size);color:var(--muted);margin-bottom:12px;}.profile-list{display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,260px),1fr));gap:var(--ui-section-gap);list-style:none;padding:0;margin:0 0 var(--ui-section-gap);}.profile-tile{position:relative;display:flex;flex-direction:column;min-width:0;min-height:224px;border:1px solid var(--line);border-radius:9px;background:var(--surface);transition:border-color .15s,background .15s;}.profile-tile:hover{border-color:var(--accent);background:var(--surface-raised);}.profile-row{width:100%;flex:1;display:flex;flex-direction:column;align-items:stretch;gap:18px;background:transparent;color:var(--text);padding:var(--ui-panel-padding);text-align:left;border-radius:9px;}.profile-row::after{content:'';position:absolute;inset:0;border-radius:9px;}.profile-row:focus-visible{outline:none;}.profile-row:focus-visible::after{outline:2px solid var(--accent);outline-offset:2px;}.profile-tile-heading{display:flex;align-items:start;justify-content:space-between;gap:14px;}.profile-mark{display:grid;place-items:center;width:43px;height:43px;flex-shrink:0;background:var(--accent-bg);border-radius:9px;color:var(--accent);}.profile-copy{display:flex;align-items:center;gap:8px;min-width:0;}.profile-copy strong{min-width:0;font-size:var(--ui-heading-size);line-height:1.4;display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;}.built-in-badge{flex-shrink:0;font-size:9px;line-height:1.4;color:var(--muted);border:1px solid var(--line);border-radius:4px;padding:4px 6px;}.profile-badges{display:flex;gap:6px;flex-wrap:wrap;justify-content:end;min-width:0;}.profile-badges span{font-size:9px;line-height:1.4;color:var(--accent);border:1px solid var(--line);border-radius:4px;padding:5px 7px;}.empty-profiles{grid-column:1/-1;border:1px solid var(--line);border-radius:9px;background:var(--surface);padding:30px;color:var(--muted);font-size:var(--ui-text-size);}.workspace-error,.profile-diagnostics{border:1px solid #ad875440;color:#c9ab7b;background:#ad875408;border-radius:6px;padding:12px 15px;font-size:var(--ui-text-size);line-height:var(--ui-line-height);margin-bottom:16px;}.profile-diagnostics p{margin:0;}.editor-save-actions{display:flex;align-items:end;justify-content:flex-end;gap:10px;flex-wrap:wrap;max-width:100%;}.editor-save-actions .destructive-button{background:#b32b38;border-color:#cd4552;color:#fff}.editor-save-actions .destructive-button:hover:enabled{background:#98232e;border-color:#e35d69;color:#fff}.editor-confirmation{box-sizing:border-box;max-height:calc(100dvh - 40px);overflow:auto;position:fixed;z-index:30;left:50%;top:50%;transform:translate(-50%,-50%);max-width:460px;width:calc(100% - 40px);padding:26px;background:var(--surface);border:1px solid var(--line);border-radius:10px;box-shadow:0 20px 80px #0005;color:var(--text);margin:0;}.editor-confirmation::backdrop{background:#0009;}.editor-confirmation p{font-size:var(--ui-text-size);color:var(--muted);line-height:var(--ui-line-height);margin:15px 0 23px;}.editor-confirmation>div{display:flex;gap:10px;justify-content:end;flex-wrap:wrap;}.editor-confirmation button{font-size:var(--ui-action-size);}@media(max-width:1050px){.profile-components-column{position:static}.profile-components-column :global(.component-palette){max-height:360px}}@media(max-width:700px){.editor-save-actions{align-self:end;}.profile-row{gap:11px;padding:16px;}.profile-copy strong{display:block;}}
</style>

<script lang="ts">
  import type {Snippet} from 'svelte';
  import type {ProfileEndpoint,DeepReadonly} from './profiles';
  import Icon from './Icon.svelte';
  import type {CanvasNode} from './profile-canvas';
  import {signalLaneUnavailableReason,type SignalBundle,type SignalLane} from './profile-signal-overview';
  import type {ProfileBlockStatus} from './profile-block-status';
  import {processingSummary,PROCESSING_PRESETS} from './profile-processing';
  import {slide} from 'svelte/transition';
  let {bundle,nodes,nodeStatus,activeTransform=$bindable(''),close,transformSettings,insert,transfer,disconnect,routeEndpoint,sourceInputs,draftConnection,activeIncompleteRowId='',addConnection,addTransformInput,removeTransform,selectTransform,routeIssue,routeInfo,readOnly=false}:
    {bundle?:SignalBundle;nodes:CanvasNode[];nodeStatus?:(node:CanvasNode)=>ProfileBlockStatus;activeTransform?:string;close:()=>void;
      transformSettings?:Snippet<[CanvasNode]>;insert?:(id:string,before?:string)=>void;transfer?:(sourceLane:string,nodeId:string,targetLane:string,before:string|null)=>boolean|void;disconnect?:(id:string)=>void;routeEndpoint?:Snippet<[string,'from'|'to',DeepReadonly<ProfileEndpoint>]>;sourceInputs?:Snippet<[SignalLane]>;draftConnection?:Snippet;activeIncompleteRowId?:string;addConnection?:()=>void;addTransformInput?:(laneId:string,nodeId:string)=>void;removeTransform?:(id:string,laneId?:string)=>void;selectTransform?:(laneId:string,id:string)=>string|undefined;routeIssue?:(laneId:string)=>string;routeInfo?:(laneId:string)=>string;readOnly?:boolean}=$props();
  const dragType='application/x-osg-chain-transform';
  let dragged=$state<{laneId:string;nodeId:string}|null>(null),dropTarget=$state(''),dragError=$state(''),dragErrorLane=$state(''),selectedLaneId=$state('');
  function movable(node:CanvasNode){return !!transfer&&!readOnly&&node.processing?.inputs.length===1&&node.processing.outputs.length===1;}
  function startDrag(event:DragEvent,laneId:string,node:CanvasNode){
    if(!movable(node)||!event.dataTransfer){event.preventDefault();return;}
    dragged={laneId,nodeId:node.id};event.dataTransfer.setData(dragType,JSON.stringify(dragged));event.dataTransfer.effectAllowed='copyMove';dragError='';event.stopPropagation();
  }
  function over(event:DragEvent,laneId:string,before:string|null){
    if(readOnly||!transfer||!event.dataTransfer?.types.includes(dragType))return;
    event.preventDefault();event.stopPropagation();dropTarget=`${laneId}:${before??''}`;
    event.dataTransfer.dropEffect=dragged?.laneId===laneId?'move':'copy';
  }
  function drop(event:DragEvent,laneId:string,before:string|null){
    if(readOnly||!transfer||!event.dataTransfer?.types.includes(dragType))return;
    event.preventDefault();event.stopPropagation();
    dragErrorLane=laneId;
    try{const value=JSON.parse(event.dataTransfer.getData(dragType));if(typeof value.laneId!=='string'||typeof value.nodeId!=='string')throw Error('Choose a transformation from this chain editor.');
      if(transfer(value.laneId,value.nodeId,laneId,before)===false)dragError='This position has incompatible ports or branched inputs. Choose another position.';else{dragError='';activeTransform='';}
    }catch(error){dragError=error instanceof Error?error.message:String(error);}finally{dragged=null;dropTarget='';}
  }
  function moveKey(event:KeyboardEvent,lane:SignalLane,id:string){
    if(!event.altKey||!['ArrowLeft','ArrowRight'].includes(event.key)||readOnly||!transfer)return;
    event.preventDefault();event.stopPropagation();const index=lane.transforms.indexOf(id),to=event.key==='ArrowLeft'?index-1:index+2;
    if(to<0||index===lane.transforms.length-1&&event.key==='ArrowRight')return;
    dragErrorLane=lane.id;try{dragError=transfer(lane.id,id,lane.id,lane.transforms[to]??null)===false?'This position has incompatible ports or branched inputs. Choose another position.':'';}catch(error){dragError=error instanceof Error?error.message:String(error);}
  }
  const byId=$derived(new Map(nodes.map(node=>[node.id,node])));
  const selected=$derived(byId.get(activeTransform));
  const lanes=$derived(bundle?.lanes??[]);
  const sourceDevices=$derived.by(()=>{
    const ids=new Set(lanes.length?lanes.flatMap(lane=>lane.sources.map(source=>source.nodeId)):bundle?[bundle.binding.from.nodeId]:[]);
    const ordered=[...nodes.filter(node=>ids.has(node.id)).map(node=>node.id),...[...ids].filter(id=>!byId.has(id)).sort()];
    return ordered.map((id,index)=>({id,name:byId.get(id)?.name??id,number:index+1}));
  });
  const selectedLane=$derived(lanes.find(lane=>lane.id===selectedLaneId&&lane.transforms.includes(activeTransform))??lanes.find(lane=>lane.transforms.includes(activeTransform)));
  const transforms=$derived(nodes.filter(node=>node.processing));
  function port(id:string,portId:string){const node=byId.get(id);return [...(node?.resource?.ports??[]),...(node?.virtual?.ports??[]),...(node?.desktop?.ports??[])].find(port=>port.id===portId)?.name??portId;}
  function edit(id:string,laneId?:string){
    if(activeTransform===id&&(!laneId||selectedLane?.id===laneId)){activeTransform='';selectedLaneId='';return;}
    selectedLaneId=laneId??'';
    activeTransform=laneId&&selectTransform?selectTransform(laneId,id)??id:id;
  }
  function middlePress(event:PointerEvent){if(event.button===1){event.preventDefault();event.stopPropagation();}}
  function deleteOnMiddleClick(event:MouseEvent,id:string,laneId?:string){if(event.button!==1)return;event.preventDefault();event.stopPropagation();if(!readOnly)removeTransform?.(id,laneId);}
  function label(node:CanvasNode){const operation=node.processing!.operation;const kind=operation.kind==='builtin'?operation.rule.kind:operation.kind;return PROCESSING_PRESETS.find(([preset])=>preset===kind)?.[1]??kind.replaceAll('-',' ');}
</script>

{#snippet addButton(lane:SignalLane,before?:string)}{#if insert}<button class="insert-transform" title="Add transformation" aria-label={`Add transformation to ${port(lane.destination.nodeId,lane.destination.portId)}`} disabled={readOnly} onclick={()=>insert?.(lane.id,before)}><Icon name="plus" size={16}/></button>{/if}{/snippet}
{#snippet settingsPanel(node:CanvasNode)}<div class="lane-settings" data-transform-settings={node.id} transition:slide={{duration:140}}><fieldset disabled={readOnly}>{@render transformSettings!(node)}</fieldset></div>{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape dismisses this region from its child controls.) -->
{#if bundle}
<section class="signal-lanes" class:multi-source={sourceDevices.length>1} aria-label="Signal lanes" onkeydown={event=>{if(event.key==='Escape'){event.preventDefault();event.stopPropagation();close();}}}>
  <header><div class="source-devices">{#if sourceDevices.length>1}<h3 class="source-device">{#each sourceDevices as source (source.id)}<span class="source-device-row" data-source-id={source.id}><span class="source-number-badge" data-source-number={source.number}>{source.number}</span><span class="source-name" title={source.name}>{source.name}</span></span>{/each}</h3>{:else}<h3 class="source-device">{sourceDevices[0]?.name??''}</h3>{/if}</div><span class="connection-direction"><Icon name="arrow" size={24}/></span><h3 class="destination-device">{byId.get(bundle.binding.to.nodeId)?.name}</h3></header>
  <div class="overview-content">
    <div class="lane-scroll">
      <div class="lane-head"><span>Status</span><span>Source</span><span>Transform chain</span><span>Destination</span><span class="actions-heading">Actions</span></div>
      {#each lanes as lane (lane.id)}
        {@const issue=routeIssue?.(lane.id)||(dragErrorLane===lane.id?dragError:'')}
        {@const info=routeInfo?.(lane.id)}
        {@const unavailable=lane.id===activeIncompleteRowId?'':signalLaneUnavailableReason(lane,byId,nodeStatus)}
        <div class="signal-lane" class:route-unavailable={!!unavailable} class:incomplete-connection={lane.id===activeIncompleteRowId} data-lane-id={lane.id} aria-label={lane.id===activeIncompleteRowId?'Incomplete connection':undefined}>
          {#if lane.id===activeIncompleteRowId&&draftConnection}
          <span class="connection-warning-slot">{#if issue}<span class="route-error-icon" role="img" title={issue} aria-label={`Connection error: ${issue}`}><Icon name="alert" size={16}/></span>{:else if info}<span class="route-info-icon" role="img" title={info} aria-label={info}><Icon name="info" size={16}/></span>{/if}</span>{@render draftConnection()}
          {:else}
          <span class="connection-warning-slot">{#if issue}<span class="route-error-icon" role="img" title={issue} aria-label={`Connection error: ${issue}`}><Icon name="alert" size={16}/></span>{:else if unavailable}<span class="route-offline-icon" role="img" title={`Route inactive: ${unavailable}`} aria-label={`Route inactive: ${unavailable}`}><Icon name="unlink" size={16}/></span>{:else}<span class="route-valid-icon" role="img" title="Valid connection" aria-label="Valid connection"><Icon name="check" size={16}/></span>{/if}</span>
          <div class="lane-endpoint">{#if sourceInputs}{@render sourceInputs(lane)}{:else}
            {#each lane.sources as source (`${source.nodeId}/${source.portId}`)}<div data-endpoint-side="from">{#if routeEndpoint}{@render routeEndpoint(lane.id,'from',source)}{:else}<span class="fallback-source">{#if sourceDevices.length>1}{@const number=sourceDevices.find(device=>device.id===source.nodeId)?.number}<span class="source-number-badge" data-source-number={number}>{number}</span>{/if}<strong>{port(source.nodeId,source.portId)}</strong></span>{/if}</div>{/each}
            {#if addTransformInput}{#each lane.transforms as id (id)}{@const node=byId.get(id)}{@const kind=node?.processing?.operation.kind}
              {#if node?.processing&&(kind==='any'||kind==='all'||kind==='priority')}
                <button class="add-transform-input" type="button" aria-label={`Add input to ${node.name}`} disabled={readOnly||node.processing.inputs.length>=8} onclick={()=>addTransformInput?.(lane.id,node.id)}><Icon name="plus" size={14}/>Add</button>
              {/if}
            {/each}{/if}
          {/if}</div>
          <div class="lane-chain" role="group" aria-label={`Transform chain for ${port(lane.destination.nodeId,lane.destination.portId)}`}>
            <div class="chain-track">
            {#each lane.transforms as id,index (id)}{@const node=byId.get(id)}
              {#if node?.processing}
                <span class="chain-step">
                {#if index>0}<button class="chain-router" class:drop-target={dropTarget===`${lane.id}:${id}`} aria-label={`Drop transformation before ${node.name}`} title="Insert here, or drop to move within this row or copy from another row" disabled={readOnly} onclick={()=>insert?.(lane.id,id)} ondragover={event=>over(event,lane.id,id)} ondrop={event=>drop(event,lane.id,id)}><Icon name="arrow" size={16}/></button>{/if}
                <span class="transform-chip-wrap"><button class="transform-chip" class:active={activeTransform===id&&selectedLane?.id===lane.id} class:dragging={dragged?.nodeId===id&&dragged.laneId===lane.id} class:drop-target={dropTarget===`${lane.id}:${id}`} draggable={movable(node)} aria-pressed={activeTransform===id&&selectedLane?.id===lane.id} data-transform-id={id} title={`${node.name} · ${processingSummary(node.processing)}${movable(node)?' · Drag to move; drop in another row to copy. Alt + arrows moves within this chain.':''}${removeTransform&&!readOnly?' · Middle-click to delete.':''}`} onpointerdown={middlePress} onauxclick={event=>deleteOnMiddleClick(event,id,lane.id)} onclick={()=>edit(id,lane.id)} onkeydown={event=>moveKey(event,lane,id)} ondragstart={event=>startDrag(event,lane.id,node)} ondragend={()=>{dragged=null;dropTarget='';}} ondragover={event=>over(event,lane.id,id)} ondrop={event=>drop(event,lane.id,id)}><strong>{label(node)}</strong></button></span>
                </span>
              {/if}
            {:else}<span class="direct">Direct</span>{/each}
            {#if dragged}<button class="chain-router chain-end" class:drop-target={dropTarget===`${lane.id}:`} aria-label="Drop transformation at end of chain" title="Drop at end of chain" disabled={readOnly} ondragover={event=>over(event,lane.id,null)} ondrop={event=>drop(event,lane.id,null)}><Icon name="arrow" size={16}/></button>{/if}
            {@render addButton(lane)}
          </div></div>
          <div class="lane-endpoint"><div data-endpoint-side="to">{#if routeEndpoint}{@render routeEndpoint(lane.id,'to',lane.destination)}{:else}<strong>{port(lane.destination.nodeId,lane.destination.portId)}</strong>{/if}{#if info&&!issue}<span class="route-info-icon" role="img" title={info} aria-label={info}><Icon name="info" size={16}/></span>{/if}</div></div><div class="lane-actions">{#if disconnect}<button class="disconnect-route danger" aria-label={`Disconnect ${port(lane.destination.nodeId,lane.destination.portId)}`} title="Disconnect route" disabled={readOnly} onclick={()=>disconnect?.(lane.id)}><Icon name="trash" size={16}/></button>{/if}</div>
          {#if unavailable}<p class="route-unavailable-message">Inactive · {unavailable}</p>{/if}
          {/if}
        </div>
        {#if selected?.processing&&transformSettings&&selectedLane?.id===lane.id&&lane.transforms.includes(selected.id)}{@render settingsPanel(selected)}{/if}
      {/each}
      {#if draftConnection&&!lanes.some(lane=>lane.id===activeIncompleteRowId)}<div class="signal-lane pending-connection" aria-label="New connection draft">{@render draftConnection()}</div>{#if selected?.processing&&transforms.some(node=>node.id===selected.id)&&transformSettings}{@render settingsPanel(selected)}{/if}{/if}
      {#if addConnection}<div class="connection-footer">{#if !lanes.length&&!draftConnection}<p class="empty">No connections yet.</p>{/if}<button class="add-connection" type="button" disabled={readOnly} onclick={addConnection}><Icon name="plus" size={15}/>Add</button></div>{:else if !lanes.length&&!draftConnection}<p class="empty">No connections yet.</p>{/if}
    </div>
  </div>
</section>
{/if}

<style>
  .signal-lanes{background:var(--surface)}
  .route-info-icon{display:flex;flex:0 0 16px;color:var(--muted)}.lane-endpoint [data-endpoint-side="to"]{display:flex;align-items:center;gap:6px}.lane-endpoint [data-endpoint-side="to"] :global(.port-combobox){flex:1;min-width:0}.connection-warning-slot{display:grid;place-items:center;align-self:stretch;justify-self:stretch;min-height:28px;color:#d3a078}.connection-warning-slot>span{display:grid;place-items:center;line-height:0}
  .route-valid-icon{color:var(--accent)}
  .route-offline-icon,.route-unavailable-message{color:var(--muted)}.route-unavailable .lane-endpoint,.route-unavailable .lane-chain{opacity:.5;filter:grayscale(1)}
  .route-unavailable-message{grid-column:2/-1;margin:0;font-size:var(--ui-text-size);line-height:1.4}
  .add-transform-input{display:inline-flex;align-items:center;align-self:flex-start;gap:5px;min-height:24px;padding:2px 7px;border:1px solid var(--line);border-radius:4px;background:var(--surface-raised);color:var(--soft);font:inherit;font-size:var(--ui-text-size);cursor:pointer}.add-transform-input:hover:enabled{border-color:var(--accent);color:var(--text)}.add-transform-input:disabled{opacity:.45;cursor:default}
  .signal-lanes header{position:sticky;top:0;z-index:2;background:var(--surface);display:grid;grid-template-columns:minmax(0,1fr) 40px minmax(0,1fr);align-items:center;gap:16px;padding:10px 16px;border-bottom:1px solid var(--line)}
  .connection-direction{display:grid;place-items:center;color:var(--accent)}.destination-device{text-align:right}h3{margin:3px 0;font-size:15px}
  .fallback-source{display:flex;align-items:center;gap:6px}
  .source-devices{display:grid;gap:3px;min-width:0}.source-device{display:grid;gap:3px;min-width:0}.source-device-row{display:flex;align-items:center;gap:6px;min-width:0}.source-name{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .overview-content{display:grid;grid-template-columns:minmax(0,1fr)}.lane-scroll{max-height:340px;overflow:auto;min-width:0}.lane-head,.signal-lane{display:grid;grid-template-columns:36px minmax(110px,.8fr) minmax(280px,2.5fr) minmax(130px,.9fr) 48px;gap:16px;padding:5px 16px;box-sizing:border-box}
  .multi-source .lane-head,.multi-source .signal-lane{grid-template-columns:36px minmax(150px,1.1fr) minmax(280px,2.5fr) minmax(130px,.9fr) 48px}
  .lane-head{align-items:center;font-size:var(--ui-text-size);font-weight:700;color:var(--muted);border-bottom:1px solid var(--line)}.lane-head>span:first-child{text-align:center}.actions-heading{text-align:right}
  .signal-lane{align-items:center;min-height:44px;border-bottom:1px solid var(--line)}.lane-endpoint{display:flex;flex-direction:column;gap:3px;min-width:0}
  .lane-chain{display:flex;gap:6px;align-items:center;flex-wrap:wrap;min-width:0}.transform-chip-wrap{position:relative;display:inline-flex;flex:0 0 auto;min-width:0;max-width:100%}
  .transform-chip{box-sizing:border-box;background:color-mix(in srgb,#9b80d8 14%,var(--surface));border:1px solid color-mix(in srgb,#9b80d8 40%,var(--line));color:var(--text);border-radius:5px;padding:6px 8px;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:2px;max-width:165px;min-width:0;text-align:center;cursor:pointer}
  .transform-chip strong{font-size:12px;line-height:14px}
  .lane-chain .transform-chip{flex:0 0 84px;width:84px;max-width:100%;height:30px;padding:2px 6px}.lane-chain .transform-chip strong{font-size:11px;line-height:12px}.lane-chain .transform-chip strong{display:block;width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .transform-chip.active,.transform-chip:hover{border-color:#bfa1ff;background:color-mix(in srgb,#9b80d8 24%,var(--surface))}
  .insert-transform{display:grid;place-items:center;flex:0 0 24px;width:24px;height:24px;padding:0;background:transparent;border:1px solid var(--line);color:var(--accent);border-radius:4px;cursor:pointer}.insert-transform:disabled{opacity:.4;cursor:default}
  .chain-track{display:flex;flex-wrap:wrap;align-items:center;gap:6px;flex:1 1 auto;min-width:0}.chain-step{display:inline-flex;align-items:center;gap:6px;flex:0 0 auto;min-width:0;max-width:100%}.chain-router{display:grid;place-items:center;flex:0 0 20px;width:20px;height:28px;padding:0;border:0;background:transparent;color:var(--muted)}.chain-router:enabled{cursor:copy}.chain-router:disabled{opacity:.5}.transform-chip[draggable=true]{cursor:grab}.transform-chip.dragging{opacity:.35}.drop-target{outline:2px solid var(--accent);outline-offset:-2px}

  .direct{color:var(--muted);font-size:12px;font-style:italic}.lane-actions{display:flex;justify-self:end;justify-content:flex-end}
  .disconnect-route{display:grid;place-items:center;width:26px;height:26px;padding:0;border:1px solid #bc3441;border-radius:4px;background:#9b2430;color:#fff;cursor:pointer}.disconnect-route:hover:enabled{background:#b32b38;border-color:#e35d69}.disconnect-route:focus-visible{outline:2px solid #ff8993;outline-offset:2px}.disconnect-route:disabled{opacity:.4;cursor:default}
  .lane-settings{padding:8px 16px;background:var(--surface-raised);border-top:1px solid var(--line);border-bottom:1px solid var(--line);min-width:0}fieldset{border:0;padding:0;min-width:0;margin:0}.empty{padding:16px;color:var(--muted)}.connection-footer{display:flex;flex-direction:column;align-items:center;justify-content:center;padding:4px 16px}.add-connection{margin:6px 0;display:inline-flex;align-items:center;gap:6px;padding:6px 10px;border:1px solid var(--line);border-radius:5px;background:var(--surface-raised);color:var(--text);cursor:pointer}.add-connection:disabled{opacity:.45;cursor:default}.pending-connection{min-height:44px;align-items:center}.pending-connection :global(> *){min-width:0}
  .pending-connection :global(.draft-destination),.incomplete-connection :global(.draft-destination){display:contents}.pending-connection :global(.connection-warning-slot){align-self:stretch;justify-self:stretch;width:auto}
  @media(max-width:850px){.lane-head,.signal-lane{grid-template-columns:36px 110px minmax(260px,1fr) 130px 48px;min-width:780px}}
</style>

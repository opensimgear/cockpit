<script lang="ts">
  import {getContext,onDestroy,tick} from 'svelte';
  import Icon from '../Icon.svelte';
  import {CONTROL_CONNECTION_CONTEXT,mergeControlConnections,type ControlConnectionContext} from '../profile-control-connections';
  let {nodeId,controlId='',controlIds=[],inline=false}:{nodeId:string;controlId?:string;controlIds?:readonly string[];inline?:boolean}=$props();
  const context=getContext<ControlConnectionContext|undefined>(CONTROL_CONNECTION_CONTEXT);
  const links=$derived(mergeControlConnections([...(controlId?[controlId]:[]),...controlIds].map(id=>context?.lookup(nodeId,id))));
  const connected=$derived(!!(links.to.length||links.from.length));
  const description=$derived([links.to.length?`Connected to ${links.to.map(item=>`${item.nodeLabel} · ${item.portLabel}`).join(', ')}`:'',links.from.length?`Connected from ${links.from.map(item=>`${item.nodeLabel} · ${item.portLabel}`).join(', ')}`:''].filter(Boolean).join('; '));
  const tooltipId=$props.id();
  let anchor=$state<HTMLButtonElement>(),popup=$state<HTMLSpanElement>();
  let opened=$state(false),left=$state(0),top=$state(0);
  let hovered=false,popupHovered=false,focused=false,disposed=false,hideTimer:ReturnType<typeof setTimeout>|undefined;
  function clearHide(){if(hideTimer!==undefined)clearTimeout(hideTimer);hideTimer=undefined;}
  function hide(){clearHide();opened=false;if(popup?.matches(':popover-open'))popup.hidePopover();}
  function position(){
    if(!anchor||!popup)return;
    const target=anchor.getBoundingClientRect(),box=popup.getBoundingClientRect(),margin=8;
    left=Math.max(margin,Math.min(target.left,window.innerWidth-box.width-margin));
    top=Math.max(margin,target.bottom+8+box.height<=window.innerHeight-margin?target.bottom+8:target.top-box.height-8);
  }
  async function show(){
    clearHide();if(!connected||disposed)return;opened=true;await tick();
    if(!opened||disposed||!popup)return;
    if(!popup.matches(':popover-open'))popup.showPopover();position();
  }
  function leave(){clearHide();hideTimer=setTimeout(()=>{if(!hovered&&!popupHovered&&!focused)hide();},160);}
  function escape(event:KeyboardEvent){if(event.key==='Escape'){event.preventDefault();event.stopPropagation();focused=false;anchor?.blur();hide();}}
  $effect(()=>{if(!connected)hide();});
  $effect(()=>{
    void links;if(!opened)return;
    void tick().then(()=>{if(opened&&!disposed)position();});
    const scroll=(event:Event)=>{if(!(event.target instanceof Node)||!popup?.contains(event.target))position();};
    window.addEventListener('resize',position);document.addEventListener('scroll',scroll,true);document.addEventListener('keydown',escape,true);
    return()=>{window.removeEventListener('resize',position);document.removeEventListener('scroll',scroll,true);document.removeEventListener('keydown',escape,true);};
  });
  onDestroy(()=>{disposed=true;hide();});
</script>

{#if connected}
  <button type="button" class="connection-badge" class:inline data-control-connection={controlId||controlIds.join(',')} data-connection-node={nodeId}
    bind:this={anchor} aria-label={description} aria-describedby={tooltipId} title=""
    onpointerenter={()=>{hovered=true;void show();}} onpointerleave={()=>{hovered=false;leave();}}
    onfocus={()=>{focused=true;void show();}} onblur={()=>{focused=false;leave();}}
    onpointerdown={event=>event.stopPropagation()} onclick={event=>{event.stopPropagation();void show();}} onkeydown={escape}><span class="badge-icon" aria-hidden="true"><Icon name="link" size={12}/></span></button>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (Contain canvas gestures; the tooltip content has no click action.) -->
  <span class="connection-tooltip" popover="auto" ontoggle={event=>{if(event.newState==='closed')hide();}} role="tooltip" id={tooltipId} bind:this={popup} style:left={`${left}px`} style:top={`${top}px`}
    onpointerdown={event=>event.stopPropagation()} onclick={event=>event.stopPropagation()} onpointerenter={()=>{popupHovered=true;clearHide();}} onpointerleave={()=>{popupHovered=false;leave();}}>
    {#if links.to.length}<span class="tooltip-section"><strong>Connected to</strong>{#each links.to as item (`${item.nodeId}/${item.portId}`)}<span class="tooltip-row"><span class="block-label">{item.nodeLabel}</span><span class="port-label">{item.portLabel}</span></span>{/each}</span>{/if}
    {#if links.from.length}<span class="tooltip-section"><strong>Connected from</strong>{#each links.from as item (`${item.nodeId}/${item.portId}`)}<span class="tooltip-row"><span class="block-label">{item.nodeLabel}</span><span class="port-label">{item.portLabel}</span></span>{/each}</span>{/if}
  </span>
{/if}

<style>
  .connection-badge{position:absolute;top:-6px;right:-4px;z-index:2;display:grid;place-items:center;box-sizing:border-box;width:24px;height:24px;margin:0;padding:0;border:0;border-radius:4px;background:transparent;color:var(--accent);cursor:help;touch-action:manipulation}
  .badge-icon{display:grid;place-items:center;box-sizing:border-box;width:18px;height:18px;border:1px solid var(--accent);border-radius:5px;background:var(--surface);color:var(--accent);box-shadow:0 0 0 1px var(--surface);transform:scale(.75)}
  .connection-badge.inline{position:relative;inset:auto;flex:0 0 24px;place-items:center;vertical-align:middle}
  .connection-badge:hover .badge-icon,.connection-badge:focus-visible .badge-icon{background:var(--accent-bg);box-shadow:0 0 0 2px color-mix(in srgb,var(--accent) 25%,transparent)}
  .connection-badge:focus-visible{outline:2px solid var(--accent);outline-offset:1px}
  .connection-tooltip{position:fixed;inset:auto;margin:0;box-sizing:border-box;min-width:180px;width:max-content;max-width:min(340px,calc(100vw - 16px));max-height:min(340px,calc(100vh - 16px));overflow:auto;padding:12px;border:1px solid var(--line);border-radius:7px;background:var(--surface);color:var(--text);box-shadow:0 8px 28px #0006;font-size:var(--ui-text-size);line-height:var(--ui-line-height);white-space:normal;text-align:left;overflow-wrap:anywhere}
  .connection-tooltip:popover-open,.tooltip-section{display:grid;gap:10px}.tooltip-section>strong{color:var(--muted);font-weight:500}.tooltip-row{display:grid;gap:2px}.block-label{color:var(--soft);font-weight:570}.port-label{color:var(--muted)}
</style>

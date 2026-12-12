<script lang="ts">
  import { showDialog } from './dialog';
  import Button from './Button.svelte';
  import {onMount} from 'svelte';
  import {gatewayRequest,subscribeProfileCleanup} from './gateway';
  import {nativeProfileActivation,type NativeProfileActivation} from './profile-runtime';
  import type {DeepReadonly} from './profiles';
  import {observeProfileActivation} from './profile-activation-observation';
  import {NativeProfileActivationWindow,type ActivationWindowProgress} from './profile-activation-window';
  import {observeActivationWindow} from './activation-window-observation';
  import {ActivationProgressPresenter,ApplicationProfileProgress} from './activation-progress-presenter';
  let fallback=$state<ActivationWindowProgress|null>(null);
  async function cancel(activationId:string){
    try{return !!(await gatewayRequest({command:'profile_activation_cancel',activationId})).profileActivation?.cancelRequested;}
    catch{return false;}
  }

  // One application-wide owner also sees native automatic selection and game
  // launch while the Profiles page has never been opened.
  onMount(()=>{
    let applying=false,disposed=false;
    let pending:DeepReadonly<NativeProfileActivation>|null|undefined;
    const presenter=new ActivationProgressPresenter(new NativeProfileActivationWindow({observe:observeActivationWindow}),cancel,progress=>fallback=progress);
    const progress=new ApplicationProfileProgress(presenter,async activationId=>{
      const result=(await gatewayRequest({command:'profile_activation_status',activationId})).profileActivation;
      return result?nativeProfileActivation(result,activationId):null;
    });
    const unsubscribe=subscribeProfileCleanup(event=>{void progress.cleanup(event);});
    const apply=async()=>{
      if(applying||disposed)return;
      applying=true;
      try{
        while(!disposed&&pending!==undefined){
          const next=pending;
          pending=undefined;
          await progress.sync(next);
        }
      }finally{applying=false;}
    };
    const stop=observeProfileActivation(next=>{
      pending=next && next.origin!=='vehicle-switch' && ['succeeded','failed','cancelled'].includes(next.phase)?null:next;
      void apply().catch(()=>{});
    });
    return()=>{disposed=true;stop();unsubscribe();progress.dispose();};
  });
</script>

{#if fallback}<dialog aria-label="Profile operation progress" oncancel={event=>{event.preventDefault();if(fallback?.canCancel)void cancel(fallback.operationId);}} {@attach showDialog}>
  <p role="status">{fallback.message}</p>{#if fallback.canCancel || fallback.phase==='cancelling'}<Button disabled={!fallback.canCancel} onclick={()=>fallback?.canCancel&&cancel(fallback.operationId)}>{fallback.phase==='cancelling'?'Cancelling…':'Cancel'}</Button>{/if}
</dialog>{/if}
<style>
  dialog[open] { --dialog-width: 600px; display: flex; align-items: center; gap: 18px; padding: 16px 18px; }
  p { flex: 1; min-width: 0; margin: 0; color: var(--text); overflow-wrap: anywhere; }
  dialog :global(button) { flex-shrink: 0; }
</style>

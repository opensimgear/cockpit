<script lang="ts">
  import Button from './Button.svelte';
  import {gameCatalogue, type GameCommandName} from './games';
  import {gatewayRequest} from './gateway';
  let { gameId, disabled = false, send = gatewayRequest }: {
    gameId: string;
    disabled?: boolean;
    send?: (request: { command: GameCommandName; gameId: string }) => Promise<unknown>;
  } = $props();
  let busy=$state(false),error=$state('');
  const game=$derived($gameCatalogue.find(game=>game.id===gameId));
  const monitor=$derived(game?.processMonitor);
  const pending=$derived(monitor?.state==='starting'||monitor?.state==='checking');
  const ready=$derived(monitor?.state==='ready');
  async function request(command:GameCommandName){
    busy=true;error='';
    try{await send({command,gameId});}
    catch(reason){error=reason instanceof Error?reason.message:String(reason);}
    finally{busy=false;}
  }
</script>

{#if game && (game.provider==='x-plane' || monitor)}
  <section class="process-monitor" aria-label="Process monitoring">
    <div><h3>Process monitoring</h3><p role="status">{monitor?.message??'Start the game to prepare native process monitoring.'}</p></div>
    {#if pending||ready}
      <Button icon={pending?'close':'stop'} disabled={busy} onclick={()=>request('game_process_monitor_cancel')}>{pending?'Cancel':'Stop'}</Button>
    {:else}
      <Button icon="check" disabled={busy||disabled||!game.installed||game.processMonitoringSupported===false} onclick={()=>request('game_process_monitor_enable')}>Allow</Button>
    {/if}
    {#if error}<p class="monitor-error" role="alert">{error}</p>{/if}
    {#if monitor?.state==='needs-permission'||monitor?.state==='failed'}
      <p class="monitor-help">Telemetry uses Windows process events to detect competing simulator instances. Automatic game detection can still use its one-second fallback. Allow may open a Windows permission prompt. Monitoring ends with the game or Cockpit.</p>
    {/if}
    {#if monitor?.state==='failed'&&monitor.details}<details><summary>Details</summary><p>{monitor.details}</p></details>{/if}
  </section>
{/if}

<style>
  .process-monitor{display:flex;align-items:center;gap:12px;flex-wrap:wrap;border-top:1px solid var(--line);padding-top:14px;margin-top:14px}
  .process-monitor>div{flex:1;min-width:180px}.process-monitor h3{font-size:var(--ui-text-size);margin:0}
  .process-monitor p{font-size:var(--ui-text-size);color:var(--muted);line-height:var(--ui-line-height);margin:6px 0 0}
  .process-monitor .monitor-error{color:var(--danger);flex-basis:100%}.monitor-help{flex-basis:100%}
  details{flex-basis:100%;font-size:var(--ui-text-size);color:var(--muted)}
</style>

<script lang="ts">
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';
  import { notifications, dismissNotification, expireElapsedNotifications, pauseNotification, resumeNotification } from './notifications';
</script>

<svelte:document onvisibilitychange={() => { if (!document.hidden) expireElapsedNotifications(); }} />

<div class="notifications" role="region" aria-label="Notifications">
  {#each $notifications as notification (notification.id)}
    <div class="toast" class:error={notification.kind === 'error'} class:warning={notification.kind === 'warning'} role={notification.kind !== 'info' ? 'alert' : 'status'}
      onpointerenter={() => pauseNotification(notification.id)} onpointerleave={() => resumeNotification(notification.id)}
      onfocusin={() => pauseNotification(notification.id,'focus')}
      onfocusout={event => { if (!(event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) resumeNotification(notification.id,'focus'); }}>
      <Icon name={notification.kind !== 'info' ? 'alert' : 'check'} size={19} />
      <p>{notification.message}</p>
      <Button variant="icon" icon="close" iconSize={16} aria-label="Dismiss notification" onclick={() => dismissNotification(notification.id)} />
      <div class="toast-countdown" aria-hidden="true">{#key notification.timerVersion}<span class="toast-countdown-fill" style:--countdown-start={notification.remainingMs/notification.durationMs} style:animation-duration={`${notification.remainingMs}ms`} style:animation-play-state={notification.paused?'paused':'running'}></span>{/key}</div>
    </div>
  {/each}
</div>

<style>
  .notifications{position:fixed;right:24px;bottom:24px;z-index:10000;display:flex;flex-direction:column;gap:10px;width:min(400px,calc(100vw - 32px));pointer-events:none}
  .toast{--toast-accent:var(--accent);position:relative;right:auto;bottom:auto;left:auto;max-width:none;pointer-events:auto;display:flex;align-items:flex-start;gap:12px;padding:16px;border:1px solid var(--line,#344452);border-left:3px solid var(--toast-accent);border-radius:9px;background:var(--surface-raised,#14212c);color:var(--text,#e1eaf0);box-shadow:0 8px 30px #0005;animation:appear .15s ease-out;overflow:hidden}
  .toast.warning{--toast-accent:var(--warning)}.toast.error{--toast-accent:var(--danger)}.toast p{flex:1;margin:0;font-size:var(--ui-text-size);line-height:var(--ui-line-height);overflow-wrap:anywhere}
  .toast-countdown{position:absolute;bottom:0;left:0;right:0;height:2px;background:#ffffff14;pointer-events:none}.toast-countdown-fill{display:block;width:100%;height:100%;background:var(--toast-accent);transform-origin:left;animation-name:countdown;animation-timing-function:linear;animation-fill-mode:forwards}
  @keyframes countdown{from{transform:scaleX(var(--countdown-start))}to{transform:scaleX(0)}}
  @keyframes appear{from{opacity:0;transform:translateY(8px)}to{opacity:1;transform:translateY(0)}}
  @media(prefers-reduced-motion:reduce){.toast{animation:none}}@media(max-width:600px){.notifications{right:16px;bottom:16px}}
  :global(.cockpit:has(#assistant-drawer-toggle[aria-expanded="false"])) > .notifications {
    bottom: calc(var(--assistant-dock-height) + 16px);
  }
  :global(.cockpit:has(#assistant-drawer-toggle[aria-expanded="true"])) > .notifications:has(.toast) {
    position: relative;
    inset: auto;
    align-self: flex-end;
    flex-shrink: 0;
    margin: 12px 16px 8px;
    max-height: min(28dvh, 12rem);
    overflow-y: auto;
    pointer-events: auto;
  }
  .toast p { min-width: 0; overflow-wrap: anywhere; }
</style>

<script lang="ts">
  import Button from '../Button.svelte';
  import Icon from '../Icon.svelte';
  import type { AssistantPageContext } from './page-context';

  type PermissionMode = 'ask' | 'auto' | 'yolo';

  let { draft = $bindable(''), input = $bindable(), permissionMode, permissionReady, changePermissionMode,
    pageContext, active, canSend, canStop, promptError, status, send, stop }: {
    draft?: string;
    input?: HTMLTextAreaElement;
    permissionMode: PermissionMode;
    permissionReady: boolean;
    changePermissionMode: (mode: PermissionMode) => void;
    pageContext?: AssistantPageContext | null;
    active: boolean;
    canSend: boolean;
    canStop: boolean;
    promptError: string;
    status: string;
    send: () => void;
    stop: () => void;
  } = $props();

  const permissions = {
    ask: { icon: 'lock', description: 'Ask for approval before every change.' },
    auto: { icon: 'wand', description: 'Allow ordinary changes and use the Auto model to flag potentially destructive actions.' },
    yolo: { icon: 'rocket', description: 'Allow changes, including deletions, automatically. Pairing, access changes and system permissions still need your approval.' },
  };
  const permission = $derived(permissions[permissionMode]);

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (active && canStop) stop();
    else if (!active && canSend) send();
  }

  function handleEnter(event: KeyboardEvent) {
    if (event.key !== 'Enter' || event.shiftKey || event.isComposing
      || event.ctrlKey || event.metaKey || event.altKey) return;
    event.preventDefault();
    if (!event.repeat && canSend) send();
  }

  function choosePermission(event: Event & { currentTarget: HTMLSelectElement }) {
    const selected = event.currentTarget.value;
    event.currentTarget.value = permissionMode;
    if (selected === 'ask' || selected === 'auto' || selected === 'yolo') changePermissionMode(selected);
  }
</script>

<form class="composer" onsubmit={submit}>
  <textarea id="assistant-draft" class="text-input" bind:this={input} bind:value={draft}
    rows="2" placeholder="How can I help?" aria-label="Message" onkeydown={handleEnter}
    aria-invalid={!!promptError} aria-describedby={promptError ? 'assistant-prompt-error' : undefined}></textarea>
  {#if promptError}<p id="assistant-prompt-error" class="error">{promptError}</p>{/if}
  <div class="composer-actions">
    <label class="permissions">
      <Icon name={permission.icon} size={13} class="permission-icon" />
      <select class="compact-field" aria-label="Assistant permissions" aria-describedby="assistant-permissions-description"
        title={permission.description} disabled={active || !permissionReady}
        value={permissionMode} onchange={choosePermission}>
        <option value="ask"><Icon name="lock" size={13} />Ask</option>
        <option value="auto"><Icon name="wand" size={13} />Auto</option>
        <option value="yolo"><Icon name="rocket" size={13} />Yolo</option>
      </select>
    </label>
    <span id="assistant-permissions-description" class="sr-only">{permission.description}</span>
    {#if pageContext}
      <span class="page-context" title={`Current page: ${pageContext.label}`}>
        <Icon name="panel" size={14} /><span>{pageContext.label}</span>
      </span>
    {/if}
    <span class="sr-only" role="status">{status}</span>
    <Button id="assistant-submit" variant="primary" icon={active ? 'stop' : 'send'} compact type="submit"
      disabled={active ? !canStop : !canSend}>
      {active ? 'Stop' : 'Send'}
    </Button>
  </div>
</form>

<style>
  .composer { padding: 10px 12px; border-top: 1px solid var(--line); display: grid; gap: 8px; }
  textarea { width: 100%; min-width: 0; max-height: 126px; resize: vertical; padding: 8px 10px; font-family: inherit; line-height: var(--ui-line-height); }
  .composer-actions { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .permissions { position: relative; display: inline-grid; flex-shrink: 0; color: var(--soft); }
  .permissions :global(.permission-icon) { position: absolute; inset-inline-start: 7px; inset-block-start: 50%; translate: 0 -50%; pointer-events: none; }
  .permissions option { align-items: center; gap: 7px; }
  .permissions option :global(svg) { flex-shrink: 0; }
  select { width: 96px; padding-inline-start: 25px; }
  .page-context { min-width: 0; display: inline-flex; align-items: center; gap: 5px; font-size: var(--ui-text-size); color: var(--soft); }
  .page-context :global(svg) { flex-shrink: 0; }
  .page-context span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .composer-actions :global(.primary-button) { margin-left: auto; flex-shrink: 0; }
  .error { margin: 0; color: var(--danger, #e5b19b); font-size: var(--ui-text-size); }
  .sr-only { position: absolute; width: 1px; height: 1px; padding: 0; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>

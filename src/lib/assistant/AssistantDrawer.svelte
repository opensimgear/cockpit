<script lang="ts">
  import Button from '../Button.svelte';
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import Icon from '../Icon.svelte';
  import AssistantComposer from './AssistantComposer.svelte';
  import AssistantMarkdown from './AssistantMarkdown.svelte';
  import AssistantToolCalls from './AssistantToolCalls.svelte';
  import { uiPreference } from '../persistence/ui-preferences';
  import type { AssistantPageContext } from './page-context';
  import { observeAssistantConnection, type AssistantConnection } from './connection';
  import { receiptPhase, scopedApprovalState, type ApprovalIdentity, type ApprovalReceipt, type ApprovalState, type PendingApproval } from './approval-state';

  let { openProfile, pageContext, getPageContext }: {
    openProfile?: (profileId: string) => Promise<'opened' | 'cancelled' | 'unavailable'>;
    pageContext?: AssistantPageContext | null;
    getPageContext?: () => AssistantPageContext | null;
  } = $props();
  type Operation = { tool: string; operationId: string | null; state: string };
  type Answer = { text: string; operations: Operation[]; error?: string };
  type Turn = Answer & {
    requestId: string;
    prompt: string;
    shortened: boolean;
    outcome: 'completed' | 'stopped' | 'failed';
    failure?: string;
  };
  type Progress = {
    requestId: string;
    sequence: number;
  } & ({ kind: 'round-started' } | { kind: 'text'; text: string }
    | { kind: 'tool-started'; tool: string }
    | { kind: 'tool-finished'; tool: string; state: string; operationId?: string });
  const nativeStop = 'The local assistant turn stopped.';
  let connection = $state<AssistantConnection | null>(null);
  const native = isTauri();
  const toolCalls = uiPreference('assistant-tool-calls');
  const permissionMode = uiPreference('assistant-permission-mode');
  const encoder = new TextEncoder();
  let open = $state(false);
  let draft = $state('');
  let turns = $state<Turn[]>([]);
  let pendingPrompt = $state('');
  let requestId = $state<string | null>(null);
  let lastRunId: string | null = null;
  let stopping = $state(false);
  let openingProfile = $state(false);
  let resetting = $state(false);
  let streamingText = $state('');
  let toolProgress = $state<Operation[]>([]);
  let progressStopped = $state(false);
  let error = $state('');
  let toggleButton: HTMLButtonElement | undefined = $state();
  let composer: HTMLTextAreaElement | undefined = $state();
  let drawer: HTMLElement | undefined = $state();
  let transcript: HTMLDivElement | undefined = $state();
  let generation = 0;
  let disposed = false;
  let previousSelectionRevision: number | undefined;
  let previousConnectionRevision: number | undefined;
  let previousProvider: AssistantConnection['provider'] | undefined;
  let pendingApproval = $state<PendingApproval | null>(null);
  let observedOperations = $state<(ApprovalIdentity & { tool: string })[]>([]);
  let approvalReceipts = $state<ApprovalReceipt[]>([]);
  let approvalSequence = 0;
  let unlistenApproval: UnlistenFn | undefined;
  const approvalRequestIds = $derived([...new Set([...turns.map(turn => turn.requestId), ...(requestId ? [requestId] : [])])].slice(-12));
  const approvalOperations = $derived.by(() => {
    const identities: ApprovalIdentity[] = [];
    for (const turn of [...turns, ...(requestId ? [{ requestId, operations: toolProgress }] : [])]) {
      for (const operation of turn.operations) {
        if (operation.operationId) identities.push({ requestId: turn.requestId, operationId: operation.operationId });
      }
    }
    for (const { requestId, operationId } of observedOperations) identities.push({ requestId, operationId });
    return identities.filter((identity, index) => approvalRequestIds.includes(identity.requestId)
      && identities.findIndex(item => item.requestId === identity.requestId && item.operationId === identity.operationId) === index).slice(-128);
  });
  const approvalScope = $derived(JSON.stringify({ requestIds: approvalRequestIds, operations: approvalOperations }));
  const promptError = $derived(encoder.encode(draft.trim()).length > 8192 ? 'Keep your prompt within 8,192 bytes.' : '');
  const permissionReady = $derived($permissionMode.ready && !$permissionMode.busy);
  const canAsk = $derived(native && permissionReady && !!connection?.ready && connection.provider !== 'off'
    && !!draft.trim() && !promptError && !requestId && !stopping && !resetting);
  const status = $derived(resetting ? 'Starting new conversation…' : stopping || (requestId && progressStopped) ? 'Stopping…'
    : requestId ? 'Working…' : turns.at(-1)?.outcome === 'stopped' ? 'Stopped.'
    : turns.length ? 'Ready for your next message.' : 'Ready.');
  const errorMessage = (cause: unknown) => cause instanceof Error ? cause.message : String(cause);

  async function showProfile(profileId: string) {
    if (!openProfile || openingProfile) return;
    openingProfile = true;
    const runGeneration = generation;
    error = '';
    try {
      const result = await openProfile(profileId);
      if (disposed || generation !== runGeneration) return;
      if (result === 'opened') await setOpen(false);
      else if (result === 'unavailable') error = 'This saved profile is no longer available.';
    } finally {
      openingProfile = false;
    }
  }

  function visibleOperations(id: string, operations: Operation[]): Operation[] {
    return [...operations, ...observedOperations.filter(operation => operation.requestId === id
      && !operations.some(item => item.operationId === operation.operationId))
      .map(operation => ({ tool: operation.tool, operationId: operation.operationId,
        state: pendingApproval?.requestId === id && pendingApproval.operationId === operation.operationId
          ? 'awaiting_approval' : 'Status unavailable' }))].slice(-128);
  }

  function operationRows(id: string, operations: Operation[]) {
    return visibleOperations(id, operations).map(operation => {
      const state = receiptPhase(id, operation.operationId, approvalReceipts) ?? operation.state;
      const receipt = state === 'completed' ? approvalReceipts.find(receipt =>
        receipt.requestId === id && receipt.operationId === operation.operationId) : undefined;
      return { ...operation, state, profileId: receipt?.profileId ?? undefined };
    });
  }

  async function refreshApproval() {
    const sequence = ++approvalSequence;
    const runGeneration = generation;
    const scope = approvalScope;
    const { requestIds, operations } = JSON.parse(scope) as { requestIds: string[]; operations: ApprovalIdentity[] };
    if (!native || disposed || !requestIds.length) { pendingApproval = null; return; }
    try {
      const response = await invoke<ApprovalState>('mcp_assistant_approval_state', { requestIds, operations });
      if (disposed || generation !== runGeneration || sequence !== approvalSequence || scope !== approvalScope) return;
      const state = scopedApprovalState(response, requestIds, operations);
      pendingApproval = state.pending;
      if (state.pending) {
        const pending = state.pending;
        if (!observedOperations.some(item => item.requestId === pending.requestId && item.operationId === pending.operationId)) {
          observedOperations = [...observedOperations.filter(item => requestIds.includes(item.requestId)),
            { requestId: pending.requestId, operationId: pending.operationId, tool: pending.title }].slice(-128);
        }
      }
      approvalReceipts = state.receipts;
    } catch {
      if (!disposed && generation === runGeneration && sequence === approvalSequence) pendingApproval = null;
    }
  }

  $effect(() => {
    approvalScope;
    untrack(() => { void refreshApproval(); });
  });

  function boundedText(text: string): string {
    let bytes = 0;
    let result = '';
    for (const character of text) {
      bytes += encoder.encode(character).length;
      if (bytes > 8192) break;
      result += character;
    }
    return result;
  }

  function conversationHistory() {
    const history: { prompt: string; text: string }[] = [];
    let bytes = 0;
    for (const turn of [...turns].reverse()) {
      if (turn.outcome !== 'completed' || !turn.text.trim()) continue;
      const size = encoder.encode(turn.prompt).length + encoder.encode(turn.text).length;
      if (bytes + size > 65536) break;
      history.unshift({ prompt: turn.prompt, text: turn.text });
      bytes += size;
    }
    return history;
  }

  function clearConversation() {
    generation += 1;
    approvalSequence += 1;
    pendingApproval = null;
    observedOperations = [];
    approvalReceipts = [];
    requestId = null;
    lastRunId = null;
    turns = [];
    pendingPrompt = '';
    draft = '';
    stopping = false;
    resetting = false;
    streamingText = '';
    toolProgress = [];
    progressStopped = false;
    error = '';
  }

  $effect(() => {
    const selectionRevision = connection?.selectionRevision;
    const connectionRevision = connection?.connectionRevision;
    const provider = connection?.provider;
    if (selectionRevision !== previousSelectionRevision
        || connectionRevision !== previousConnectionRevision
        || provider !== previousProvider) {
      previousSelectionRevision = selectionRevision;
      previousConnectionRevision = connectionRevision;
      previousProvider = provider;
      // Saving a connection retires native requests. Forget every local result too.
      untrack(clearConversation);
      if (!connection?.ready) open = false;
    }
  });

  async function setOpen(value: boolean) {
    open = value;
    await tick();
    if (disposed || open !== value) return;
    if (value) {
      (composer ?? transcript)?.focus({ preventScroll: true });
    }
    else toggleButton?.focus();
  }

  async function changePermissionMode(mode: 'ask' | 'auto' | 'yolo') {
    if (!permissionReady || requestId || mode === $permissionMode.value) return;
    error = '';
    try { await permissionMode.save(mode); }
    catch (cause) { if (!disposed) error = errorMessage(cause); }
  }

  function keydown(event: KeyboardEvent) {
    const target = event.target;
    if (event.key === 'Escape' && open && target instanceof Node
        && (target === toggleButton || drawer?.contains(target))) {
      event.preventDefault();
      void setOpen(false);
    }
  }

  function scrollToLatest() {
    if (transcript) transcript.scrollTop = transcript.scrollHeight;
  }

  $effect.pre(() => {
    turns; pendingPrompt; requestId; streamingText; toolProgress; pendingApproval; error;
    observedOperations; approvalReceipts;
    const region = transcript;
    if (!region) return;
    const { scrollHeight, scrollTop, clientHeight } = region;
    if (scrollHeight - scrollTop - clientHeight > 8) return;
    void tick().then(() => {
      if (transcript === region && region.scrollTop >= scrollTop - 1) scrollToLatest();
    });
  });

  function settleTurn(turn: Turn) {
    turns = [...turns, turn].slice(-12);
    pendingPrompt = '';
  }

  function completedOperations(operations: Operation[]) {
    const authoritative = new Map(operations.flatMap(operation =>
      operation.operationId ? [[operation.operationId, operation] as const] : []));
    const activity = toolProgress.map(operation => {
      if (!operation.operationId) return operation;
      const saved = authoritative.get(operation.operationId);
      if (!saved) return operation;
      authoritative.delete(operation.operationId);
      return saved;
    });
    const untracked = operations.filter(operation => !operation.operationId
      && !activity.some(item => item.tool === operation.tool && !item.operationId));
    return [...activity, ...authoritative.values(), ...untracked].slice(-64);
  }

  async function ask() {
    if (!canAsk || !connection) return;
    const selectedConnection = connection;
    if (!selectedConnection.ready || selectedConnection.provider === 'off') return;
    const id = crypto.randomUUID();
    const runGeneration = generation;
    const prompt = draft.trim();
    const history = conversationHistory();
    const currentPage = getPageContext ? getPageContext() : pageContext;
    turns = turns.slice(-11);
    requestId = id;
    lastRunId = id;
    pendingPrompt = prompt;
    draft = '';
    streamingText = '';
    toolProgress = [];
    progressStopped = false;
    error = '';
    void tick().then(scrollToLatest);
    try {
      let lastSequence = -1;
      const progress = new Channel<Progress>(event => {
        if (disposed || runGeneration !== generation || requestId !== id || progressStopped
            || event.requestId !== id || !Number.isSafeInteger(event.sequence)
            || event.sequence <= lastSequence || event.sequence < 0) return;
        lastSequence = event.sequence;
        if (event.kind === 'round-started') streamingText = '';
        else if (event.kind === 'text') streamingText = boundedText(event.text);
        else if (event.kind === 'tool-started') {
          toolProgress = [...toolProgress, { tool: event.tool.slice(0, 256), state: 'running', operationId: null }].slice(-64);
        } else if (event.kind === 'tool-finished') {
          const tool = event.tool.slice(0, 256);
          const operation = { tool, state: event.state.slice(0, 256), operationId: event.operationId?.slice(0, 256) ?? null };
          let index = toolProgress.length - 1;
          while (index >= 0 && (toolProgress[index].tool !== tool || toolProgress[index].state !== 'running')) index -= 1;
          toolProgress = index < 0 ? [...toolProgress, operation].slice(-64)
            : toolProgress.map((item, position) => position === index ? operation : item);
        }
      });
      const result = await invoke<Answer>('mcp_assistant_ask', {
        requestId: id,
        selectionRevision: selectedConnection.selectionRevision,
        modelRevision: selectedConnection.modelRevision,
        expectedRevision: selectedConnection.connectionRevision,
        prompt,
        history,
        permissionMode: $permissionMode.value,
        pageContext: currentPage ?? undefined,
        progress,
      });
      if (disposed || runGeneration !== generation || requestId !== id) return;
      const outcome = result.error === nativeStop ? 'stopped' : result.error ? 'failed' : 'completed';
      const text = outcome === 'completed' ? boundedText(result.text) : streamingText;
      settleTurn({ requestId: id, prompt, text, operations: completedOperations(result.operations),
        shortened: outcome === 'completed' && text !== result.text, outcome, failure: result.error });
    } catch (cause) {
      if (!disposed && runGeneration === generation && requestId === id) {
        const failure = errorMessage(cause);
        const outcome = failure === nativeStop ? 'stopped' : 'failed';
        settleTurn({ requestId: id, prompt, text: streamingText, operations: toolProgress,
          shortened: false, outcome, failure });
      }
    } finally {
      if (!disposed && runGeneration === generation && requestId === id) {
        requestId = null;
        streamingText = '';
        toolProgress = [];
        void refreshApproval();
      }
    }
  }

  async function stop() {
    const id = requestId;
    const runGeneration = generation;
    if (!id || stopping || progressStopped) return;
    stopping = true;
    progressStopped = true;
    error = '';
    try {
      const cancelled = await invoke<boolean>('mcp_assistant_stop', { requestId: id });
      if (disposed || runGeneration !== generation || lastRunId !== id) return;
      // Let the ask settle: a stopped request can still return committed receipts.
      void refreshApproval();
      if (requestId === id && !cancelled) progressStopped = false;
    } catch (cause) {
      if (!disposed && runGeneration === generation && lastRunId === id) {
        if (requestId === id) progressStopped = false;
        error = errorMessage(cause);
      }
    } finally {
      if (!disposed && lastRunId === id) stopping = false;
    }
  }

  async function newConversation() {
    const id = lastRunId;
    clearConversation();
    const resetGeneration = generation;
    resetting = !!id;
    try {
      // A completed run can still own pending native approvals.
      if (id) await invoke('mcp_assistant_stop', { requestId: id });
    } catch (cause) {
      if (!disposed && generation === resetGeneration) error = errorMessage(cause);
    } finally {
      if (!disposed && generation === resetGeneration) {
        resetting = false;
        await tick();
        if (open) composer?.focus();
      }
    }
  }

  onMount(() => observeAssistantConnection(current => { connection = current; }));

  onMount(() => {
    if (!native) return;
    void listen('assistant-approval-changed', () => { void refreshApproval(); }).then(stop => {
      if (disposed) stop();
      else { unlistenApproval = stop; void refreshApproval(); }
    }).catch(() => {});
  });

  onDestroy(() => {
    disposed = true;
    approvalSequence += 1;
    unlistenApproval?.();
    if (lastRunId) void invoke('mcp_assistant_stop', { requestId: lastRunId }).catch(() => {});
  });
</script>

<svelte:window onkeydown={keydown} />

{#if connection && connection.provider !== 'off'}
  <div class="assistant-dock">
    <button id="assistant-drawer-toggle" class="dock-toggle" bind:this={toggleButton} type="button" aria-expanded={open} aria-controls="assistant-drawer" onclick={() => { void setOpen(!open); }}>
      <Icon name="command" size={16} /><strong>Assistant</strong><span class="dock-status">{connection.ready ? (pendingApproval ? 'Waiting for approval' : requestId ? 'Working…' : connection.model) : 'Setup required'}</span><span class:expanded={open} class="dock-chevron"><Icon name="chevron" size={14} /></span>
    </button>
  </div>
  <section id="assistant-drawer" bind:this={drawer} class:open class="assistant-drawer" aria-label="Local assistant" inert={!open} aria-hidden={!open}>
    <header>
      <div class="heading"><h2>Assistant</h2><p>ACP · {connection.ready ? connection.model : 'Setup required'}</p></div>
      <div class="header-actions">
        {#if connection.ready}<Button icon="plus" id="assistant-new-conversation" disabled={resetting} onclick={() => { void newConversation(); }}>New conversation</Button>{/if}
      </div>
    </header>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users can scroll conversation history.) -->
    <div class="conversation" bind:this={transcript} role="region" aria-label="Conversation" tabindex="0">
      {#if !connection.ready}<p class="empty">Install and sign in to the selected ACP adapter in Settings → AI integration.</p>
      {:else if !turns.length && !pendingPrompt}<p class="empty">Ask about your Cockpit or request a change. Native actions use Cockpit's approval controls.</p>{/if}
      {#each turns as turn (turn.requestId)}
        <article class="turn" data-turn-outcome={turn.outcome}>
          <div class="user-message"><h3>You</h3><p>{turn.prompt}</p></div>
          <div aria-label="Assistant response">
            <h3>Assistant</h3>
            {#if turn.text}<AssistantMarkdown text={turn.text} />{/if}
            {#if turn.outcome === 'stopped'}<p class="shortened">Stopped. Any completed native actions are listed below.</p>{/if}
            {#if turn.outcome === 'failed'}<p class="error" role="alert">Turn failed. {turn.failure}</p>{/if}
            {#if turn.shortened}<p class="shortened">Response shortened to fit the conversation limit.</p>{/if}
          </div>
          <AssistantToolCalls operations={operationRows(turn.requestId, turn.operations)}
            showCalls={$toolCalls.value} openProfile={openProfile ? profileId => { void showProfile(profileId); } : undefined} {openingProfile} />
        </article>
      {/each}
      {#if pendingPrompt}<div class="user-message pending"><h3>You</h3><p>{pendingPrompt}</p></div>{/if}
      {#if requestId}
        <section class="turn" aria-label="Assistant progress" aria-live="off">
          <div><h3>Assistant</h3><AssistantMarkdown id="assistant-streaming-text" text={streamingText} /></div>
          <div id="assistant-tool-progress">
            <AssistantToolCalls operations={operationRows(requestId, toolProgress)}
              showCalls={$toolCalls.value} openProfile={openProfile ? profileId => { void showProfile(profileId); } : undefined} {openingProfile} />
          </div>
        </section>
      {/if}
      {#if pendingApproval}
        <section id="assistant-pending-approval" class="receipts pending-approval" aria-label="Pending native approval" role="status">
          <h3>{pendingApproval.title}</h3><p>{pendingApproval.summary}</p>
          <p class="shortened">Awaiting approval in Cockpit's review dialog.</p>
        </section>
      {/if}
      {#if error}<p class="error" role="alert">{error}</p>{/if}
    </div>
    {#if connection.ready}
      <AssistantComposer bind:draft bind:input={composer} permissionMode={$permissionMode.value}
        {permissionReady} {changePermissionMode} {pageContext}
        active={!!requestId} canSend={canAsk} canStop={!!requestId && !stopping && !progressStopped}
        {promptError} status={!native ? 'Open the Cockpit desktop app to ask.' :
          !$permissionMode.ready ? ($permissionMode.error || 'Loading Assistant permissions…') : status}
        send={() => { void ask(); }} stop={() => { void stop(); }} />
    {/if}
  </section>
{/if}

<style>
  .assistant-dock { flex: 0 0 auto; border-top: 1px solid #2e3948; background: #14191f; z-index: 20; }
  .dock-toggle { display: flex; align-items: center; gap: 8px; width: 100%; min-height: calc(var(--assistant-dock-height) - 1px); padding: 3px 16px; background: transparent; color: #e8eef6; text-align: left; }
  .dock-toggle:hover { background: #19222d; }
  .dock-toggle:focus-visible { outline-offset: -2px; }
  .dock-toggle > :global(svg) { color: #a0d9ab; }
  .dock-status { color: #aeb8c6; font-size: var(--ui-text-size); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .dock-chevron { margin-left: auto; display: flex; transform: rotate(-90deg); }
  .dock-chevron.expanded { transform: rotate(90deg); }
  .assistant-drawer { position: absolute; z-index: 19; right: 16px; bottom: var(--assistant-dock-height); width: min(660px, calc(100% - 32px)); height: min(620px, calc(100% - var(--assistant-dock-height) - 20px)); display: flex; flex-direction: column; border: 1px solid var(--line); border-radius: 10px 10px 0 0; background: var(--surface); color: var(--text); box-shadow: 0 -8px 36px #0003; transform: translateY(18px); opacity: 0; visibility: hidden; transition: transform 160ms ease, opacity 160ms ease; }
  .assistant-drawer.open { transform: translateY(0); opacity: 1; visibility: visible; }
  header { display: flex; align-items: center; flex-wrap: wrap; gap: 12px; padding: 16px; border-bottom: 1px solid var(--line); }
  h2 { margin: 0; font-size: var(--ui-heading-size); }
  .heading { min-width: 0; flex: 1; }
  .heading p { color: var(--muted); margin: 5px 0 0; font-size: var(--ui-text-size); overflow-wrap: anywhere; }
  .header-actions { display: flex; align-items: center; gap: 8px; }
  .conversation { flex: 1; min-height: 0; overflow-y: auto; padding: 16px; display: flex; flex-direction: column; gap: 20px; overflow-wrap: anywhere; }
  .conversation:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
  .empty,.shortened { color: var(--muted); }
  .turn { display: grid; gap: 14px; }
  h3 { margin: 0 0 6px; font-size: var(--ui-text-size); }
  p { margin: 0; font-size: var(--ui-text-size); line-height: var(--ui-line-height); }
  .user-message p { white-space: pre-wrap; }
  .user-message { justify-self: end; align-self: flex-end; width: fit-content; max-width: 66%; padding: 10px 12px; background: var(--surface-raised); border: 1px solid var(--line); border-radius: 9px 9px 2px 9px; }
  .user-message h3 { color: var(--muted); font-weight: 500; }
  .receipts { padding: 12px; border: 1px solid var(--line); border-radius: 6px; }
  .pending-approval { display: grid; gap: 8px; white-space: pre-wrap; }
  .error { color: var(--danger, #e5b19b); }
  @media (max-width: 520px) { .assistant-drawer { right: 0; width: 100%; height: calc(100% - var(--assistant-dock-height)); border-radius: 0; } header, .conversation { padding: 12px; } }
  @media (prefers-reduced-motion: reduce) { .assistant-drawer { transition: none; transform: none; } }
</style>

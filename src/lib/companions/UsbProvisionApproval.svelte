<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import Icon from '../Icon.svelte';

  type ApprovalReview = {
    proposalId: string;
    title: string;
    summary: string;
    requester: string;
    approveLabel: string;
    declineLabel: string;
    needsPassword: boolean;
    secretKind?: 'api-key';
    expiresAtMs: number;
  };

  let review = $state<ApprovalReview | null>(null);
  let password = $state('');
  let error = $state('');
  let submitting = $state(false);
  const validApiKey = $derived(password.length <= 4096 && /^[\x21-\x7e]+$/.test(password));
  let disposed = false;
  let expiryTimer: ReturnType<typeof setTimeout> | undefined;
  let unlisten: UnlistenFn | undefined;
  let requestSequence = 0;

  function showDialog(node: HTMLDialogElement) {
    if (!node.open) node.showModal();
    node.querySelector<HTMLButtonElement>('button[value="decline"]')?.focus();
    return () => { if (node.open) node.close(); };
  }

  function clearSecret() {
    password = '';
  }

  function clearExpiry() {
    if (expiryTimer) clearTimeout(expiryTimer);
    expiryTimer = undefined;
  }

  function scheduleExpiry(target: ApprovalReview) {
    expiryTimer = setTimeout(() => expire(target.proposalId), Math.max(0, target.expiresAtMs - Date.now()));
  }

  async function respond(target: ApprovalReview, approved: boolean, secret: string | null): Promise<boolean> {
    let responsePassword = approved && target.needsPassword ? secret ?? '' : null;
    try {
      await invoke('mcp_approval_respond', {
        proposalId: target.proposalId,
        approved,
        password: responsePassword,
      });
      return true;
    } catch {
      // Do not surface native error text here: the response may contain input data.
      return false;
    } finally {
      responsePassword = null;
    }
  }

  async function decide(approved: boolean) {
    const target = review;
    if (!target || submitting) return;
    if (approved && target.secretKind === 'api-key' && !validApiKey) {
      error = 'Enter an API key without spaces.';
      return;
    }
    const sequence = ++requestSequence;
    const stillCurrent = Date.now() < target.expiresAtMs;
    const accepted = approved && stillCurrent;
    let submittedPassword: string | null = accepted && target.needsPassword ? password : null;
    clearSecret();
    clearExpiry();
    if (accepted) {
      submitting = true;
      scheduleExpiry(target);
    }
    else review = null;

    const sent = await respond(target, accepted, submittedPassword);
    submittedPassword = null;

    if (!disposed && sequence === requestSequence && review?.proposalId === target.proposalId) {
      clearExpiry();
      submitting = false;
      if (sent || !accepted || Date.now() >= target.expiresAtMs) review = null;
      else {
        error = target.secretKind === 'api-key'
          ? 'Cockpit could not send the approval. Enter the API key again.'
          : target.needsPassword
          ? 'Cockpit could not send the approval. Enter the password again and retry.'
          : 'Cockpit could not send the approval. Please retry.';
        scheduleExpiry(target);
      }
    }
  }

  function expire(proposalId: string) {
    const target = review;
    if (!target || target.proposalId !== proposalId) return;
    ++requestSequence;
    clearSecret();
    clearExpiry();
    review = null;
    submitting = false;
  }

  function clearReview() {
    clearSecret();
    error = '';
    submitting = false;
    clearExpiry();
    review = null;
  }

  function receive(payload: unknown) {
    if (!payload || typeof payload !== 'object') return;
    const candidate = payload as Partial<ApprovalReview>;
    if (typeof candidate.proposalId !== 'string' || !candidate.proposalId.trim()) return;
    if (typeof candidate.title !== 'string' || typeof candidate.summary !== 'string'
      || typeof candidate.requester !== 'string' || typeof candidate.approveLabel !== 'string'
      || typeof candidate.declineLabel !== 'string'
      || typeof candidate.needsPassword !== 'boolean' || typeof candidate.expiresAtMs !== 'number'
      || !Number.isFinite(candidate.expiresAtMs) || candidate.expiresAtMs <= Date.now()) return;
    const next: ApprovalReview = {
      proposalId: candidate.proposalId,
      title: candidate.title.slice(0, 200),
      summary: candidate.summary,
      requester: candidate.requester.slice(0, 120),
      approveLabel: candidate.approveLabel.slice(0, 80),
      declineLabel: candidate.declineLabel.slice(0, 80),
      needsPassword: candidate.needsPassword,
      secretKind: candidate.secretKind === 'api-key' ? 'api-key' : undefined,
      expiresAtMs: candidate.expiresAtMs,
    };
    review = next;
    scheduleExpiry(next);
  }

  async function refreshReview() {
    const sequence = ++requestSequence;
    clearReview();
    try {
      const payload = await invoke<ApprovalReview | null>('mcp_approval_review');
      if (!disposed && sequence === requestSequence) receive(payload);
    } catch {
      // Only an authoritative, live pending review may be displayed.
    }
  }

  function defaultDecline(event: KeyboardEvent) {
    if (event.key !== 'Enter' || event.isComposing) return;
    if (event.target instanceof HTMLButtonElement && event.target.value === 'approve') return;
    event.preventDefault();
    void decide(false);
  }

  onMount(() => {
    disposed = false;
    void refreshReview();
    void listen('mcp-approval-review', () => { void refreshReview(); })
      .then(stop => {
        if (disposed) stop();
        else {
          unlisten = stop;
          void refreshReview();
        }
      })
      .catch(() => {});
    return () => {
      disposed = true;
      ++requestSequence;
      unlisten?.();
      clearExpiry();
      clearSecret();
    };
  });
</script>

{#if review}
  <div class="modal-backdrop">
    <dialog class="modal provision-approval approval-review" aria-labelledby="mcp-approval-title" aria-describedby="mcp-approval-summary" {@attach showDialog}
      onkeydown={defaultDecline}
      oncancel={event => { event.preventDefault(); void decide(false); }}>
      <span class="modal-icon"><Icon name={review.needsPassword ? 'usb' : 'lock'} size={30} /></span>
      <h2 id="mcp-approval-title">{review.title}</h2>
      <p id="mcp-approval-summary" class="provision-summary">{review.summary}</p>
      <p class="provision-requester">Requested by <strong>{review.requester}</strong></p>
      {#if review.needsPassword}
        <label class="provision-password">
          {#if review.secretKind === 'api-key'}
            <span>API key</span>
            <input class="text-input" type="password" bind:value={password} autocomplete="off" maxlength="4096" spellcheck="false" aria-label="API key" />
          {:else}
            <span>Wi-Fi password</span>
            <input class="text-input" type="password" bind:value={password} autocomplete="new-password" spellcheck="false" aria-label="Wi-Fi password" />
            <small>Leave blank for an open network. Cockpit sends the password only to the connected companion.</small>
          {/if}
        </label>
      {/if}
      {#if error}<p class="provision-error" role="alert">{error}</p>{/if}
      <div class="modal-actions">
        <button class="secondary-button" value="decline" disabled={submitting} onclick={() => decide(false)}><Icon name="close" size={14} />{review.declineLabel}</button>
        <button class="primary-button" value="approve" disabled={submitting || (review.secretKind === 'api-key' && !validApiKey)} onclick={() => decide(true)}><Icon name="check" size={14} />{review.approveLabel}</button>
      </div>
    </dialog>
  </div>
{/if}

<style>
  .provision-approval { width: min(520px, 100%); }
  .provision-summary { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 40vh; overflow-y: auto; }
  .provision-requester { color: var(--muted); font-size: var(--ui-text-size); margin-top: 12px; }
  .provision-requester strong { color: var(--soft); font-weight: 550; }
  .provision-password { display: grid; gap: 7px; margin: 20px 0 0; color: var(--soft); font-size: var(--ui-text-size); }
  .provision-password small { color: var(--muted); line-height: 1.5; }
  .provision-error { color: #ff8993; font-size: var(--ui-text-size); margin-top: 12px; }
</style>

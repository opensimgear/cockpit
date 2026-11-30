<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import Icon from '../Icon.svelte';

  type ProvisionReview = {
    proposalId: string;
    summary: string;
    requester: string;
    needsPassword: boolean;
    expiresAtMs: number;
  };

  let review = $state<ProvisionReview | null>(null);
  let password = $state('');
  let error = $state('');
  let submitting = $state(false);
  let disposed = false;
  let expiryTimer: ReturnType<typeof setTimeout> | undefined;
  let unlisten: UnlistenFn | undefined;

  function showDialog(node: HTMLDialogElement) {
    if (!node.open) node.showModal();
    return () => { if (node.open) node.close(); };
  }

  function clearSecret() {
    password = '';
  }

  function clearExpiry() {
    if (expiryTimer) clearTimeout(expiryTimer);
    expiryTimer = undefined;
  }

  function scheduleExpiry(target: ProvisionReview) {
    expiryTimer = setTimeout(() => expire(target.proposalId), Math.max(0, target.expiresAtMs - Date.now()));
  }

  async function respond(target: ProvisionReview, approved: boolean, secret: string | null): Promise<boolean> {
    let responsePassword = approved && target.needsPassword ? secret ?? '' : null;
    try {
      await invoke('mcp_usb_provision_respond', {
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
    const stillCurrent = Date.now() < target.expiresAtMs;
    const accepted = approved && stillCurrent;
    let submittedPassword: string | null = accepted && target.needsPassword ? password : null;
    clearSecret();
    clearExpiry();
    if (accepted) submitting = true;
    else review = null;

    const sent = await respond(target, accepted, submittedPassword);
    submittedPassword = null;

    if (review?.proposalId === target.proposalId) {
      submitting = false;
      if (sent || !accepted || Date.now() >= target.expiresAtMs) review = null;
      else {
        error = 'Cockpit could not send the approval. Enter the password again and retry.';
        scheduleExpiry(target);
      }
    }
  }

  function expire(proposalId: string) {
    const target = review;
    if (!target || target.proposalId !== proposalId || submitting) return;
    clearSecret();
    clearExpiry();
    review = null;
    void respond(target, false, null);
  }

  function showReview(payload: ProvisionReview) {
    clearSecret();
    error = '';
    submitting = false;
    clearExpiry();
    review = payload;
    if (payload.expiresAtMs <= Date.now()) {
      review = null;
      void respond(payload, false, null);
      return;
    }
    scheduleExpiry(payload);
  }

  function receive(payload: unknown) {
    if (!payload || typeof payload !== 'object') return;
    const candidate = payload as Partial<ProvisionReview>;
    if (typeof candidate.proposalId !== 'string' || !candidate.proposalId.trim()) return;
    if (candidate.expiresAtMs === 0) {
      if (review?.proposalId === candidate.proposalId) {
        clearSecret();
        clearExpiry();
        review = null;
      }
      return;
    }
    if (typeof candidate.summary !== 'string' || typeof candidate.requester !== 'string'
      || typeof candidate.needsPassword !== 'boolean' || typeof candidate.expiresAtMs !== 'number'
      || !Number.isFinite(candidate.expiresAtMs)) {
      void respond({
        proposalId: candidate.proposalId,
        summary: '', requester: '', needsPassword: false, expiresAtMs: 0,
      }, false, null);
      return;
    }
    const next: ProvisionReview = {
      proposalId: candidate.proposalId,
      summary: candidate.summary.slice(0, 4000),
      requester: candidate.requester.slice(0, 120),
      needsPassword: candidate.needsPassword,
      expiresAtMs: candidate.expiresAtMs,
    };
    if (review && review.proposalId !== next.proposalId) {
      const previous = review;
      clearExpiry();
      clearSecret();
      review = null;
      void respond(previous, false, null);
    }
    showReview(next);
  }

  onMount(() => {
    disposed = false;
    void listen<ProvisionReview>('mcp-usb-provision-review', event => receive(event.payload))
      .then(stop => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
      clearExpiry();
      clearSecret();
    };
  });
</script>

{#if review}
  <div class="modal-backdrop">
    <dialog class="modal provision-approval" aria-labelledby="usb-provision-title" aria-describedby="usb-provision-summary" {@attach showDialog}
      oncancel={event => { event.preventDefault(); void decide(false); }}
      onclose={() => { if (review && !submitting) void decide(false); }}>
      <span class="modal-icon"><Icon name="usb" size={30} /></span>
      <h2 id="usb-provision-title">Approve USB connection setup</h2>
      <p id="usb-provision-summary" class="provision-summary">{review.summary}</p>
      <p class="provision-requester">Requested by <strong>{review.requester}</strong></p>
      {#if review.needsPassword}
        <label class="provision-password">
          <span>Wi-Fi password</span>
          <input class="text-input" type="password" bind:value={password} autocomplete="new-password" spellcheck="false" aria-label="Wi-Fi password" />
          <small>Leave blank for an open network. Cockpit sends the password only to the connected companion.</small>
        </label>
      {/if}
      {#if error}<p class="provision-error" role="alert">{error}</p>{/if}
      <div class="modal-actions">
        <button class="secondary-button" disabled={submitting} onclick={() => decide(false)}><Icon name="close" size={14} />Reject</button>
        <button class="primary-button" disabled={submitting} onclick={() => decide(true)}><Icon name="check" size={14} />Approve setup</button>
      </div>
    </dialog>
  </div>
{/if}

<style>
  .provision-approval { width: min(520px, 100%); }
  .provision-summary { white-space: pre-wrap; overflow-wrap: anywhere; }
  .provision-requester { color: var(--muted); font-size: var(--ui-text-size); margin-top: 12px; }
  .provision-requester strong { color: var(--soft); font-weight: 550; }
  .provision-password { display: grid; gap: 7px; margin: 20px 0 0; color: var(--soft); font-size: var(--ui-text-size); }
  .provision-password small { color: var(--muted); line-height: 1.5; }
  .provision-error { color: #ff8993; font-size: var(--ui-text-size); margin-top: 12px; }
</style>

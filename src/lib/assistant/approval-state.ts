export type ApprovalIdentity = { requestId: string; operationId: string };
export type ApprovalReceipt = ApprovalIdentity & { phase: string; profileId?: string };
export type PendingApproval = ApprovalIdentity & { title: string; summary: string; expiresAtMs: number };
export type ApprovalState = { pending: PendingApproval | null; receipts: ApprovalReceipt[] };

const labels: Record<string, string> = {
  pending: 'Pending',
  'awaiting-approval': 'Awaiting approval',
  executing: 'Executing…',
  completed: 'completed',
  failed: 'Failed',
  rejected: 'Rejected',
  cancelled: 'Cancelled',
  stale: 'Stale — no longer applicable',
  expired: 'Expired',
  uncertain: 'Outcome uncertain',
};

export function receiptPhase(requestId: string, operationId: string | null, receipts: ApprovalReceipt[]): string | null {
  return receipts.find(receipt => receipt.requestId === requestId && receipt.operationId === operationId)?.phase ?? null;
}

export function operationLabel(phase: string | null, fallback: string): string {
  return phase ? labels[phase] ?? 'Unknown native status' : fallback === 'running' ? 'Running…' : fallback.replaceAll('_', ' ');
}

export function scopedApprovalState(value: ApprovalState, requestIds: string[], operations: ApprovalIdentity[]): ApprovalState {
  const pending = value.pending && requestIds.includes(value.pending.requestId)
    && value.pending.expiresAtMs > Date.now() ? value.pending : null;
  // Pending identities are supplied by the native review, never by assistant text.
  const identities = pending ? [...operations, pending] : operations;
  const receipts = value.receipts.filter(receipt => requestIds.includes(receipt.requestId)
    && identities.some(identity => identity.requestId === receipt.requestId && identity.operationId === receipt.operationId))
    .slice(-128);
  return { pending, receipts };
}

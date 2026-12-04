import type { FeedbackWidget, FeedbackValue } from '@opensimgear/companion-contracts';

export type TimedFeedback = FeedbackValue & { receivedAtMs: number };

export interface FeedbackProvenanceRow {
  channelId: string;
  label: string;
  stage: string;
  source: string;
  freshness: string;
  simulatorConfirmed: boolean;
}

const stageLabels: Record<FeedbackValue['provenance'], string> = {
  requested: 'Requested',
  local: 'Local',
  'host-accepted': 'Host accepted',
  'host-submitted': 'Host submitted',
  'game-confirmed': 'Simulator confirmed',
};

export function feedbackProvenanceRows(
  channels: FeedbackWidget[],
  samples: Record<string, TimedFeedback>,
  now: number,
): FeedbackProvenanceRow[] {
  const declared = new Map<string, FeedbackWidget>(), outputs = new Map<string, FeedbackWidget>();
  for (const channel of channels) {
    if (!declared.has(channel.channelId)) declared.set(channel.channelId, channel);
    outputs.set(channel.id, channel);
  }
  return [...declared].map(([channelId, fallback]) => {
    const sample = samples[channelId];
    const observedOutput = sample ? outputs.get(sample.outputId) : undefined;
    const channel = observedOutput?.channelId === channelId ? observedOutput : fallback;
    if (!sample) return {
      channelId, label: channel.label, stage: 'Unavailable', source: 'Unavailable',
      freshness: 'No sample received', simulatorConfirmed: false,
    };

    const ageMs = Number.isFinite(sample.sourceAgeMs) && Number.isFinite(sample.receivedAtMs) && Number.isFinite(now)
      ? Math.max(0, sample.sourceAgeMs + Math.max(0, now - sample.receivedAtMs)) : Infinity;
    const current = sample.status === 'fresh' && ageMs < 1000;
    const simulatorConfirmed = current && sample.provenance === 'game-confirmed' && sample.sourceKind === 'simulator';
    const stage = sample.provenance === 'game-confirmed'
      ? sample.sourceKind !== 'simulator' ? 'Unverified'
        : simulatorConfirmed ? stageLabels[sample.provenance] : 'Historical simulator confirmation'
      : stageLabels[sample.provenance] ?? 'Not reported';
    const freshness = !Number.isFinite(ageMs) ? 'Unknown · invalid source age'
      : sample.status === 'disconnected' ? 'Disconnected'
      : sample.status === 'unknown' ? 'Unknown'
      : sample.status === 'stale' || ageMs >= 1000 ? `Stale · ${Math.floor(ageMs)} ms`
      : ageMs > 250 ? `Aging · ${Math.floor(ageMs)} ms`
      : `Fresh · ${Math.floor(ageMs)} ms`;

    return { channelId, label: channel.label, stage, source: sample.sourceKind, freshness, simulatorConfirmed };
  });
}

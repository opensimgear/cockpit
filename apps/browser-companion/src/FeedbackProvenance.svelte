<script lang="ts">
  import type { FeedbackWidget } from '@opensimgear/companion-contracts';
  import type { TimedFeedback } from './feedback-provenance';
  import { feedbackProvenanceRows } from './feedback-provenance';

  let { channels, samples, now, visible = true, open = $bindable(false) }: {
    channels: FeedbackWidget[];
    samples: Record<string, TimedFeedback>;
    now: number;
    visible?: boolean;
    open?: boolean;
  } = $props();
  const rows = $derived(open && visible ? feedbackProvenanceRows(channels, samples, now) : []);
</script>

<details bind:open>
  <summary>Feedback provenance</summary>
  {#if open && visible}
    <ul class="feedback-provenance">
      {#each rows as row (row.channelId)}
        <li data-feedback-channel={row.channelId}>
          <strong>{row.label}</strong>
          <span>Stage: {row.stage}</span>
          <span>Source: {row.source}</span>
          <span>Freshness: {row.freshness}</span>
        </li>
      {/each}
    </ul>
    <p>Only fresh simulator feedback marked game-confirmed is shown as current confirmation.</p>
  {/if}
</details>

<style>
  details{position:relative}summary{cursor:pointer;user-select:none}.feedback-provenance{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:8px;margin:10px 0;padding:0;list-style:none}.feedback-provenance li{display:grid;gap:4px;padding:10px;border:1px solid #344452;border-radius:7px;color:#c5d3dc}.feedback-provenance strong{color:#e1eaf0}p{margin:8px 0;color:#9aafbf;font-size:12px}
</style>

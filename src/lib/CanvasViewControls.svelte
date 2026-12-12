<script lang="ts">
  import Button from './Button.svelte';
  let {zoom,fitLabel="Fit all",zoomLabel="Canvas zoom",layoutBusy=false,readOnly=false,onfit,onlayout,onzoom}: {
    zoom:number;fitLabel?:string;zoomLabel?:string;layoutBusy?:boolean;readOnly?:boolean;
    onfit:()=>void;onlayout?:()=>void;onzoom:(factor:number)=>void;
  }=$props();
</script>

<div class="canvas-view-controls">
  <Button variant="icon" icon="fit" iconSize={16} aria-label={fitLabel} title={fitLabel} onclick={onfit} />
  {#if onlayout}
    <Button variant="icon" icon="layout" iconSize={16} aria-label="Auto-layout" title={layoutBusy?'Arranging with ELK…':'Auto-layout with ELK Layered'} aria-busy={layoutBusy} disabled={readOnly||layoutBusy} onclick={onlayout} />
  {/if}
  <div class="zoom-controls">
    <Button variant="icon" icon="minus" aria-label="Zoom out" title="Zoom out" onclick={()=>onzoom(1/1.2)} />
    <output aria-label={zoomLabel}>{Math.round(zoom*100)}%</output>
    <Button variant="icon" icon="plus" aria-label="Zoom in" title="Zoom in" onclick={()=>onzoom(1.2)} />
  </div>
</div>

<style>
  .canvas-view-controls{display:flex;align-items:center;gap:8px;margin-left:auto}
  .canvas-view-controls > :global(button){width:32px;height:32px;border:1px solid var(--line)}
  .zoom-controls{display:flex;align-items:center;border:1px solid var(--line);border-radius:6px}
  .zoom-controls :global(button){width:30px;height:30px}
  output{min-width:44px;text-align:center;font-size:var(--ui-caption-size);color:var(--muted)}
</style>

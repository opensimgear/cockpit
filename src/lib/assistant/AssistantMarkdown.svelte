<script lang="ts">
  import { renderMarkdown } from './markdown';

  let { text, id }: { text: string; id?: string } = $props();
  const html = $derived(renderMarkdown(text));
</script>

<div {id} class="answer markdown">{@html html}</div>

<style>
  .markdown { min-width: 0; font-size: var(--ui-text-size); line-height: var(--ui-line-height); overflow-wrap: anywhere; }
  .markdown :global(p), .markdown :global(ul), .markdown :global(ol), .markdown :global(blockquote),
  .markdown :global(pre), .markdown :global(table) { margin: 0 0 10px; }
  .markdown :global(:last-child) { margin-bottom: 0; }
  .markdown :global(h1), .markdown :global(h2), .markdown :global(h3),
  .markdown :global(h4), .markdown :global(h5), .markdown :global(h6) { margin: 14px 0 6px; font-size: 1.08em; line-height: 1.4; }
  .markdown :global(h1), .markdown :global(h2) { font-size: 1.18em; }
  .markdown :global(:first-child) { margin-top: 0; }
  .markdown :global(ul), .markdown :global(ol) { padding-left: 22px; }
  .markdown :global(li) { margin: 3px 0; }
  .markdown :global(a) { color: var(--accent); text-decoration: underline; text-underline-offset: 2px; }
  .markdown :global(code) { font-size: .92em; border-radius: 3px; background: var(--input-bg); padding: 1px 4px; white-space: pre-wrap; }
  .markdown :global(pre) { overflow-x: auto; padding: 10px; border: 1px solid var(--line); border-radius: 5px; background: var(--input-bg); }
  .markdown :global(pre code) { display: block; padding: 0; white-space: pre; overflow-wrap: normal; }
  .markdown :global(blockquote) { padding-left: 10px; border-left: 2px solid var(--line); color: var(--soft); }
  .markdown :global(hr) { border: 0; border-top: 1px solid var(--line); margin: 14px 0; }
  .markdown :global(table) { display: block; max-width: 100%; overflow-x: auto; border-collapse: collapse; }
  .markdown :global(th), .markdown :global(td) { padding: 5px 8px; border: 1px solid var(--line); text-align: left; }
</style>

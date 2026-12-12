import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';
import { parse } from 'svelte/compiler';
import { showDialog } from './dialog.ts';
import { render } from 'svelte/server';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { createServer } from 'vite';
import { stories, matchingStories } from '../style-guide/catalogue.ts';
import { loadComponent } from './test-component-loader.mjs';

test('component search finds titles, groups and implementation names', () => {
  const ids = query => matchingStories(query).map(item => item.id);
  assert.deepEqual(ids('  HAT  axis '), ['inputs']);
  assert.deepEqual(ids('controls search'), ['filters']);
  assert.ok(ids('tag').includes('dialogs'));
  assert.deepEqual(ids('no such component'), []);
  assert.deepEqual(matchingStories('  '), stories);
});

test('button variants preserve native form semantics, labels and disabled state', async () => {
  const Button = await loadComponent('./Button.svelte');
  const html = props => render(Button, { props }).body;
  assert.match(html({}), /type="button"/);
  const submit = html({ type: 'submit', variant: 'primary', disabled: true });
  assert.match(submit, /type="submit"/);
  assert.match(submit, /disabled/);
  assert.match(submit, /primary-button/);
  const icon = html({ variant: 'icon', icon: 'close', 'aria-label': 'Cancel' });
  assert.match(icon, /aria-label="Cancel"/);
  assert.match(icon, /<svg/);
  const destructive = html({ variant: 'danger', compact: true, class: 'delete-row' });
  assert.match(destructive, /secondary-button destructive-button compact-button delete-row/);
  const tab = html({ variant: 'tab', role: 'tab', 'aria-selected': true, tabindex: 0 });
  assert.match(tab, /tab-button/);
  assert.match(tab, /aria-selected="true"/);
  assert.match(tab, /tabindex="0"/);
  assert.match(html({ variant: 'nav', 'aria-current': 'page' }), /nav-button current/);
  assert.match(html({ variant: 'chip', draggable: true }), /transform-chip/);
  assert.doesNotMatch(html({ variant: 'nav' }), /current/);
});

test('dialogs focus the designated action and close on unmount', () => {
  const calls = [];
  const node = {
    showModal() { calls.push('show'); },
    close() { calls.push('close'); },
    querySelector(selector) {
      assert.equal(selector, '[data-dialog-focus]');
      return { focus() { calls.push('focus'); } };
    },
  };
  const dispose = showDialog(node);
  assert.deepEqual(calls, ['show', 'focus']);
  dispose();
  assert.deepEqual(calls, ['show', 'focus', 'close']);
  showDialog({ ...node, open: true, querySelector: () => null })();
  assert.deepEqual(calls, ['show', 'focus', 'close', 'close']);
});

// A shared control may be demonstrated inside a larger pattern. Resolve the
// actual component imports so a filename in the catalogue alone cannot pass.
async function componentUses(entry) {
  const consumers = new Map();
  async function visit(file) {
    const { instance } = parse(await readFile(file, 'utf8'), { modern: true });
    for (const statement of instance?.content.body ?? []) {
      if (statement.type !== 'ImportDeclaration') continue;
      const path = statement.source.value;
      if (!path.startsWith('.') || !path.endsWith('.svelte')) continue;
      const child = new URL(path, file);
      const uses = consumers.get(child.href) ?? new Set();
      uses.add(file.href);
      if (consumers.has(child.href)) continue;
      consumers.set(child.href, uses);
      await visit(child);
    }
  }
  await visit(new URL(entry, import.meta.url));
  return consumers;
}

test('the guide includes every component used by multiple Cockpit views', async () => {
  const app = await componentUses('../App.svelte');
  const guide = await componentUses('../style-guide/StyleGuide.svelte');
  assert.ok(app.has(new URL('./Button.svelte', import.meta.url).href));
  const missing = [...app].filter(([url, views]) => views.size > 1 && !guide.has(url));
  assert.deepEqual(missing.map(([url]) => url.split('/').pop()), []);
});

test('every unique story renders a preview and a standalone example without the native app', async t => {
  const vite = await createServer({
    configFile: false,
    plugins: [svelte({ hot: false })],
    cacheDir: 'node_modules/.vite-style-guide-test',
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => vite.close());
  // Use Vite's instance of the server runtime so snippets share render context.
  const { render: renderStory } = await vite.ssrLoadModule('svelte/server');
  const { default: Examples } = await vite.ssrLoadModule('/src/style-guide/Examples.svelte');
  const ids = new Set();
  for (const { id } of stories) {
    assert.ok(!ids.has(id), 'duplicate story ' + id);
    ids.add(id);
    for (const preview of [true, false]) {
      const { body } = renderStory(Examples, { props: { story: id, preview, light: false } });
      assert.match(body, /<(button|input|label|svg|span|h2|code)\b/, id + (preview ? ' preview' : ' example'));
      if (id === 'fields' && !preview) {
        assert.match(body, /<select\b/);
        assert.match(body, /<input[^>]*type="file"/);
      }
    }
  }
});

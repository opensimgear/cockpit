import assert from 'node:assert/strict';
import test from 'node:test';
import { render } from 'svelte/server';
import { loadComponent } from '../test-component-loader.mjs';
import { loadModules } from '../test-module-loader.mjs';

const modules = await loadModules(['./games', './system-inventory', './activity/model']);
const panels = [
  ['Game', './GameListFilters.svelte', { games: [], tags: {}, manageTags() {} },
    { ...modules.get('./games').emptyGameListFilters(), name: 'Simulator' }],
  ['Device', './SystemDeviceFilters.svelte', {},
    { ...modules.get('./system-inventory').emptySystemFilters(), connections: ['usb'] }],
  ['Activity', './activity/ActivityFilters.svelte', { page: null },
    { ...modules.get('./activity/model').emptyActivityFilters(), time: 'today' }],
];

for (const [label, path, props, selected] of panels) {
  test(`${label} filters expose a named region and enable Clear only with a selection`, async () => {
    const Panel = await loadComponent(path, modules);
    for (const filters of [undefined, selected]) {
      const html = render(Panel, { props: { ...props, filters } }).body;
      assert.match(html, new RegExp(`<section[^>]*aria-label="${label} filters"`));
      const buttons = [...html.matchAll(/<button\b([^>]*)>(.*?)<\/button>/gs)];
      const clear = buttons.filter(([, , content]) => content.includes('Clear'));
      assert.equal(clear.length, 1);
      assert.equal(/\bdisabled\b/.test(clear[0][1]), !filters);
    }
  });
}

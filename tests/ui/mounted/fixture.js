import { mount, tick, unmount } from 'svelte';

const components = import.meta.glob('/src/lib/*.svelte');
const extra = {
  BrowserCompanion: () => import('/apps/browser-companion/src/App.svelte'),
  App: () => import('/src/App.svelte'),
  CompiledPanel: () => import('@opensimgear/companion-ui/compiled-panel'),
};
export const events = [];
let previous;

export async function dispose() {
  if (previous) await unmount(previous);
  previous = undefined;
}

export async function render({ component, props, callbacks }) {
  await dispose();
  events.length = 0;
  const load = extra[component] ?? components['/src/lib/' + component + '.svelte'];
  const { default: Component } = await load();
  for (const name of callbacks) {
    props[name] = (...args) => { events.push({ name, args }); };
  }
  previous = mount(Component, { target: document.querySelector('#fixture'), props });
  await tick();
}

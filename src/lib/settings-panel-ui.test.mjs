import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import { compile } from 'svelte/compiler';
import { render } from 'svelte/server';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import { loadModules } from './test-module-loader.mjs';
import { loadComponent } from './test-component-loader.mjs';

const Button = await loadComponent('./Button.svelte');
const Switch = await loadComponent('./Switch.svelte');
const modules = await loadModules(['./canvas-navigation', './canvas-styling', './profile-diagram', './persistence/ui-preferences']);
const { createCanvasNavigationStore } = modules.get('./canvas-navigation');
const { createCanvasStylingStore } = modules.get('./canvas-styling');
const file = new URL('./SettingsPanel.svelte', import.meta.url);
const { js } = compile(await readFile(file, 'utf8'), { filename: file.pathname, generate: 'server' });
const code = ts.transpileModule(js.code, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
function html(store = createCanvasNavigationStore(null), styling = createCanvasStylingStore(null), theme = {}) {
  const exports = {};
  vm.runInNewContext(code, { exports, TextEncoder, require(name) {
    if (name === 'svelte/internal/server') return server;
    if (name === 'svelte') return svelte;
    if (name === './Switch.svelte') return { default: Switch };
    if (name === './Button.svelte') return { default: Button };
    if (name.endsWith('.svelte')) return { default: () => {} };
    if (name === './canvas-navigation') return { ...modules.get(name), canvasNavigation: store, setWheelAction: store.setWheelAction };
    if (name === './canvas-styling') return { ...modules.get(name), canvasStyling: styling, setArrowStyle: styling.setArrowStyle, setCornerRadius: styling.setCornerRadius };
    if (modules.has(name)) return modules.get(name);
    throw Error(`Settings must not issue native or profile requests while rendering: ${name}`);
  } }, { filename: file.pathname });
  return render(exports.default, { props: { light: false, onToggleTheme() {}, ...theme } }).body;
}
function general(body) { return body.slice(body.indexOf('id="settings-panel-general"'), body.indexOf('id="settings-panel-styling"')); }
function styling(body) { return body.slice(body.indexOf('id="settings-panel-styling"'), body.indexOf('id="settings-panel-outputs"')); }

test('General is initially selected and owns the Canvas mouse-wheel preference', () => {
  const body = html(), content = general(body);
  assert.match(body, /id="settings-tab-general"[^>]*aria-selected="true"/);
  assert.doesNotMatch(content.match(/^[^>]*>/)?.[0] ?? '', /\bhidden(?:[\s=>]|$)/);
  assert.match(content, /<section\b[^>]*aria-label="Canvas navigation"[^>]*>/);
  assert.match(content, /<h2>Canvas<\/h2>/);
  const select = content.match(/<select\b([^>]*aria-label="Canvas mouse wheel"[^>]*)>([^]*?)<\/select>/);
  assert.ok(select); assert.match(select[1], /aria-describedby="canvas-wheel-help"/);
  assert.match(select[2], /<option\b[^>]*value="pan"[^>]*selected[^>]*>Scroll \(pan\)<\/option>/);
  assert.match(select[2], /<option\b[^>]*value="zoom"[^>]*>Zoom<\/option>/);
  assert.match(content, /Hold Ctrl\/⌘ to reverse the action/);
  assert.match(content, /Changes are saved automatically/);
  assert.equal((body.match(/aria-label="Canvas mouse wheel"/g) ?? []).length, 1);
});

test('General exposes an opt-in persisted Windows process event switch with its permission fallback explained', () => {
  const content = general(html());
  assert.match(content, /aria-label="Game process events"/);
  assert.match(content, /Windows may require permission to subscribe to process events/);
  assert.match(content, /one shared check every second/);
  assert.match(content, /Changes are saved automatically/);
  assert.match(content, /role="switch" aria-label="Use Windows process events"[^>]*aria-checked="false"/);
  assert.match(content, /aria-label="Use Windows process events"[^>]*aria-describedby="game-process-events-help"[^>]*title="Windows permission/);
});

test('theme switch follows the saved value and is disabled while saving', () => {
  const switchTag = theme => styling(html(undefined, undefined, theme)).match(/<button\b[^>]*aria-label="Light theme"[^>]*>/)[0];
  const dark = switchTag({ light: false });
  assert.match(dark, /role="switch"[^>]*aria-checked="false"/);
  assert.doesNotMatch(dark, /disabled/);
  const saving = switchTag({ light: true, themeBusy: true });
  assert.match(saving, /role="switch"[^>]*aria-checked="true"/);
  assert.match(saving, /disabled/);
});

test('Styling offers five text sizes with 100% selected by default', () => {
  const body = html();
  assert.doesNotMatch(general(body), /id="text-size"/);
  const control = styling(body).match(/<select\b[^>]*id="text-size"[^>]*>([^]*?)<\/select>/);
  assert.ok(control);
  assert.match(styling(body), /<label for="text-size"[^>]*>Text size<\/label>/);
  const options = [...control[1].matchAll(/<option\b[^>]*value="(\d+)"([^>]*)>(\d+)%<\/option>/g)];
  assert.deepEqual(options.map(([, value, , label]) => [value, label]), ['90', '100', '110', '120', '130'].map(size => [size, size]));
  assert.deepEqual(options.filter(([, , attrs]) => attrs.includes('selected')).map(([, value]) => value), ['100']);
});

test('the rendered selection follows the local navigation store across changes', () => {
  const store = createCanvasNavigationStore(null);
  store.setWheelAction('zoom');
  assert.match(general(html(store)), /<option\b[^>]*value="zoom"[^>]*selected[^>]*>Zoom<\/option>/);
  store.setWheelAction('pan');
  assert.match(general(html(store)), /<option\b[^>]*value="pan"[^>]*selected[^>]*>Scroll \(pan\)<\/option>/);
});

test('a navigation storage failure is shown beside the still-usable local setting', () => {
  const store = createCanvasNavigationStore({ getItem() { throw Error('denied'); }, setItem() { throw Error('full'); } });
  const content = general(html(store));
  assert.match(content, /role="alert"[^>]*>Canvas navigation could not be loaded locally/);
  const select = content.match(/<select\b[^>]*aria-label="Canvas mouse wheel"[^>]*>/)?.[0];
  assert.ok(select); assert.doesNotMatch(select, /\bdisabled(?:[\s=>]|$)/);
  store.setWheelAction('zoom');
  assert.match(general(html(store)), /Canvas navigation could not be saved locally/);
});

test('Styling has no parallel-connection preference', () => {
  const body = html(), content = styling(body);
  assert.doesNotMatch(content, /Collapse parallel connections|arrow-collapse/);
  assert.doesNotMatch(content, /type="checkbox"/);
  assert.doesNotMatch(general(body), /Collapse parallel connections/);
});

test('arrow style and radius remain independently editable', () => {
  const navigation = createCanvasNavigationStore(null), store = createCanvasStylingStore(null);
  store.setArrowStyle('orthogonal');
  store.setCornerRadius(17);
  const content = styling(html(navigation, store));
  assert.doesNotMatch(content, /type="checkbox"/);
  assert.match(content, /<option\b[^>]*value="orthogonal"[^>]*selected[^>]*>/);
  assert.match(content, /aria-label="Arrow corner radius"[^>]*value="17"/);
  assert.match(general(html(navigation, store)), /<option\b[^>]*value="pan"[^>]*selected[^>]*>/);
});

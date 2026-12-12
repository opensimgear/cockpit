import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import { compile } from 'svelte/compiler';
import { render } from 'svelte/server';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import { loadModules, libModuleName } from '../test-module-loader.mjs';

const modules = await loadModules(['./profile-canvas', './profile-control-connections']);
const { CONTROL_CONNECTION_CONTEXT } = modules.get('./profile-control-connections');
const transpile = source => ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;
const cache = new Map();

async function component(name, parent = import.meta.url) {
  const key = libModuleName(name, parent);
  if (cache.has(key)) return cache.get(key);
  const filename = new URL(`../${key.slice(2)}`, import.meta.url);
  const { js } = compile(await readFile(filename, 'utf8'), { filename: filename.pathname, generate: 'server' });
  const dependencies = new Map();
  for (const match of js.code.matchAll(/from\s+['"]([^'"]+\.svelte)['"]/g)) {
    const dependency = libModuleName(match[1], filename);
    dependencies.set(dependency, { default: await component(match[1], filename) });
  }
  const exports = {};
  vm.runInNewContext(transpile(js.code), {
    exports,
    TextEncoder,
    require(specifier) {
      const dependency = libModuleName(specifier, filename);
      if (dependency === 'svelte/internal/server') return server;
      if (dependency === 'svelte') return svelte;
      if (dependencies.has(dependency)) return dependencies.get(dependency);
      const key = dependency.replace(/\.ts$/, '');
      if (modules.has(key)) return modules.get(key);
      throw new Error(`Unexpected component dependency ${specifier}`);
    },
  }, { filename: filename.pathname });
  cache.set(key, exports.default);
  return exports.default;
}

await component('../Icon.svelte');
await component('../SearchField.svelte');
await component('./ProfilePortPager.svelte');
await component('./ProfilePortTile.svelte');
await component('./ControlConnectionBadge.svelte');
const source = await readFile(new URL('./ProfileIntegrationPorts.svelte', import.meta.url), 'utf8');
function harness({ ports = [], busy = false, error = '', query = '', page = 0, direction = 'output', connections = new Map(), duringRender = () => {} } = {}) {
  const seeded = source.replace("let query=$state(''),page=$state(0);",
    `let query=$state(${JSON.stringify(query)}),page=$state(${page});`)
    .replace('</script>', `captureIntegrationPorts({filter,setPage(value){page=value;},get state(){return{query,page};}});</script>`);
  assert.notEqual(seeded, source, 'The component state seed must match production source.');
  const compiled = compile(seeded, { filename: new URL('./ProfileIntegrationPorts.svelte', import.meta.url).pathname, generate: 'server' });
  const dependencies = new Map();
  const filename = new URL('./ProfileIntegrationPorts.svelte', import.meta.url);
  for (const match of compiled.js.code.matchAll(/from\s+['"]([^'"]+\.svelte)['"]/g)) {
    const dependency = libModuleName(match[1], filename);
    dependencies.set(dependency, { default: cache.get(dependency) });
  }
  const captured = {};
  const exports = {};
  vm.runInNewContext(transpile(compiled.js.code), {
    exports,
    TextEncoder,
    captureIntegrationPorts: value => { Object.assign(captured, value); duringRender(value); },
    require(specifier) {
      const dependency = libModuleName(specifier, filename);
      if (dependency === 'svelte/internal/server') return server;
      if (dependency === 'svelte') return svelte;
      if (dependencies.has(dependency)) return dependencies.get(dependency);
      const key = dependency.replace(/\.ts$/, '');
      if (modules.has(key)) return modules.get(key);
      throw new Error(`Unexpected component dependency ${specifier}`);
    },
  }, { filename: filename.pathname });
  const retried = [];
  const body = render(exports.default, { props: {
    nodeId: 'integration', ports, busy, error, direction,
    retry: () => retried.push('retry'),
  }, context: new Map([[CONTROL_CONNECTION_CONTEXT, { lookup: (nodeId, portId) => nodeId === 'integration' ? connections.get(portId) : undefined }]]) }).body;
  return { body, handlers: captured, retried };
}

const state = (unit = null) => ({ delivery: 'state', schema: { type: 'number', min: 0, max: 100, unit }, freshnessMs: 1000, fallback: null });
const port = (id, name = id, direction = 'output', unit = null) => ({
  id, name, direction, contract: state(unit), key: `choice:${id}`, profilePortId: null,
  sourceId: 'game-source', observed: null, current: true,
});

test('renders the complete output catalogue as paged choices without adding declarations', () => {
  const ports = [...Array.from({ length: 40 }, (_, index) => port(`out-${index}`, `Output ${index}`)), port('input-speed', 'Input speed', 'input')];
  const { body } = harness({ ports });

  assert.equal((body.match(/class="port-tile/g) ?? []).length, 10);
  assert.match(body, /aria-label="Integration outputs"/);
  assert.match(body, /Output 0/);
  assert.match(body, /Output 9/);
  assert.doesNotMatch(body, /Output 10|Input speed/);
  assert.match(body, /1–10 \/ 40/);
});

test('input catalogue page shows automatic unpinned inputs without output choices', () => {
  const action = { delivery: 'action', semantics: 'setter', endpoint: 'light', parameters: [], readable: false, display: null, ownership: null };
  const ports = [port('state-output', 'Aircraft state'), { ...port('set-light', 'Set light', 'input'), contract: action }];
  const { body } = harness({ ports, direction: 'input' });
  assert.match(body, /aria-label="Integration inputs"/);
  assert.match(body, /Set light/);
  assert.doesNotMatch(body, /Aircraft state/);
  assert.match(body, /Filter inputs/);
  assert.match(body, /action · setter/);
});

test('port searches label the text box and offer a clear action only for active filters', () => {
  for (const direction of ['input', 'output']) {
    const empty = harness({ direction }).body;
    assert.match(empty, new RegExp(`<input\\b[^>]*aria-label="Filter ${direction}s"`));
    assert.doesNotMatch(empty, /aria-label="Clear (input|output) filter"/);
    const filtered = harness({ direction, query: 'Speed' }).body;
    assert.match(filtered, /<input\b[^>]*value="Speed"/);
    assert.match(filtered, new RegExp(`<button\\b[^>]*aria-label="Clear ${direction} filter"`));
  }
});

test('input quick filter finds later catalogue entries beyond the first page', () => {
  const ports = [...Array.from({ length: 36 }, (_, index) => port(`in-${index}`, `Input ${index}`, 'input')),
    port('late-id', 'Tail command', 'input'), port('output-late', 'Tail command output', 'output')];
  const byName = harness({ ports, direction: 'input', query: 'Tail command' }).body;
  assert.match(byName, /Tail command/);
  assert.doesNotMatch(byName, /Input 0|Tail command output/);
  const byId = harness({ ports, direction: 'input', query: 'late-id' }).body;
  assert.match(byId, /Tail command/);
  assert.doesNotMatch(byId, /Tail command output/);
});

test('an output quick filter finds later-page names, IDs, and units while excluding input choices', () => {
  const ports = [...Array.from({ length: 36 }, (_, index) => port(`out-${index}`, `Output ${index}`)),
    port('late-id', 'Tail channel', 'output', 'km/h'), port('input-late', 'Tail channel input', 'input', 'km/h')];
  const byName = harness({ ports, query: 'Tail channel' }).body;
  assert.match(byName, /Tail channel/);
  assert.doesNotMatch(byName, /Output 0|Tail channel input/);
  const byId = harness({ ports, query: 'late-id' }).body;
  assert.match(byId, /Tail channel/);
  assert.doesNotMatch(byId, /Tail channel input/);
  const byUnit = harness({ ports, query: 'KM/H' }).body;
  assert.match(byUnit, /Tail channel/);
  assert.doesNotMatch(byUnit, /Tail channel input/);
});

test('loading and errors stay visible, retry is disabled while busy, and rows remain passive', () => {
  const ports = [port('out-0')];
  const snapshots = [];
  const { body, retried } = harness({ ports, busy: true, error: 'Catalogue refresh failed', query: 'out', page: 4,
    duringRender(handlers) {
      handlers.filter('updated');
      snapshots.push(handlers.state.page);
      handlers.setPage(3);
      handlers.filter('');
      snapshots.push(handlers.state.page);
    },
  });

  assert.match(body, /Loading outputs…/);
  assert.match(body, /role="alert"/);
  assert.match(body, /Catalogue refresh failed/);
  const retryTag = html => [...html.matchAll(/<button\b([^>]*)>([\s\S]*?)<\/button>/g)].find(match => match[2].includes('Retry'))?.[1];
  assert.match(retryTag(body), /\bdisabled\b/);
  assert.doesNotMatch(body, /<button[^>]*class="port-tile/);
  assert.deepEqual(snapshots, [0, 0]);
  assert.deepEqual(retried, []);
  const retryEnabled = harness({ ports, error: 'Catalogue refresh failed' }).body;
  assert.doesNotMatch(retryTag(retryEnabled), /\bdisabled\b/);
});

test('connected rows come first and use the shared controller badge without row connection actions', () => {
  for (const direction of ['input', 'output']) {
    const ports = Array.from({ length: 16 }, (_, index) => port(`port-${index}`, `Signal ${index}`, direction));
    ports[15] = { ...ports[15], profilePortId: 'saved-port' };
    const links = { to: direction === 'output' ? [{ nodeId: 'target', portId: 'button', nodeLabel: 'Target controller', portLabel: 'Button 1' }] : [],
      from: direction === 'input' ? [{ nodeId: 'source', portId: 'button', nodeLabel: 'Source controller', portLabel: 'Button 2' }] : [] };
    const { body, handlers } = harness({ ports, direction, connections: new Map([['saved-port', links]]) });
    const rows = [...body.matchAll(/<div class="port-tile[^>]*data-port-key="([^"]+)"/g)].map(match => match[1]);
    assert.equal(rows[0], 'choice:port-15');
    assert.equal(rows.length, 10);
    assert.match(body, /data-control-connection="saved-port"/);
    assert.match(body, direction === 'input' ? /Connected from Source controller/ : /Connected to Target controller/);
    assert.equal((body.match(/class="connection-badge/g) ?? []).length, 1);
    assert.doesNotMatch(body, /<button[^>]*class="port-tile|aria-label="Connect |class="port-tile[^>]*onclick=/);
    assert.equal(handlers.choose, undefined);
  }
});

test('unconnected ports stay passive without connection icons on later pages', () => {
  const ports = Array.from({ length: 40 }, (_, index) => port(`input-${index}`, `Command ${index}`, 'input'));
  const { body } = harness({ ports, direction: 'input', page: 1 });
  assert.doesNotMatch(body, /connection-badge|aria-label="Connect /);
  assert.match(body, /Command 10/);
  assert.match(body, /11–20 \/ 40/);
});

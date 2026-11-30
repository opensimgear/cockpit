import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';
import ts from 'typescript';
import { compile } from 'svelte/compiler';
import { render } from 'svelte/server';
import * as server from 'svelte/internal/server';
import * as svelte from 'svelte';
import { loadModules } from './test-module-loader.mjs';

const modules = await loadModules(['./profile-inspection', './profile-runtime']);
const profileId = '11111111-1111-4111-8111-111111111111', hash = `sha256:${'1'.repeat(64)}`;
const owner = { session: '22222222-2222-4222-8222-222222222222', generation: 1, profileId, profileRevision: 2, gameId: null };
const output = { id: 'virtual', name: 'Controls', required: false, ports: [], layout: {
  buttons: ['fire'], axes: [{ portId: 'steer', range: 'bipolar', fallback: 12 }], hats: ['view'],
} };
const status = current => ({ profiles: { profileSession: { state: current ? 'running' : 'stopped', owner: current,
  appliedSnapshot: current ? { profileId: current.profileId, revision: current.profileRevision, semanticHash: hash } : null, degradation: [], fault: null } } });
const contract = (schema, fallback) => ({ delivery: 'state', schema, freshnessMs: 1000, fallback });
const port = (id, schema, fallback, value) => ({ endpoint: { nodeId: 'virtual', portId: id }, direction: 'input', contract: contract(schema, fallback),
  sample: { status: 'known', value: { kind: 'scalar', value } }, observedUs: '1' });
const ports = [port('steer', { type: 'integer', min: -32768, max: 32767, unit: null }, 12, -123),
  port('view', { type: 'integer', min: -1, max: 7, unit: null }, -1, 2), port('fire', { type: 'boolean' }, false, true)];
const capture = () => ({ profileInspection: { schemaVersion: 1, owner, appliedSnapshot: { profileId, revision: 2, semanticHash: hash },
  programHash: hash, capturedUs: '2', offset: 0, total: ports.length, ports } });

async function harness(send, props = {}) {
  const file = new URL('./ProfileVirtualInputs.svelte', import.meta.url);
  const source = (await readFile(file, 'utf8')).replace('</script>', 'capture({mount(){mounted=true;return watchInputs();},controls:inputControls,get mode(){return mode;}});</script>');
  const { js } = compile(source, { filename: file.pathname, generate: 'server' }), exports = {}, timers = new Map(), events = new Map(), requests = [];
  let handlers;
  const document = { hidden: false, addEventListener(name, fn) { events.set(name, fn); }, removeEventListener(name) { events.delete(name); } };
  const window = { setInterval(fn) { timers.set(1, fn); return 1; }, clearInterval(id) { timers.delete(id); } };
  vm.runInNewContext(ts.transpileModule(js.code, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText, {
    exports, TextEncoder, document, window, capture(value) { handlers = value; }, require(name) {
      if (name === 'svelte/internal/server') return server;
      if (name === 'svelte') return svelte;
      if (name.endsWith('.svelte')) return { default() {} };
      if (name === './gateway') return { gatewayRequest: async request => { requests.push(JSON.parse(JSON.stringify(request))); return send(request); } };
      if (modules.has(name)) return modules.get(name);
      throw Error(`Unexpected dependency ${name}`);
    },
  });
  const body = render(exports.default, { props: { output, profileId, revision: 2, ...props } }).body;
  return { body, handlers, requests, timers, events, document };
}
const settle = () => new Promise(resolve => setImmediate(resolve));

test('inactive virtual controllers preview their actual declared layout without native output', async () => {
  const h = await harness(() => status(null));
  assert.equal(h.requests.length, 0);
  const controls = h.handlers.controls();
  assert.deepEqual(JSON.parse(JSON.stringify(controls.map(control => [control.capability.id, control.value.normalized]))), [['steer', 12], ['view', null], ['fire', 0]]);
  const cleanup = h.handlers.mount(); await settle();
  assert.equal(h.handlers.mode, 'preview'); assert.equal(h.requests.length, 1);
  cleanup(); assert.equal(h.timers.size, 0); assert.equal(h.events.size, 0);
});

test('only the matching applied revision supplies live axes, hats and button values', async () => {
  let current = owner;
  const h = await harness(request => request.command === 'profile_status' ? status(current) : capture());
  const cleanup = h.handlers.mount(); await settle();
  assert.equal(h.handlers.mode, 'live');
  assert.deepEqual(JSON.parse(JSON.stringify(h.handlers.controls().map(control => control.value.normalized))), [-123, 2, 1]);
  assert.equal(h.requests[1].nodeId, 'virtual');
  current = { ...owner, profileRevision: 3 }; h.timers.get(1)(); await settle();
  assert.equal(h.handlers.mode, 'preview'); assert.equal(h.requests.length, 3);
  assert.ok(h.requests.every(request => ['profile_status', 'profile_runtime_inspect'].includes(request.command)));
  cleanup();
});

test('navigation cancels a pending live capture and hidden pages stop polling', async () => {
  let release;
  const h = await harness(request => request.command === 'profile_status' ? status(owner) : new Promise(resolve => { release = resolve; }));
  const cleanup = h.handlers.mount(); await settle(); cleanup(); release(capture()); await settle();
  assert.equal(h.handlers.mode, 'preview'); assert.equal(h.timers.size, 0); assert.equal(h.events.size, 0);
  const hidden = await harness(() => status(owner)); hidden.document.hidden = true;
  const stop = hidden.handlers.mount(); await settle(); assert.equal(hidden.requests.length, 0); stop();
});

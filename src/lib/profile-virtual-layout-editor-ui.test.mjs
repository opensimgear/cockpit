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

const modules = await loadModules(['./profile-graph', './profile-editor']);
const graph = modules.get('./profile-graph'), { blankProfile } = modules.get('./profile-editor');
const plain = value => JSON.parse(JSON.stringify(value));
const output = () => ({ id: 'virtual', name: 'Controls', required: true, ports: [], layout: {
  buttons: ['button-1', 'fire'], axes: [{ portId: 'steer', range: 'bipolar', fallback: -12 }], hats: ['view'],
} });
const filename = new URL('./ProfileVirtualEditor.svelte', import.meta.url);
const source = (await readFile(filename, 'utf8')).replace('</script>', 'capture({resize,axis,limit});</script>');
const code = ts.transpileModule(compile(source, { filename: filename.pathname, generate: 'server' }).js.code, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;

function harness(value = output(), change) {
  const exports = {}, edits = [];
  let handlers;
  vm.runInNewContext(code, { exports, TextEncoder, capture(value) { handlers = value; }, require(name) {
    if (name === 'svelte/internal/server') return server;
    if (name === 'svelte') return svelte;
    if (name.endsWith('.svelte')) return { default() {} };
    if (modules.has(name)) return modules.get(name);
    throw Error(`Unexpected virtual editor dependency ${name}`);
  } });
  const body = render(exports.default, { props: { output: value, change(next) {
    edits.push(plain(next)); return change?.(next);
  } } }).body;
  return { body, edits, handlers };
}

test('the virtual settings expose every supported control count and axis settings without writing on render', () => {
  const h = harness();
  for (const label of ['Buttons', 'Axes', 'Hats', 'Axis 1 range', 'Axis 1 neutral']) assert.ok(h.body.includes(`aria-label="${label}"`), label);
  assert.equal(h.edits.length, 0);
  assert.ok(h.body.indexOf('class="counts') < h.body.indexOf('class="axis-settings'));
});

test('resizing preserves existing control IDs, metadata and unrelated layout settings', () => {
  const value = output(), before = plain(value), h = harness(value);
  h.handlers.resize('buttons', { value: '4' });
  assert.deepEqual(h.edits[0].layout.buttons, ['button-1', 'fire', 'button-2', 'button-3']);
  assert.deepEqual(h.edits[0].layout.axes, before.layout.axes);
  assert.deepEqual(h.edits[0].layout.hats, before.layout.hats);
  assert.equal(h.edits[0].required, true); assert.equal(h.edits[0].id, value.id); assert.equal(h.edits[0].name, value.name);
  assert.deepEqual(plain(value), before);
});

test('new IDs avoid collisions across all input methods and new axes have valid defaults', () => {
  const value = output(); value.layout.hats = ['button-2', 'axis-1'];
  const h = harness(value);
  h.handlers.resize('buttons', { value: '3' });
  assert.equal(h.edits[0].layout.buttons.at(-1), 'button-3');
  h.handlers.resize('axes', { value: '2' });
  assert.deepEqual(h.edits[1].layout.axes[1], { portId: 'axis-2', range: 'bipolar', fallback: 0 });
  h.handlers.resize('hats', { value: '3' });
  assert.deepEqual(h.edits[2].layout.hats, ['button-2', 'axis-1', 'hat-1']);
});

test('counts enforce integral per-type and shared control limits', () => {
  const h = harness();
  for (const [kind, value] of [['buttons', '129'], ['axes', '17'], ['hats', '5'], ['buttons', '127'], ['axes', '1.5'], ['hats', '-1'], ['axes', ''], ['axes', 'NaN']]) {
    const input = { value }; h.handlers.resize(kind, input);
    assert.equal(input.value, String(output().layout[kind].length));
  }
  assert.equal(h.edits.length, 0);
  assert.equal(h.handlers.limit('buttons', 128), 126);
  h.handlers.resize('axes', { value: '16' }); assert.equal(h.edits[0].layout.axes.length, 16);
});

test('the last control cannot be removed and other control types can be set to zero', () => {
  const value = output(); value.layout = { buttons: ['fire'], axes: [], hats: [] };
  const h = harness(value); h.handlers.resize('buttons', { value: '0' }); assert.equal(h.edits.length, 0);
  const other = harness(); other.handlers.resize('axes', { value: '0' }); assert.deepEqual(other.edits[0].layout.axes, []);
});

test('axis range and neutral edits are bounded and keep the same logical input', () => {
  const value = output(), before = plain(value), h = harness(value);
  h.handlers.axis(0, 'range', { value: 'unipolar' });
  assert.deepEqual(h.edits[0].layout.axes[0], { portId: 'steer', range: 'unipolar', fallback: 0 });
  h.handlers.axis(0, 'fallback', { value: '1234' }); assert.equal(h.edits[1].layout.axes[0].fallback, 1234);
  for (const value of ['32768', '-32769', '1.5', '']) h.handlers.axis(0, 'fallback', { value });
  assert.equal(h.edits.length, 2); assert.deepEqual(plain(output()), before);
});

test('count growth uses the existing graph layout mutation and protects connected inputs on shrink', () => {
  let value = { document: blankProfile('11111111-1111-4111-8111-111111111111'), assignments: [] };
  value = graph.graphSetVirtual(value, { id: 'virtual', name: 'Controls', required: false, layout: { buttons: ['fire'], axes: [], hats: [] } });
  const input = value.document.virtualOutputs[0].ports[0];
  value.document.resources = [{ id: 'source', name: 'Source', kind: 'device', required: false, ports: [{ ...plain(input), id: 'pressed', direction: 'output' }] }];
  value = graph.graphConnect(value, { nodeId: 'source', portId: 'pressed' }, { nodeId: 'virtual', portId: 'fire' });
  const original = plain(value);
  const h = harness(value.document.virtualOutputs[0], next => { value = graph.graphSetVirtual(value, next); });
  h.handlers.resize('buttons', { value: '2' }); assert.equal(value.document.virtualOutputs[0].ports.length, 2);
  assert.deepEqual(plain(value.document.bindings), original.document.bindings);
  const protectedEditor = harness(value.document.virtualOutputs[0], next => { value = graph.graphSetVirtual(value, next); });
  protectedEditor.handlers.resize('axes', { value: '1' });
  const beforeRemoval = plain(value);
  const final = harness(value.document.virtualOutputs[0], next => { value = graph.graphSetVirtual(value, next); });
  final.handlers.resize('buttons', { value: '0' }); assert.deepEqual(plain(value), beforeRemoval);
});

import assert from 'node:assert/strict';
import test from 'node:test';
import { loadModules } from '../../test-module-loader.mjs';

const path = './profiles/routing/transform-inputs';
const modules = await loadModules([path]);
const { currentInputPort, selectedSource, transformInputSpecs, laneInputs, revisedInputs } = modules.get(path);
const { processingTemplate } = modules.get('./profile-processing');
const state = { delivery: 'state', schema: { type: 'boolean' }, freshnessMs: 1000, fallback: null };
const choice = (id, direction = 'output') => ({
  id, key: 'key-' + id, profilePortId: id, direction, observed: null, contract: state,
});
const first = choice('one'), second = choice('two'), third = choice('three');
const choices = { stick: [first, second, third], panel: [choice('lamp', 'input')] };
const gate = processingTemplate('gate', 'gate-1', state);
const or = processingTemplate('any', 'or-1', state);
const endpoint = port => ({ nodeId: 'stick', port });
const lane = { transforms: [or.id], sources: [{ nodeId: 'stick', portId: first.id }] };
const binding = (port, to) => ({
  from: { nodeId: 'stick', portId: port.id },
  to: { nodeId: or.id, portId: to },
});
const document = { processingNodes: [or], bindings: [binding(first, 'first'), binding(second, 'second')] };

test('saved and observed ports preserve identity across a discovery refresh', () => {
  const descriptor = { id: 'button' };
  const expected = { ...first, observed: { descriptor, contractHash: 'expected' } };
  const different = { ...expected, observed: { descriptor, contractHash: 'other' } };
  const current = { ...expected, key: 'new-key' };
  assert.equal(currentInputPort(choices, endpoint({ ...second, key: 'old-key' })), second);
  assert.equal(currentInputPort({ stick: [different, current] }, endpoint(expected)), current);
  assert.equal(currentInputPort({ stick: [different] }, endpoint(expected)), undefined);
  assert.equal(currentInputPort({}, endpoint(first)), undefined);
  assert.equal(currentInputPort(choices, endpoint({ ...first, profilePortId: null })), undefined);
});

test('selection resolves only an existing output on the exact source', () => {
  const select = (nodeId, key) => selectedSource(choices, JSON.stringify([nodeId, key]));
  assert.equal(select('stick', second.key).port, second);
  assert.equal(select('stick', second.key).nodeId, 'stick');
  assert.equal(select('missing', second.key), undefined);
  assert.equal(select('panel', 'key-lamp'), undefined);
  assert.equal(selectedSource(choices, 'malformed'), undefined);
});

test('a Gate keeps its value input in the chain while its gate remains selectable', () => {
  for (const contract of [state, undefined]) {
    const [control, extra] = transformInputSpecs([gate, or], contract);
    assert.equal(control.key, 'gate-1/gate');
    assert.equal(control.addAfter, false);
    assert.equal(control.canRemove, false);
    assert.equal(extra.key, 'or-1/second');
    assert.equal(extra.addAfter, true);
    assert.equal(extra.canAdd, true);
    assert.equal(extra.canRemove, false);
  }
});

test('only added inputs are removable and no more than eight inputs can be authored', () => {
  const added = Array.from({ length: 6 }, (_, index) => ({ ...or.inputs[1], id: 'extra-' + index }));
  const full = { ...or, inputs: [...or.inputs, ...added] };
  const slots = transformInputSpecs([full], state);
  assert.equal(slots.length, 7);
  assert.equal(slots[0].canRemove, false);
  assert.ok(slots.slice(1).every(slot => slot.canRemove));
  assert.ok(slots.every(slot => !slot.canAdd));
  assert.equal(slots.filter(slot => slot.addAfter).length, 1);
  assert.equal(slots.at(-1).addAfter, true);
});

test('lanes resolve saved inputs but never reinstate a field cleared in an incomplete draft', () => {
  const saved = laneInputs(document, lane, choices);
  assert.equal(saved.groups[0].id, or.id);
  assert.equal(saved.fields[0].endpoint.port, first);
  assert.equal(saved.fields[1].endpoint.port, second);
  const draft = { from: endpoint(third), transforms: [or] };
  const pending = laneInputs(document, lane, choices, draft);
  assert.equal(pending.fields[0].endpoint.port, third);
  assert.equal(pending.fields[1].endpoint, undefined);
  const inputs = { 'or-1/second': endpoint(first) };
  assert.equal(laneInputs(document, lane, choices, { ...draft, inputs }).fields[1].endpoint.port, first);
  assert.equal(laneInputs(document, lane, choices).fields[1].endpoint.port, second);
});

test('missing ports and retired transforms do not create phantom lane fields', () => {
  assert.equal(laneInputs(document, lane, {}).fields.length, 0);
  assert.equal(laneInputs(document, { ...lane, sources: [] }, choices).fields.length, 0);
  const removed = laneInputs(document, { ...lane, transforms: ['missing'] }, choices);
  assert.equal(removed.fields.length, 1);
  assert.equal(removed.groups.length, 0);
  assert.equal(laneInputs({ ...document, bindings: [] }, lane, choices).fields[1].endpoint, undefined);
});

test('revising a chain preserves side inputs, honors overrides and leaves committed bindings untouched', () => {
  const before = structuredClone(document.bindings);
  const revise = changes => revisedInputs([or, gate], state, document.bindings, choices, changes);
  const kept = revise({});
  assert.deepEqual(Object.keys(kept), ['or-1/second']);
  assert.equal(kept['or-1/second'].port, second);
  const replaced = revise({ 'or-1/second': endpoint(third), 'gate-1/gate': endpoint(first) });
  assert.equal(replaced['or-1/second'].port, third);
  assert.equal(replaced['gate-1/gate'].port, first);
  assert.deepEqual(Object.keys(revise({ 'or-1/second': null })), []);
  assert.deepEqual(document.bindings, before);
});

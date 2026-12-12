import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { performance } from 'node:perf_hooks';
import * as diagram from './profile-diagram.ts';
import { loadModules } from './test-module-loader.mjs';

const editor = (await loadModules(['./profile-editor'], new Map([['./profile-diagram', diagram]]))).get('./profile-editor');
const { PROFILE_BLOCK_WIDTH: width, PROFILE_BLOCK_HEIGHT: height, profileAutoLayout } = editor;
const fixture = async file => JSON.parse(await readFile(new URL('../../tests/fixtures/profiles/' + file, import.meta.url), 'utf8'));

// Time the public operation separately from coverage collection, fixture I/O,
// path sampling and assertions. Report the median of three independent calls.
function checkDuration(t, budget, count, route) {
  const samples = [];
  for (let i = 0; i < 3; i++) {
    const start = performance.now();
    const results = route();
    samples.push(performance.now() - start);
    for (const paths of results) assert.equal(paths.length, count, 'a faster route must still draw every binding');
  }
  const median = samples.toSorted((a, b) => a - b)[1];
  t.diagnostic('Routing times in ms: ' + samples.map(Math.round).join(', '));
  assert.ok(median < budget, 'Median routing time exceeded ' + budget + ' ms');
}

test('complete profile routing takes less than three seconds', async t => {
  const doc = await fixture('complete-rig.json');
  const ids = [...doc.resources, ...doc.processingNodes, ...doc.virtualOutputs, ...(doc.desktopOutputs ?? [])].map(node => node.id);
  const nodes = profileAutoLayout(ids, doc.bindings).map(({ nodeId, ...position }) => ({ id: nodeId, position }));
  checkDuration(t, 3000, doc.bindings.length, () => [diagram.diagramRoutes(nodes, doc.bindings, width, height)]);
});

test('both Feature Lab styles route in under two seconds', async t => {
  const { nodes, bindings } = await fixture('feature-lab-geometry.json');
  checkDuration(t, 2000, bindings.length, () => [
    diagram.diagramRoutes(nodes, bindings, width, height),
    diagram.diagramRoutes(nodes, bindings, width, height, { style: 'orthogonal', cornerRadius: 64 }),
  ]);
});

test('both styles route a hundred parallel inputs in under 2.5 seconds', t => {
  const nodes = [{ id: 'source', position: { x: 0, y: 0 } }, { id: 'target', position: { x: 900, y: 320 } }];
  const bindings = Array.from({ length: 100 }, (_, index) => ({
    id: 'parallel-' + String(index).padStart(3, '0'),
    from: { nodeId: 'source', portId: 'out' },
    to: { nodeId: 'target', portId: 'in' },
  }));
  checkDuration(t, 2500, 100, () => [
    diagram.diagramRoutes(nodes, bindings, width, height),
    diagram.diagramRoutes(nodes, bindings, width, height, { style: 'orthogonal', cornerRadius: 40 }),
  ]);
});

import assert from 'node:assert/strict';
import test from 'node:test';
import { componentPage, emitted, expect, render } from './browser.mjs';

const contract = { delivery: 'state', schema: { type: 'boolean' }, freshnessMs: 1000, fallback: null };
const port = (id, name, direction) => ({ id, name, direction, contract });
const source = {
  id: 'stick', name: 'Stick', kind: 'device', required: false,
  ports: [port('press', 'Trigger', 'output')],
};
const target = {
  id: 'panel', name: 'Panel', kind: 'device', required: false,
  ports: [port('red', 'Red lamp', 'input'), port('green', 'Green lamp', 'input')],
};
const bindings = target.ports.map(({ id }) => ({
  id: 'route-' + id,
  from: { nodeId: source.id, portId: 'press' },
  to: { nodeId: target.id, portId: id },
}));
const document = {
  schemaVersion: 2, id: '11111111-1111-4111-8111-111111111111', name: 'Lights', revision: 1,
  eligibility: { gameIds: [] }, resources: [source, target], bindings,
  processingNodes: [], virtualOutputs: [], visibility: [], overrides: [], companionAssignments: [],
  editor: {
    positions: [{ nodeId: source.id, x: 0, y: 0 }, { nodeId: target.id, x: 700, y: 100 }],
    viewport: { x: 0, y: 0, zoom: 1 },
  },
};

async function editor(t, readOnly = false) {
  const page = await componentPage(t);
  await render(page, 'ProfileRoutingEditor', {
    document, assignments: [], inventory: [], inventoryClient: {}, readOnly,
  }, ['change']);
  const wire = page.getByRole('button', { name: 'Inspect signals from Stick to Panel' });
  const lanes = page.getByRole('region', { name: 'Signal lanes' });
  await expect(wire).toHaveCount(1);
  return { page, wire, lanes };
}

test('Enter and Space inspect both routes in a bundle without editing or moving blocks', async t => {
  const { page, wire, lanes } = await editor(t);
  for (const key of ['Enter', 'Space']) {
    await wire.press(key);
    await expect(wire).toHaveAttribute('aria-pressed', 'true');
    await expect(lanes.getByRole('group', { name: 'Transform chain for Red lamp' })).toBeVisible();
    await expect(lanes.getByRole('group', { name: 'Transform chain for Green lamp' })).toBeVisible();
    await lanes.getByRole('button', { name: 'Disconnect Red lamp' }).press('Escape');
    await expect(lanes).toBeHidden();
    await expect(wire).toHaveAttribute('aria-pressed', 'false');
  }
  assert.deepEqual(await emitted(page), []);
});

test('zoom, cancel, drag and keyboard movement keep screen and document coordinates separate', async t => {
  const page = await componentPage(t);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await render(page, 'ProfileCanvas', {
    document, assignments: [], inventory: [], inventoryClient: {}, fitOnMount: false,
  }, ['change']);
  const block = page.getByRole('button', { name: /Panel/ }).filter({ hasText: 'Panel' });
  const canvas = page.getByRole('application', { name: 'Profile canvas' });
  const zoom = page.getByLabel('Canvas zoom');
  await expect(zoom).toHaveText('100%');
  await page.getByRole('button', { name: 'Zoom in' }).click();
  await expect(zoom).toHaveText('120%');
  await expect(block).toBeVisible();
  const bounds = await block.boundingBox();
  const start = { x: Math.round(bounds.x + bounds.width / 2), y: Math.round(bounds.y + bounds.height / 2) };
  async function drag() {
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await page.mouse.move(start.x + 60, start.y + 24, { steps: 4 });
  }

  await canvas.focus();
  await drag();
  await page.keyboard.press('Escape');
  await page.mouse.up();
  assert.deepEqual(await emitted(page), []);
  await drag();
  await page.mouse.up();
  const changes = await emitted(page);
  assert.equal(changes.length, 1);
  const [{ args: [moved, label] }] = changes;
  assert.equal(label, 'Move component');
  assert.deepEqual(moved.editor.positions.find(item => item.nodeId === 'panel'), { nodeId: 'panel', x: 750, y: 120 });
  assert.deepEqual(moved.bindings, document.bindings);

  // The host owns the document. Without feeding the emitted change back, the next edit starts at the original position.
  await block.press('Alt+Shift+ArrowUp');
  const next = await emitted(page);
  assert.equal(next.length, 2);
  assert.deepEqual(next[1].args[0].editor.positions.find(item => item.nodeId === 'panel'), { nodeId: 'panel', x: 700, y: 36 });
});

test('disconnecting one lane keeps the other binding on the shared source intact', async t => {
  const { page, wire, lanes } = await editor(t);
  await wire.press('Enter');
  await lanes.getByRole('button', { name: 'Disconnect Red lamp' }).click();
  const events = await emitted(page);
  assert.equal(events.length, 1);
  const [{ name, args: [draft, label] }] = events;
  assert.equal(name, 'change');
  assert.equal(label, 'Disconnect ports');
  assert.deepEqual(draft.document.bindings, [bindings[1]]);
  assert.deepEqual(draft.document.resources, document.resources);
  assert.deepEqual(draft.assignments, []);
});

test('read-only lanes can be inspected without offering a writable transform or disconnect action', async t => {
  const { page, wire, lanes } = await editor(t, true);
  await wire.press('Enter');
  await expect(lanes).toBeVisible();
  await expect(lanes.getByRole('group', { name: /Transform chain for/ })).toHaveCount(2);
  await expect(lanes.getByRole('button', { name: /^(Disconnect|Add transformation)/, disabled: false })).toHaveCount(0);
  assert.deepEqual(await emitted(page), []);
});

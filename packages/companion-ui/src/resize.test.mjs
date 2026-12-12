import assert from 'node:assert/strict';
import test from 'node:test';
import { resizedCornerBounds } from '@opensimgear/companion-ui/presentation';

const box = Object.freeze({ x: .25, y: .25, width: .5, height: .5 });
const grid = { columns: 8, rows: 4, snap: true };

test('dragging a corner snaps the selected edges to the grid and fixes the opposite corner', () => {
  const cases = {
    nw: { x: .375, y: .5, width: .375, height: .25 },
    ne: { x: .25, y: .5, width: .625, height: .25 },
    sw: { x: .375, y: .25, width: .375, height: .75 },
    se: { x: .25, y: .25, width: .625, height: .75 },
  };
  for (const [corner, expected] of Object.entries(cases)) {
    assert.deepEqual(resizedCornerBounds(box, .13, .13, grid, corner), expected, corner);
  }
});

test('free resizing preserves sub-grid motion but never inverts or extends beyond the panel', () => {
  const free = { ...grid, snap: false };
  assert.deepEqual(resizedCornerBounds(box, -.0625, -.0625, free, 'se'),
    { x: .25, y: .25, width: .4375, height: .4375 });
  assert.deepEqual(resizedCornerBounds(box, -2, -2, free, 'nw'),
    { x: 0, y: 0, width: .75, height: .75 });
  assert.deepEqual(resizedCornerBounds(box, 2, 2, free, 'se'),
    { x: .25, y: .25, width: .75, height: .75 });
  assert.deepEqual(resizedCornerBounds(box, 2, 2, free, 'nw'),
    { x: .625, y: .5, width: .125, height: .25 });
  assert.deepEqual(resizedCornerBounds(box, -2, -2, free, 'se'),
    { x: .25, y: .25, width: .125, height: .25 });
});

test('a corner closer than one grid cell to the edge stays anchored inside the viewport', () => {
  const nearOrigin = { x: 0, y: 0, width: .0625, height: .125 };
  const nearEnd = { x: .9375, y: .875, width: .0625, height: .125 };
  assert.deepEqual(resizedCornerBounds(nearOrigin, 1, 1, grid, 'nw'), nearOrigin);
  assert.deepEqual(resizedCornerBounds(nearEnd, -1, -1, grid, 'se'), nearEnd);
});

import assert from 'node:assert/strict';
import test from 'node:test';
import { loadModules } from '../test-module-loader.mjs';

const path = './profile-canvas/coordinates';
const { arrowDelta, canvasPoint, centeredDrop, clientPoint, draggedPosition, stagePoint } = (await loadModules([path])).get(path);

function assertPoint(actual, expected) {
  assert.deepEqual({ ...actual }, { ...expected });
}

const stage = { left: 140, top: 72 };
const view = { x: -30, y: 12, zoom: 2 };

test('wire anchors and pointer hits agree after scrolling, panning and zooming', () => {
  const pointer = { clientX: 310, clientY: 224 };
  assertPoint(stagePoint(pointer, stage), { x: 170, y: 152 });
  const point = canvasPoint(pointer, stage, view);
  assertPoint(point, { x: 100, y: 70 });
  assertPoint(clientPoint(point, stage, view), { x: 310, y: 224 });
  const small = { x: 56, y: -24, zoom: 0.25 };
  const outside = { clientX: 120, clientY: 48 };
  assertPoint(canvasPoint(outside, stage, small), { x: -304, y: 0 });
});

test('one screen displacement maps to the same canvas drag as its two pointer positions', () => {
  const start = { clientX: 410, clientY: 140 };
  const offset = { x: -60, y: 24 };
  for (const zoom of [0.25, 1, 2]) {
    const camera = { ...view, zoom };
    const position = canvasPoint(start, stage, camera);
    const end = canvasPoint({ clientX: start.clientX + offset.x, clientY: start.clientY + offset.y }, stage, camera);
    assertPoint(draggedPosition(position, offset, zoom), end);
  }
});

test('palette drops center a block in canvas units before bounding its position', () => {
  const size = { width: 288, height: 128 };
  assertPoint(centeredDrop({ x: 100, y: 70 }, size), { x: -44, y: 6 });
  assertPoint(centeredDrop({ x: 1e6 + 144, y: -1e6 }, size), { x: 1e6, y: -1e6 });
  assertPoint(centeredDrop({ x: -2e6, y: 2e6 }, size), { x: -1e6, y: 1e6 });
});

test('arrow shortcuts move one axis, pan in the opposite direction and leave other keys alone', () => {
  assertPoint(arrowDelta('ArrowLeft', 16), { x: -16, y: 0 });
  assertPoint(arrowDelta('ArrowDown', 64), { x: 0, y: 64 });
  assertPoint(arrowDelta('ArrowRight', -40), { x: -40, y: 0 });
  assertPoint(arrowDelta('ArrowUp', -40), { x: 0, y: 40 });
  assert.equal(arrowDelta('Escape', 16), undefined);
});

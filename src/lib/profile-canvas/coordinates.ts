import type { CanvasPoint, CanvasViewport } from '../profile-canvas';

type ClientPoint = { clientX: number; clientY: number };
type StageOrigin = { left: number; top: number };

/** Zoom is anchored in screen pixels relative to the stage, before applying the camera. */
export function stagePoint(pointer: ClientPoint, stage: StageOrigin): CanvasPoint {
  return { x: pointer.clientX - stage.left, y: pointer.clientY - stage.top };
}

export function canvasPoint(pointer: ClientPoint, stage: StageOrigin, view: CanvasViewport): CanvasPoint {
  const local = stagePoint(pointer, stage);
  return { x: (local.x - view.x) / view.zoom, y: (local.y - view.y) / view.zoom };
}

export function clientPoint(anchor: CanvasPoint, stage: StageOrigin, view: CanvasViewport): CanvasPoint {
  return {
    x: stage.left + view.x + anchor.x * view.zoom,
    y: stage.top + view.y + anchor.y * view.zoom,
  };
}

/** A drag delta already excludes both stage and camera offsets. */
export function draggedPosition(origin: CanvasPoint, delta: CanvasPoint, zoom: number): CanvasPoint {
  return { x: origin.x + delta.x / zoom, y: origin.y + delta.y / zoom };
}

export function centeredDrop(point: CanvasPoint, size: { width: number; height: number }): CanvasPoint {
  const clamp = (value: number) => Math.min(1e6, Math.max(-1e6, value));
  return { x: clamp(point.x - size.width / 2), y: clamp(point.y - size.height / 2) };
}

export function arrowDelta(key: string, step: number): CanvasPoint | undefined {
  switch (key) {
    case 'ArrowLeft': return { x: -step, y: 0 };
    case 'ArrowRight': return { x: step, y: 0 };
    case 'ArrowUp': return { x: 0, y: -step };
    case 'ArrowDown': return { x: 0, y: step };
  }
}

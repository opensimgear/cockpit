export type WirePoint = { x: number; y: number };

export function orthogonalSegments(points: readonly WirePoint[]): boolean {
  return points.every((point, index) => {
    if (index === 0) return true;
    const previous = points[index - 1];
    // Exactly one coordinate must change. A repeated point is not a segment.
    return (point.x === previous.x) !== (point.y === previous.y);
  });
}

/** Handles may sit on a bend, an endpoint or any point along a straight span. */
export function profileWireHandleOnRoute(point: WirePoint, points: readonly WirePoint[]): boolean {
  return points.some((a, index) => {
    const b = points[index + 1];
    if (!b) return false;
    return a.x === b.x
      ? point.x === a.x && point.y >= Math.min(a.y, b.y) && point.y <= Math.max(a.y, b.y)
      : point.y === a.y && point.x >= Math.min(a.x, b.x) && point.x <= Math.max(a.x, b.x);
  });
}

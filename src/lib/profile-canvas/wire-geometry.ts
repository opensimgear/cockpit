import { orthogonalSegments, profileWireHandleOnRoute, type WirePoint } from '../profiles/domain/wire-path.ts';

export { profileWireHandleOnRoute, type WirePoint };

export const equal = (a: WirePoint, b: WirePoint) => a.x === b.x && a.y === b.y;

export function validPoints(points: readonly WirePoint[]): boolean {
  return points.length >= 2 && points.length <= 128 &&
    points.every(point => Number.isFinite(point.x) && Number.isFinite(point.y) &&
      Math.abs(point.x) <= 1_000_000 && Math.abs(point.y) <= 1_000_000) &&
    orthogonalSegments(points);
}

function redundantCorner(a: WirePoint, b: WirePoint, c: WirePoint): boolean {
  // A reversal is intentional geometry. Remove b only if it lies between a and c.
  return (a.x === b.x && b.x === c.x && (b.y - a.y) * (c.y - b.y) >= 0) ||
    (a.y === b.y && b.y === c.y && (b.x - a.x) * (c.x - b.x) >= 0);
}

/** Remove empty segments and redundant corners without altering the drawn path. */
export function profileWireCorners(points: readonly WirePoint[]): WirePoint[] {
  return handleCorners(points, []);
}

export function handleCorners(points: readonly WirePoint[], handles: readonly WirePoint[]): WirePoint[] {
  const result: WirePoint[] = [];
  for (const point of points) {
    if (result.length && equal(result.at(-1)!, point)) continue;
    result.push({ ...point });
    while (result.length >= 3) {
      const [a, b, c] = result.slice(-3);
      if (!redundantCorner(a, b, c) || handles.some(handle => equal(handle, b))) break;
      result.splice(result.length - 2, 1);
    }
  }
  return result;
}

export function orthogonalJoin(a: WirePoint, b: WirePoint, axis: 'x' | 'y'): WirePoint[] {
  if (equal(a, b)) return [a];
  if (axis === 'x' ? a.y === b.y : a.x === b.x) return [a, b];
  const middle = a[axis] === b[axis] ? a[axis] + 20 : (a[axis] + b[axis]) / 2;
  return axis === 'x'
    ? [a, { x: middle, y: a.y }, { x: middle, y: b.y }, b]
    : [a, { x: a.x, y: middle }, { x: b.x, y: middle }, b];
}

function anchorWithHandles(
  points: readonly WirePoint[], start: WirePoint, end: WirePoint, handles: readonly WirePoint[],
): WirePoint[] {
  // Handles can sit in the middle of a span. Visit them in the wire's travel order.
  const inner: WirePoint[] = [];
  for (let index = 0; index < points.length - 1; index++) {
    const a = points[index];
    const b = points[index + 1];
    if (index > 0) inner.push(a);
    const distance = (point: WirePoint) => Math.hypot(point.x - a.x, point.y - a.y);
    const span = handles
      .filter(handle => !equal(handle, a) && !equal(handle, b) && profileWireHandleOnRoute(handle, [a, b]))
      .sort((left, right) => distance(left) - distance(right));
    inner.push(...span);
  }
  if (!inner.length) return [];
  const anchored = handleCorners([
    ...orthogonalJoin(start, inner[0], 'x'),
    ...inner.slice(1),
    ...orthogonalJoin(inner.at(-1)!, end, 'x').slice(1),
  ], handles);
  return validPoints(anchored) ? anchored : [];
}

function anchorStraightWire(start: WirePoint, end: WirePoint): WirePoint[] {
  if (start.y === end.y && end.x > start.x) return [{ ...start }, { ...end }];
  const lane = Math.max(start.x + 20, (start.x + end.x) / 2);
  return profileWireCorners([start, { x: lane, y: start.y }, { x: lane, y: end.y }, end]);
}

/** Re-anchor a saved path after blocks move, retaining its manually chosen lanes. */
export function profileAnchorWireRoute(
  points: readonly WirePoint[], start: WirePoint, end: WirePoint, handles: readonly WirePoint[] = [],
): WirePoint[] {
  if (!validPoints(points)) return [];
  if (equal(points[0], start) && equal(points.at(-1)!, end)) return points.map(point => ({ ...point }));
  if (handles.length) return anchorWithHandles(points, start, end, handles);
  if (points.length === 2) return anchorStraightWire(start, end);

  const inner = points.slice(1, -1).map(point => ({ ...point }));
  // A single shared bend cannot serve two different endpoint heights.
  if (inner.length === 1) return [];
  const first = inner[0];
  const last = inner.at(-1)!;
  // When a block overtakes a bend, add a short horizontal lead back to the saved lane.
  if (first.x > start.x) first.y = start.y;
  else inner.unshift({ x: start.x + 20, y: start.y }, { x: start.x + 20, y: first.y });
  if (last.x < end.x) last.y = end.y;
  else inner.push({ x: end.x - 20, y: last.y }, { x: end.x - 20, y: end.y });
  const anchored = profileWireCorners([start, ...inner, end]);
  return validPoints(anchored) ? anchored : [];
}

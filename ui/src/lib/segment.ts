// Does a pointer stroke cross a box? A fast drag reports points tens of pixels apart: testing
// only those points (or points sampled between them) misses a narrow clip, or a note whose
// corner the stroke clips on a diagonal. The whole segment is tested against the box instead.

/**
 * True when the segment (ax, ay)–(bx, by) touches the box [x0, x1] × [y0, y1], edges included
 * (Liang–Barsky clipping). A zero-length segment is a point test.
 */
export function segmentHitsBox(ax: number, ay: number, bx: number, by: number, x0: number, y0: number, x1: number, y1: number): boolean {
  let t0 = 0, t1 = 1;
  const dx = bx - ax, dy = by - ay;
  const clip = (p: number, q: number) => {
    if (p === 0) return q >= 0; // parallel to this edge: inside its slab or not at all
    const r = q / p;
    if (p < 0) { if (r > t1) return false; if (r > t0) t0 = r; }
    else { if (r < t0) return false; if (r < t1) t1 = r; }
    return true;
  };
  return clip(-dx, ax - x0) && clip(dx, x1 - ax) && clip(-dy, ay - y0) && clip(dy, y1 - ay);
}

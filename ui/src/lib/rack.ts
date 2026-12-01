// Channel Rack window logic: how wide the window wants to be, where a channel moves.
import { gridW } from './pattern';

/**
 * The widest grid the window grows to on its own, in steps (16 bars). In practice the screen is
 * the limit: the window grows until it spans it, and only then does the grid scroll.
 */
export const RACK_FIT_STEPS = 256;
/** Docked at its automatic width, the rack shows at most one bar (FL); a longer pattern scrolls (it shares the row with the Playlist). */
export const RACK_DOCK_FIT_STEPS = 16;

/**
 * The Channel Rack's width (px) for a pattern of `steps` steps: exactly the pattern at step width
 * `cw` (2 bars show 2 bars), at most `RACK_FIT_STEPS` steps' worth, then no more than `room` (the
 * space to the screen's right edge) and no less than `min`. `left`: the channel strip; `pad`:
 * the frame around the grid. The greyed steps past the pattern (a click there lengthens it) show
 * when the user drags the window wider, as in FL; the fit no longer adds a greyed bar of its own.
 */
export function rackFitWidth(steps: number, o: { left: number; cw: number; pad: number; min: number; room: number }): number {
  const shown = Math.min(steps, RACK_FIT_STEPS);
  const want = o.left + gridW(shown, o.cw) + o.pad;
  return Math.round(Math.max(o.min, Math.min(want, o.room)));
}

/**
 * A width the user drags the floating rack to, snapped to the grid (FL): the nearest width that
 * shows whole beats (4 steps), so the window never ends in a cut-off step. Kept within `min`
 * and `max` (the screen), in beats while those allow it.
 */
export function rackSnapWidth(w: number, o: { left: number; cw: number; pad: number; min: number; max: number }): number {
  const at = (beats: number) => o.left + gridW(beats * 4, o.cw) + o.pad;
  const beat = at(2) - at(1);
  let n = Math.max(1, Math.round((w - at(1)) / beat) + 1);
  while (n > 1 && at(n) > o.max) n--;
  while (at(n) < o.min && at(n + 1) <= o.max) n++;
  return Math.round(Math.max(o.min, Math.min(at(n), o.max)));
}

/**
 * The docked Channel Rack's width (px) when the user has not set one: the pattern's own steps
 * (no greyed extra bar) at the compact step width `cw`, no less than `min`. Docked, the rack shares
 * the row with the Playlist, so it takes what the beat needs, up to `RACK_DOCK_FIT_STEPS` (a 4-bar
 * pattern took over 1000 px and left the Playlist at its minimum); the grid scrolls for longer ones.
 */
export function rackDockFitWidth(steps: number, o: { left: number; cw: number; pad: number; min: number }): number {
  return Math.round(Math.max(o.min, o.left + gridW(Math.min(Math.max(steps, 1), RACK_DOCK_FIT_STEPS), o.cw) + o.pad));
}

/**
 * Where a window of width `w` at `x` goes so that it stays on a screen `screen` px wide with
 * `margin` px to spare: it keeps its place while it fits and slides left when it has grown past
 * the right edge (the Channel Rack widening with its pattern).
 */
export function fitOnScreen(x: number, w: number, screen: number, margin = 10): { x: number; w: number } {
  const ww = Math.min(w, Math.max(0, screen - 2 * margin));
  return { x: Math.max(margin, Math.min(x, screen - margin - ww)), w: ww };
}

/** Alt+↑ / ↓: the index channel `i` of `n` moves to by `d`, or null at the top / bottom. */
export function moveIndex(i: number, n: number, d: number): number | null {
  const to = i + d;
  return i < 0 || to < 0 || to >= n || to === i ? null : to;
}

/** Convert a gap in the current list to the index after removing the dragged channel. */
export function rackMoveIndex(from: number, slot: number): number | null {
  if (from < 0) return null;
  const index = slot > from ? slot - 1 : slot;
  return index === from ? null : index;
}

/** A sample dropped near a row boundary creates a channel. The middle replaces its sound. */
export function rackSampleDrop(offset: number, height: number): 'before' | 'after' | 'replace' {
  const edge = Math.min(6, height / 4);
  if (offset < edge) return 'before';
  if (offset >= height - edge) return 'after';
  return 'replace';
}

// The Playlist's right button over the clip area (FL): a right-click on a clip's body deletes
// it at once, a right-drag deletes every clip its stroke crosses (one undo step), and a
// right-click on empty space only drops the selection. A double right-click on empty space,
// the second press held, is FL's quick mute: the stroke mutes every clip it crosses, or
// unmutes them when the first clip it crosses was muted (one undo step). Extracted from
// Playlist.tsx so the gesture runs in plain vitest: the view passes its hit tests, its
// selection and the window-level drag in `PlRightDeps`.
import type { Clip, Id, Op } from '../api/types';
import { t as tl } from '../lib/i18n';
import { armMuteSweep, takeMuteSweep } from '../lib/muteArm';

/** A pointer event as this gesture reads it: client px, and the grid point (`pt`). */
export interface PlRightEv { clientX: number; clientY: number; x: number; y: number }

/** What the press landed on: the clip (none = empty space), and whether it is a comp boundary. */
export interface PlRightHit { id: Id; boundary: boolean }

export interface PlRightDeps {
  clips(): readonly Clip[];
  /** Every clip whose box the segment a–b crosses (the stroke between two reported points),
   * nearest to `a` first: the mute sweep's first clip sets its direction. */
  onSegment(a: { x: number; y: number }, b: { x: number; y: number }): Id[];
  gesture(label: string): { update(ops: Op[]): void; end(): void };
  sel(): readonly Id[];
  setSel(ids: Id[]): void;
  /** Window-level drag until the button comes up. */
  track(move: (ev: PlRightEv) => void, up: (ev: PlRightEv) => void): void;
  /** The page's forced cursor for the drag (null clears it). */
  cursor(c: string | null): void;
  say(msg: string): void;
  /** A click (no drag) on a comp boundary: its menu. */
  boundaryMenu(): void;
}

/** How far (client px) a right press travels before it is a drag that deletes. */
const DRAG_PX = 5;

export function playlistRightDown(d: PlRightDeps, e: PlRightEv, h: PlRightHit | null) {
  // every right press consumes the armed click, so only the second press of the pair sweeps
  if (takeMuteSweep('pl', e.clientX, e.clientY) && !h) return muteSweep(d, e);
  deleteStroke(d, e, h);
}

function deleteStroke(d: PlRightDeps, e: PlRightEv, h: PlRightHit | null) {
  const sx = e.clientX, sy = e.clientY;
  let g: ReturnType<PlRightDeps['gesture']> | null = null;
  const del = (cid: Id | undefined) => {
    if (cid == null || !g || !d.clips().some(c => c.id === cid)) return;
    g.update([{ op: 'removeClips', ids: [cid] }]);
    if (d.sel().includes(cid)) d.setSel(d.sel().filter(x => x !== cid));
  };
  // a press on a clip's body deletes it at once; a comp boundary keeps its menu
  const start = () => { g = d.gesture(tl('a.pl.deleteClips')); d.cursor('not-allowed'); if (h) del(h.id); };
  if (h && !h.boundary) start();
  // a fast stroke reports far-apart points: every clip the path between them crosses goes (FL),
  // narrow ones too, not only the ones under the reported points
  let last = { x: e.x, y: e.y };
  d.track(ev => {
    if (!g && Math.hypot(ev.clientX - sx, ev.clientY - sy) > DRAG_PX) start();
    if (!g) return;
    const q = { x: ev.x, y: ev.y };
    for (const id of d.onSegment(last, q)) del(id);
    last = q;
  }, () => {
    d.cursor(null);
    if (g) { g.end(); return; }
    if (h?.boundary) { d.boundaryMenu(); return; }
    // FL: a right-click on empty space only drops the selection, no menu. It also arms the
    // quick mute: a second right press here at once sweeps mute.
    if (d.sel().length) d.setSel([]);
    armMuteSweep('pl', sx, sy);
  });
}

function muteSweep(d: PlRightDeps, e: PlRightEv) {
  const g = d.gesture(tl('a.pl.muteClips'));
  let val: boolean | null = null, n = 0;
  const done = new Set<Id>();
  let last = { x: e.x, y: e.y };
  const sweep = (ev: PlRightEv) => {
    const q = { x: ev.x, y: ev.y };
    const put: Clip[] = [];
    for (const id of d.onSegment(last, q)) {
      const c = d.clips().find(x => x.id === id);
      if (!c || done.has(id)) continue;
      // the first clip the stroke crosses decides: muted → the sweep unmutes, else it mutes
      if (val == null) val = !c.muted;
      done.add(id);
      if (!!c.muted !== val) put.push({ ...c, muted: val });
    }
    last = q;
    if (put.length) { n += put.length; g.update([{ op: 'putClips', clips: put }]); }
  };
  d.cursor('pointer');
  d.say(tl('a.pl.muteSweep'));
  d.track(sweep, ev => {
    sweep(ev);
    d.cursor(null);
    g.end();
    d.say(n ? tl(val ? 'a.pl.mutedClips' : 'a.pl.unmutedClips', { n }) : tl('a.pl.muteSweepNone'));
  });
}

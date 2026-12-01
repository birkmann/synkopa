// The Playlist's right button over clips, driven through fake deps: right-click delete,
// right-drag delete (fast strokes included), the comp boundary's menu, and the quick mute
// (a double right-click on empty space, the second press held and swept).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Clip, Id, Op } from '../api/types';
import { resetMuteArm } from '../lib/muteArm';
import { playlistRightDown, type PlRightEv, type PlRightHit } from './playlistRight';

/** One track of clips, 10 px per beat, 20 px tall: a clip's box is [start*10, (start+len)*10) × [0, 20). */
const clip = (id: Id, start: number, len = 2, muted?: boolean): Clip =>
  ({ id, kind: 'pat', ref: 1, track: 0, start, len, offset: 0, ...(muted ? { muted } : {}) } as unknown as Clip);

function makeDeps(init: Clip[], sel: Id[] = []) {
  let clips = init.slice();
  let selection = sel.slice();
  const rec = { gestures: [] as { label: string; ops: Op[][]; ended: number }[], says: [] as string[], cursors: [] as (string | null)[], menus: 0 };
  let move: ((ev: PlRightEv) => void) | null = null, up: ((ev: PlRightEv) => void) | null = null;
  const hitAt = (x: number, y: number): PlRightHit | null => {
    if (y < 0 || y >= 20) return null;
    const c = [...clips].reverse().find(c => x >= c.start * 10 && x < (c.start + c.len) * 10);
    return c ? { id: c.id, boundary: false } : null;
  };
  // the segment a–b against each box, sampled finely (the real one is exact): nearest to a first
  const onSegment = (a: { x: number; y: number }, b: { x: number; y: number }) => {
    const out: Id[] = [];
    for (let k = 0; k <= 200; k++) {
      const x = a.x + (b.x - a.x) * k / 200, y = a.y + (b.y - a.y) * k / 200;
      const h = hitAt(x, y);
      if (h && !out.includes(h.id)) out.push(h.id);
    }
    return out;
  };
  const deps = {
    clips: () => clips,
    onSegment,
    gesture: (label: string) => {
      const g = { label, ops: [] as Op[][], ended: 0 };
      rec.gestures.push(g);
      return {
        update(ops: Op[]) {
          g.ops.push(ops);
          for (const op of ops) {
            if (op.op === 'removeClips') clips = clips.filter(c => !op.ids.includes(c.id));
            if (op.op === 'putClips') clips = clips.map(c => op.clips.find(x => x.id === c.id) ?? c);
          }
        },
        end() { g.ended++; },
      };
    },
    sel: () => selection,
    setSel: (ids: Id[]) => { selection = ids; },
    track: (m: (ev: PlRightEv) => void, u: (ev: PlRightEv) => void) => { move = m; up = u; },
    cursor: (c: string | null) => { rec.cursors.push(c); },
    say: (msg: string) => { rec.says.push(msg); },
    boundaryMenu: () => { rec.menus++; },
  };
  const ev = (x: number, y = 10): PlRightEv => ({ clientX: x, clientY: y, x, y });
  const api = {
    rec, deps,
    clips: () => clips,
    sel: () => selection,
    /** A right press at x: what it lands on comes from the same hit test. */
    press: (x: number, y = 10, h: PlRightHit | null | undefined = undefined) => playlistRightDown(deps, ev(x, y), h === undefined ? hitAt(x, y) : h),
    move: (x: number, y = 10) => move?.(ev(x, y)),
    up: (x: number, y = 10) => up?.(ev(x, y)),
    click: (x: number, y = 10) => { api.press(x, y); api.up(x, y); },
  };
  return api;
}

beforeEach(() => resetMuteArm());
afterEach(() => vi.restoreAllMocks());

describe('Playlist right button: delete (unchanged)', () => {
  it('a right-click on a clip deletes it at once, one undo step, and drops it from the selection', () => {
    const d = makeDeps([clip(1, 0), clip(2, 4)], [1, 2]);
    d.press(5);
    expect(d.clips().map(c => c.id)).toEqual([2]); // before the button comes up
    d.up(5);
    expect(d.rec.gestures).toHaveLength(1);
    expect(d.rec.gestures[0].label).toBe('Delete clips');
    expect(d.rec.gestures[0].ended).toBe(1);
    expect(d.sel()).toEqual([2]);
  });

  it('a right-drag from empty space deletes every clip it crosses, a fast one too', () => {
    const d = makeDeps([clip(1, 2, 1), clip(2, 4, 1), clip(3, 6, 1), clip(4, 20)]);
    d.press(5);
    d.move(95); // one far-apart point: the clips between are on the stroke
    d.up(95);
    expect(d.clips().map(c => c.id)).toEqual([4]);
    expect(d.rec.gestures).toHaveLength(1);
  });

  it('a right-click on empty space only drops the selection', () => {
    const d = makeDeps([clip(1, 4)], [1]);
    d.click(5);
    expect(d.clips()).toHaveLength(1);
    expect(d.sel()).toEqual([]);
    expect(d.rec.gestures).toHaveLength(0);
  });

  it('a right-click on a comp boundary opens its menu and deletes nothing', () => {
    const d = makeDeps([clip(1, 0)]);
    d.press(5, 10, { id: 1, boundary: true });
    d.up(5);
    expect(d.rec.menus).toBe(1);
    expect(d.clips()).toHaveLength(1);
  });

  it('two quick right-clicks on two clips delete both (the second press is no mute)', () => {
    const d = makeDeps([clip(1, 0), clip(2, 2)]);
    d.click(5);
    d.click(22);
    expect(d.clips()).toEqual([]);
  });

  it('a delete stroke ending on empty space does not arm the mute: the next quick stroke deletes', () => {
    const d = makeDeps([clip(1, 2, 1), clip(2, 6, 1)]);
    d.press(5); d.move(35); d.up(35);
    d.press(35); d.move(75); d.up(75);
    expect(d.clips()).toEqual([]);
  });
});

describe('Playlist quick mute: double right-click on empty space, hold and sweep (FL)', () => {
  it('mutes every clip the sweep crosses, live, one undo step, nothing deleted', () => {
    const d = makeDeps([clip(1, 2, 1), clip(2, 4, 1), clip(3, 6, 1), clip(4, 20)]);
    d.click(5);
    d.press(5);
    d.move(45);
    expect(d.clips().find(c => c.id === 1)!.muted).toBe(true); // while the button is held
    d.move(75);
    d.up(75);
    expect(d.clips().map(c => [c.id, !!c.muted])).toEqual([[1, true], [2, true], [3, true], [4, false]]);
    const g = d.rec.gestures.at(-1)!;
    expect(g.label).toBe('Mute clips');
    expect(g.ended).toBe(1);
    expect(d.rec.gestures).toHaveLength(1);
    expect(d.rec.says.at(-1)).toBe('Muted clips: 3');
  });

  it('when the first clip crossed is muted, the sweep unmutes', () => {
    const d = makeDeps([clip(1, 2, 1, true), clip(2, 4, 1), clip(3, 6, 1, true)]);
    d.click(5);
    d.press(5); d.move(75); d.up(75);
    expect(d.clips().map(c => !!c.muted)).toEqual([false, false, false]);
    expect(d.rec.says.at(-1)).toBe('Unmuted clips: 2');
  });

  it('a sweep leftwards takes its direction from the clip nearest the press', () => {
    const d = makeDeps([clip(1, 2, 1, true), clip(2, 6, 1)]);
    d.click(85);
    d.press(85); d.move(5); d.up(5);
    // clip 2 is reached first (unmuted) → the sweep mutes, clip 1 stays muted
    expect(d.clips().map(c => !!c.muted)).toEqual([true, true]);
  });

  it('a second press on a clip deletes it: a right press on a clip never mutes', () => {
    const d = makeDeps([clip(1, 1)]);
    d.click(8); // empty, just left of the clip
    d.press(11); d.up(11);
    expect(d.clips()).toEqual([]);
  });

  it('too slow or too far: the second press is a plain right-drag (deletes)', () => {
    let now = 1000;
    vi.spyOn(performance, 'now').mockImplementation(() => now);
    const d = makeDeps([clip(1, 2, 1), clip(2, 6, 1)]);
    d.click(5);
    now += 400;
    d.press(5); d.move(35); d.up(35);
    expect(d.clips().map(c => c.id)).toEqual([2]);
    d.click(45);
    d.press(52); d.move(75); d.up(75);
    expect(d.clips()).toEqual([]);
  });

  it('a third press is a plain right button again', () => {
    const d = makeDeps([clip(1, 2, 1)]);
    d.click(5);
    d.press(5); d.up(5); // the sweep, released in place
    expect(d.rec.says.at(-1)).toBe('Mute sweep crossed no clips');
    d.press(5); d.move(35); d.up(35);
    expect(d.clips()).toEqual([]);
  });
});

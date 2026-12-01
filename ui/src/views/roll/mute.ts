// The mute sweep (FL: double right-click and hold, then drag): every note of the channel the
// stroke crosses is muted, or unmuted when the first note it crosses was already muted, so one
// sweep both mutes and un-mutes a passage. One undo step. The notes dim as the stroke reaches
// them; the status line says how many changed when the button comes up.
import { t } from '../../lib/i18n';
import { keyOf, notesText, noteWidth } from '../../lib/pattern';
import { segmentHitsBox } from '../../lib/segment';
import { rollX, rollY } from '../patternDraw';
import type { Note } from '../../api/types';
import type { Pt, RollCtx, RollMove, RollPtr } from './types';

/** `n` with its mute state set: a sounding note carries no `muted` key (as the engine writes it). */
export function withMute(n: Note, on: boolean): Note {
  if (on) return { ...n, muted: true };
  const { muted: _m, ...rest } = n;
  return rest;
}

/** Alt+M / Alt+Shift+M (FL): mute (`on`) or unmute notes `idx`. `on` undefined: mute, unless
 * every one of them is muted already, then unmute (Alt+M toggles, as it does on clips).
 * Returns the new notes, how many changed and which way it went. */
export function muteNotes(notes: readonly Note[], idx: readonly number[], on?: boolean): { notes: Note[]; changed: number; on: boolean } {
  const val = on ?? !idx.every(i => notes[i]?.muted);
  const set = new Set(idx);
  let changed = 0;
  const out = notes.map((n, i) => {
    if (!set.has(i) || !!n.muted === val) return n;
    changed++;
    return withMute(n, val);
  });
  return { notes: out, changed, on: val };
}

export function muteSweep(ctx: RollCtx, e: RollPtr) {
  const g = ctx.gest(t('b.pe.gestMuteNotes'));
  const notes = ctx.notes().slice();
  // the first note the stroke crosses decides: muted → the sweep unmutes, else it mutes
  let val: boolean | null = null, changed = 0;
  let last: Pt = e.p;
  const sweep = (m: RollMove) => {
    const a = last, b = m.p; last = b;
    const G = ctx.geo(), ch = ctx.ch();
    let dirty = false;
    // in stroke order: the note nearest the stroke's start sets the direction
    const hits: { i: number; d: number }[] = [];
    notes.forEach((n, i) => {
      if (n.ch !== ch.id) return;
      const x0 = rollX(G, n.step), y0 = rollY(G, keyOf(n, ch));
      if (segmentHitsBox(a.x, a.y, b.x, b.y, x0, y0, x0 + noteWidth(n, G.pps) - 1e-6, y0 + G.rowH - 1e-6))
        hits.push({ i, d: Math.hypot(x0 - a.x, y0 - a.y) });
    });
    hits.sort((p, q) => p.d - q.d);
    for (const { i } of hits) {
      if (val == null) val = !notes[i].muted;
      if (!!notes[i].muted === val) continue;
      notes[i] = withMute(notes[i], val);
      changed++; dirty = true;
    }
    if (dirty) g.update([ctx.notesOp(notes)]);
  };
  ctx.say(t('b.pe.muteSweep'));
  ctx.beginDrag({ cursor: 'pointer' }, sweep, m => {
    sweep(m);
    g.end();
    ctx.say(changed ? t(val ? 'b.pe.mutedX' : 'b.pe.unmutedX', { x: notesText(changed) }) : t('b.pe.muteSweepNone'));
  });
}

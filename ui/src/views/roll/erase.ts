// The eraser: the D tool, and any right-drag on the grid. Sweeping over notes removes them
// one by one (per note — the stamp tool has its own per-chord eraser).
import { t } from '../../lib/i18n';
import { keyOf, noteAt, notesText, noteWidth } from '../../lib/pattern';
import { segmentHitsBox } from '../../lib/segment';
import { rollX, rollY } from '../patternDraw';
import { DBL_SLOP } from '../../ui/drag';
import type { Pt, RollCtx, RollMove, RollPtr, RollTool } from './types';

/** `clean`: called when the press ends as a plain click that deleted nothing (the first half of
 * the mute sweep's double right-click, `grid.ts`). */
export function eraseDrag(ctx: RollCtx, e: RollPtr, clean?: () => void) {
  const g = ctx.gest(t('b.pe.gestDelNotes'));
  // the drag's own copy of the notes: deletions shrink it, indices stay stable against it
  let notes = ctx.notes().slice(), n0 = notes.length;
  let last: Pt | null = null;
  // The press deletes the note under it (the topmost). A move deletes every note of the channel
  // the stroke crossed since the last event: a fast flick reports points far apart, and testing
  // only those skipped the notes between them (FL deletes everything the stroke crosses).
  const del = (m: RollMove) => {
    const a = last; last = m.p;
    const before = notes.length;
    if (!a) {
      const i = noteAt(notes, ctx.ch().id, ctx.ch(), m.p.step, m.p.key, ctx.geo().pps);
      if (i >= 0) notes = notes.filter((_, k) => k !== i);
    } else {
      const G = ctx.geo(), ch = ctx.ch(), b = m.p;
      notes = notes.filter(n => {
        if (n.ch !== ch.id) return true;
        const x0 = rollX(G, n.step), y0 = rollY(G, keyOf(n, ch));
        // the hit box noteAt uses: right edge open, one row tall
        return !segmentHitsBox(a.x, a.y, b.x, b.y, x0, y0, x0 + noteWidth(n, G.pps) - 1e-6, y0 + G.rowH - 1e-6);
      });
    }
    if (notes.length !== before) g.update([ctx.notesOp(notes)]);
  };
  ctx.setSel(new Set<number>());
  del(e);
  ctx.beginDrag({ cursor: 'not-allowed' }, del, m => {
    g.end();
    if (notes.length < n0) ctx.say(t('b.pe.deleted', { x: notesText(n0 - notes.length) }));
    else if (clean && Math.hypot(m.p.x - e.p.x, m.p.y - e.p.y) <= DBL_SLOP) clean();
  });
}

/** Erase (D): the sweep, and the cursor that says so. */
export const eraseTool: RollTool = {
  id: 'erase',
  cursor: () => 'not-allowed',
  down(ctx, e) { eraseDrag(ctx, e); },
};

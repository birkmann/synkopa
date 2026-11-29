// The EQ graph's side margins: a band at either end of the frequency axis keeps a handle that is
// on the canvas and can be grabbed.
import { describe, expect, it } from 'vitest';
import type { EqBand } from '../../api/types';
import { fx2x } from '../../lib/eq';
import { EQ_PAD, eqInnerW, handleX } from './eq';
import { eqHit } from './eqEdit';

const band = (f: number): EqBand => ({ type: 'peak', f, g: 0, q: 1, on: true } as EqBand);
const W = 600, Wi = eqInnerW(W), H = 240;
/** canvas px → axis px, as the pointer handlers map them */
const axis = (canvasX: number) => canvasX - EQ_PAD;

describe('EQ graph margins', () => {
  it('20 Hz and 20 kHz sit inside the canvas, a margin from each side', () => {
    expect(EQ_PAD + fx2x(20, Wi)).toBe(EQ_PAD);
    expect(EQ_PAD + fx2x(20000, Wi)).toBeCloseTo(W - EQ_PAD, 6);
  });

  it('a band at 20 Hz or 20 kHz is grabbed on its whole handle, both halves on the canvas', () => {
    const lo = [band(20)], hi = [band(20000)];
    for (const cx of [EQ_PAD - 8, EQ_PAD, EQ_PAD + 8]) expect(eqHit(lo, axis(cx), H / 2, Wi, H)).toBe(0);
    for (const cx of [W - EQ_PAD + 8, W - EQ_PAD, W - EQ_PAD - 8]) expect(eqHit(hi, axis(cx), H / 2, Wi, H)).toBe(0);
  });

  it('a band below 20 Hz or above 20 kHz (typed in, or the engine limits 10 Hz / 22 kHz) is shown and hit at the margin, never off the canvas', () => {
    for (const f of [10, 12, 21000, 22000]) {
      const x = EQ_PAD + handleX(f, Wi);
      expect(x).toBeGreaterThanOrEqual(11);
      expect(x).toBeLessThanOrEqual(W - 11);
      expect(eqHit([band(f)], axis(x), H / 2, Wi, H)).toBe(0);
    }
  });
});

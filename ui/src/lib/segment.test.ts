import { describe, expect, it } from 'vitest';
import { segmentHitsBox } from './segment';

describe('segmentHitsBox', () => {
  const box = [10, 10, 20, 20] as const;
  const hits = (ax: number, ay: number, bx: number, by: number) => segmentHitsBox(ax, ay, bx, by, ...box);
  it('a stroke straight through a box hits it, even when both ends are outside', () => {
    expect(hits(0, 15, 30, 15)).toBe(true);
    expect(hits(15, 0, 15, 30)).toBe(true);
  });
  it('clipping a corner on a diagonal hits', () => {
    expect(hits(18, 8, 22, 12)).toBe(true);
  });
  it('a narrow box between two far-apart points is not skipped', () => {
    expect(segmentHitsBox(63.5, 5, 75.5, 5, 64, 0, 67, 10)).toBe(true);
  });
  it('misses: beside, before the start, after the end', () => {
    expect(hits(0, 25, 30, 25)).toBe(false);
    expect(hits(0, 0, 5, 5)).toBe(false);
    expect(hits(25, 0, 30, 30)).toBe(false);
    expect(hits(0, 0, 9, 40)).toBe(false);
  });
  it('a point is a point test, edges included', () => {
    expect(hits(10, 10, 10, 10)).toBe(true);
    expect(hits(15, 15, 15, 15)).toBe(true);
    expect(hits(21, 15, 21, 15)).toBe(false);
  });
});

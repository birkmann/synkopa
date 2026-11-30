import { describe, expect, it } from 'vitest';
import engine from './__fixtures__/fx-catalog.json';
import { bloomEff, bloomKey, voicingNotes } from './bloom';
import { mockCatalog } from '../api/mockData';

// The window draws and the mock simulates from these mirrors of crates/engine/src/dsp/bloom.rs;
// the expected values are the engine's own (bloom_tests.rs).
describe('bloom mirror', () => {
  it('macros at zero leave the preset alone and move the right way', () => {
    const base = bloomEff({ gdens: 8 });
    expect(base.gRate).toBeCloseTo(8);
    expect(base.sFb).toBeCloseTo(0.75);
    const dense = bloomEff({ gdens: 8, density: 100 });
    expect(dense.gRate).toBeCloseTo(32);
    expect(dense.rDecay).toBeCloseTo(4.5);
    expect(bloomEff({ gsync: 2, density: 100 }).gBeats).toBe(0.0625);
    const wide = bloomEff({ space: 100 });
    expect(wide.sFb).toBeLessThanOrEqual(0.98);
    expect(wide.sMix).toBeCloseTo(0.8);
  });

  it('voicings match the engine', () => {
    expect(voicingNotes(0, 1, 1)).toEqual([48, 52, 55, 60, 64, 67]);
    expect(voicingNotes(9, 2, 1)).toEqual([57, 60, 64, 69, 72, 76]);
    expect(voicingNotes(2, 1, 2)).toEqual([62, 64, 66, 67, 69, 71, 73]);
    expect(voicingNotes(0, 0, 2, true)).toHaveLength(12);
    expect(voicingNotes(7, 1, 0)).toEqual([55, 62, 67, 74, 79]);
  });

  it('Song resolves to the project key, a chosen key wins', () => {
    expect(bloomKey(bloomEff({}), 9, 2)).toMatchObject({ key: 9, scale: 2, none: false, fromSong: true });
    expect(bloomKey(bloomEff({}), null, 1).none).toBe(true);
    expect(bloomKey(bloomEff({ rkey: 3, rscale: 4 }), 9, 2)).toMatchObject({ key: 2, scale: 3, fromSong: false });
  });

  it('the mock catalog matches the engine (params and presets)', () => {
    const eng = (engine as unknown as { types: Record<string, { params: { id: string; def: number; min: number; max: number }[] }>; presets: Record<string, { name: string; params: Record<string, number> }[]> });
    const mine = mockCatalog();
    expect(mine.types.bloom!.params.map(p => [p.id, p.def, p.min, p.max])).toEqual(eng.types.bloom.params.map(p => [p.id, p.def, p.min, p.max]));
    expect(mine.presets.bloom!.map(p => [p.name, p.params])).toEqual(eng.presets.bloom.map(p => [p.name, p.params]));
  });
});

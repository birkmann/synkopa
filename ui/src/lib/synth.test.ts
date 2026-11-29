import { describe, expect, it } from 'vitest';
import { SYNTH_CATALOG as cat } from '../api/synthCatalog';
import { emptyProject, mockCatalog } from '../api/mockData';
import { applyPatternOp, PatternOpError } from './pattern';
import { clampSynth, filterDb, MODEL, newSynthChannel, presetState, synthDefaults, synthParam, synthParams, synthValue, withSynthParam, withSynthPreset } from './synth';

describe('synth catalog', () => {
  it('has the panel sections in order and complete presets', () => {
    expect(cat.sections.map(s => s.id)).toEqual(['osc1', 'osc2', 'subnoise', 'unison', 'analog', 'filter', 'ampenv', 'modenv', 'lfo1', 'lfo2', 'matrix', 'voice', 'fx', 'macros']);
    const n = synthParams(cat).length;
    expect(cat.presets.length).toBeGreaterThanOrEqual(30);
    for (const p of cat.presets) expect(Object.keys(p.params).length).toBe(n);
    expect(cat.presets.some(p => p.name === '808 Deep')).toBe(true);
    expect(mockCatalog().synth.presets.length).toBe(cat.presets.length);
  });
});

describe('synth channels', () => {
  it('a new channel plays its preset, basses at a low root', () => {
    const c = newSynthChannel(cat, 7, '808 Deep');
    expect(c.kind).toBe('synth');
    if (c.kind !== 'synth') return;
    expect(c.synth.preset).toBe('808 Deep');
    expect(c.root).toBe(36);
    const blank = newSynthChannel(cat, 8, null);
    if (blank.kind !== 'synth') throw new Error('kind');
    expect(blank.synth.params).toEqual(synthDefaults(cat));
  });

  it('a knob clamps, keeps the other values and drops the preset name', () => {
    const c = newSynthChannel(cat, 7, cat.presets[1].name);
    const d = withSynthParam(cat, c, 'flt_cutoff', 99999);
    if (d.kind !== 'synth' || c.kind !== 'synth') throw new Error('kind');
    expect(d.synth.params.flt_cutoff).toBe(synthParam(cat, 'flt_cutoff')!.max);
    expect(d.synth.preset).toBeNull();
    expect(d.synth.params.amp_r).toBe(c.synth.params.amp_r);
    expect(clampSynth(synthParam(cat, 'o1_wave')!, 2.6)).toBe(3);
    expect(synthValue(cat, { preset: null, params: {} }, 'amp_s')).toBe(synthParam(cat, 'amp_s')!.def);
    const e = withSynthPreset(cat, d, 'Supersaw Hymn');
    if (e.kind !== 'synth') throw new Error('kind');
    expect(e.synth).toEqual(presetState(cat, 'Supersaw Hymn'));
  });

  it('putChannel validates synth parameters like the engine', () => {
    const p = emptyProject();
    const c = newSynthChannel(cat, p.nextId, 'Pluck Future');
    expect(applyPatternOp(p, { op: 'putChannel', channel: c }, true)).toBe(true);
    expect(p.channels!.some(x => x.id === c.id)).toBe(true);
    const bad = structuredClone(c);
    if (bad.kind === 'synth') bad.synth.params.nope = 1;
    expect(() => applyPatternOp(p, { op: 'putChannel', channel: bad }, true)).toThrow(PatternOpError);
  });
});

describe('filter response (the panel plot)', () => {
  const at = (model: number, mode: number, res: number, f: number, hpf = 20) => filterDb(model, mode, 1000, res, hpf, f);
  it('draws each model like the engine: four-pole ladder 12 dB down at the cutoff', () => {
    expect(at(MODEL.clean, 1, 0, 50)).toBeCloseTo(0, 1);
    expect(at(MODEL.ladder, 1, 0, 1000)).toBeCloseTo(-12, 0);
    expect(at(MODEL.ladder, 0, 0, 1000)).toBeCloseTo(-6, 0);
    // resonance: the ladder loses its bass, the cascade keeps it
    expect(at(MODEL.ladder, 1, 0.8, 50)).toBeLessThan(-9);
    expect(Math.abs(at(MODEL.cascade, 1, 0.8, 50))).toBeLessThan(3);
    // a resonant peak at the cutoff for every model
    for (const m of [MODEL.ladder, MODEL.cascade, MODEL.bite]) expect(at(m, 1, 0.85, 1000)).toBeGreaterThan(at(m, 1, 0.85, 300));
    // modes: high pass lets highs through, notch has its hole
    expect(at(MODEL.bite, 3, 0, 10000)).toBeGreaterThan(-1);
    expect(at(MODEL.ladder, 4, 0, 1000)).toBeLessThan(-30);
  });
  it('multiplies in the high pass, off at 20 Hz', () => {
    expect(at(MODEL.clean, 1, 0, 50, 20)).toBeCloseTo(at(MODEL.clean, 1, 0, 50), 6);
    expect(at(MODEL.clean, 1, 0, 50, 400)).toBeLessThan(-25);
    expect(at(MODEL.clean, 1, 0, 400, 400)).toBeCloseTo(-3, 0);
  });
});

describe('preset browser search', () => {
  it('finds by name, category and filter model, best match first', async () => {
    const { searchPresets, presetModel } = await import('../views/SynthBrowser');
    const names = (q: string) => searchPresets(cat, cat.presets, q).map(p => p.name);
    expect(names('ladder')).toEqual(expect.arrayContaining(['Ladder Bass', 'Ladder Lead', 'Melodic Bass']));
    expect(names('ladder')[0]).toMatch(/^Ladder/); // a name match ranks above a model match
    expect(names('pad analog')).toContain('Analog Pad');
    expect(names('pad analog')).not.toContain('Pad Warm'); // every word must match
    expect(names('bass mono').every(n => cat.presets.find(p => p.name === n)!.params.v_mode !== 0)).toBe(true);
    expect(names('zzz')).toEqual([]);
    expect(presetModel(cat, cat.presets.find(p => p.name === 'Analog Pad')!)).toBe('Cascade');
    expect(presetModel(cat, cat.presets.find(p => p.name === 'Pad Warm')!)).toBeNull();
  });
});

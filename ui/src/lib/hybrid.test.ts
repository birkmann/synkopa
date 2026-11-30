import { describe, expect, it } from 'vitest';
import { SYNTH_CATALOG as synth } from '../api/synthCatalog';
import { HYBRID_CATALOG as hybrid } from '../api/hybridCatalog';
import { emptyProject, mockCatalog } from '../api/mockData';
import type { Channel } from '../api/types';
import { autoValueText, denormalize, normalize, readTarget, targetLabel, writeTargetOps } from './automation';
import { applyPatternOp, PatternOpError } from './pattern';
import { catalogFor, hybridView, newHybridChannel, newSynthChannel, synthOf, synthParam, synthParams, synthValue, withSynthParam, withSynthPreset } from './synth';

const cat = hybridView(synth, hybrid);

describe('hybrid catalog', () => {
  it('is the synth plus the sample layer, starting from its own values', () => {
    expect(cat.sections.map(s => s.id)).toEqual([...synth.sections.map(s => s.id), 'layer']);
    expect(cat.sections.at(-1)!.params.map(d => d.id)).toEqual(['smp_level', 'smp_coarse', 'smp_fine', 'smp_start', 'smp_oscfade']);
    // a Hybrid starts with its recordings up and oscillator 1 down; the synth's own defaults are untouched
    expect(synthParam(cat, 'smp_level')!.def).toBe(100);
    expect(synthParam(cat, 'o1_level')!.def).toBe(0);
    expect(synthParam(synth, 'o1_level')!.def).toBe(80);
    expect(synthParam(synth, 'smp_level')).toBeUndefined();
    // one view per catalog (a component's stable input)
    expect(hybridView(synth, hybrid)).toBe(cat);
    const c = mockCatalog();
    expect(catalogFor(c, { kind: 'hybrid' })).toBe(hybridView(c.synth, c.hybrid));
    expect(catalogFor(c, { kind: 'synth' })).toBe(c.synth);
  });

  it('has complete presets on catalog instruments, in every category', () => {
    const n = synthParams(cat).length;
    expect(hybrid.presets.length).toBeGreaterThanOrEqual(10);
    for (const p of hybrid.presets) {
      expect(Object.keys(p.params).length, p.name).toBe(n);
      expect(p.params.smp_level, p.name).toBeGreaterThan(0);
      expect(hybrid.categories, p.name).toContain(p.category);
    }
    for (const c of hybrid.categories) expect(hybrid.presets.some(p => p.category === c), c).toBe(true);
  });
});

describe('hybrid channels', () => {
  it('a new channel plays its preset on the preset\'s instrument; a plain one the grand piano alone', () => {
    const c = newHybridChannel(cat, 7, 'Glass Bell');
    expect(c.kind).toBe('hybrid');
    if (c.kind !== 'hybrid') return;
    expect(c.hybrid.instrument).toBe('glockenspiel');
    expect(c.hybrid.preset).toBe('Glass Bell');
    expect(synthOf(c)).toBe(c.hybrid);
    const plain = newHybridChannel(cat, 8, null);
    if (plain.kind !== 'hybrid') return;
    expect(plain.name).toBe('Hybrid');
    expect(plain.hybrid.instrument).toBe('grand-piano');
    expect(synthValue(cat, plain.hybrid, 'smp_level')).toBe(100);
    expect(synthValue(cat, plain.hybrid, 'o1_level')).toBe(0);
  });

  it('a knob edits the patch and keeps the instrument; a preset brings its own', () => {
    const c = newHybridChannel(cat, 7, 'Glass Bell');
    const e = withSynthParam(cat, c, 'smp_oscfade', 5000);
    if (e.kind !== 'hybrid') throw new Error('kind');
    expect(e.hybrid.params.smp_oscfade).toBe(2000);
    expect(e.hybrid.preset).toBeNull();
    expect(e.hybrid.instrument).toBe('glockenspiel');
    const p = withSynthPreset(cat, e, 'Lo-Fi Flute');
    if (p.kind !== 'hybrid') throw new Error('kind');
    expect(p.hybrid).toMatchObject({ instrument: 'flute', preset: 'Lo-Fi Flute' });
    // the layer's knobs are not a synth channel's
    const s = newSynthChannel(synth, 9, null);
    expect(withSynthParam(synth, s, 'smp_level', 50)).toBe(s);
  });

  it('the ops accept a Hybrid and check its parameters and instrument like the engine', () => {
    const p = emptyProject();
    const c = newHybridChannel(cat, 4242, 'Kalimba Sky');
    const put = (ch: Channel) => applyPatternOp(p, { op: 'putChannel', channel: ch }, true);
    put(c);
    expect((p.channels ?? []).some(x => x.id === 4242 && x.kind === 'hybrid')).toBe(true);
    if (c.kind !== 'hybrid') return;
    expect(() => put({ ...c, hybrid: { ...c.hybrid, instrument: 'theremin' } })).toThrow(PatternOpError);
    expect(() => put({ ...c, hybrid: { ...c.hybrid, instrument: 'theremin' } })).toThrow(/theremin/);
    expect(() => put({ ...c, hybrid: { ...c.hybrid, params: { nope: 1 } } })).toThrow(PatternOpError);
    // a synth channel has no sample layer
    const s = newSynthChannel(synth, 4243, null);
    if (s.kind !== 'synth') return;
    expect(() => put({ ...s, synth: { preset: null, params: { smp_level: 50 } } })).toThrow(PatternOpError);
  });

  it('automation reads and writes a Hybrid\'s parameters, the layer\'s too', () => {
    const p = { ...emptyProject(), channels: [newHybridChannel(cat, 4242, 'Glass Bell')] };
    const t = { kind: 'synth' as const, chanId: 4242, param: 'smp_level' };
    expect(readTarget(p, t)).toBe(100);
    const ops = writeTargetOps(p, t, 40);
    expect(ops).toHaveLength(1);
    const ch = (ops![0] as { channel: Channel }).channel;
    expect(ch.kind === 'hybrid' && ch.hybrid.params.smp_level).toBe(40);
    expect(ch.kind === 'hybrid' && ch.hybrid.instrument).toBe('glockenspiel');
    // a layer parameter keeps its range, name and unit; a shared one starts from the Hybrid's value
    const c = mockCatalog();
    const coarse = { kind: 'synth' as const, chanId: 4242, param: 'smp_coarse' };
    expect(normalize(p, c, coarse, 12)).toBeCloseTo(0.75);
    expect(denormalize(p, c, coarse, 0.25)).toBeCloseTo(-12);
    expect(targetLabel(p, c, coarse)).toContain('Coarse');
    expect(autoValueText(p, c, coarse, 0.75)).toContain('st');
    const plain = { ...p, channels: [newHybridChannel(cat, 4242, null)] };
    if (plain.channels[0].kind === 'hybrid') plain.channels[0].hybrid.params = {};
    expect(denormalize(plain, c, { kind: 'synth', chanId: 4242, param: 'smp_level' }, 0.5)).toBeCloseTo(100);
  });
});

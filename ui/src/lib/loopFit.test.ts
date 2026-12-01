import { describe, expect, it } from 'vitest';
import type { SampleInfo } from '../api/types';
import { bpmText, fitsSong, foldTempo, keyFits, relativeKey, shortKey, songMode, tempoFits } from './loopFit';

const loop = (bpm: number, key?: [number, boolean]): SampleInfo => ({
  dur: 8, kind: 'loop', tempo: { bpm, beats: 16, from: 'name' }, feat: [],
  ...(key ? { key: { root: key[0], minor: key[1], from: 'name' } } : {}),
});

describe('loopFit', () => {
  it('folds a tempo to the nearest octave of the song (engine fold_tempo)', () => {
    expect(foldTempo(70, 140)).toBe(140);
    expect(foldTempo(170, 85)).toBe(85);
    expect(foldTempo(124, 128)).toBe(124);
    expect(foldTempo(100, 128)).toBe(100);
    expect(foldTempo(60, 175)).toBe(240);
  });
  it('a tempo fits within 5 %, half and double time included', () => {
    expect(tempoFits(124, 128)).toBe(true); // −3.1 %
    expect(tempoFits(121, 128)).toBe(false); // −5.5 %
    expect(tempoFits(64, 128)).toBe(true);
    expect(tempoFits(256, 128)).toBe(true);
    expect(tempoFits(90, 128)).toBe(false);
  });
  it('a key fits as the same key or its relative; no key on either side fits', () => {
    const am = { root: 9, minor: true };
    expect(relativeKey(am)).toEqual({ root: 0, minor: false });
    expect(relativeKey({ root: 0, minor: false })).toEqual(am);
    expect(keyFits({ root: 9, minor: true }, am)).toBe(true);
    expect(keyFits({ root: 0, minor: false }, am)).toBe(true);
    expect(keyFits({ root: 4, minor: true }, am)).toBe(false); // a fifth away: not without retuning
    expect(keyFits({ root: 9, minor: false }, am)).toBe(false); // A major is not A minor
    expect(keyFits(undefined, am)).toBe(true); // drums
    expect(keyFits({ root: 4, minor: true }, null)).toBe(true); // the song has no key
  });
  it('the song mode comes from the scale; chromatic or unknown keys compare nothing', () => {
    expect(songMode(9, 2, true)).toEqual({ root: 9, minor: true });
    expect(songMode(9, 4, true)).toEqual({ root: 9, minor: true });
    expect(songMode(0, 1, true)).toEqual({ root: 0, minor: false });
    expect(songMode(0, 0, true)).toBeNull();
    expect(songMode(0, 1, false)).toBeNull();
  });
  it('a loop fits the song in tempo and key; one-shots always fit', () => {
    const song = { bpm: 128, key: { root: 9, minor: true } };
    expect(fitsSong(loop(126, [9, true]), song)).toBe(true);
    expect(fitsSong(loop(64), song)).toBe(true);
    expect(fitsSong(loop(126, [2, true]), song)).toBe(false);
    expect(fitsSong(loop(100, [9, true]), song)).toBe(false);
    expect(fitsSong({ dur: 0.4, kind: 'oneShot', feat: [] }, song)).toBe(true);
    expect(fitsSong({ dur: 8, kind: 'loop', feat: [] }, song)).toBe(false); // a loop with no tempo cannot be placed in time
  });
  it('writes tempos and keys as packs do', () => {
    expect(bpmText(124)).toBe('124');
    expect(bpmText(124.02)).toBe('124');
    expect(bpmText(92.5)).toBe('92.5');
    expect(shortKey({ root: 1, minor: true })).toBe('C#m');
    expect(shortKey({ root: 10, minor: false })).toBe('A#');
  });
});

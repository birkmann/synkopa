// Does a library loop fit the song? Its tempo, halved or doubled to the nearest of the song's
// (a 70 BPM loop plays as 140 in a 140 BPM song), within a few percent of the song's; its key
// the song's or the song's relative (the same notes: A minor and C major). A loop with no key
// (drums, noise) fits any key. Mirrors `crates/engine/src/sample_info.rs` (`fold_tempo`), which
// is what stretches a loop dropped on the Playlist.
import type { SampleInfo, SampleKey } from '../api/types';

/** How far a loop's tempo may be from the song's and still "fit" (Splice / Nota use ±5 %). */
export const TEMPO_TOLERANCE = 0.05;

/** The loop's tempo halved or doubled to the nearest of the song's (engine `fold_tempo`). */
export function foldTempo(bpm: number, song: number): number {
  if (!(bpm > 0) || !(song > 0)) return bpm;
  let b = bpm;
  while (b * 1.5 < song) b *= 2;
  while (b > song * 1.5) b /= 2;
  if (Math.abs(Math.log(b * 2 / song)) < Math.abs(Math.log(b / song))) b *= 2;
  else if (Math.abs(Math.log(b * 0.5 / song)) < Math.abs(Math.log(b / song))) b *= 0.5;
  return b;
}

export const tempoFits = (bpm: number, song: number, tol = TEMPO_TOLERANCE): boolean => Math.abs(foldTempo(bpm, song) / song - 1) <= tol + 1e-9;

/** The relative key: the same notes in the other mode (A minor ↔ C major). */
export const relativeKey = (k: { root: number; minor: boolean }) => ({ root: (k.root + (k.minor ? 3 : 9)) % 12, minor: !k.minor });

/** The song's key as root + mode, from the engine scale id (1 major, 2 minor, 3/4 their pentatonics); null when none is known or the scale has no mode (chromatic). */
export function songMode(root: number, scale: number, known: boolean): { root: number; minor: boolean } | null {
  if (!known) return null;
  if (scale === 1 || scale === 3) return { root: ((root % 12) + 12) % 12, minor: false };
  if (scale === 2 || scale === 4) return { root: ((root % 12) + 12) % 12, minor: true };
  return null;
}

export function keyFits(k: Pick<SampleKey, 'root' | 'minor'> | undefined, song: { root: number; minor: boolean } | null): boolean {
  if (!k || !song) return true;
  const rel = relativeKey(song);
  return (k.root === song.root && k.minor === song.minor) || (k.root === rel.root && k.minor === rel.minor);
}

/** A loop that plays in the song as it is: in tempo and in key. One-shots fit any song. */
export function fitsSong(i: SampleInfo, song: { bpm: number; key: { root: number; minor: boolean } | null }): boolean {
  if (i.kind !== 'loop') return true;
  if (!i.tempo || !tempoFits(i.tempo.bpm, song.bpm)) return false;
  return keyFits(i.key, song.key);
}

const NOTES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B'];
/** "Am", "C#", "F#m": the short form sample packs write. */
export const shortKey = (k: { root: number; minor: boolean }) => NOTES[((k.root % 12) + 12) % 12] + (k.minor ? 'm' : '');
/** "124" or "92.5". */
export const bpmText = (bpm: number) => (Math.abs(bpm - Math.round(bpm)) < 0.05 ? String(Math.round(bpm)) : bpm.toFixed(1));

// Bloom's macro mapping and voicing, mirrored from crates/engine/src/dsp/bloom.rs (`effective`,
// `voicing_notes`) so the window can draw what the engine will do before the first reading,
// and the in-browser mock behaves like the engine. Keep the two in step (bloom.test.ts).

/** Parameters after the four macros, in natural units (seconds, 0..1 amounts). */
export interface BloomEff {
  route: number;
  gMix: number; gSize: number; gRate: number; gBeats: number; gSpray: number; gPitch: number; gPmode: number; gPspray: number;
  gRev: number; gPan: number; gFb: number; gHold: boolean;
  rMix: number; /** 0..11, or −1 = follow the song (resolved by the caller) */ rKey: number; rScale: number; rVoice: number;
  rDecay: number; rBright: number; rInharm: number;
  sMix: number; sPitch: number; sAmt: number; sFb: number; sDiff: number; sTime: number; sBeats: number; sDamp: number;
  drift: number; duck: number; lowcut: number; highcut: number;
  /** Pulse period in beats (0 = off), shape, depth 0..1, target (0 filter, 1 pump, 2 grains, 3 pitch). */
  lBeats: number; lShape: number; lDepth: number; lTarget: number;
  fCut: number; fRes: number; drive: number;
}

const G_SYNC_BEATS = [0, 0.125, 0.25, 0.5, 1, 2, 4];
const S_SYNC_BEATS = [0, 0.25, 0.5, 0.75, 1, 1.5, 2];
const L_RATE_BEATS = [0, 0.25, 0.5, 1, 2, 4, 8];
const c01 = (x: number) => Math.min(1, Math.max(0, x));
const cl = (x: number, a: number, b: number) => Math.min(b, Math.max(a, x));

export function bloomEff(p: Record<string, number>): BloomEff {
  const at = (k: string, d: number) => p[k] ?? d;
  const d = at('density', 0) / 100, pi = at('pitch', 0) / 100, m = at('motion', 0) / 100, s = at('space', 0) / 100;
  const sync = cl(Math.round(at('gsync', 0)), 0, 6);
  const key = at('rkey', 0), scale = Math.round(at('rscale', 0));
  return {
    route: cl(Math.round(at('route', 0)), 0, 2),
    gMix: c01(at('gmix', 100) / 100),
    gSize: cl(at('gsize', 240) / 1000, 0.01, 0.8),
    gRate: cl(at('gdens', 18) * 4 ** d, 0.5, 48),
    gBeats: sync === 0 ? 0 : G_SYNC_BEATS[sync] / 2 ** Math.round(d * 2),
    gSpray: cl(at('gspray', 0.45) * 2 ** (m * 1.5) + Math.max(0, m) * 0.3, 0, 4),
    gPitch: cl(at('gpitch', 0), -24, 24),
    gPmode: cl(Math.round(at('gpmode', 1)), 0, 4),
    gPspray: c01(at('gpspray', 35) / 100 + 0.5 * pi),
    gRev: c01(at('grev', 75) / 100 + 0.4 * m),
    gPan: c01(at('gpan', 85) / 100 + 0.4 * m),
    gFb: cl(at('gfb', 35) / 100 + 0.3 * d, 0, 0.8),
    gHold: at('ghold', 0) >= 0.5,
    rMix: c01(at('rmix', 0) / 100),
    rKey: key < 0.5 ? -1 : cl(Math.round(key) - 1, 0, 11),
    rScale: scale <= 0 ? -1 : cl(scale - 1, 0, 4),
    rVoice: cl(Math.round(at('rvoice', 1)), 0, 2),
    rDecay: cl(at('rdecay', 1.5) * 3 ** d, 0.02, 12),
    rBright: c01(at('rbright', 50) / 100 + 0.3 * pi),
    rInharm: c01(at('rinharm', 0) / 100),
    sMix: c01(at('smix', 40) / 100 + 0.4 * s),
    sPitch: cl(Math.round(at('spitch', 0)), 0, 6),
    sAmt: c01(at('samt', 0) / 100 + 0.5 * pi),
    sFb: cl(1 - (1 - at('sfb', 75) / 100) * 2 ** (-1.5 * s), 0, 0.98),
    sDiff: c01(at('sdiff', 90) / 100 + 0.3 * s),
    sTime: cl(at('stime', 180) / 1000, 0.015, 1.5),
    sBeats: S_SYNC_BEATS[cl(Math.round(at('ssync', 0)), 0, 6)],
    sDamp: cl(at('sdamp', 3500), 800, 16000),
    drift: c01(0.25 + 0.5 * m),
    duck: c01(at('duck', 0) / 100),
    lowcut: cl(at('lowcut', 140), 20, 1000),
    highcut: cl(at('highcut', 20000), 1000, 20000),
    lBeats: L_RATE_BEATS[cl(Math.round(at('lrate', 0)), 0, 6)],
    lShape: cl(Math.round(at('lshape', 0)), 0, 4),
    lDepth: c01(at('ldepth', 50) / 100),
    lTarget: cl(Math.round(at('ltarget', 0)), 0, 3),
    fCut: cl(at('fcut', 20000), 200, 20000),
    fRes: c01(at('fres', 0) / 100),
    drive: c01(at('drive', 0) / 100),
  };
}

/** `pitch::scale_mask` (crates/engine/src/pitch.rs): bit n = semitone n above the key. */
export function scaleMask(scale: number): number {
  return [0b1111_1111_1111, 0b1010_1011_0101, 0b0101_1010_1101, 0b0010_1001_0101, 0b0100_1010_1001][scale] ?? 0b1111_1111_1111;
}

/** The resolved key and scale: the effect's own, else the song's; `none` when neither is set. */
export function bloomKey(e: BloomEff, songKey: number | null | undefined, songScale: number): { key: number; scale: number; none: boolean; fromSong: boolean } {
  const fromSong = e.rKey < 0;
  if (fromSong && songKey == null) return { key: 0, scale: 0, none: true, fromSong };
  const key = fromSong ? songKey! : e.rKey;
  const scale = e.rScale < 0 ? songScale : e.rScale;
  return { key, scale, none: false, fromSong };
}

/** MIDI notes the resonator voicing rings (C3–C5), as `voicing_notes` in dsp/bloom.rs. */
export function voicingNotes(key: number, scale: number, voice: number, none = false): number[] {
  const k = none ? 0 : key, mask = none ? scaleMask(0) : scaleMask(scale), r3 = 48 + k;
  const has = (iv: number) => (mask & (1 << (iv % 12))) !== 0;
  const out: number[] = [];
  const push = (m: number) => { if (out.length < 16 && !out.includes(m)) out.push(m); };
  if (voice === 0) [r3, r3 + 7, r3 + 12, r3 + 19, r3 + 24].forEach(push);
  else if (voice === 1) {
    const third = has(4) ? 4 : has(3) ? 3 : 5;
    [r3, r3 + third, r3 + 7, r3 + 12, r3 + 12 + third, r3 + 19].forEach(push);
  } else for (let iv = 0; iv < 12; iv++) if (has(iv)) push(r3 + 12 + iv);
  return out;
}

/** Shimmer interval per choice, in semitones (the first line's; ±12 alternates). */
export const SHIMMER_ST = [12, 7, -12, 24, 12, 0.12, 12];

/** Grain spray lanes for a pitch-spray mode, in semitones from the base pitch. */
export function sprayLanes(mode: number, amount: number): number[] {
  if (amount <= 0) return [0];
  if (mode === 0) return [0, 12, -12, 24];
  if (mode === 1) return [0, 12, 7, -12, 19];
  return [0];
}

/** How far a grain may stray in pitch, ± semitones (Detune and Free spray continuously). */
export function sprayRange(mode: number, amount: number): number {
  return mode === 2 ? 0.3 : mode === 3 ? 12 * amount : 0;
}

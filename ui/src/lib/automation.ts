// Automation (playlist envelopes): normalisation of every automatable control to 0..1 exactly
// as the engine does, the value of an envelope at a beat, which clip drives a target at the
// playhead, and the ops that create a new automation clip ("Automatyzuj na playliście").
import { t as tl, tName, type TranslationKey } from './i18n';
import { keysDenorm, keysNorm, keysText, keysValue } from './keysKnobs';
import { CLIP_GAIN_DB, MB_RELEASE, MB_RING, type AutoPoint, type AutoTarget, type CurveShape, type Automation, type Catalog, type Channel, type Clip, type Id, type Op, type Project, type Track } from '../api/types';
import { insertTrackOps } from './clipOps';
import { catalogFor, synthOf, synthParam } from './synth';

/**
 * A synth target's parameter, read against its channel's catalog: a Hybrid has the sample layer's
 * parameters and its own starting values (oscillator 1 at 0, not the synth's 80).
 */
function synthDef(p: Project, cat: Catalog, t: { chanId: Id; param: string }) {
  const c = chanOf(p, t.chanId);
  return synthParam(c ? catalogFor(cat, c) : cat.synth, t.param);
}
import { dbText, hzText, panText, volText } from './format';
import { pFmt } from './presets';

const lg = (x: number, a: number, b: number) => Math.log(Math.max(a, Math.min(b, x)) / a) / Math.log(b / a);
const ex = (v: number, a: number, b: number) => a * Math.pow(b / a, v);
const lin = (x: number, a: number, b: number) => (Math.max(a, Math.min(b, x)) - a) / (b - a);
const unlin = (v: number, a: number, b: number) => a + v * (b - a);
const c01 = (v: number) => Math.min(1, Math.max(0, v));

/** EQ band sub-parameters: `band:<i>:f|g|q`. */
export function parseBandParam(param: string): { i: number; k: 'f' | 'g' | 'q' } | null {
  const m = /^band:(\d+):([fgq])$/.exec(param);
  return m ? { i: +m[1], k: m[2] as 'f' | 'g' | 'q' } : null;
}
export const BAND_RANGE = { f: [20, 20000, true], g: [-30, 30, false], q: [0.1, 18, true] } as const;

export function targetKey(t: AutoTarget): string {
  switch (t.kind) {
    case 'fx': return 'fx:' + t.fxId + ':' + t.param;
    case 'mix': return 'mix:' + t.fxId;
    case 'insertVol': return 'iv:' + t.id;
    case 'insertPan': return 'ip:' + t.id;
    case 'trackVol': return 'tv:' + t.id;
    case 'chanVol': return 'cv:' + t.id;
    case 'chanPan': return 'cp:' + t.id;
    case 'synth': return 'sy:' + t.chanId + ':' + t.param;
    case 'keys': return 'ky:' + t.chanId + ':' + t.param;
    case 'musicBox': return 'mb:' + t.chanId + ':' + t.param;
    case 'plugin': return 'pl:' + t.fxId + ':' + t.paramId;
    case 'clipGain': return 'cg:' + t.id;
    case 'clipPan': return 'cpn:' + t.id;
  }
}

const chanOf = (p: Project, id: Id): Channel | undefined => p.channels?.find(c => c.id === id);
const clipOf = (p: Project, id: Id) => p.clips.find(c => c.id === id && c.kind === 'audio');

/**
 * Music Box knobs: release is logarithmic ms; ring spans 25..250 % (the engine normalizes it
 * range-relative before the voice reads it); the rest are linear 0..100 %.
 */
function musicBoxNorm(t: Extract<AutoTarget, { kind: 'musicBox' }>, x: number): number {
  if (t.param === 'release') return lg(x, MB_RELEASE.min, MB_RELEASE.max);
  return t.param === 'ring' ? lin(x, MB_RING.min, MB_RING.max) : lin(x, 0, 100);
}
function musicBoxDenorm(t: Extract<AutoTarget, { kind: 'musicBox' }>, v: number): number {
  if (t.param === 'release') return ex(v, MB_RELEASE.min, MB_RELEASE.max);
  return t.param === 'ring' ? unlin(v, MB_RING.min, MB_RING.max) : unlin(v, 0, 100);
}

function fxOf(p: Project, id: Id) {
  for (const m of p.inserts) { const f = m.fx.find(x => x.id === id); if (f) return { m, f }; }
  return null;
}

/** Plain value → normalised 0..1. */
export function normalize(p: Project, cat: Catalog | null, t: AutoTarget, x: number): number {
  switch (t.kind) {
    case 'mix': case 'insertVol': case 'trackVol': case 'chanVol': return c01(x);
    case 'plugin': return c01(x);
    case 'insertPan': case 'chanPan': case 'clipPan': return c01((x + 1) / 2);
    case 'clipGain': return lin(x, CLIP_GAIN_DB.min, CLIP_GAIN_DB.max);
    case 'keys': return keysNorm(t.param, x);
    case 'musicBox': return musicBoxNorm(t, x);
    case 'synth': {
      const d = cat && synthDef(p, cat, t);
      if (!d) return c01(x);
      return d.log ? lg(x, d.min, d.max) : lin(x, d.min, d.max);
    }
    case 'fx': {
      const b = parseBandParam(t.param);
      if (b) { const [a, z, log] = BAND_RANGE[b.k]; return log ? lg(x, a, z) : lin(x, a, z); }
      const ff = fxOf(p, t.fxId); const d = ff && cat?.types[ff.f.type]?.params.find(q => q.id === t.param);
      if (!d) return c01(x);
      return d.log ? lg(x, d.min, d.max) : lin(x, d.min, d.max);
    }
  }
}

/** Normalised 0..1 → plain value (choice params snap to an option). */
export function denormalize(p: Project, cat: Catalog | null, t: AutoTarget, v: number): number {
  v = c01(v);
  switch (t.kind) {
    case 'mix': case 'insertVol': case 'trackVol': case 'chanVol': return v;
    case 'plugin': return v;
    case 'insertPan': case 'chanPan': case 'clipPan': return v * 2 - 1;
    case 'clipGain': return unlin(v, CLIP_GAIN_DB.min, CLIP_GAIN_DB.max);
    case 'keys': return keysDenorm(t.param, v);
    case 'musicBox': return musicBoxDenorm(t, v);
    case 'synth': {
      const d = cat && synthDef(p, cat, t);
      if (!d) return v;
      const x = d.log ? ex(v, d.min, d.max) : unlin(v, d.min, d.max);
      return d.options ? Math.round(x) : x;
    }
    case 'fx': {
      const b = parseBandParam(t.param);
      if (b) { const [a, z, log] = BAND_RANGE[b.k]; return log ? ex(v, a, z) : unlin(v, a, z); }
      const ff = fxOf(p, t.fxId); const d = ff && cat?.types[ff.f.type]?.params.find(q => q.id === t.param);
      if (!d) return v;
      const x = d.log ? ex(v, d.min, d.max) : unlin(v, d.min, d.max);
      return d.options ? Math.round(x) : x;
    }
  }
}

/** The control's current (static) value in its own unit, or null if the target is gone. */
export function readTarget(p: Project, t: AutoTarget): number | null {
  switch (t.kind) {
    case 'plugin': return null; // lives in the plugin, not the project; the fx window passes it
    case 'mix': return fxOf(p, t.fxId)?.f.mix ?? (fxOf(p, t.fxId) ? 1 : null);
    case 'insertVol': return p.inserts.find(m => m.id === t.id)?.vol ?? null;
    case 'insertPan': return p.inserts.find(m => m.id === t.id)?.pan ?? null;
    case 'trackVol': return p.tracks.find(x => x.id === t.id)?.vol ?? null;
    case 'chanVol': return chanOf(p, t.id)?.vol ?? null;
    case 'chanPan': return chanOf(p, t.id)?.pan ?? null;
    case 'clipGain': return clipOf(p, t.id)?.gain ?? null;
    case 'clipPan': return clipOf(p, t.id)?.pan ?? null;
    // a release the instrument decides reads as the knob's neutral position
    case 'keys': { const c = chanOf(p, t.chanId); return c?.kind === 'keys' ? keysValue(c.keys, t.param) : null; }
    case 'musicBox': { const c = chanOf(p, t.chanId); return c?.kind === 'musicbox' ? c.musicBox[t.param] : null; }
    case 'synth': {
      const s = chanOf(p, t.chanId); const c = s && synthOf(s); if (!c) return null;
      // null for a parameter the patch leaves out: it plays its default (`createAutomationOps` reads it)
      return c.params[t.param] ?? null;
    }
    case 'fx': {
      const ff = fxOf(p, t.fxId); if (!ff) return null;
      const b = parseBandParam(t.param);
      if (b) { const band = ff.f.bands?.[b.i]; return band ? band[b.k] : null; }
      return ff.f.params[t.param] ?? null;
    }
  }
}

/**
 * The ops that set the control to plain value `x` (the inverse of `readTarget`), or null when the
 * project does not hold the value (a hosted plugin's parameter) or the target is gone.
 */
export function writeTargetOps(p: Project, t: AutoTarget, x: number): Op[] | null {
  if (!isFinite(x)) return null;
  const chan = (id: Id, f: (c: Channel) => Channel | null): Op[] | null => {
    const c = chanOf(p, id), n = c && f(c);
    return n ? [{ op: 'putChannel', channel: n }] : null;
  };
  const insert = (id: Id, patch: Partial<Project['inserts'][number]>): Op[] | null => {
    const m = p.inserts.find(q => q.id === id);
    return m ? [{ op: 'putInsert', insert: { ...m, ...patch } }] : null;
  };
  const fx = (id: Id, f: (fx: Project['inserts'][number]['fx'][number]) => Project['inserts'][number]['fx'][number] | null): Op[] | null => {
    const ff = fxOf(p, id), n = ff && f(ff.f);
    return ff && n ? [{ op: 'putFx', insertId: ff.m.id, fx: n }] : null;
  };
  switch (t.kind) {
    case 'plugin': return null;
    case 'mix': return fx(t.fxId, f => ({ ...f, mix: x }));
    case 'insertVol': return insert(t.id, { vol: x });
    case 'insertPan': return insert(t.id, { pan: x });
    case 'trackVol': { const tr = p.tracks.find(q => q.id === t.id); return tr ? [{ op: 'putTrack', track: { ...tr, vol: x } }] : null; }
    case 'chanVol': return chan(t.id, c => ({ ...c, vol: x }));
    case 'chanPan': return chan(t.id, c => ({ ...c, pan: x }));
    case 'clipGain': case 'clipPan': {
      const c = clipOf(p, t.id);
      return c ? [{ op: 'putClips', clips: [{ ...c, [t.kind === 'clipGain' ? 'gain' : 'pan']: x }] }] : null;
    }
    case 'keys': return chan(t.chanId, c => (c.kind === 'keys' ? { ...c, keys: { ...c.keys, [t.param]: x } } : null));
    case 'musicBox': return chan(t.chanId, c => (c.kind === 'musicbox' ? { ...c, musicBox: { ...c.musicBox, [t.param]: x } } : null));
    case 'synth': return chan(t.chanId, c => (c.kind === 'synth' ? { ...c, synth: { ...c.synth, params: { ...c.synth.params, [t.param]: x } } }
      : c.kind === 'hybrid' ? { ...c, hybrid: { ...c.hybrid, params: { ...c.hybrid.params, [t.param]: x } } } : null));
    case 'fx': {
      const b = parseBandParam(t.param);
      return fx(t.fxId, f => {
        if (!b) return { ...f, params: { ...f.params, [t.param]: x } };
        if (!f.bands?.[b.i]) return null;
        return { ...f, bands: f.bands.map((band, i) => (i === b.i ? { ...band, [b.k]: x } : band)) };
      });
    }
  }
}

/** `(e^(s·x) − 1) / (e^s − 1)`: 0 at 0, 1 at 1, slow start for s > 0, straight at s = 0. */
const bend = (x: number, s: number) => (Math.abs(s) < 1e-6 ? x : Math.expm1(s * x) / Math.expm1(s));
/** Steps of a `stairs` segment for `tension` −1..1: 2..16 (model.rs `stairs_of`). */
export const stairsOf = (tension = 0) => 2 + Math.round((Math.min(1, Math.max(-1, tension)) + 1) / 2 * 14);
/** Cycles of a `pulse` / `wave` segment for `tension` −1..1: 1..16 (model.rs `cycles_of`). */
export const cyclesOf = (tension = 0) => 1 + Math.round((Math.min(1, Math.max(-1, tension)) + 1) / 2 * 15);
/**
 * Progress 0..1 along a segment of `shape` and `tension` at `f` (0..1 of its time): exactly the
 * engine's `curve_at` (model.rs), both checked against crates/engine/tests/fixtures/curves.json.
 */
export function curveAt(shape: CurveShape | undefined, tension: number | undefined, f: number): number {
  const k = Math.min(1, Math.max(-1, tension ?? 0));
  f = Math.min(1, Math.max(0, f));
  switch (shape ?? 'curve') {
    case 'curve': return bend(f, 8 * k);
    case 'double': { const s = 4 + 6 * k; return f < 0.5 ? 0.5 * bend(2 * f, s) : 1 - 0.5 * bend(2 - 2 * f, s); }
    case 'hold': return 0;
    case 'stairs': { const n = stairsOf(k); return Math.min(1, Math.floor(f * n) / (n - 1)); }
    case 'pulse': { if (f >= 1) return 1; const x = f * cyclesOf(k); return x - Math.floor(x) < 0.5 ? 1 : 0; }
    case 'wave': return 0.5 - 0.5 * Math.cos(Math.PI * (2 * cyclesOf(k) - 1) * f);
    case 'halfSine': { const e = (k + 1) / 2, a = f * Math.PI / 2; return e * Math.sin(a) + (1 - e) * (1 - Math.cos(a)); }
  }
}

/** Envelope value at `t` beats: each segment shaped by its end point, held at the ends (model.rs `value_at`). */
export function valueAt(points: AutoPoint[], t: number): number | null {
  if (!points.length) return null;
  if (t <= points[0].t) return points[0].v;
  let lo = 0, hi = points.length;
  while (lo < hi) { const m = (lo + hi) >> 1; if (points[m].t <= t) lo = m + 1; else hi = m; }
  if (lo >= points.length) return points[points.length - 1].v;
  const a = points[lo - 1], b = points[lo];
  return a.v + (b.v - a.v) * curveAt(b.shape, b.tension, (t - a.t) / Math.max(1e-9, b.t - a.t));
}

/** Automations per target key (for "is this knob automated?"). */
export function automatedKeys(p: Project): Set<string> {
  const used = new Set<Id>();
  for (const c of p.clips) if (c.kind === 'auto' && !c.muted) used.add(c.ref);
  const s = new Set<string>();
  for (const a of p.automations ?? []) {
    if (!used.has(a.id)) continue;
    // the engine does not play these (catalog::sets_latency), so the control is not driven
    const t = a.target;
    if (t.kind === 'fx') { const f = fxOf(p, t.fxId)?.f; if (f && setsLatency(f.type, t.param)) continue; }
    s.add(targetKey(t));
  }
  return s;
}

/**
 * Parameters that change an effect's latency (engine `catalog::sets_latency`): look-ahead and
 * quality switches. Delay compensation is planned when the mixer is built, not while it plays,
 * so these are set by hand, not automated.
 */
export function setsLatency(type: string, param: string): boolean {
  if (type === 'gate' || type === 'limit' || type === 'deess') return param === 'look';
  if (type === 'rider') return param === 'look' || param === 'speed';
  if (type === 'sat') return param === 'hq';
  return false;
}

/** An automation clip of one target: beats [start, end) play `points` from `offset` on. */
export type AutoSpan = { start: number; end: number; offset: number; points: AutoPoint[] };

/**
 * The value a target's automation clips give it at `beat` (engine `drive_value`, rt.rs): the clip
 * under the playhead (the latest-starting one where clips overlap); between clips, where the last
 * one before ended; before the first clip, where that clip begins. `spans` sorted by start.
 */
export function spansValue(spans: AutoSpan[], beat: number): number | null {
  let covering: AutoSpan | null = null, ended: AutoSpan | null = null;
  for (const s of spans) {
    if (s.start > beat) break;
    if (beat < s.end) covering = s;
    else if (!ended || s.end >= ended.end) ended = s;
  }
  if (covering) return valueAt(covering.points, beat - covering.start + covering.offset);
  if (ended) return valueAt(ended.points, ended.end - ended.start + ended.offset);
  const f = spans[0];
  return f ? valueAt(f.points, f.offset) : null;
}

/** The unmuted automation clips of each target key, sorted by start (stable, like the engine). */
export function automationSpans(p: Project): Map<string, AutoSpan[]> {
  const autos = new Map((p.automations ?? []).map(a => [a.id, a]));
  const m = new Map<string, AutoSpan[]>();
  for (const c of p.clips) {
    if (c.kind !== 'auto' || c.muted) continue;
    const a = autos.get(c.ref); if (!a) continue;
    const k = targetKey(a.target);
    let l = m.get(k); if (!l) m.set(k, l = []);
    l.push({ start: c.start, end: c.start + c.len, offset: c.offset, points: a.points });
  }
  for (const l of m.values()) l.sort((a, b) => a.start - b.start);
  return m;
}

/**
 * Normalised value driving `target` at `beat` (see `spansValue`: also before, between and after
 * its clips), or null when no unmuted automation clip drives it.
 */
export function automatedValue(p: Project, target: AutoTarget, beat: number): number | null {
  return spansValue(automationSpans(p).get(targetKey(target)) ?? [], beat);
}

/** A track to put a new automation clip on: an empty track (no clips at all), else a new one at the end. */
/**
 * The track an automation clip over beats [start, start + len) goes on: the first one with nothing
 * in that span (FL's playlist tracks hold any kind of clip; the rest of the track may be in use),
 * never an armed one; `p.tracks.length` (a new track at the bottom) when every track is busy there.
 */
export function trackForAutomation(p: Project, start: number, len: number): number {
  const end = start + len, busy = new Set<number>();
  for (const c of p.clips) if (c.start < end - 1e-9 && c.start + c.len > start + 1e-9) busy.add(c.track);
  for (let i = 0; i < p.tracks.length; i++) if (!busy.has(i) && !p.tracks[i].arm) return i;
  return p.tracks.length;
}

/**
 * Ops that create an automation for `target` holding `value` (plain units): the envelope with two
 * points, a clip of `len` beats at `start`, on a track free over that span or a new one.
 */
export function createAutomationOps(p: Project, cat: Catalog | null, target: AutoTarget, name: string, color: string, start: number, len: number, alloc: () => Id, current?: number): { ops: Op[]; clipId: Id; autoId: Id; track: number } {
  const cur = target.kind === 'plugin'
    ? current ?? 0
    : readTarget(p, target) ?? (target.kind === 'synth' && cat ? synthDef(p, cat, target)?.def : undefined) ?? 0;
  const v = normalize(p, cat, target, cur);
  const autoId = alloc();
  const auto: Automation = { id: autoId, name, color, target, points: [{ t: 0, v }, { t: len, v }] };
  const ops: Op[] = [{ op: 'putAutomation', automation: auto }];
  let track = trackForAutomation(p, start, len);
  if (track >= p.tracks.length) {
    const tid = alloc();
    ops.push(...insertTrackOps(structuredClone(p), p.tracks.length, tid));
    const put = ops.find(o => o.op === 'putTrack' && o.track.id === tid) as { op: 'putTrack'; track: Track } | undefined;
    if (put) { put.track.name = tl('a.au.label'); put.track.color = color; put.track.h = 48; }
    track = p.tracks.length;
  }
  const clipId = alloc();
  const clip: Clip = { id: clipId, track, start, len, offset: 0, kind: 'auto', ref: autoId, muted: false, gain: 0, fadeIn: 0, fadeOut: 0, pan: 0, norm: false, rev: false };
  ops.push({ op: 'putClips', clips: [clip] });
  return { ops, clipId, autoId, track };
}

/** Human label of a target ("Vocal · EQ · Band 3 Gain"). `paramLabel` names a
 * hosted plugin's parameter (the project does not know plugin parameter names). */
export function targetLabel(p: Project, cat: Catalog | null, t: AutoTarget, paramLabel?: string): string {
  const insName = (id: Id) => tName(p.inserts.find(m => m.id === id)?.name ?? '?');
  switch (t.kind) {
    case 'plugin': {
      const ff = fxOf(p, t.fxId);
      const pn = paramLabel ?? tl('a.au.pluginParam', { id: String(t.paramId) });
      return ff ? tName(ff.m.name) + ' · ' + pn : pn;
    }
    case 'insertVol': return insName(t.id) + ' · ' + tl('a.au.vol');
    case 'insertPan': return insName(t.id) + ' · ' + tl('a.au.pan');
    case 'trackVol': return (p.tracks.find(x => x.id === t.id)?.name ?? '?') + ' · ' + tl('a.au.trackVol');
    case 'chanVol': return (chanOf(p, t.id)?.name ?? '?') + ' · ' + tl('a.au.vol');
    case 'chanPan': return (chanOf(p, t.id)?.name ?? '?') + ' · ' + tl('a.au.pan');
    case 'keys': return (chanOf(p, t.chanId)?.name ?? '?') + ' · ' + tl(('b.kp.' + t.param) as TranslationKey);
    case 'musicBox': return (chanOf(p, t.chanId)?.name ?? '?') + ' · ' + tl(t.param === 'release' ? 'b.mb.release' : t.param === 'ring' ? 'b.mb.ring' : t.param === 'brightness' ? 'b.mb.brightness' : t.param === 'body' ? 'b.mb.body' : t.param === 'mechanical' ? 'b.mb.mechanical' : 'b.mb.spread');
    case 'synth': return (chanOf(p, t.chanId)?.name ?? '?') + ' · ' + tName((cat && synthDef(p, cat, t)?.label) ?? t.param);
    case 'clipGain': case 'clipPan': {
      const c = clipOf(p, t.id), src = c && p.sources.find(s => s.id === c.ref);
      return (src?.name ?? '?') + ' · ' + tl(t.kind === 'clipGain' ? 'a.au.clipGain' : 'a.au.clipPan');
    }
    case 'mix': { const ff = fxOf(p, t.fxId); return ff ? tName(ff.m.name) + ' · ' + tName(cat?.types[ff.f.type]?.name ?? ff.f.type) + ' · Mix' : 'Mix'; }
    case 'fx': {
      const ff = fxOf(p, t.fxId); if (!ff) return t.param;
      const fxn = tName(cat?.types[ff.f.type]?.name ?? ff.f.type);
      const b = parseBandParam(t.param);
      const pn = b ? 'Band ' + (b.i + 1) + ' ' + ({ f: 'Freq', g: 'Gain', q: 'Q' })[b.k] : tName(cat?.types[ff.f.type]?.params.find(q => q.id === t.param)?.label ?? t.param);
      return tName(ff.m.name) + ' · ' + fxn + ' · ' + pn;
    }
  }
}

/** Clamp/sort helper for edited envelopes (keeps each point's segment shape). */
export function sortPoints(pts: AutoPoint[]): AutoPoint[] {
  return pts.map(q => ({ ...q, t: Math.max(0, q.t), v: c01(q.v) })).sort((a, b) => a.t - b.t);
}

/** The control's value for normalised `v`, as its knob shows it ("−6.0 dB", "1.20 kHz", "25L"). */
export function autoValueText(p: Project, cat: Catalog | null, t: AutoTarget, v: number): string {
  const x = denormalize(p, cat, t, v);
  switch (t.kind) {
    case 'insertVol': case 'trackVol': case 'chanVol': return volText(x);
    case 'insertPan': case 'chanPan': case 'clipPan': return panText(x);
    case 'clipGain': return dbText(x);
    case 'mix': return Math.round(x * 100) + '%';
    case 'synth': { const d = cat && synthDef(p, cat, t); return d ? pFmt(d, x) : Math.round(v * 100) + '%'; }
    case 'keys': return keysText(t.param, x);
    case 'musicBox': return t.param === 'release' ? Math.round(x) + ' ms' : Math.round(x) + '%'; // release ms, the rest percent (MB_RELEASE, MB_*)
    case 'plugin': return Math.round(x * 100) + '%';
    case 'fx': {
      const b = parseBandParam(t.param);
      if (b) return b.k === 'f' ? hzText(x) : b.k === 'g' ? dbText(x) : 'Q ' + x.toFixed(2);
      const ff = fxOf(p, t.fxId); const d = ff && cat?.types[ff.f.type]?.params.find(q => q.id === t.param);
      return d ? pFmt(d, x) : Math.round(v * 100) + '%';
    }
  }
}

/**
 * A value typed for a point → normalised 0..1, or null if it is not a number. Read in the
 * control's own unit where it has one people type ("-6" dB, "1.2k" Hz, "250" ms, "30" %);
 * volume faders take dB, pans −100 (L) … 100 (R).
 */
export function parseAutoValue(p: Project, cat: Catalog | null, t: AutoTarget, text: string): number | null {
  const vol = t.kind === 'insertVol' || t.kind === 'trackVol' || t.kind === 'chanVol';
  if (vol && /-?inf|∞/i.test(text)) return 0;
  const pan = t.kind === 'insertPan' || t.kind === 'chanPan' || t.kind === 'clipPan';
  // a centred pan reads "C" (panText): typing C, centre or center means the middle
  if (pan && /^\s*(c|cent(er|re))\s*$/i.test(text)) return normalize(p, cat, t, 0);
  // a label in front of the number (an EQ band's "Q 0.71") is read past
  const m = /^\s*(?:[a-z]+\s+)?([-+]?\d*[.,]?\d+)\s*(k)?/i.exec(text);
  if (!m) return null;
  let x = parseFloat(m[1].replace(',', '.')) * (m[2] ? 1000 : 1);
  if (!isFinite(x)) return null;
  switch (t.kind) {
    case 'insertVol': case 'trackVol': case 'chanVol': {
      // dB → fader travel (gain = 2·t³)
      return c01(Math.cbrt(Math.pow(10, x / 20) / 2));
    }
    case 'insertPan': case 'chanPan': case 'clipPan': {
      if (/l\s*$/i.test(text)) x = -Math.abs(x);
      return normalize(p, cat, t, Math.max(-1, Math.min(1, x / 100)));
    }
    case 'mix': return c01(x / 100);
    case 'musicBox': if (t.param === 'ring') return c01((x - MB_RING.min) / (MB_RING.max - MB_RING.min)); if (t.param !== 'release') return c01(x / 100); break;
  }
  return normalize(p, cat, t, x);
}

// The browser preview's sample analysis: it has no audio, so it reads what the engine reads
// first — the file's name and folder (`crates/engine/src/sample_info.rs`, `name_tags`) — and
// "hears" what the name does not say: a loop with no tempo in its name is 120 BPM, a file's
// timbre is its group's. Enough for the filters, the badges and "Find similar" to behave as in
// the app.
import type { SampleInfo, SampleKey } from './types';
import { factoryFile } from '../lib/factory';

const FEATURES = 17;
const KEY_BASE: Record<string, number> = { c: 0, d: 2, e: 4, f: 5, g: 7, a: 9, b: 11 };

/** Words of a name: split at anything but letters, digits and `#`, and where letters meet digits. */
const words = (s: string): string[] => s.split(/[^\p{L}\p{N}#]+/u).flatMap(w => w.match(/\d+|[^\d]+/g) ?? []).filter(Boolean);

function keyWord(w: string, next?: string): [number, boolean] | null {
  const m = /^([a-g])(sharp|flat|#|b(?=$|m$|min$|minor$|maj$|major$))?(m|min|minor|maj|major)?$/i.exec(w);
  if (!m) return null;
  const acc = !m[2] ? 0 : /^(sharp|#)$/i.test(m[2]) ? 1 : -1;
  const q = m[3]?.toLowerCase(), n = next?.toLowerCase();
  let minor: boolean;
  if (q) minor = !q.startsWith('maj');
  else if (n && /^(minor|min|m)$/.test(n)) minor = true;
  else if (n && /^(major|maj)$/.test(n)) minor = false;
  else if (acc) minor = false;
  else return null;
  return [(((KEY_BASE[m[1].toLowerCase()] + acc) % 12) + 12) % 12, minor];
}

/** Mirrors the engine's `name_tags`. */
export function nameTags(stem: string, folder = '') {
  const w = words(stem);
  let bpm: [number, boolean] | null = null, key: [number, boolean] | null = null, kind: 'loop' | 'oneShot' | null = null;
  const kindOf = (l: string) => (/^(loops?|grooves?)$/.test(l) ? 'loop' : /^(oneshots?|shots?|hits?|stabs?)$/.test(l) ? 'oneShot' : null);
  w.forEach((word, i) => {
    const l = word.toLowerCase(), next = w[i + 1], prev = w[i - 1]?.toLowerCase();
    kind ??= kindOf(l);
    if (l === 'one' && /^shots?$/i.test(next ?? '')) kind = 'oneShot';
    if (/^\d{1,3}$/.test(word)) {
      const v = +word, explicit = /^bpm$/i.test(next ?? '') || prev === 'bpm';
      if (explicit && v >= 40 && v <= 300) bpm = [v, true];
      else if (!bpm && v >= 60 && v <= 200) bpm = [v, false];
      return;
    }
    if (!key) key = keyWord(word, next) ?? (word.length === 1 && /[A-G]/.test(word) && prev === 'key' ? keyWord(word, 'major') : null);
  });
  if (!kind) {
    const fw = words(folder).map(x => x.toLowerCase());
    const i = fw.findIndex((x, j) => (x === 'one' && fw[j + 1]?.startsWith('shot')) || kindOf(x));
    if (i >= 0) kind = fw[i] === 'one' ? 'oneShot' : kindOf(fw[i]);
  }
  return { bpm: bpm as [number, boolean] | null, key: key as [number, boolean] | null, kind: kind as 'loop' | 'oneShot' | null };
}

function hash(s: string) { let h = 2166136261; for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); } return h >>> 0; }

/** A file's analysis as the mock "hears" it. */
export function mockSampleInfo(path: string, group: string): SampleInfo {
  const parts = path.split(/[\\/]/), file = parts.pop() ?? path, folder = parts.pop() ?? '';
  const fac = factoryFile(path);
  const stem = (fac?.file ?? file).replace(/\.[^.]+$/, '');
  const tags = nameTags(stem, folder);
  const loop = tags.kind === 'loop' || (tags.kind == null && (/loops?$/i.test(group) || /\bloops?\b|pętl/i.test(group)));
  // timbre: the group's, with a little of the file's own
  const g = hash(group), f = hash(path);
  const feat = Array.from({ length: FEATURES }, (_, i) => ((g >>> (i % 24)) & 15) / 4 + (((f >>> (i % 24)) & 7) - 3.5) / 20);
  if (!loop) return { dur: fac?.dur ?? 0.6 + (f % 140) / 100, kind: 'oneShot', feat };
  const bpm = tags.bpm?.[0] ?? 120;
  const beats = fac ? Math.round(fac.dur * bpm / 60) : 16;
  const key: SampleKey | undefined = tags.key ? { root: tags.key[0], minor: tags.key[1], from: 'name' } : undefined;
  return { dur: fac?.dur ?? beats * 60 / bpm, kind: 'loop', tempo: { bpm, beats, from: tags.bpm ? 'name' : 'audio' }, ...(key ? { key } : {}), feat };
}

/** Mirrors the engine's `sample_info::similar`: same kind only, values scaled by their spread. */
export function mockSimilar(query: number, pool: SampleInfo[], n: number): [number, number][] {
  const q = pool[query]; if (!q) return [];
  const same = pool.map((x, i) => [x, i] as const).filter(([x]) => x.kind === q.kind);
  const W = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1];
  const scale = W.map((w, d) => {
    const m = same.reduce((a, [x]) => a + x.feat[d], 0) / same.length;
    const sd = Math.sqrt(same.reduce((a, [x]) => a + (x.feat[d] - m) ** 2, 0) / same.length);
    return w / Math.max(sd, 1e-3);
  });
  return same.filter(([, i]) => i !== query)
    .map(([x, i]): [number, number] => [i, Math.sqrt(x.feat.reduce((a, v, d) => a + ((v - q.feat[d]) * scale[d]) ** 2, 0))])
    .sort((a, b) => a[1] - b[1]).slice(0, n);
}

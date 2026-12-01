// What the library's files are (loop or one-shot, tempo, key, fingerprint), as the engine's
// background analysis reports them. The browser asks for the files of every list it loads;
// answers arrive at once from the cache or later in `library-analysis` batches. Kept in a map
// read through one version signal, so a batch of a hundred answers is one update, not a
// hundred.
import { createSignal } from '../lib/reactive';
import { be } from '../api/backend';
import type { SampleAnalyzed, SampleInfo } from '../api/types';

/** Most answers kept; the least recently answered go first (a library of 50k files stays well under
 *  ~30 MB of fingerprints). An evicted file is simply asked again when its list loads. */
export const INFO_CAP = 50_000;
const infos = new Map<string, SampleInfo | null>();
const [version, bump] = createSignal(0, { equals: false });
const [pending, setPending] = createSignal(0);
let listening: Promise<void> | null = null;
const outstanding = new Set<string>();

function take(items: SampleAnalyzed[]) {
  for (const it of items) {
    // re-inserted at the end: the Map's order is the eviction order
    infos.delete(it.path);
    infos.set(it.path, it.info ?? null);
    outstanding.delete(it.path);
  }
  for (const k of infos.keys()) { if (infos.size <= INFO_CAP) break; infos.delete(k); }
  setPending(outstanding.size);
  if (items.length) bump(0);
}

/** The analysis of a file: its info, `null` when it could not be analysed, `undefined` while it waits. Reactive. */
export function sampleInfo(path: string): SampleInfo | null | undefined {
  version();
  return infos.get(path);
}
/** Files still queued for analysis (0 when everything asked for has an answer). Reactive. */
export const analysisPending = pending;
/** Bumped whenever answers arrive (to recompute lists that filter on them). */
export const analysisVersion = version;

/** Revalidate the files when a list is loaded; in-flight paths are requested only once. */
export async function requestInfo(paths: string[]): Promise<void> {
  const want = [...new Set(paths)].filter(p => !outstanding.has(p));
  if (!want.length) return;
  for (const p of want) outstanding.add(p);
  setPending(outstanding.size);
  try {
    listening ??= be().on('library-analysis', b => take(b.items)).then(() => {}).catch(e => { listening = null; throw e; });
    await listening;
    take(await be().libraryAnalyze(want));
  } catch {
    for (const p of want) outstanding.delete(p);
    setPending(outstanding.size);
  }
}

/** For tests: forget everything. */
export function resetSampleInfo() { infos.clear(); outstanding.clear(); setPending(0); bump(0); }

/** For tests: how many answers are held. */
export const infoCount = () => infos.size;

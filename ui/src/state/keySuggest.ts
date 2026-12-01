// The key the song sounds in, re-checked as the project grows: a moment after the edits stop,
// the engine listens to the pitched notes and the audio (`projectKey`). When it finds a key
// that fits clearly better than the one in use, the key badge shows an update mark until the
// user takes it or keeps theirs. "Keep" is remembered per project file for that key only: a
// later, different suggestion shows again. An unsaved song has an identity of its own (a new
// one each time a project is created or opened), kept in memory and carried to its file on the
// first save, so keeping a key in one new song never hides a suggestion in another.
import { createRoot } from 'solid-js';
import { createSignal, effect } from '../lib/reactive';
import { be } from '../api/backend';
import type { ProjectKey } from '../api/types';
import { S } from './store';

/** How long after the last edit the key is checked again. */
export const KEY_CHECK_MS = 1200;
const KEEP_KEY = 'wave.keyKeep';

const [found, setFound] = createSignal<ProjectKey | null>(null);
const [kept, setKept] = createSignal<Record<string, string>>(loadKept());
let started = false;
let timer: ReturnType<typeof setTimeout> | null = null;
let asked = 0;

function loadKept(): Record<string, string> {
  try {
    const v = JSON.parse(localStorage.getItem(KEEP_KEY) ?? '{}') as unknown;
    return v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).filter(([, x]) => typeof x === 'string')) as Record<string, string> : {};
  } catch { return {}; }
}
const keyId = (k: { root: number; minor: boolean }) => `${k.root}:${k.minor ? 'm' : 'M'}`;
let unsaved = 0;
let unsavedSeq = 0;
const projectId = () => S.path ?? `unsaved:${unsaved}`;
/** A project was created or opened: an unsaved one is a different song from the last. */
export function newProjectIdentity() { unsaved = ++unsavedSeq; }
function saveKept(next: Record<string, string>) {
  setKept(next);
  // only songs with a file are remembered across restarts
  const files = Object.fromEntries(Object.entries(next).filter(([k]) => !k.startsWith('unsaved:')));
  try { localStorage.setItem(KEEP_KEY, JSON.stringify(files)); } catch { /* private window */ }
}

async function check() {
  const n = ++asked, revision = S.revision, path = S.path;
  try {
    const r = await be().projectKey();
    if (n === asked && revision === S.revision && path === S.path) setFound(r); // an older answer never overwrites a newer one
  } catch { /* the badge keeps the last answer; the next edit asks again */ }
}

/** Starts the background check (once, however many badges are drawn). */
export function watchProjectKey() {
  if (started) return;
  started = true;
  let lastPath = S.path;
  createRoot(() => effect(() => {
    void S.revision;
    // first save of an unsaved song: its kept key goes with it to its file
    if (lastPath == null && S.path != null) {
      const k = kept()[`unsaved:${unsaved}`];
      if (k) saveKept({ ...kept(), [S.path]: k });
    }
    lastPath = S.path;
    asked++;
    setFound(null);
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => { timer = null; void check(); }, KEY_CHECK_MS);
  }));
}

/** The analysis as last checked (null before the first answer). */
export const projectKeyInfo = found;

/** The key to offer instead of the current one, unless the user kept theirs over this very key. */
export function keySuggestion(): { root: number; minor: boolean } | null {
  const s = found()?.suggestion;
  if (!s) return null;
  return kept()[projectId()] === keyId(s) ? null : s;
}

/** "Keep mine": this suggestion is not shown again for this project (a different one will be). */
export function keepCurrentKey() {
  const s = found()?.suggestion; if (!s) return;
  saveKept({ ...kept(), [projectId()]: keyId(s) });
}

/** Ask again now (after taking a suggestion, so the mark goes at once). */
export function recheckProjectKey() { if (timer) clearTimeout(timer); timer = null; void check(); }

/** For tests. */
export function resetKeySuggest() { setFound(null); setKept({}); asked++; if (timer) clearTimeout(timer); timer = null; }

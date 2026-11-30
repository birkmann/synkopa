import type { LibFile } from '../api/types';
import { createSignal } from '../lib/reactive';
import { parseRecent } from '../lib/recentSamples';

// Favourite samples, like the FX and synth pickers' stars but per file: the paths the user
// starred in the Library, with each file's metadata cached so the rows render without the
// library being loaded. Newer star wins; the same file appears once.
const KEY = 'wave.browser.fav';
const LIMIT = 500;

function load(): LibFile[] {
  try { return parseRecent(localStorage.getItem(KEY), LIMIT); } catch { return []; }
}
const [favs, setFavs] = createSignal(load());
export { favs };

export function isFav(path: string): boolean {
  return favs().some(f => f.path === path);
}

export function toggleFav(file: Pick<LibFile, 'path'> & Partial<LibFile>) {
  if (typeof file.name !== 'string' || typeof file.group !== 'string') return;
  const entry: LibFile = { path: file.path, name: file.name, group: file.group, root: file.root, pitched: file.pitched };
  setFavs(list => {
    const next = list.some(f => f.path === entry.path) ? list.filter(f => f.path !== entry.path) : [entry, ...list].slice(0, LIMIT);
    try { localStorage.setItem(KEY, JSON.stringify(next)); } catch { /* private window */ }
    return next;
  });
}

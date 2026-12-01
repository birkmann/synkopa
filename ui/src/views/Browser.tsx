import { recentSamples, rememberSample } from '../state/recentSamples';
import { favs, isFav, toggleFav } from '../state/browserFavs';
import { createMemo, For, Match, Show, Switch } from 'solid-js';
import { batch, createSignal, createStore, effect, onCleanup, onMount } from '../lib/reactive';
import { be } from '../api/backend';
import type { Channel, ClipKind, Id, Kit, LibFile, LibraryProgress, Pattern, SampleKey, SampleOrigin, SampleTempo, Source } from '../api/types';
import { clamp, fmtBytes, baseName } from '../lib/format';
import { t } from '../lib/i18n';
import { rackSampleDrop } from '../lib/rack';
import { snapFloor } from '../lib/snap';
import * as A from '../state/actions';
import { getPeaks, peakRange, peaksVersion } from '../state/peaks';
import { S } from '../state/store';
import { barOf } from '../lib/pattern';
import { openMenu, say, setU, U, type MenuItem } from '../state/ui';
import { track } from '../ui/drag';
import { fitCanvas } from '../ui/frameLoop';
import { dropClipAt, dropPatternsAt, gridPoint } from './Playlist';
import { rangeSelect, toggleSelect } from '../lib/mixer';
import { patternPreview } from './playlistDraw';
import { setPreviewWave } from '../state/previewWave';
import { addSampler, addSamplerFiles, chanById, channels, loadIntoSampler, newPattern, samplerTarget, openPattern, replaceWithFile, replaceWithSource, showPatternWindow, type SampleFile, type SamplerLoad } from '../state/pattern';
import { libGroup, STD_KIT } from '../state/library';
import { browserSources, FACTORY_FILES } from '../lib/factory';
import { flatten, groupFiles, groupOpen, GHEAD_H, matches, ROW_H, searchTerms, stepIndex, windowRange, type FlatItem } from '../lib/libraryView';
import { noteName } from '../lib/pitch';
import { libFileGlyph, libGroupGlyph, type MenuGlyph } from '../ui/menuIcons';
import { patternItemMenu } from './patternShared';
import { InstIcon, patternIcon, sampleIcon } from '../ui/instIcons';
import { PanelBoundary } from '../ui/PanelBoundary';
import { analysisPending, requestInfo, sampleInfo } from '../state/sampleInfo';
import { bpmText, fitsSong, relativeKey, shortKey, songMode } from '../lib/loopFit';
import { songKey } from '../state/songKey';

/**
 * A sample row's middle button (FL): load the sample into the open sampler window, else into the
 * selected sampler channel; with neither the status line says why. The press never starts the
 * browser's autoscroll or a (Linux) primary-selection paste.
 */
const middleLoad = (item: () => SamplerLoad) => ({
  onMouseDown: (e: MouseEvent) => {
    if (e.button !== 1) return;
    e.preventDefault(); e.stopPropagation();
    void loadIntoSampler(item());
  },
  onAuxClick: (e: MouseEvent) => { if (e.button === 1) e.preventDefault(); },
});

/**
 * Drag something from the browser with a ghost label; `onDrop` gets the release point. `over`
 * names what a drop at a point would do (the ghost shows it instead of the name), or null.
 */
function dragGhost(e: PointerEvent, name: string, color: string, onClick: () => void, onDrop: (x: number, y: number, alt: boolean) => void, over?: (x: number, y: number) => string | null) {
  const sx = e.clientX, sy = e.clientY; let drag = false;
  track(ev => {
    if (!drag && Math.hypot(ev.clientX - sx, ev.clientY - sy) > 4) drag = true;
    if (drag) setU('ghost', { x: ev.clientX + 12, y: ev.clientY + 8, name: over?.(ev.clientX, ev.clientY) ?? name, color });
  }, ev => {
    if (over) markRow();
    setU('ghost', null);
    if (ev.type !== 'pointerup') return;
    if (!drag) return onClick();
    onDrop(ev.clientX, ev.clientY, ev.altKey);
  }, 'grabbing');
}

/**
 * Press on a Project-tab item: it becomes the playlist brush; a click (no drag) runs `onClick`.
 * Dragged, a pattern lands in the Playlist; audio lands there or, over the Channel Rack, becomes a sampler.
 */
function pick(kind: ClipKind, ref: Id, name: string, color: string, e: PointerEvent, onClick: () => void = () => {}) {
  if (e.button !== 0) return;
  e.preventDefault();
  setU('cur', { kind, ref, clipId: null });
  say(t('d.br.picked', { name }));
  const src = kind === 'audio' ? S.project.sources.find(s => s.id === ref) : undefined;
  if (src) return dragGhost(e, name, color, onClick, (x, y, alt) => dropSource(src, x, y, alt), sampleOver);
  dragGhost(e, name, color, onClick, (x, y, alt) => { dropClipAt(x, y, kind, ref, alt); });
}

/** The preview key of a project source (library previews use the file path). */
const srcKey = (id: Id) => 'src:' + id;
/** A press on a project source: hear it alone from the top, every time (as a library file and FL's browser; Esc stops). */
function previewSource(s: Source) {
  const key = srcKey(s.id);
  setU('previewPath', key);
  be().previewSource(s.id).then(w => setPreviewWave(key, s.name, w)).catch(e => { setU('previewPath', null); say(t('d.br.preverr', { err: String(e) })); });
  say(t('d.br.prev', { name: s.name }));
}

export async function importFiles(paths: string[], at?: { track: number; beat: number }, samples: SampleFile[] = []) {
  if (!paths.length) return;
  try {
    // a loop placed on the Playlist plays at the song tempo (the engine stretches what it takes for a loop)
    const r = await be().importAudio({ paths, track: at?.track, beat: at?.beat, fit: !!at });
    if (r.sourceIds.length) for (const f of samples) if (!r.errors.some(e => e.path === f.path)) rememberSample(f);
    if (r.sourceIds.length) setU('cur', { kind: 'audio', ref: r.sourceIds[r.sourceIds.length - 1], clipId: null });
    if (r.clipIds.length) setU('sel', r.clipIds);
    // the failed files are named, not swallowed: everything else imported
    const fit = r.fitted?.[0];
    if (r.errors.length) say(t('d.br.partial', { names: r.errors.map(e => baseName(e.path)).join(', ') }));
    else if (fit && paths.length === 1) say(t('d.br.fitted', { name: paths.map(p => samples.find(f => f.path === p)?.name?.replace(/\.[^.]+$/, '') ?? baseName(p)).join(', '), from: bpmText(fit.from), to: bpmText(fit.to) }));
    else say(t('d.br.loaded', { names: paths.map(baseName).join(', ') }));
  } catch (err) { say(t('d.br.loadfail', { err: String(err) })); }
}

/** Import at a client point if it is over the playlist grid. */
export function importAt(paths: string[], x: number, y: number, alt = false, samples: SampleFile[] = []) {
  const p = gridPoint(x, y);
  // a MIDI file opens the import dialog (its pattern goes where it was dropped); audio is loaded
  const midi = paths.find(f => /\.midi?$/i.test(f));
  if (midi) {
    void A.midiImport({ path: midi, ...(p.inside && p.track >= 0 ? { track: p.track, beat: Math.max(0, snapFloor(p.beat, A.snapUnit(alt))) } : {}) });
    paths = paths.filter(f => !/\.midi?$/i.test(f));
    if (!paths.length) return;
  }
  if (!p.inside || p.track < 0) return importFiles(paths, undefined, samples);
  return importFiles(paths, { track: p.track, beat: Math.max(0, snapFloor(p.beat, A.snapUnit(alt))) }, samples);
}

function Thumb(props: { src: Source }) {
  let cv!: HTMLCanvasElement;
  effect(() => {
    peaksVersion();
    const pk = getPeaks(props.src.id); if (!pk || !cv) return;
    const W = cv.clientWidth || 180, H = 14, dpr = window.devicePixelRatio || 1;
    fitCanvas(cv, W, H);
    const g = cv.getContext('2d')!; g.setTransform(dpr, 0, 0, dpr, 0, 0); g.clearRect(0, 0, W, H);
    const bins = pk.length / 2, mid = H / 2;
    g.globalAlpha = 0.7; g.fillStyle = props.src.color; g.beginPath();
    for (let x = 0; x < W; x++) {
      const a = Math.floor(x / W * bins), b = Math.max(a + 1, Math.floor((x + 1) / W * bins));
      const [mn, mx] = peakRange(pk, a, b);
      g.rect(x, mid - mx * mid, 1, Math.max(0.6, (mx - mn) * mid));
    }
    g.fill();
  });
  return <canvas ref={cv} style={{ display: 'block', width: '100%', height: '14px' }} />;
}

const PREVIEW_H = 18;
/** One scratch canvas draws every preview; the pixels go to an <img>. A canvas element per
 *  pattern would be a compositor layer each (80+ in a song), and every layer-tree update of the
 *  page then costs ~10 ms more: a dropped frame while dragging a clip. Images paint into their
 *  parent's layer. */
let scratch: HTMLCanvasElement | null = null;
/**
 * A pattern's notes in miniature, laid out like its clips in the Playlist (drum channels one
 * row each, melodic parts by key), one pass across the full width. Empty patterns draw a
 * faint baseline. Redraws when the notes, the channels or the panel width change.
 */
function PatPreview(props: { pat: Pattern; chans: Map<Id, Channel> }) {
  let el!: HTMLImageElement;
  const [w, setW] = createSignal(0);
  onMount(() => {
    const ro = new ResizeObserver(() => setW(Math.round(el.clientWidth)));
    ro.observe(el);
    onCleanup(() => ro.disconnect());
  });
  const src = createMemo(() => {
    const W = w(), p = props.pat;
    if (!W) return '';
    const r = patternPreview(p, props.chans, PREVIEW_H); // reads every note: tracks edits
    const dpr = window.devicePixelRatio || 1;
    const cv = (scratch ??= document.createElement('canvas'));
    fitCanvas(cv, W, PREVIEW_H);
    const g = cv.getContext('2d')!;
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.clearRect(0, 0, cv.width, cv.height);
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.fillStyle = p.color;
    if (!r.length) {
      g.globalAlpha = 0.25; g.fillRect(0, PREVIEW_H / 2, W, 1);
    } else {
      const k = W / Math.max(p.len, 1e-3);
      // bar lines, so a 4-bar pattern reads as 4 bars
      g.globalAlpha = 0.18;
      for (let b = 4; b < p.len; b += 4) g.fillRect(Math.round(b * k), 0, 1, PREVIEW_H);
      g.globalAlpha = 0.9;
      for (let i = 0; i < r.length; i += 4) g.fillRect(r[i] * k, r[i + 1], Math.max(1.5, r[i + 2] * k - 0.5), r[i + 3]);
    }
    g.globalAlpha = 1;
    return cv.toDataURL();
  });
  return <img ref={el} class="pprev" src={src() || undefined} alt="" draggable="false" />;
}

/**
 * Press on a pattern in the Browser. Ctrl+click adds it to the selection or takes it out,
 * Shift+click selects the range from the current one (as the Channel Rack's names do); a plain
 * press on one of several selected drags them all onto the Playlist, one track each. A plain click
 * elsewhere is a single pattern again.
 */
function pressPattern(p: Pattern, e: PointerEvent) {
  if (e.button !== 0) return;
  const anchor = U.cur?.kind === 'pat' ? U.cur.ref : null;
  const order = S.project.patterns.map(x => x.id);
  if (e.ctrlKey || e.metaKey || e.shiftKey) {
    e.preventDefault();
    const next = e.shiftKey ? rangeSelect(order, anchor, p.id) : toggleSelect(U.patSel, anchor, p.id);
    setU('patSel', next.length > 1 ? next : []);
    // the last one picked is the brush (and the range's anchor), unless it was just taken out
    if (next.includes(p.id)) setU('cur', { kind: 'pat', ref: p.id, clipId: null });
    else if (next.length) setU('cur', { kind: 'pat', ref: next[next.length - 1], clipId: null });
    if (next.length > 1) say(t('d.br.patsSel', { n: next.length }));
    return;
  }
  const many = U.patSel.length > 1 && U.patSel.includes(p.id);
  if (!many) {
    setU('patSel', []);
    return pick('pat', p.id, p.name, p.color, e, () => openPattern(p.id));
  }
  e.preventDefault();
  // in the Browser's order, so they land top to bottom as listed
  const refs = order.filter(id => U.patSel.includes(id));
  dragGhost(e, t('d.br.patsDrag', { n: refs.length }), p.color, () => { setU('patSel', []); setU('cur', { kind: 'pat', ref: p.id, clipId: null }); openPattern(p.id); },
    (x, y, alt) => { dropPatternsAt(x, y, refs, alt); });
}

function PatternsTab() {
  const chanMap = createMemo(() => new Map((S.project.channels ?? []).map(c => [c.id, c])));
  return (
    <div class="scroll">
      <div class="bhead">
        <span>{t('d.br.patCount', { n: S.project.patterns.length })}</span>
        <button class="linkbtn add" title={t('d.br.newpat.tip')} onClick={() => { newPattern(); showPatternWindow(); }}>{t('d.br.new')}</button>
      </div>
      <div class="plist">
        <For each={S.project.patterns}>
          {p => (
            <div class={['pitem', { on: U.patSel.length ? U.patSel.includes(p.id) : U.cur?.kind === 'pat' && U.cur.ref === p.id }]} title={t('d.br.pat.tip')} style={{ '--c': p.color }}
              onContextMenu={e => { e.preventDefault(); patternItemMenu(p, e.clientX, e.clientY); }}
              onPointerDown={e => pressPattern(p, e)}>
              <div class="prow">
                <Show when={patternIcon(p, chanMap(), (id: number) => S.project.sources.find(s => s.id === id))} fallback={<span style={{ width: '8px', height: '8px', 'border-radius': '2px', flex: 'none', background: p.color }} />}>
                  {id => <span class="picon" style={{ color: p.color }}><InstIcon id={id()} size={12} /></span>}
                </Show>
                <span class="nm">{p.name}</span>
                <span class="meta">{t('d.br.bars', { n: p.len / barOf(p) })}</span>
              </div>
              <PatPreview pat={p} chans={chanMap()} />
            </div>
          )}
        </For>
      </div>
    </div>
  );
}

function AudioTab() {
  const list = createMemo(() => browserSources(S.project));
  const importBtn = async () => {
    try { const paths = await be().pickAudioFiles(); if (paths) await importFiles(paths); }
    catch (e) { say(t('d.br.noimport', { err: String(e) })); }
  };
  return (
    <div class="scroll">
      <div class="bhead">
        <span>{t('d.br.audioCount', { n: list().length })}</span>
        <button class="linkbtn add" title={t('d.br.import.tip')} onClick={importBtn}>{t('d.br.import')}</button>
      </div>
      <Show when={list().length} fallback={<div class="bempty"><span>{t('d.br.audioEmpty')}</span><button class="smallbtn primary" title={t('d.br.import.tip')} onClick={importBtn}>{t('d.br.import')}</button></div>}>
        <div style={{ display: 'flex', 'flex-direction': 'column', padding: '4px 0' }}>
          <For each={list()}>
            {s => (
              <div class={['sitem', { on: U.cur?.kind === 'audio' && U.cur.ref === s.id, playing: U.previewing && U.previewPath === srcKey(s.id) }]} title={t('d.br.src.tip')}
                {...middleLoad(() => ({ source: s.id }))}
                onPointerDown={e => {
                  pick('audio', s.id, s.name, s.color, e);
                  if (e.button === 0) previewSource(s);
                }}>
                <div class="row" style={{ gap: '8px' }}>
                  {/* the icon its clips show in the Playlist (guessed from the name), else a sample's */}
                  <span class="picon" style={{ color: s.color }}><InstIcon id={sampleIcon(s) ?? 'sample'} size={12} /></span>
                  <span class="ell" style={{ flex: 1, font: '500 12px var(--sans)' }}>{s.name}</span>
                  <span class="mono" style={{ 'font-size': '10px', color: 'var(--fg4)' }}>{s.dur.toFixed(2)}s</span>
                </div>
                <Thumb src={s} />
              </div>
            )}
          </For>
        </div>
        <div class="bnote">{t('d.br.dragnote')}</div>
      </Show>
    </div>
  );
}

// ---------- library ----------
const STD = 'k:' + STD_KIT;
// The kits, folders and groups left open are remembered across restarts (FL's browser keeps its tree).
const OPEN_KEY = 'wave.browser.open';
type KindFilter = 'all' | 'loop' | 'oneShot';
function loadBrowserOpen(): { open: Record<string, boolean>; gopen: Record<string, boolean | undefined>; kind: KindFilter; fits: boolean } {
  try {
    const v = JSON.parse(localStorage.getItem(OPEN_KEY) ?? 'null') as { open?: unknown; gopen?: unknown; kind?: unknown; fits?: unknown } | null;
    const flags = (o: unknown) => Object.fromEntries(Object.entries(o && typeof o === 'object' ? o : {}).filter(([, x]) => typeof x === 'boolean')) as Record<string, boolean>;
    const kind: KindFilter = v?.kind === 'loop' || v?.kind === 'oneShot' ? v.kind : 'all';
    return { open: flags(v?.open), gopen: flags(v?.gopen), kind, fits: v?.fits === true };
  } catch { return { open: {}, gopen: {}, kind: 'all', fits: false }; } // private window, or not JSON
}
function saveBrowserOpen() {
  try { localStorage.setItem(OPEN_KEY, JSON.stringify({ open: lib.open, gopen: lib.gopen, kind: lib.kind, fits: lib.fits })); } catch { /* private window */ }
}
/**
 * `files` by list key (`k:<kit>`, `f:<folder>`); `open` = kits and folders shown open; `gopen` =
 * groups the user opened or closed while browsing, `sopen` = the same during the current search
 * (forgotten when the search text changes); `sel` = the row the keyboard is on.
 */
const [lib, setLib] = createStore<{
  kits: Kit[]; folders: string[]; open: Record<string, boolean>; files: Record<string, LibFile[] | undefined>; errs: Record<string, string | undefined>;
  gopen: Record<string, boolean | undefined>; sopen: Record<string, boolean | undefined>; q: string; sel: { key: string; path: string } | null;
  progress: Record<string, LibraryProgress | undefined>; loaded: boolean; error: string | null;
  /** the list was cut off at the folder walk's cap (the note under the list says so) */
  trunc: Record<string, boolean | undefined>;
  /** Loops / One-shots / everything, and "Fits" (loops in the song's tempo and key) */
  kind: KindFilter; fits: boolean;
  /** "Find similar": the file asked about and the files that sound like it (null while ranking) */
  similar: { path: string; name: string; files: LibFile[] | null; among: number } | null;
}>({ kits: [], folders: [], files: {}, errs: {}, sopen: {}, q: '', sel: null, progress: {}, loaded: false, error: null, trunc: {}, similar: null, ...loadBrowserOpen() });
/** Where the library list was scrolled to, so leaving the tab (Patterns, Audio) and coming back returns to the same place. */
let libScroll = 0;
const terms = createMemo(() => searchTerms(lib.q));
const searching = () => terms().length > 0;
/** A type filter or "Fits" is on: like a search, the tree opens to what is left. */
const filtering = () => lib.kind !== 'all' || lib.fits;
/** Searching or filtering: every list loads, sections and groups open on what they keep. */
const narrowed = () => searching() || filtering();
/** The song a loop has to fit: its tempo, and its key and mode when one is known. */
const song = createMemo(() => { const k = songKey(); return { bpm: S.project.bpm, key: songMode(k.root, k.scale, k.from !== 'none') }; });
/** Does a file pass the type filter and "Fits"? A file not analysed yet (or that failed) is left out while one is on. */
function passes(f: LibFile): boolean {
  if (!filtering()) return true;
  const i = sampleInfo(f.path);
  if (!i) return false;
  if (lib.kind !== 'all' && i.kind !== lib.kind) return false;
  return !lib.fits || fitsSong(i, song());
}
const keeps = (f: LibFile) => matches(f, terms(), libGroup) && passes(f);
/** Whole sections (STANDARD LIBRARY, KITS, FOLDERS) the user closed; in U so it survives a restart. A search opens everything it matched, like the groups inside a list. */
const secOpen = (s: 'std' | 'kits' | 'folders') => narrowed() || !U.browserSec[s];
const toggleSec = (s: 'std' | 'kits' | 'folders') => { if (!narrowed()) setU('browserSec', s, U.browserSec[s] ? undefined : true); };
const GROUP_COLOR = new Map(FACTORY_FILES.map(f => [f.group, f.color]));
let listEl: HTMLDivElement | undefined, searchEl: HTMLInputElement | undefined;

const listQuery = (key: string) => (key.startsWith('k:') ? { kit: key.slice(2) } : { folder: key.slice(2) });
const loading = new Map<string, Promise<void>>();
/** Loads a list once; a failure is kept (`errs`) and shown with a way to try again. */
function ensure(key: string): Promise<void> {
  if (lib.files[key]) return Promise.resolve();
  let p = loading.get(key);
  if (!p) {
    setLib('errs', key, undefined);
    p = be().libraryFiles(listQuery(key)).then(
      r => { setLib('files', key, r.files); setLib('trunc', key, r.truncated || undefined); void requestInfo(r.files.map(f => f.path)); },
      e => setLib('errs', key, String(e)),
    ).finally(() => loading.delete(key));
    loading.set(key, p);
  }
  return p;
}
async function refreshLib() {
  try { const l = await be().libraryList(); setLib({ kits: l.kits, folders: l.folders, loaded: true, error: null }); if (narrowed()) loadAll(); }
  catch (e) { setLib({ loaded: true, error: String(e) }); }
}
function toggleOpen(key: string) {
  const open = !lib.open[key];
  setLib('open', key, open);
  saveBrowserOpen();
  if (!open) return;
  // a list loaded before is checked again: a file replaced on disk gets a fresh answer
  const known = lib.files[key];
  if (known) void requestInfo(known.map(f => f.path));
  void ensure(key);
}
/** A search looks in everything that is installed, opened before or not. */
function loadAll() {
  for (const k of lib.kits) if (k.installed) void ensure('k:' + k.id);
  for (const f of lib.folders) void ensure('f:' + f);
}
function setQuery(q: string) {
  // the similar list does not follow the search: changing it goes back to the library
  setLib({ q, sopen: {}, similar: null });
  if (searching()) loadAll();
}
/** Turns the type filter or "Fits" on or off; every list is loaded (and analysed) to filter it. */
function setFilter(kind: KindFilter, fits: boolean) {
  setLib({ kind, fits, sopen: {}, similar: null });
  saveBrowserOpen();
  if (filtering()) loadAll();
}
const matchCount = (key: string) => (lib.files[key] ?? []).reduce((n, f) => n + (keeps(f) ? 1 : 0), 0);
/** Every file of the lists loaded so far, by path. */
const loadedFiles = () => { const m = new Map<string, LibFile>(); for (const fs of Object.values(lib.files)) for (const f of fs ?? []) m.set(f.path, f); return m; };
/** "Find similar": ranks the analysed files of every list against `f` (all lists are loaded and analysed for it). */
let similarRequest = 0;
async function findSimilar(f: LibFile) {
  const request = ++similarRequest;
  const name = f.name.replace(/\.[^.]+$/, '');
  setLib('similar', { path: f.path, name, files: null, among: 0 });
  loadAll();
  await Promise.all([...loading.values()]);
  const all = loadedFiles();
  const among = [...all.keys()].filter(p => sampleInfo(p));
  try {
    const r = await be().librarySimilar(f.path, among, 30);
    if (request !== similarRequest || lib.similar?.path !== f.path) return; // another file was asked about meanwhile
    setLib('similar', { path: f.path, name, files: r.map(x => all.get(x.path)).filter((x): x is LibFile => !!x), among: among.length });
    bumpWalk(1);
  } catch (e) { if (request === similarRequest && lib.similar?.path === f.path) { setLib('similar', null); say(String(e)); } }
}
/**
 * The flat row model of every mounted list (`k:<kit>`, `f:<folder>`, the standard library's
 * key), each list's way to scroll a row into its drawn window, and the walk the keyboard
 * follows: every drawn file of the library, in row order. `LibraryTab` fills `walk` from
 * these; a list reports its model through `flats` and nudges `walkTick` when it changes.
 */
const flats: Record<string, FlatItem[]> = {};
const reveals: Record<string, (path: string) => void> = {};
const [walkTick, bumpWalk] = createSignal(0, { equals: false });
let walk: { f: LibFile; k: string }[] = [];
const rowSelected = (key: string, path: string) => lib.sel?.key === key && lib.sel.path === path;
const revealAt = (i: number) => {
  const r = walk[i]; if (!r) return;
  // the favourites and recents are plain DOM rows (no virtualized window to scroll to)
  if (r.k === 'fav' || r.k === 'recent' || r.k === 'similar') {
    const row = Array.from(listEl?.querySelectorAll<HTMLElement>(`.b${r.k} .fitem`) ?? []).find(el => el.dataset.path === r.f.path);
    row?.scrollIntoView({ block: 'nearest' });
  } else reveals[r.k]?.(r.f.path);
};
/** Bumped by the shared scroll container, its content resizing (a group or section opening elsewhere, a load finishing), and viewport resize: every drawn window follows. */
const [layoutTick, bumpLayout] = createSignal(0, { equals: false });

function startPreview(f: LibFile) {
  setU('previewPath', f.path);
  be().previewFile(f.path).then(w => setPreviewWave(f.path, f.name, w)).catch(e => say(t('d.br.preverr', { err: String(e) })));
  say(t('d.br.prev', { name: f.name }));
}

/** ↑ ↓ walk the drawn rows (open groups, the search's matches) and play each; Enter makes a sampler channel. Works past the window: the walk follows the flat models, the lists scroll what is picked. */
function onListKey(e: KeyboardEvent) {
  if (e.ctrlKey || e.metaKey || e.altKey || (e.shiftKey && e.key !== 'F10')) return; // Shift+arrows nudge clips: not this list's (Shift+F10 is the row menu)
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    const cur = walk.findIndex(r => rowSelected(r.k, r.f.path));
    e.preventDefault(); e.stopPropagation();
    if (e.key === 'ArrowUp' && cur <= 0) { searchEl?.focus(); return; }
    const i = stepIndex(walk.length, cur, e.key === 'ArrowDown' ? 1 : -1);
    if (i < 0) return;
    const r = walk[i];
    setLib('sel', { key: r.k, path: r.f.path });
    revealAt(i);
    startPreview(r.f);
  } else if (e.key === 'Escape' && U.previewing) {
    e.preventDefault(); e.stopPropagation();
    void be().previewStop(); setU('previewPath', null);
  } else if (e.key === 'Enter' && lib.sel) {
    const r = walk.find(x => rowSelected(x.k, x.f.path));
    if (!r) return;
    e.preventDefault(); e.stopPropagation();
    void addSamplerFiles([r.f]);
  } else if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) {
    // the row menu (star, add as sampler) for the row the keyboard is on — the pointer's
    // right-click, reachable without a mouse
    const r = walk.find(x => rowSelected(x.k, x.f.path));
    if (!r) return;
    e.preventDefault(); e.stopPropagation();
    const row = Array.from(listEl?.querySelectorAll<HTMLElement>('.fitem') ?? []).find(el => el.dataset.path === r.f.path);
    const rect = row?.getBoundingClientRect();
    openMenu(rect ? Math.round(rect.left) : 200, rect ? Math.round(rect.bottom + 4) : 200, fileRowMenu(r.f), 90);
  }
}

type SampleDrop =
  | { kind: 'replace'; channel: Channel; row?: HTMLElement }
  | { kind: 'before' | 'after'; channel: Channel; row: HTMLElement }
  | { kind: 'append' | 'import' };

function fileTarget(x: number, y: number): SampleDrop {
  const el = document.elementFromPoint(x, y) as HTMLElement | null;
  const w = el?.closest<HTMLElement>('[data-channel-window]'), win = w ? chanById(Number(w.dataset.channelWindow)) : undefined;
  if (win?.kind === 'sample') return { kind: 'replace', channel: win };
  const row = el?.closest<HTMLElement>('.rackwin [data-ch]');
  const channel = row ? chanById(Number(row.dataset.ch)) : undefined;
  if (channel && row) {
    const { top, height } = row.getBoundingClientRect();
    return { kind: rackSampleDrop(y - top, height), channel, row };
  }
  return { kind: w || el?.closest('.rackwin') ? 'append' : 'import' };
}
let marked: HTMLElement | undefined;
function markRow(row?: HTMLElement, kind?: 'replace' | 'before' | 'after') {
  if (marked === row && marked?.dataset.sampleDrop === kind) return;
  if (marked) delete marked.dataset.sampleDrop;
  marked = row;
  if (row && kind) row.dataset.sampleDrop = kind;
}
/**
 * What a sample dragged to `x, y` would do (marking the Channel Rack row it would land on): the
 * ghost's label, or null when the point is not the rack (the Playlist / the project take it).
 */
function sampleOver(x: number, y: number): string | null {
  const d = fileTarget(x, y);
  if ('row' in d && d.row) markRow(d.row, d.kind);
  else markRow();
  switch (d.kind) {
    case 'replace': return t('d.br.dropReplace', { name: d.channel.name });
    case 'before': return t('d.br.dropBefore', { name: d.channel.name });
    case 'after': return t('d.br.dropAfter', { name: d.channel.name });
    case 'append': return t('d.br.dropNewCh');
    case 'import': return null;
  }
}
/** Where a channel dropped before / after `d.channel` goes, looked up when it lands (the rack may change while files load). */
const dropIndex = (d: { kind: 'before' | 'after'; channel: Channel }) => () => {
  const index = channels().findIndex(c => c.id === d.channel.id);
  return index < 0 ? undefined : index + (d.kind === 'after' ? 1 : 0);
};
/**
 * Drop audio files (library files, or files dragged in from the system) at a point: onto the
 * Channel Rack they become sampler channels (FL) — a row's edge inserts there, its middle replaces
 * the sample (the other files follow it as new channels); elsewhere they go to the Playlist / the project.
 */
function dropFiles(files: SampleFile[], x: number, y: number, alt: boolean) {
  const d = fileTarget(x, y);
  const audio = files.filter(f => !/\.midi?$/i.test(f.path));
  // a MIDI file is never a sample: the import dialog handles it (and whatever came with it) as before
  if (d.kind === 'import' || audio.length < files.length) return void importAt(files.map(f => f.path), x, y, alt, audio);
  if (d.kind === 'replace') {
    const [first, ...rest] = audio;
    void replaceWithFile(d.channel, first).then(() => {
      if (rest.length) return addSamplerFiles(rest, dropIndex({ kind: 'after', channel: d.channel }));
    });
    return;
  }
  if (d.kind === 'before' || d.kind === 'after') return void addSamplerFiles(audio, dropIndex(d));
  void addSamplerFiles(audio);
}
/** Drop a project source (Browser ▸ Project ▸ Audio) at a point: a sampler on the rack, else an audio clip in the Playlist. */
function dropSource(src: Source, x: number, y: number, alt: boolean) {
  const d = fileTarget(x, y);
  if (d.kind === 'replace') return replaceWithSource(d.channel, src.id);
  if (d.kind === 'before' || d.kind === 'after') return addSampler(src.id, undefined, dropIndex(d)());
  if (d.kind === 'append') return addSampler(src.id);
  dropClipAt(x, y, 'audio', src.id, alt);
}

/**
 * Files dragged in from the system (Explorer, a web browser): while they hover, the rack row they
 * would land on is marked and a label says what the drop does; over anything else the Playlist's
 * drop hint shows. Returns whether the rack is the target.
 */
export function osDragOver(x: number, y: number): boolean {
  const label = sampleOver(x, y);
  setU('ghost', label ? { x: x + 12, y: y + 8, name: label, color: '#47b8a8' } : null);
  return label != null;
}
export function osDragEnd() { markRow(); setU('ghost', null); }
export function osDrop(paths: string[], x: number, y: number, alt: boolean) {
  osDragEnd();
  dropFiles(paths.map(path => ({ path })), x, y, alt);
}

const Chev = (props: { open: boolean }) => (
  <svg class={['chev', { open: props.open }]} width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 5l7 7-7 7" /></svg>
);
const Glyph = (props: { g: MenuGlyph; size: number }) => (
  <svg width={props.size} height={props.size} viewBox={props.g.vb} fill="currentColor" aria-hidden="true"><path fill-rule={props.g.eo ? 'evenodd' : 'nonzero'} d={props.g.d} /></svg>
);

/** FL's "Send to selected channel": the middle-click's target, named in the tooltip; disabled with the reason when there is none. */
function sendToSamplerItem(item: SamplerLoad): MenuItem {
  const to = samplerTarget();
  return { t: 'item', label: t('d.br.send'), kbd: t('d.br.send.kbd'), disabled: !to.ch,
    title: to.ch ? t(to.via === 'window' ? 'd.br.send.tipWin' : 'd.br.send.tipSel', { name: to.ch.name }) : to.why,
    act: () => void loadIntoSampler(item) };
}

/** The row's menu, shared by the pointer (right-click) and the keyboard (ContextMenu / Shift+F10). */
function fileRowMenu(f: LibFile): MenuItem[] {
  const starred = isFav(f.path);
  return [
    { t: 'title', label: f.name },
    sendToSamplerItem({ file: f }),
    { t: 'item', label: t('d.br.addsampler'), title: t('d.br.addsampler.tip'), act: () => void addSamplerFiles([f]) },
    { t: 'item', label: t(starred ? 'd.br.unfav' : 'd.br.fav'), title: t('d.br.fav.tip'),
      act: () => { toggleFav(f); bumpWalk(1); } },
    { t: 'item', label: t('d.br.similar'), title: sampleInfo(f.path) ? t('d.br.similar.tip') : t('d.br.similar.wait'), disabled: !sampleInfo(f.path), act: () => void findSimilar(f) },
  ];
}

/** "Loop: 124 BPM, 16 beats — tempo from the file name, key Am detected by listening". */
function loopTip(i: { tempo: SampleTempo; key?: SampleKey }) {
  const from = (o: SampleOrigin) => t(o === 'name' ? 'd.br.info.name' : 'd.br.info.audio');
  return t('d.br.info.tip', { bpm: bpmText(i.tempo.bpm), beats: Math.round(i.tempo.beats * 10) / 10, tfrom: from(i.tempo.from) })
    + (i.key ? t('d.br.info.key', { key: shortKey(i.key), kfrom: from(i.key.from) }) : '');
}

function FileRow(props: { f: LibFile; k: string; sub: boolean }) {
  const f = props.f, color = GROUP_COLOR.get(f.group);
  // a loop shows its tempo and key (from the background analysis) where a one-shot shows its note
  const loopInfo = () => { const i = sampleInfo(f.path); return i?.kind === 'loop' && i.tempo ? { tempo: i.tempo, key: i.key } : null; };
  return (
    <div class={['fitem', { playing: U.previewing && U.previewPath === f.path, sel: rowSelected(props.k, f.path), sub: props.sub }]} data-path={f.path} title={t('d.br.file.tip')}
      {...middleLoad(() => ({ file: f }))}
      onContextMenu={e => {
        e.preventDefault(); setLib('sel', { key: props.k, path: f.path });
        openMenu(e.clientX, e.clientY, fileRowMenu(f), 90);
      }}
      onPointerDown={e => {
        if (e.button !== 0) return;
        e.preventDefault(); setLib('sel', { key: props.k, path: f.path }); listEl?.focus({ preventScroll: true });
        // FL: the press itself plays the sample, from the top every time (a second click never stops it; Esc does)
        startPreview(f);
        dragGhost(e, f.name, color ?? '#47b8a8', () => {}, (x, y, alt) => dropFiles([f], x, y, alt), sampleOver);
      }}>
      <span class="fico" style={{ color: color ?? 'var(--fg4)' }}><Glyph g={libFileGlyph(f)} size={11} /></span>
      <span class="ell nm">{f.name.replace(/\.[^.]+$/, '')}</span>
      <Show when={isFav(f.path)}><span class="fstar" title={t('d.br.fav.tip')}>★</span></Show>
      <Show when={loopInfo()} fallback={<Show when={f.pitched && f.root != null}><span class="fkey" title={t('d.br.key.tip')}>{noteName(f.root!)}</span></Show>}>
        {i => <span class="fbpm" title={loopTip(i())}>{bpmText(i().tempo.bpm)}<Show when={i().key}>{k => <b>{shortKey(k())}</b>}</Show></span>}
      </Show>
    </div>
  );
}

function GroupHead(props: { k: string; g: { name: string; total: number }; open: boolean }) {
  const key = () => props.k + '|' + props.g.name;
  const choices = () => (narrowed() ? 'sopen' : 'gopen');
  return (
    <div class="grow" role="button" aria-expanded={props.open ? 'true' : 'false'} title={t('d.br.group.tip', { n: props.g.total })} style={{ '--c': GROUP_COLOR.get(props.g.name) ?? 'var(--fg3)' }}
      onClick={() => { setLib(choices(), key(), !props.open); if (!narrowed()) saveBrowserOpen(); }}>
      <Chev open={props.open} />
      <span class="gico"><Glyph g={libGroupGlyph(props.g.name)} size={11} /></span>
      <span class="ell nm">{libGroup(props.g.name)}</span>
      <span class="cnt">{props.g.total}</span>
    </div>
  );
}

function FileList(props: { k: string }) {
  const all = () => lib.files[props.k];
  const groups = createMemo(() => groupFiles(filtering() ? (all() ?? []).filter(passes) : all() ?? [], terms(), libGroup));
  const choices = () => (narrowed() ? 'sopen' : 'gopen');
  // every row of the list with its offset (virtualized: the block is this tall, only the
  // viewport's rows are built)
  const flat = createMemo(() => flatten(groups(), g => groupOpen(lib[choices()][props.k + '|' + g], narrowed(), all()!.length)));
  const totalH = () => { const f = flat(); return f.length ? f[f.length - 1].y + (f[f.length - 1].kind === 'ghead' ? GHEAD_H : ROW_H) : 0; };
  let el: HTMLDivElement | undefined;
  const [win, setWin] = createSignal<{ f: FlatItem[]; i0: number; i1: number } | null>(null, { equals: (a, b) => !!a && !!b && a.f === b.f && a.i0 === b.i0 && a.i1 === b.i1 });
  /** The rows the browser viewport shows right now; scroll and resize run this again. */
  const recompute = () => {
    const f = flat();
    if (!el || !listEl || !f.length) return setWin(null);
    layoutTick();
    // the viewport as a range of the block's own coordinates: its top is `off` above the
    // block's first row (negative when the list is scrolled deep), so it spans `clientHeight`
    const off = el.getBoundingClientRect().top - listEl.getBoundingClientRect().top;
    const [i0, i1] = windowRange(f, -off, listEl.clientHeight - off);
    setWin({ f, i0, i1 });
  };
  effect(recompute);
  onMount(() => {
    reveals[props.k] = path => {
      const f = flat(), i = f.findIndex(it => it.kind === 'frow' && it.f?.path === path);
      if (i < 0 || !el || !listEl) return;
      const y = el.getBoundingClientRect().top - listEl.getBoundingClientRect().top + listEl.scrollTop + f[i].y;
      listEl.scrollTop = clamp(y - 48, 0, listEl.scrollHeight - listEl.clientHeight);
    };
    onCleanup(() => delete reveals[props.k]);
  });
  // the keyboard walk reads the model; a fresh list or a new open/search state rebuilds it
  effect(() => { flats[props.k] = flat(); bumpWalk(1); });
  onCleanup(() => delete flats[props.k]);
  const slice = () => { const w = win(); return w ? w.f.slice(w.i0, w.i1 + 1) : []; };
  return (
    <div class="flist" ref={el}>
      <Show when={all()} fallback={
        <Show when={lib.errs[props.k]} fallback={<div class="fnote">{t('d.br.loading')}</div>}>
          {err => <div class="fnote err">{t('d.br.liberr', { err: err() })} <button class="linkbtn" onClick={() => void ensure(props.k)}>{t('d.br.retry')}</button></div>}
        </Show>
      }>
        <Show when={groups().length} fallback={<div class="fnote">{searching() ? t('d.br.nomatch', { q: lib.q.trim() }) : filtering() ? t('d.br.f.none') : t('d.br.nofiles')}</div>}>
          <div style={{ position: 'relative', height: totalH() + 'px' }}>
            <Show when={win()}>
              {w => (
                <div style={{ position: 'absolute', top: w().f[w().i0]?.y + 'px', left: 0, right: 0 }}>
                  <For each={slice()}>
                    {it => it.kind === 'ghead'
                      ? <GroupHead k={props.k} g={it.g!} open={!!it.open} />
                      : <FileRow f={it.f!} k={props.k} sub={!!it.sub} />}
                  </For>
                </div>
              )}
            </Show>
          </div>
          <Show when={lib.trunc[props.k]}><div class="fnote">{t('d.br.truncated')}</div></Show>
        </Show>
      </Show>
    </div>
  );
}

function LibraryTab() {
  let contentEl: HTMLDivElement | undefined;
  onMount(() => {
    void ensure(STD);
    // kits and folders left open last time load their lists again; a folder only while it is
    // still in the library (one removed is never walked again), so folders wait for the list
    const reopen = () => { for (const [key, open] of Object.entries(lib.open)) if (key !== 'recent' && key !== 'fav' && open && (!key.startsWith('f:') || lib.folders.includes(key.slice(2)))) void ensure(key); };
    if (lib.loaded) reopen(); else void refreshLib().then(reopen);
    // back where the list was: the rows come in over a few frames, so try until it fits
    if (libScroll > 0) {
      const want = libScroll; let tries = 0;
      const back = () => {
        if (!listEl || tries++ > 40) return;
        listEl.scrollTop = want;
        if (Math.abs(listEl.scrollTop - want) > 1) requestAnimationFrame(back);
      };
      requestAnimationFrame(back);
    }
    let off: (() => void) | null = null;
    be().on('library-progress', p => {
      setLib('progress', p.id, p);
      if (p.error) say(t('d.br.instfail', { id: p.id, err: p.error }));
      else if (p.done >= p.total) { setLib('progress', p.id, undefined); void refreshLib(); say(t('d.br.installed', { id: p.id })); }
    }).then(u => { off = u; });
    const onScroll = () => bumpLayout(1);
    const keepScroll = () => { if (listEl) libScroll = listEl.scrollTop; };
    listEl?.addEventListener('scroll', keepScroll, { passive: true });
    listEl?.addEventListener('scroll', onScroll, { passive: true });
    // the content is observed too: a group or section opening ABOVE a list shifts it without a
    // scroll event, and every drawn window has to re-measure when that happens
    const ro = new ResizeObserver(onScroll);
    if (listEl) ro.observe(listEl);
    if (contentEl) ro.observe(contentEl);
    onCleanup(() => { listEl?.removeEventListener('scroll', onScroll); listEl?.removeEventListener('scroll', keepScroll); ro.disconnect(); off?.(); });
  });
  // The keyboard walk: every drawn file in row order — the standard library, then the open
  // kits, then the open folders. `walkTick` covers a list's model changing (load, open, search).
  effect(() => {
    walkTick();
    const out: { f: LibFile; k: string }[] = [];
    const push = (k: string) => { for (const it of flats[k] ?? []) if (it.kind === 'frow' && it.f) out.push({ f: it.f, k }); };
    if (lib.similar) { for (const f of lib.similar.files ?? []) out.push({ f, k: 'similar' }); walk = out; return; }
    if (favOpen()) for (const f of favs()) out.push({ f, k: 'fav' });
    if (recentOpen()) for (const f of recentSamples()) out.push({ f, k: 'recent' });
    if (stdShown() && secOpen('std')) push(STD);
    for (const k of kits()) if (k.installed && isOpen('k:' + k.id)) push('k:' + k.id);
    for (const f of folders()) if (secOpen('folders') && isOpen('f:' + f)) push('f:' + f);
    walk = out;
  });
  const install = (k: Kit) => {
    setLib('progress', k.id, { id: k.id, done: 0, total: k.bytes });
    be().libraryInstall(k.id).catch(e => { setLib('progress', k.id, undefined); say(t('d.br.insterr', { err: String(e) })); });
  };
  const addFolder = async () => { try { setLib('folders', await be().libraryAddFolder()); if (narrowed()) loadAll(); } catch (e) { say(String(e)); } };
  const removeFolder = async (p: string) => { try { setLib('folders', await be().libraryRemoveFolder(p)); setLib('files', 'f:' + p, undefined); setLib('trunc', 'f:' + p, undefined); setLib('open', 'f:' + p, false); saveBrowserOpen(); } catch (e) { say(String(e)); } };
  // browsing: every kit and folder; searching: the installed ones the search found something in
  const kits = () => lib.kits.filter(k => k.id !== STD_KIT && (!narrowed() || (k.installed && matchCount('k:' + k.id) > 0)));
  const mine = () => kits().filter(k => k.installed || lib.progress[k.id]), avail = () => kits().filter(k => !k.installed && !lib.progress[k.id]);
  const recentOpen = () => !narrowed() && lib.open.recent !== false;
  const toggleRecent = () => { setLib('open', 'recent', !recentOpen()); saveBrowserOpen(); };
  const favOpen = () => !narrowed() && lib.open.fav !== false;
  const toggleFavSec = () => { setLib('open', 'fav', !favOpen()); saveBrowserOpen(); bumpWalk(1); };
  effect(() => { if (favOpen()) void requestInfo(favs().map(f => f.path)); });
  effect(() => { if (recentOpen()) void requestInfo(recentSamples().map(f => f.path)); });
  const [moreOpen, setMoreOpen] = createSignal(false);
  const collapseAll = () => {
    // Search opens matching sections automatically, so return to the normal tree first.
    batch(() => {
      setLib(draft => {
        draft.q = '';
        draft.kind = 'all';
        draft.fits = false;
        draft.similar = null;
        draft.sopen = {};
        draft.sel = null;
        draft.open.recent = false;
        draft.open.fav = false;
        for (const key of Object.keys(draft.open)) draft.open[key] = false;
        for (const key of Object.keys(draft.gopen)) draft.gopen[key] = false;
        // Small lists default to expanded groups: close those too, even without a saved choice.
        for (const [key, files] of Object.entries(draft.files)) {
          for (const f of files ?? []) if (f.group) draft.gopen[key + '|' + f.group] = false;
        }
      });
      setU('browserSec', 'std', true);
      setU('browserSec', 'folders', true);
      setMoreOpen(false);
    });
    saveBrowserOpen();
    libScroll = 0;
    if (listEl) listEl.scrollTop = 0;
  };
  const kitRow = (k: Kit) => {
              const prog = () => lib.progress[k.id], key = 'k:' + k.id;
              return (
                <div class="kit">
                  <div class={['top', { can: k.installed && !narrowed() }]} role={k.installed ? 'button' : undefined} aria-expanded={k.installed ? (isOpen(key) ? 'true' : 'false') : undefined} onClick={() => k.installed && !narrowed() && toggleOpen(key)}>
                    <Show when={k.installed} fallback={<span style={{ width: '12px', flex: 'none' }} />}><Chev open={isOpen(key)} /></Show>
                    <span class="nm ell">{k.name}</span>
                    <Show when={!k.installed && !prog()}><button class="smallbtn primary" onClick={e => { e.stopPropagation(); install(k); }}>{t('d.br.install')}</button></Show>
                  </div>
                  <Show when={!narrowed()}>
                    <span class="desc" style={{ 'padding-left': '20px' }}>{k.description}</span>
                    <span class="meta" style={{ 'padding-left': '20px' }}>{t('d.br.kitmeta', { n: k.count, size: fmtBytes(k.bytes) }) + (k.installed ? t('d.br.kitinst') : '')}</span>
                  </Show>
                  <Show when={prog()}>
                    {p => (
                      <div style={{ 'padding-left': '20px', display: 'flex', 'flex-direction': 'column', gap: '3px' }}>
                        <div class="prog"><div style={{ width: clamp(p().total ? p().done / p().total : 0, 0, 1) * 100 + '%' }} /></div>
                        <span class="meta">{p().error ? p().error : t('d.br.downloading', { n: Math.round(p().total ? p().done / p().total * 100 : 0) })}</span>
                      </div>
                    )}
                  </Show>
                  <Show when={k.installed && isOpen(key)}><div class="flist in"><FileList k={key} /></div></Show>
                </div>
              );
            };
  const folders = () => lib.folders.filter(f => !narrowed() || matchCount('f:' + f) > 0);
  const stdShown = () => !narrowed() || !lib.files[STD] || matchCount(STD) > 0;
  const nothing = () => narrowed() && !!lib.files[STD] && !stdShown() && !kits().length && !folders().length;
  // a folder cut off at the walk's cap hides itself from a search whose matches its retained files
  // don't show — say so, or "no matches" would claim a search the browser never completed
  const searchTruncated = () => narrowed() && lib.folders.some(f => lib.trunc['f:' + f] && matchCount('f:' + f) === 0);
  const isOpen = (key: string) => narrowed() || !!lib.open[key];
  /** "Only loops at 128 BPM ±5 % (or half / double time) and A minor or its relative C …". */
  const fitsTip = () => {
    const k = song().key;
    return t('d.br.f.fits.tip', { bpm: bpmText(song().bpm), key: k ? t('d.br.f.fits.key', { key: shortKey(k), rel: shortKey(relativeKey(k)) }) : t('d.br.f.fits.nokey') });
  };
  return (
    <>
      <div class="bsearch" title={t('d.br.search.tip')}>
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="M20 20l-3.6-3.6" /></svg>
        <input ref={searchEl} type="text" spellcheck="false" autocomplete="off" value={lib.q} placeholder={t('d.br.search')} aria-label={t('d.br.search')}
          onInput={e => setQuery(e.currentTarget.value)}
          onKeyDown={e => {
            if (e.key === 'Escape') { e.stopPropagation(); if (lib.q) setQuery(''); else e.currentTarget.blur(); }
            else if (e.key === 'ArrowDown') { e.preventDefault(); setLib('sel', null); listEl?.focus({ preventScroll: true }); onListKey(e); }
          }} />
        <Show when={lib.q}><button class="xbtn" title={t('d.br.search.clear')} aria-label={t('d.br.search.clear')} onClick={() => { setQuery(''); searchEl?.focus(); }}>×</button></Show>
        <button type="button" class="bcollapse" title={t('d.br.collapseAll')} aria-label={t('d.br.collapseAll')} onClick={collapseAll}>
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 11 6-6 6 6m-12 8 6-6 6 6" /></svg>
        </button>
      </div>
      <div class="bfilter">
        <div class="seg" role="group" title={t('d.br.f.kind.tip')}>
          <For each={[['all', 'd.br.f.all'], ['loop', 'd.br.f.loops'], ['oneShot', 'd.br.f.shots']] as const}>
            {([k, label]) => <button type="button" class={{ on: lib.kind === k }} aria-pressed={lib.kind === k ? 'true' : 'false'} onClick={() => setFilter(k, lib.fits)}>{t(label)}</button>}
          </For>
        </div>
        <button type="button" class={['bfits', { on: lib.fits }]} aria-pressed={lib.fits ? 'true' : 'false'} title={fitsTip()} onClick={() => setFilter(lib.kind, !lib.fits)}>
          {t('d.br.f.fits')} <span class="mono">{bpmText(song().bpm)}<Show when={song().key}>{k => ' · ' + shortKey(k())}</Show></span>
        </button>
      </div>
      <div class="scroll" ref={listEl} tabindex={0} onKeyDown={onListKey}>
        <Show when={filtering() && analysisPending() > 0}><div class="bnote banalyse">{t('d.br.f.analysing', { n: analysisPending() })}</div></Show>
        <Show when={lib.similar}>
          {sim => (
            <div class="bsimilar">
              <div class="bhead">
                <span class="ell">{t('d.br.similar.head', { name: sim().name })}</span>
                <button class="xbtn" title={t('d.br.similar.close')} aria-label={t('d.br.similar.close')} onClick={() => { setLib('similar', null); bumpWalk(1); listEl?.focus({ preventScroll: true }); }}>×</button>
              </div>
              <Show when={sim().files} fallback={<div class="fnote">{t('d.br.loading')}</div>}>
                {files => (
                  <Show when={files().length} fallback={<div class="fnote">{t('d.br.similar.none', { n: sim().among })}</div>}>
                    <div class="flist"><For each={files()}>{f => <FileRow f={f} k="similar" sub={false} />}</For></div>
                    <div class="bnote">{t('d.br.similar.among', { n: sim().among })}</div>
                  </Show>
                )}
              </Show>
            </div>
          )}
        </Show>
        <div ref={contentEl} style={{ display: lib.similar ? 'none' : undefined }}>
        <Show when={lib.error}><div class="bnote" style={{ color: 'var(--danger)' }}>{lib.error}</div></Show>
        <Show when={nothing()}><div class="bnote">{searching() ? t('d.br.nomatch', { q: lib.q.trim() }) : t('d.br.f.none')}</div></Show>
        <Show when={searchTruncated()}><div class="bnote">{t('d.br.searchtrunc')}</div></Show>
        <Show when={!narrowed() && favs().length}>
          <div class="bfav">
            <button type="button" class="bhead tog" style={{ width: '100%', background: 'transparent', border: 0, 'text-align': 'left', cursor: 'pointer' }} aria-expanded={favOpen() ? 'true' : 'false'} onClick={toggleFavSec}>
              <Chev open={favOpen()} />
              <span class="ell">{t('d.br.favs')}</span>
              <span class="hmeta">{favs().length}</span>
            </button>
            <Show when={favOpen()}>
              <div class="flist"><For each={favs()}>{f => <FileRow f={f} k="fav" sub={false} />}</For></div>
            </Show>
          </div>
        </Show>
        <Show when={!narrowed() && recentSamples().length}>
          <div class="brecent">
            <button type="button" class="bhead tog" style={{ width: '100%', background: 'transparent', border: 0, 'text-align': 'left', cursor: 'pointer' }} aria-expanded={recentOpen() ? 'true' : 'false'} onClick={toggleRecent}>
              <Chev open={recentOpen()} />
              <span class="ell">{t('d.br.recent')}</span>
              <span class="hmeta">{recentSamples().length}</span>
            </button>
            <Show when={recentOpen()}>
              <div class="flist"><For each={recentSamples()}>{f => <FileRow f={f} k="recent" sub={false} />}</For></div>
            </Show>
          </div>
        </Show>
        <Show when={stdShown()}>
          <div class="bhead tog" role="button" aria-expanded={secOpen('std') ? 'true' : 'false'} title={t('d.br.sec.tip')} onClick={() => toggleSec('std')}>
            <Chev open={secOpen('std')} />
            <span class="ell" style={{ 'text-transform': 'uppercase' }}>{t('d.br.stdlib')}</span>
            <Show when={lib.files[STD]}>{f => <span class="hmeta">{narrowed() ? `${matchCount(STD)} / ${f().length}` : f().length}</span>}</Show>
          </div>
          <Show when={secOpen('std')}>
            <div class="flist"><FileList k={STD} /></div>
          </Show>
        </Show>
        {/* installed kits sit in the list like the library's own groups: no section header */}
        <For each={mine()}>{kitRow}</For>
        <Show when={!narrowed() || folders().length}>
          <div class="bhead top tog" role="button" aria-expanded={secOpen('folders') ? 'true' : 'false'} title={t('d.br.sec.tip')} onClick={() => toggleSec('folders')}>
            <Chev open={secOpen('folders')} />
            <span class="ell">{t('d.br.folders')}</span>
            <button class="linkbtn add" onClick={e => { e.stopPropagation(); void addFolder(); }} title={t('d.br.addfolder.tip')}>{t('d.br.add')}</button>
          </div>
          <Show when={secOpen('folders')}>
          <For each={folders()} fallback={<div class="bnote">{t('d.br.addown')}</div>}>
            {f => (
              <>
                <div class="folder" role="button" aria-expanded={isOpen('f:' + f) ? 'true' : 'false'} onClick={() => !narrowed() && toggleOpen('f:' + f)} title={f}>
                  <Chev open={isOpen('f:' + f)} />
                  <span class="ell" style={{ flex: 1 }}>{baseName(f) || f}</span>
                  <button class="xbtn" title={t('d.br.rmfolder')} onClick={e => { e.stopPropagation(); void removeFolder(f); }}>×</button>
                </div>
                <Show when={isOpen('f:' + f)}><div class="flist"><FileList k={'f:' + f} /></div></Show>
              </>
            )}
          </For>
          </Show>
        </Show>
        <div class="bnote">{t('d.br.libnote')}</div>
        {/* kits not downloaded yet: used once in a while, so they wait behind one row at the end of the list */}
        <Show when={!narrowed() && avail().length}>
          <button class="bmore" aria-expanded={moreOpen() ? 'true' : 'false'} aria-label={t('d.br.more')} title={t('d.br.more')} onClick={() => setMoreOpen(v => !v)}>
            <span class={['plus', { open: moreOpen() }]}>+</span>
          </button>
          <Show when={moreOpen()}><For each={avail()}>{kitRow}</For></Show>
        </Show>
        </div>
      </div>
    </>
  );
}

const BROWSER_TABS = ['patterns', 'audio', 'library'] as const;
/** A tab as a failure names it: "Browser (Library)" (the tab's label is in capitals). */
const tabName = (k: typeof BROWSER_TABS[number]) => { const l = t(`d.br.tab.${k}`); return t('d.ui.pn.browserTab', { tab: l[0] + l.slice(1).toLowerCase() }); };

export function Browser() {
  const split = (e: PointerEvent) => {
    if (e.button !== 0) return; e.preventDefault(); e.stopPropagation();
    const sx = e.clientX, w0 = U.pickW;
    track(ev => setU('pickW', clamp(w0 + ev.clientX - sx, 160, 460)), null, 'col-resize');
  };
  return (
    <>
      <div class="browser" style={{ width: U.pickW + 'px' }}>
        <div class="btabs">
          <For each={BROWSER_TABS}>{k => <button class={{ on: U.browserTab === k }} onClick={() => setU('browserTab', k)}>{t(`d.br.tab.${k}`)}</button>}</For>
        </div>
        {/* each tab behind its own error boundary: a failed tab leaves the tabs and the splitter working */}
        <Switch fallback={<PanelBoundary name={tabName('library')}><LibraryTab /></PanelBoundary>}>
          <Match when={U.browserTab === 'patterns'}><PanelBoundary name={tabName('patterns')}><PatternsTab /></PanelBoundary></Match>
          <Match when={U.browserTab === 'audio'}><PanelBoundary name={tabName('audio')}><AudioTab /></PanelBoundary></Match>
        </Switch>
      </div>
      <div class="vsplit" onPointerDown={split} onDblClick={() => setU('pickOpen', false)} title={t('d.br.resize')} />
    </>
  );
}

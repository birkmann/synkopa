// TypeScript mirror of crates/engine/src/model.rs, ops.rs, catalog.rs and the DTOs in docs/architecture.md.
// JSON is camelCase; enum tags are lowercase.

export type Id = number;

/** Fader position that gives unity gain (gain = 2·t³). */
export const VOL_UNITY = 0.7937;
/** Beats shown on the playlist; the arrangement may not go past this. */
export const TOTAL_BEATS = 2048; // engine `model::TOTAL_BEATS`: 512 bars

export interface LoopRange { a: number; b: number }

export interface Track {
  id: Id; name: string; color: string;
  muted: boolean; solo: boolean; arm: boolean;
  vol: number; h: number; insert: Id;
  /** Instrument icon id (ui/instIcons INST_ICONS), absent = none. */
  icon?: string | null;
}

/** `plugin`: a hosted VST3 or LV2 effect (`Fx.plugin.format`); projects from before LV2 said `vst3`, which the engine reads as `plugin`. */
export type FxKind = 'eq' | 'comp' | 'sat' | 'delay' | 'reverb' | 'limit' | 'fet' | 'deess' | 'tune' | 'denoise' | 'voice' | 'rider' | 'half' | 'warp' | 'chorus' | 'phaser' | 'gate' | 'filter' | 'stereo' | 'multiband' | 'patina' | 'bloom' | 'master' | 'analyzer' | 'plugin';
/** Built-in kinds the effect picker lists (the views keep a label and blurb per kind). */
export type BuiltinKind = Exclude<FxKind, 'plugin'>;
/** Every built-in kind, including ones the picker does not list yet ('rider': added by "Auto wokal"). */
export type AnyBuiltinKind = Exclude<FxKind, 'plugin'>;
export type BandType = 'lowcut' | 'lowshelf' | 'peak' | 'highshelf' | 'highcut' | 'notch' | 'bandpass' | 'tilt';
/** Which part of the stereo image a band works on. */
export type Placement = 'stereo' | 'left' | 'right' | 'mid' | 'side';
/** Dynamic EQ: the band's gain moves by up to `range` dB as its level goes over `thr` dBFS: its own
 *  level in the band, or with a sidechain (`Fx.key`) the key's level in the band. */
export interface DynBand { range: number; thr: number }

/** Up to 24 bands (MAX_BANDS). `slope` (cuts only): 12/24/36/48 dB/oct. Missing fields take the engine defaults. */
export interface EqBand {
  on: boolean; type: BandType; f: number; g: number; q: number;
  slope?: number; place?: Placement; dynamic?: DynBand | null;
}
export const MAX_BANDS = 24;

/** Hosted plugin formats: VST3 everywhere, LV2 on Linux. */
export type PluginFormat = 'vst3' | 'lv2';
export const PLUGIN_FORMAT_LABEL: Record<PluginFormat, string> = { vst3: 'VST3', lv2: 'LV2' };
/** What a project stores about a hosted plugin. `cid`: VST3 class id, LV2 plugin URI. */
export interface PluginRef {
  format: PluginFormat; path: string; cid: string; name: string; vendor: string; state?: string;
}

export interface Fx {
  id: Id; type: FxKind; bypass: boolean;
  /** Dry/wet 0..1 (1 = fully processed; missing = 1). */
  mix?: number;
  preset?: number | null;
  params: Record<string, number>;
  bands?: EqBand[];
  plugin?: PluginRef;
  /** Warp only: its time and volume map slots. */
  maps?: WarpMaps;
  /** Compressor, Gate, Filter, EQ (its dynamic bands): the insert whose sound drives the detector (sidechain); absent = its own input. */
  key?: Id;
  /** Master only: what its last whole-song listen measured and decided (`master_listen`). */
  listen?: MasterListen;
}

/** A Master's whole-song listen (crates/engine/src/model.rs `MasterListen`). */
export interface MasterListen {
  /** Seconds of audio heard. */
  seconds: number;
  /** Target index (`MASTER_TARGETS`) the settings were made for. */
  target: number;
  inLufs: number; inTp: number; inLra: number;
  outLufs: number; outTp: number; outLra: number;
  /** Input minus the reference balance per third octave (`THIRDS`), dB; `balanceOut` after the master. */
  balance: number[];
  balanceOut: number[];
  /** The target was out of the limiter's reach. */
  short?: boolean;
  /** How far the peaks would have to come down for the target, dB. */
  peakCut?: number;
  /** The target needed more than `MAX_CLEAN_CUT_DB` of peak cut: the listen aimed at `aim` instead. */
  guarded?: boolean;
  /** The loudness the settings were made for (the target, or the loudest clean level). */
  aim?: number;
}

/** The reply of `master_listen`. */
export interface MasterListenResult { revision: number; fxId: Id; fx: Fx | null; listen: MasterListen }

/** A Warp map over one bar: `t` 0..4 beats, `v` 0..1 (time: 1 = now, 0 = 8 beats back; volume: gain). */
export interface WarpSlot { name: string; points: AutoPoint[] }
export interface WarpMaps { time: WarpSlot[]; vol: WarpSlot[] }
export interface WarpLibraryMap { cat: string; name: string; points: AutoPoint[] }

export interface Insert {
  id: Id; name: string; color: string;
  vol: number; pan: number;
  /** Stereo width (M/S side gain): 0 mono, 1 unchanged (default when absent), 2 extra wide. */
  width?: number;
  muted: boolean; solo: boolean;
  fx: Fx[];
  /** Post-fader sends to other inserts (FL's mixer routing; absent = none). See lib/routing.ts. */
  sends?: InsertSend[];
  /** The output also goes to the master (absent = true). False: only where it sends. */
  master?: boolean;
}
/** One send of an insert: the insert it feeds, and the level (linear 0..2). */
export interface InsertSend { to: Id; gain: number }

/** MIDI key at which a sampler plays its sample unpitched (C5 in FL Studio's naming, C4 here). */
export const SAMPLE_ROOT = 60;
/**
 * A synth channel's sound: parameter values by id (`Catalog.synth`; a missing id plays its default,
 * the engine rejects unknown ids). `preset`: the factory preset the values came from, for display
 * (null once a knob was changed, or for a blank patch). Parameter edits are `putChannel` with the
 * new `synth`; they take the engine's fast path (no timeline rebuild) and glide on held notes.
 */
export interface SynthState { preset: string | null; params: Record<string, number> }
/**
 * A Hybrid channel's sound: the Synkopa Instruments instrument whose recordings are its sample
 * layer (`KeysInstrument.id`) and the synth patch they play through. The parameters are the
 * synth's plus the layer's (`Catalog.hybrid.layer`); a missing id plays `Catalog.hybrid.base`'s
 * value, else the synth's default.
 */
export interface HybridState extends SynthState { instrument: string }
/**
 * Synkopa Instruments (sampled instruments, crates/engine/src/keys.rs): `instrument` = a catalog id
 * (`KeysInstrument.id`; absent in old projects = the grand piano); `release` = how long a note
 * rings after its key is let go, in ms — absent = each region's own time, as the instrument was
 * mapped; `dynamics` 0..100 % = how much the velocity changes the level (the timbre always
 * follows the velocity); `articulation` = the keyswitch key of one of the instrument's
 * articulations (absent = its default).
 */
export interface KeysState {
  instrument?: string; release?: number; dynamics: number; articulation?: number;
  /** ms of fade-in added to every note (0 = as recorded) — `KEYS_ATTACK`. Absent in older projects = the default. */
  attack?: number;
  /** −100 dark .. +100 bright: a shelf over the highs — `KEYS_TONE`. */
  tone?: number;
  /** Stereo width of the recordings, % — `KEYS_WIDTH` (a mono instrument has none to change). */
  width?: number;
  /** Fine tune, cents — `KEYS_TUNE`. */
  tune?: number;
  /** Level of the key-release noises, % — `KEYS_NOISE`. */
  noise?: number;
}
/** `def`: where the knob sits when the instrument's own release applies (and automation's neutral value). */
export const KEYS_RELEASE = { min: 40, max: 3000, def: 350 } as const;
export const KEYS_DYNAMICS = { min: 0, max: 100, def: 100 } as const;
export const KEYS_ATTACK = { min: 0, max: 2000, def: 0 } as const;
export const KEYS_TONE = { min: -100, max: 100, def: 0 } as const;
export const KEYS_WIDTH = { min: 0, max: 150, def: 100 } as const;
export const KEYS_TUNE = { min: -100, max: 100, def: 0 } as const;
export const KEYS_NOISE = { min: 0, max: 100, def: 100 } as const;
/** A Keys channel's automatable knobs. */
export type KeysParam = 'release' | 'dynamics' | 'attack' | 'tone' | 'width' | 'tune' | 'noise';
export const KEYS_DEFAULT_INSTRUMENT = 'grand-piano';
export type KeysCategory = 'piano' | 'electric' | 'strings' | 'guitar' | 'winds' | 'mallets';
export type KeysPhase = 'idle' | 'missing' | 'loading' | 'ready' | 'error';
/**
 * One instrument of the Keys catalog and where it stands: `installed` = its recordings are on
 * this computer (bundled, or library kit `kit` downloaded, `bytes` to download); `state` = the
 * loader (`idle` = no channel plays it now, `missing` = a channel plays it but it is not here).
 * `range` = playable MIDI keys; `articulations` = keyswitch key and name (empty for most).
 */
export interface KeysInstrument {
  id: string; name: string; category: KeysCategory; description: string; kit: string; bundled: boolean;
  credit: string; license: string; range: [number, number]; articulations: { key: number; name: string }[];
  /** Without a chosen articulation: notes shorter than `seconds` play `short`, longer ones `long` (strings). */
  auto: { short: number; long: number; seconds: number } | null;
  /** Stereo recordings (Width changes their image); `releaseNoise`: it plays key-release noises (the Noise knob). */
  stereo: boolean; releaseNoise: boolean;
  bytes: number; installed: boolean; state: KeysPhase; error: string | null;
}
export interface KeysStatus { instruments: KeysInstrument[] }
/**
 * Music Box (the modeled tine instrument): `ring` 25..250 % of the natural decay of the note's
 * fundamental, `brightness` 0..100 % = how hard the pluck excites the overtone stack, `body`
 * 0..100 % = the wooden resonance of the box under the tines, `mechanical` 0..100 % = the tick of
 * the pin at the start of every note, `spread` 0..100 % = the width of the comb across the stereo
 * image, `release` ms = how long a note rings after its key is let go. Mirrors
 * crates/engine/src/musicbox.rs.
 */
export interface MusicBoxState { ring: number; brightness: number; body: number; mechanical: number; spread: number; release: number }
export const MB_RING = { min: 25, max: 250, def: 100 } as const;
export const MB_BRIGHTNESS = { min: 0, max: 100, def: 45 } as const;
export const MB_BODY = { min: 0, max: 100, def: 30 } as const;
export const MB_MECHANICAL = { min: 0, max: 100, def: 25 } as const;
export const MB_SPREAD = { min: 0, max: 100, def: 35 } as const;
export const MB_RELEASE = { min: 40, max: 3000, def: 400 } as const;
/**
 * How a sampler channel plays its sample (crates/engine/src/model.rs `SamplerState`).
 * `start`/`end`: the part of the file that plays, fractions 0..1. `semi` (−24..24) and `fine`
 * (cents) transpose on top of the note. For keys, auditions and legacy notes, `gate` switches
 * between one-shot and fading over `release` ms after note-off. Explicit Piano Roll notes always
 * stop at their set length. `attack`/`decay`
 * in ms, `sustain` 0..1 (0 = the decay is the whole sound). `cut` 0 = none, 1..8 = a cut group:
 * a new note silences every sounding note of the group's channels.
 */
export interface SamplerState {
  start: number; end: number; reverse: boolean; norm: boolean; semi: number; fine: number;
  /**
   * The volume envelope (FL Studio's Channel settings ▸ Volume): `env` switches it on. Off, the sample plays as
   * recorded. On, notes are shaped by delay → attack → hold → decay to `sustain` (0..1) and fade over `release`
   * from their note-off; times in ms, tensions −1..1 bend the attack, decay and release (0 = straight).
   */
  env: boolean; delay: number; attack: number; hold: number; decay: number; sustain: number; release: number;
  attackTension: number; decayTension: number; releaseTension: number;
  cut: number;
  fadeInMs?: number; fadeOutMs?: number;
}
export const SAMPLER = {
  semi: { min: -24, max: 24 }, fine: { min: -100, max: 100 },
  delay: { min: 0, max: 5000 }, attack: { min: 0, max: 2000 }, hold: { min: 0, max: 5000 }, decay: { min: 0, max: 5000 },
  release: { min: 1, max: 5000, def: 20 },
  fadeMaxMs: 5000, cutGroups: 8, minSpan: 0.001,
} as const;
export const samplerDefault = (): SamplerState => ({
  start: 0, end: 1, reverse: false, norm: false, semi: 0, fine: 0,
  env: false, delay: 0, attack: 0, hold: 0, decay: 0, sustain: 1, release: SAMPLER.release.def,
  attackTension: 0, decayTension: 0, releaseTension: 0, cut: 0, fadeInMs: 0, fadeOutMs: 0,
});
/**
 * What a channel plays: a sample of a project source (the sampler), the built-in synth, Synkopa Instruments, or a hosted
 * VST3 instrument (`plugin`; its sound, parameters and editor are the plugin's, `state` is saved with the project).
 */
export type ChannelSrc =
  /** `slices`: slice mode, where each slice starts (increasing fractions of the file); absent = off. */
  | { kind: 'sample'; source: Id; sampler: SamplerState; slices?: number[] }
  | { kind: 'synth'; synth: SynthState }
  | { kind: 'hybrid'; hybrid: HybridState }
  | { kind: 'keys'; keys: KeysState }
  | { kind: 'musicbox'; musicBox: MusicBoxState }
  | { kind: 'plugin'; plugin: PluginRef };
/**
 * A Channel Rack row, global to the project (every pattern can have notes for it).
 * `vol` fader position (0.7937 = 0 dB), `pan` −1..1, `insert` null = the clip's track insert,
 * `root` = the key a step plays (and the sampler's original pitch).
 */
export type Channel = {
  id: Id; name: string; color: string;
  vol: number; pan: number; mute: boolean; solo: boolean; insert: Id | null; root: number;
  /** The Channel Rack filter group (FL's filter groups); absent = unsorted. */
  group?: string;
} & ChannelSrc;
/**
 * A pattern note: channel `ch`, `step`/`len` in 16ths, `p` MIDI key (absent = the channel's root),
 * `v` velocity 0..1 (absent = 1).
 */
/** `trig` is true for a step trigger, false for a held note, absent on legacy notes. */
/** `pan`: the note's own pan, -1..1, added to its channel's (absent = 0). Sampler and Synkopa Instruments channels play it. */
/** `slide`: an FL slide note. It starts no sound; the channel's sounding notes glide by the distance
 * from the highest of them to its key, over its length (sampler, Keys and Synth channels; plugins ignore it). */
export interface Note { ch: Id; step: number; len: number; p?: number; v?: number; pan?: number; trig?: boolean; slide?: boolean; /** Muted (FL's Mute tool, Alt+M): kept and drawn dimmed, never played; absent = sounding. */ muted?: boolean }
/** `len` in beats; `swing` 0..1 (absent = 0). Notes at or past `len` are kept but hidden and silent. */
/**
 * `len` (beats) is derived by the engine: the end of the last note rounded up to a bar, at least
 * `minLen` (whole bars the user keeps on purpose, ≥ 1 bar). A `len` sent in `putPattern` is ignored.
 * `channelLoops` maps a channel id to a loop length in whole steps (the engine's `channel_loops`):
 * the channel's steps 0..n repeat to fill the pattern, phase-anchored to the start; notes of that
 * channel from step n on are not played.
 */
/** A tempo point on the song's timeline (engine `model::TempoPoint`): from this beat, the
 * tempo is `bpm` — or, when `ramp`, it glides linearly in beats to the next point's BPM.
 * Before the first point the tempo is the project's `bpm`. */
/** Mirrors the engine's tempo-point bounds (model.rs). */
export const MIN_TEMPO_BPM = 20;
export const MAX_TEMPO_BPM = 300;
export const MAX_TEMPO_POINTS = 4096;

export interface TempoPoint { beat: number; bpm: number; ramp?: boolean }

/** A time-signature change on the song's timeline (engine `model::SigPoint`): from this
 * beat, a bar counts `num` units of `1/den` — `4·num/den` beats (7/8 is 3.5). Before the
 * first point a bar is 4/4's four beats. */
/** Mirrors the engine's signature-point bounds (model.rs). */
export const MAX_SIG_NUM = 32;
export const MAX_SIG_POINTS = 1024;
export const SIG_DENS = [1, 2, 4, 8, 16];

export interface SigPoint { beat: number; num: number; den: number }

export interface Pattern { id: Id; name: string; color: string; len: number; minLen?: number; notes: Note[]; swing?: number; channelLoops?: Record<string, number>
  /** The pattern's own bar length in beats: the signature where it was created (4/4 default). Kept stable afterwards (engine `Pattern::bar`). */
  bar?: number }

export interface Source {
  id: Id; name: string; color: string; path: string;
  dur: number; sr: number; ch: number; peakDb: number;
}

/** `comp`: plays a take group's comp (`ref` = comp id, `offset` in comp beats). */
export type ClipKind = 'pat' | 'audio' | 'auto' | 'comp';

/** One recorded pass. `start`/`len` in comp beats, `offset` beats into the source. Takes are never cut. */
export interface Take { id: Id; name: string; ref: Id; start: number; len: number; offset: number; color?: string | null }
/** `take` plays over [from, to) (comp beats). `xfade`: crossfade at `from`, seconds (comp default when absent). */
export interface CompRegion { take: Id; from: number; to: number; xfade?: number | null }
/**
 * A take group and its comp. Comp beat = clip.offset + (timeline beat − clip.start).
 * `regions` sorted, non-overlapping, gaps silent. `xfade`: default boundary crossfade, seconds.
 */
export interface Comp { id: Id; name: string; takes: Take[]; regions: CompRegion[]; xfade: number }
/** Default comp crossfade (s) and the choices offered on a boundary. */
export const DEFAULT_XFADE = 0.01;
export const MAX_XFADE = 0.5;
export interface Clip {
  id: Id; track: number; start: number; len: number; offset: number;
  kind: ClipKind; ref: Id; muted: boolean; gain: number;
  fadeIn: number; fadeOut: number; pan: number; norm: boolean; rev: boolean;
  /** Note-level pitch edits (the pitch editor); rendered offline by the engine. */
  tune?: ClipTune | null;
  /** Audio clips: how many times longer the clip plays its audio (2 = half speed; absent = 1).
   *  `offset` and `len` are beats of the stretched audio. */
  stretch?: number;
  /** Stretch by changing speed and pitch together instead of keeping the pitch. */
  resample?: boolean;
  /** Keep this audio region and its beat length when constant project BPM changes. */
  followTempo?: boolean;
  /** Audio clips: transposition in semitones (cents as the fraction), ±`CLIP_PITCH`; the length stays.
   *  Rendered offline with the stretch, in the background (absent = 0). */
  pitch?: number;
  /** Audio clips: the mixer insert this clip plays into, past its track (the editor sets it for every
   *  clip of the sample, like FL's audio clip channel). Absent/null = the track's insert. */
  insert?: Id | null;
  /** Audio clips: the MIDI key at which the sample sounds at its own pitch (FL's root note; shared by every clip of
   *  the sample). The sample editor's keyboard plays it transposed from here; absent = `SAMPLE_ROOT` (C5). */
  root?: number;
  /** Audio clips: warp markers pinning source moments to stretched-audio positions, sorted by `at`
   *  (see `WarpPoint`). Absent = the plain `stretch` mapping. */
  warp?: WarpPoint[];
}
/** One warp marker: the audio at `at` seconds of the clip's source plays at `to` seconds of the
 *  stretched clip audio. Between two markers the material stretches by their slope, so a marker
 *  pins a moment and dragging it re-times the material around it; before the first and after the
 *  last it stretches to reach them. Markers need the keep-pitch stretch (resampling maps
 *  linearly and cannot honor them). */
export interface WarpPoint { at: number; to: number }
/** Range of `Clip.stretch`. */
export const STRETCH_MIN = 0.25;
export const STRETCH_MAX = 4;
/** Farthest `Clip.pitch`, semitones either way. */
export const CLIP_PITCH = 12;
/** Most `Clip.warp` markers a clip may hold, and how close two may sit (seconds). */
export const WARP_MAX = 1024;
export const WARP_SPACING = 0.005;

/** Times in seconds of the source; `shift`/`formant` in cents, `drift` 0..1, `gain` dB.
 *  `speed`: retune speed in ms — how long the pitch takes to reach its correction (95 %); 0 = instant
 *  (hard tune); absent = the reference's speed, else immediate. */
export interface NoteEdit { start: number; end: number; shift: number; drift: number; formant: number; gain: number; speed?: number | null }
/** `pencil`: hand-drawn `[seconds, midi]` points, sorted; gaps > 30 ms end a run.
 *  `reference`: Tune to Reference — the base pitch comes from another performance; notes and pencil apply on top. */
export interface ClipTune { notes: NoteEdit[]; pencil?: [number, number][]; reference?: RefTune | null }
/** `editTune`: note-level pitch edits (crates/engine/src/tune_edit.rs). Indices name the notes as they were before
 *  the op (`init` when the clip has none yet); parts apply as clear, reset, notes, split, merge, erasePencil, pencil.
 *  `base` = segmentation fingerprint the indices were read from (refused when it changed). */
export interface TuneEdit {
  base?: string; init?: [number, number][]; clear?: boolean; reset?: number[];
  notes?: { i: number; shift?: number; shiftBy?: number; drift?: number; formant?: number; gain?: number; speed?: number | null }[];
  split?: { i: number; at: number }[]; merge?: number[]; erasePencil?: [number, number][]; pencil?: [number, number][];
}
/** Tune to Reference: `source` = the reference audio; correction/vibrato/influence 0..1;
 *  `octave` in semitones (multiple of 12), null = automatic; key 0..11 and scale 0..4 for the non-reference share. */
export interface RefTune {
  source: Id; correction: number; vibrato: number; influence: number; octave?: number | null; key?: number; scale?: number;
  /** Retune speed (ms) for notes without their own; absent = immediate. */
  speed?: number | null;
  /** The reference is a melody from the project (then `source` is 0 and `influence` 1). */
  melody?: Melody | null;
}
/** A melody reference: a copy of a channel's piano roll notes where the playlist plays them over the clip, in
 *  seconds of the take's source. `span` = only notes within it (a piano roll selection). */
export interface Melody { channel: Id; span?: [number, number] | null; notes: MelodyNote[] }
export interface MelodyNote { start: number; end: number; key: number }
/** `melody_channels`: a channel playing notes over the clip; `fit` 0..1 = share of the singing it matches. */
export interface MelodyChannel { channel: Id; name: string; notes: number; fit: number }

/** `pitch_analyze`: pitch every 1/rate s (null = unvoiced), levels 0..1, segmented notes (seconds of the source).
 *  `confidence` 0..1 per frame; `backend` = the detector ("rmvpe" or "yin"). */
export interface NoteBlob { start: number; end: number; pitch: number; level: number }
/** `backend`: the pitch detector ("rmvpe" | "yin"); `noteBackend`: what found the notes ("game" = the GAME note model, "tracker" = built-in). */
export interface PitchAnalysis { rate: number; curve: (number | null)[]; levels: number[]; notes: NoteBlob[]; confidence?: number[]; backend?: string; noteBackend?: string }

/** `pitch_target`: per analysis frame from `start` (null = unvoiced/none). `targetF0` is the base pitch the
 *  engine renders; where `alignmentConfidence` is ~0 it equals the take's own pitch. `notes` are the
 *  reference's notes on the take's time axis. `reason` is set when the reference was rejected. */
export interface PitchTarget {
  rate: number; start: number;
  sourceF0: (number | null)[]; referenceF0: (number | null)[]; targetF0: (number | null)[];
  alignmentConfidence: number[]; refTime: (number | null)[];
  octave: number; notes: NoteBlob[]; score: number; reason: string | null;
}
/** An optional analysis model: RMVPE pitch (`f0_model_status`) or the GAME note model (`note_model_status`;
 *  `backend` is then "game" or "tracker"). */
export interface F0ModelStatus {
  id: string; name: string; bytes: number; installed: boolean; backend: string;
  licenseNote: string; licenseUrl: string; path: string; error: string | null;
}
/** An update found on GitHub Releases (`update_check`). `notes`: the release notes (Markdown), `date`: `YYYY-MM-DD`. */
export interface UpdateInfo { version: string; notes: string | null; date: string | null }
/** `app_info`: the running version, the version whose notes were last shown (null on a fresh install), the auto-check switch. */
/** `pluginEditors`: plugins can open their own windows in this session (Windows; Linux with an X11 display or XWayland);
 *  `pluginEditorsWhy`: why not, when they cannot. */
export interface AppInfo { version: string; seenVersion: string | null; autoUpdate: boolean; pluginEditors: boolean; pluginEditorsWhy?: string }
export interface UpdateProgress { done: number; total: number }
export interface ModelProgress { id: string; done: number; total: number; error?: string }

/** The stems HTDemucs separates, in its order. */
export type StemId = 'drums' | 'bass' | 'other' | 'vocals';
/** `stems_model_status`: the stem separation model (downloaded on first use). */
export interface StemModelStatus {
  id: string; name: string; bytes: number; installed: boolean;
  licenseNote: string; licenseUrl: string; path: string; stems: StemId[];
}
/** `stems-progress` while `extractStems` runs: `prepare` (copying/resampling the region), `load` (the model),
 *  `separate` (`frac` 0..1, once per 5.85 s of audio), `place` (the stems go into the playlist). */
export interface StemsProgress { clipId: Id; stage: 'prepare' | 'load' | 'separate' | 'place'; frac: number }
/** What `extractStems` made: one source, track and clip per stem in the model's order; `track` = the first new track. */
export interface ExtractStemsResult { sourceIds: Id[]; clipIds: Id[]; track: number; mutedClip: Id; revision: number }
export interface TempoCandidate { bpm: number; score: number }
export interface TempoEstimate { bpm: number; confidence: number; candidates: TempoCandidate[]; firstBeat: number }
export interface KeyCandidate { root: number; minor: boolean; score: number }
export interface KeyEstimate {
  root: number; minor: boolean; confidence: number;
  candidates: KeyCandidate[]; chroma: number[]; tuningCents: number;
}
/** A previewed file or source (engine `PreviewWave`): its length and its waveform as [min,max] pairs
 *  spread over that length (at most 1024 pairs). */
export interface PreviewWave { secs: number; peaks: number[] }
export interface MusicAnalysis { tempo: TempoEstimate | null; key: KeyEstimate | null }

/** `chords_*` (crates/engine/src/chords.rs): the qualities the chord model names. */
export type ChordQuality = 'maj' | 'min' | '7' | 'maj7' | 'm7' | 'sus2' | 'sus4' | 'dim';
/** `full`: every quality; `simple`: major and minor triads only. */
export type ChordDetail = 'full' | 'simple';
/** One detected chord: project beats `start..end` (changes on beats), `root` 0 = C, `name` like "Bbmaj7". */
export interface ChordSegment { start: number; end: number; root: number; quality: ChordQuality; name: string; confidence: number }
/** `chords_analyze`: the chords of an audio clip (`start..end` = the clip, project beats), transposed by the
 *  clip's own pitch shift (`transpose`), spelled with flats when the clip is in a flat key. */
export interface ChordAnalysis {
  clipId: Id; start: number; end: number; detail: ChordDetail; transpose: number; flats: boolean;
  segments: ChordSegment[]; model: string;
}
/** `chords_model`: the chord recognition model (downloaded on first use). */
export interface ChordModelStatus { id: string; name: string; bytes: number; installed: boolean; licenseNote: string; licenseUrl: string; path: string }
/** `audio_to_midi` (Convert to MIDI, melody): `shortest` seconds, `quantize` steps (0 = as sung), `velocity` 0..1
 *  (null = follow the singing), `low`/`high` MIDI keys (null = no limit), `channel` (null = a new piano),
 *  `preview` = answer the notes without changing the project. */
export interface AudioToMidiArgs {
  clipId: Id; shortest?: number; quantize?: number; velocity?: number | null; low?: number | null; high?: number | null;
  channel?: Id | null; preview?: boolean;
}
/** What `audio_to_midi` found (and, without `preview`, wrote): `notes` in steps from the bar at song beat `start`;
 *  `takeRange` = the keys the take holds (5th–95th percentile); `noteBackend` = what found the notes. */
export interface AudioToMidiResult {
  clipId: Id; count: number; notes: { step: number; len: number; p: number; v: number }[]; start: number;
  takeRange: [number, number] | null; low: number | null; high: number | null; backend: string; noteBackend: string; edited: boolean;
  /** After a convert: the new pattern, its channel (new or the one picked), its Playlist clip. */
  patternId?: Id; channelId?: Id; newChannel?: boolean; patternClipId?: Id | null; track?: number; revision?: number;
}
/** `chords_to_pattern`: the new pattern (and channel, when `newChannel`) and its Playlist clip. */
export interface ChordsToPatternResult {
  patternId: Id; channelId: Id; newChannel: boolean; clipId: Id | null; track: number; start: number; chords: number; revision: number;
}

/** `auto_vocal_plan` (crates/engine/src/autovocal.rs): `natural` = sung, gentle tune; `hard` = rap windows, fast retune. */
export type AutoVocalStyle = 'natural' | 'hard';
/** One insert effect of the planned chain, in chain order. Apply as `PutFx` with these params and `mix`. */
export interface PlannedFx {
  type: AnyBuiltinKind;
  /** Full parameter set (catalog ids). */
  params: Record<string, number>;
  /** Effect dry/wet (`Fx.mix`, 0..1). */
  mix: number;
  /** false: proposed but should be added bypassed (e.g. tune without a detected key). */
  enabled: boolean;
  /** One line on why (tooltip). */
  note: string;
}
export interface AutoVocalAnalysis {
  durationS: number; sampleRate: number; peakDbfs: number; truePeakDbtp: number; lufs: number;
  /** Typical sung word level (K-weighted, 200 ms) = the rider's target. */
  wordLevelDb: number; noiseFloorDb: number;
  /** Share of the take that is confident vocal, 0..1. */
  sungShare: number;
  /** p95 high/low band ratio (≥ 5 kHz vs below), dB. */
  sibilanceDb: number;
  key: { root: number; minor: boolean; name: string; confidence: number } | null;
  /** Share of voiced pitch on the beat's scale (< 0.75 → tune snaps chromatically). */
  scaleShare: number | null;
  pitchOffCents: number | null;
  beatLufs: number | null;
}
export interface AutoVocalStages {
  /** Rider gain on confident frames, p5 / p50 / p95 dB. */
  riderGainDb: [number, number, number];
  /** [research target, engine] pairs. */
  fetP99GrDb: [number, number]; compMeanGrDb: [number, number]; sibilanceAfterDb: [number, number];
  /** 400 ms loudness IQR before → after the dynamics, dB. */
  iqr400Db: [number, number];
  lufsAfter: number; truePeakAfterDbtp: number;
}
export interface AutoVocalPlan {
  version: number;
  style: AutoVocalStyle;
  analysis: AutoVocalAnalysis;
  /** Insert chain, first = first in the chain: tune, rider, fet, comp, deess, reverb, limit (no rider when baked). */
  chain: PlannedFx[];
  /** Suggested vocal level change (dB) to sit 1.2 LU under the beat; null without a beat clip. */
  trackGainDb: number | null;
  stages: AutoVocalStages;
  warnings: string[];
  /** With `autoVocalPlan({ bakeRider: true })`: the rider stage, taken out of `chain`, to render into the clip
   *  with `bakeRider({ clipId, params: riderBake.params })` before the chain goes on the insert. Else null. */
  riderBake: PlannedFx | null;
}
/** The reply of the whole Auto Vocal journey (`backend.autoVocal`): the plan applied — the rider baked into
 *  the audio when it was not already there — and the calibrated chain on the clip's insert. */
export interface AutoVocalResult {
  revision: number;
  clipId: Id;
  insertId: Id;
  style: AutoVocalStyle;
  /** Set when this run baked the rider: the new source and the clip (same id) now playing it. */
  riderBaked: { sourceId: Id; clipId: Id } | null;
  /** The chain stage ids, in chain order. */
  fxIds: Id[];
  /** How many chain stages are active (the Tune stage is bypassed when no key was detected). */
  fxCount: number;
  trackGainDb: number | null;
  warnings: string[];
  /** Musical key of the vocal (the beat clip joins the analysis), for the done toast. */
  key: string | null;
  /** 400 ms loudness IQR before → after the dynamics, dB. */
  spread: [number, number];
}

/** What an automation moves. `param`: catalog param id, or `band:<i>:f|g|q` of an EQ. */
export type AutoTarget =
  | { kind: 'fx'; fxId: Id; param: string }
  | { kind: 'mix'; fxId: Id }
  | { kind: 'insertVol'; id: Id }
  | { kind: 'insertPan'; id: Id }
  | { kind: 'trackVol'; id: Id }
  /** A Channel Rack channel's fader position and pan. */
  | { kind: 'chanVol'; id: Id }
  | { kind: 'chanPan'; id: Id }
  /** A synth or Hybrid channel's parameter (`Catalog.synth` id; a Hybrid's also `Catalog.hybrid.layer`'s). */
  | { kind: 'synth'; chanId: Id; param: string }
  /** A Synkopa Instruments channel's release (ms, log) or dynamics (%). */
  | { kind: 'keys'; chanId: Id; param: KeysParam }
  /** A Music Box channel's knob: ring/brightness/body/mechanical/spread (%) or release (ms, log). */
  | { kind: 'musicBox'; chanId: Id; param: 'ring' | 'brightness' | 'body' | 'mechanical' | 'spread' | 'release' }
  /** A hosted plugin parameter (`paramId` as `pluginParams` reports it: VST3 id, LV2 port index); values are normalized 0..1. */
  | { kind: 'plugin'; fxId: Id; paramId: number }
  /** An audio clip's own gain (−24..+12 dB, `CLIP_GAIN_DB`) and pan. */
  | { kind: 'clipGain'; id: Id }
  | { kind: 'clipPan'; id: Id };
/** The span of an audio clip's gain automation, dB (the sample editor's VOL knob; rt.rs `CLIP_GAIN_DB`). */
export const CLIP_GAIN_DB = { min: -24, max: 12 } as const;
/** `t` beats from the start of the automation, `v` normalised 0..1. */
/** How a segment travels from the previous point to this one (FL's curve types). */
export type CurveShape = 'curve' | 'double' | 'hold' | 'stairs' | 'pulse' | 'wave' | 'halfSine';
/** `tension` (−1..1, 0 = straight) and `shape` (default `curve`) shape the segment that ends here. */
export interface AutoPoint { t: number; v: number; tension?: number; shape?: CurveShape }
export interface Automation { id: Id; name: string; color: string; target: AutoTarget; points: AutoPoint[] }

/** Mirrors the engine's MIDI-learn bounds (model.rs). CC 1/64/120/123 keep their fixed
 * keyboard meanings and a binding may not take them. */
export const MAX_CC_MAPS = 128;
export const RESERVED_CCS = [1, 64, 120, 123];

/** One learned MIDI CC → parameter binding (engine `model::MidiMap`). `min`/`max` are the
 * fraction of the target's own range the CC sweep covers (0..1 = the full range; range
 * editing comes with the mappings manager). */
export interface MidiMap { id: Id; cc: number; target: AutoTarget; min: number; max: number; enabled: boolean }

export interface Project {
  version: number; bpm: number;
  /** Tempo points over the song (the tempo map). Empty = the constant `bpm` everywhere. */
  tempoPoints?: TempoPoint[]
  /** Signature points over the song (mid-song meter changes). Empty = 4/4 everywhere. */
  sigPoints?: SigPoint[]
  tracks: Track[]; inserts: Insert[]; patterns: Pattern[]; sources: Source[]; clips: Clip[];
  loop: LoopRange | null; nextId: Id;
  /** Automation envelopes; played by clips of kind `auto` (`ref` = automation id). */
  automations?: Automation[];
  /** Take groups with their comps; played by clips of kind `comp`. */
  comps?: Comp[];
  /** Channel Rack rows shared by every pattern. */
  channels?: Channel[];
  /** The lyrics notebook (absent in old projects = no pages). */
  notebook?: Notebook;
  /** Named Playlist time markers, sorted by `at` (absent = none: the engine omits an empty list). */
  markers?: Marker[];
  /** Musical key for the piano roll and scale-aware note tools (0 = C; null = none set). */
  key?: number | null;
  /** Which pitches are in: 0 chromatic, 1 major, 2 natural minor, 3/4 pentatonic (`pitch::scale_mask`). */
  scale?: number;
  /** Pairs of inserts the mix assistant does not report (either order; absent = none). */
  maskIgnore?: [Id, Id][];
  /** Learned MIDI CC → parameter bindings ("MIDI learn"); absent = none. */
  ccMaps?: MidiMap[];
}

/** A `transformNotes` verb: deterministic in `seed` and the pattern's notes. */
export type TransformVerb =
  | { kind: 'humanize'; timing?: number; velocity?: number }
  | { kind: 'quantize'; grid?: number; amount?: number; scaleAware?: boolean }
  | { kind: 'euclidFill'; ch: Id; k: number; n: number; rotate?: number; vel?: number }
  | { kind: 'strum'; width?: number; ramp?: number }
  | { kind: 'euclidDrums'; voices: { ch: Id; k: number; n: number; rotate?: number; vel?: number }[]; bars?: number }
  | { kind: 'melody'; ch: Id; bars?: number; density?: number; repeat?: number }
  | { kind: 'chord'; harmony?: string }
  | { kind: 'progression'; ch: Id; bars?: number; template?: string; voiceLead?: boolean; degrees?: number[] }
  /** FL's chop: held notes cut into pieces `len` steps long (≥ 0.25). */
  | { kind: 'chop'; len?: number }
  /** FL's glue: touching / overlapping held notes of one channel and key become one. */
  | { kind: 'glue' }
  /** FL's arpeggiator: each chord (notes starting together, per channel) becomes a run of its keys. */
  | { kind: 'arpeggiate'; mode?: 'up' | 'down' | 'upDown' | 'random'; rate?: number; gate?: number; octaves?: number };
/** Which notes a `transformNotes` verb touches. */
export type TransformSelect =
  | { kind: 'indices'; indices: number[] }
  | { kind: 'range'; from: number; to: number; ch?: Id };

/** One notebook page: each line of `text` is a bar counted from `startBar` (1-based); `[…]` lines are headers. */
export interface LyricPage { id: Id; name: string; startBar: number; text: string }
export interface Notebook { pages: LyricPage[] }
/** A named point on the song timeline ("Intro", "Hook"): `at` in beats like a clip's `start`. Only a label, never played. */
export interface Marker { id: Id; at: number; name: string }

export type Op =
  | { op: 'putClips'; clips: Clip[] }
  | { op: 'removeClips'; ids: Id[] }
  | { op: 'putTrack'; track: Track }
  | { op: 'putInsert'; insert: Insert }
  | { op: 'removeTrack'; id: Id }
  | { op: 'removeInsert'; id: Id }
  | { op: 'putFx'; insertId: Id; fx: Fx; index?: number }
  | { op: 'removeFx'; fxId: Id }
  | { op: 'moveFx'; fxId: Id; to: number }
  | { op: 'putPattern'; pattern: Pattern }
  | { op: 'putChannel'; channel: Channel; index?: number | null }
  | { op: 'removeChannel'; id: Id }
  | { op: 'removePattern'; id: Id }
  | { op: 'putSource'; source: Source }
  | { op: 'removeSource'; id: Id }
  | { op: 'setBpm'; bpm: number }
  | { op: 'setTempoPoints'; points: TempoPoint[] }
  | { op: 'setSigPoints'; points: SigPoint[] }
  | { op: 'setCcMaps'; maps: MidiMap[] }
  | { op: 'setLoop'; loop: LoopRange | null }
  | { op: 'setMaskIgnore'; pairs: [Id, Id][] }
  | { op: 'putAutomation'; automation: Automation }
  | { op: 'transformNotes'; pattern: Id; verb: TransformVerb; seed?: number; select?: TransformSelect }
  | { op: 'editTune'; clip: Id; edit: TuneEdit }
  | { op: 'setKey'; key: number | null; scale?: number }
  | { op: 'removeAutomation'; id: Id }
  | { op: 'putComp'; comp: Comp }
  | { op: 'removeComp'; id: Id }
  | { op: 'putNotebook'; notebook: Notebook }
  | { op: 'putMarker'; marker: Marker }
  | { op: 'removeMarker'; id: Id };

export interface TransportDto {
  playing: boolean; rec: boolean; monitor: boolean; metro: boolean; countIn: boolean; startBeat: number;
  /** The recording filter (right-click on Record): the input's audio becomes takes; keyboard notes a pattern. One of these two stays on. */
  recAudio: boolean; recNotes: boolean;
  /** Input quantize of recorded notes: starts snap to multiples of this many beats (0 = as played). */
  recQuantize: number;
  /** The recording filter: control tweaks during playback are captured into automation envelopes. */
  recAutomation: boolean;
  /** Automation capture keeps writing the held value after release, until the transport stops (else touch: stop at release). */
  recAutoLatch: boolean;
}

export interface StateDto {
  project: Project; revision: number; canUndo: boolean; canRedo: boolean;
  /** What the step Ctrl+Z would take back was called ("Move clips", a script's `--label`). */
  undoLabel?: string | null;
  /** Same for the step Ctrl+Shift+Z would redo. */
  redoLabel?: string | null;
  transport: TransportDto; path: string | null; dirty: boolean;
  /** The revision at which the current project replaced another one (new, open, recovery); it
   * moves only then. The UI arms every learned CC binding a state holds when it moves. */
  replacedAt?: number;
  /** Comp id (as a string key) → take played instead of the comp. Live only, not undone. */
  audition?: Record<string, Id>;
  /** Audio clips whose pitch-preserving stretch is being rendered (they play resampled meanwhile). */
  stretching?: Id[];
  /** Audio clips whose stretch failed (they play resampled): clip id → message. */
  stretchErrors?: Record<string, string>;
  /** Sources whose audio is not loaded (moved, deleted, unreadable; they play silence): source id → why. */
  missing?: Record<string, string>;
  /** Hosted plugins that did not load (not installed, refused; they pass audio through, their saved state is kept): fx id → why. */
  fxErrors?: Record<string, string>;
  /** Automations a manual tweak overrode while playing (they drive again on re-enable or stop). Live only, not undone. */
  overriddenAutos?: Id[];
}

/** `options`: a discrete choice (value = index), shown as buttons instead of a knob. */
export interface ParamDef { id: string; label: string; min: number; max: number; def: number; unit: string; log: boolean; options?: string[] }
export interface TypeDef { name: string; params: ParamDef[] }
export interface Preset { name: string; params: Record<string, number>; bands?: EqBand[] }
/** One panel section of the synth (ids in order: osc1, osc2, subnoise, unison, filter, ampenv, modenv, lfo1, lfo2, matrix, voice, fx). */
export interface SynthSection { id: string; name: string; params: ParamDef[] }
/** A factory synth preset: `params` is the complete parameter set (every id). */
export interface SynthPreset { name: string; category: string; params: Record<string, number> }
/** A factory Hybrid preset: its complete parameter set and the instrument of its sample layer. */
export interface HybridPreset extends SynthPreset { instrument: string }
/**
 * The Hybrid's part of the catalog: the sample layer's section, the values a Hybrid starts from
 * where they differ from the synth's defaults (`base`, by parameter id) and its presets.
 */
export interface HybridCatalog { layer: SynthSection; base: Record<string, number>; categories: string[]; presets: HybridPreset[] }
export interface SynthCatalog {
  sections: SynthSection[]; categories: string[]; presets: SynthPreset[];
  /** One cycle of every frame of every oscillator wave, `[wave][frame][point]` (peak 1): what the panel draws. */
  waves: number[][][];
}
export interface Catalog {
  types: Partial<Record<FxKind, TypeDef>>;
  presets: Partial<Record<FxKind, Preset[]>>;
  /** The built-in synth (Channel Rack channels of kind `synth`). */
  synth: SynthCatalog;
  /** The Hybrid (kind `hybrid`): what it has beside the synth's sections. */
  hybrid: HybridCatalog;
  /** Warp's factory slots (catalog.rs `warp`). */
  warp?: WarpMaps;
  /** Warp's map library by category (catalog.rs `warpLibrary`), loaded into a slot from its menu. */
  warpLibrary?: { time: WarpLibraryMap[]; vol: WarpLibraryMap[] };
}

export interface AudioHost { id: string; name: string }
export interface AudioDevices { outputs: string[]; inputs: string[] }
export interface AudioConfig {
  host: string; output: string | null; input: string | null; sampleRate: number | null; bufferSize: number | null;
  /** Input channel recorded and monitored (0-based), mono in both sides; null = the first. */
  inputChannel?: number | null;
  /** Recording calibration in ms (signed), added to the measured round trip: positive moves
   *  takes earlier. Omitted/null when sent = keep the saved value; saved with the audio
   *  config. Changing only this does not restart the audio device. */
  recOffsetMs?: number | null;
}
export interface AudioStatus extends AudioConfig {
  running: boolean; actualRate: number; actualBuffer: number; latencyMs: number;
  inputChannels: number; error: string | null; note: string | null; asioCompiled: boolean;
  /** Unavailable output or driver that prevents the configured output from opening. */
  unavailableOutput: string | null;
  /** Input dropouts since the input opened (each a short faded gap in a take): "przerwy w wejściu: N". */
  inputUnderruns: number;
  /** Times input piled up (the output stalled) and was skipped, faded. */
  inputOverruns: number;
  /** Input clock vs output clock in ppm as followed by the jitter buffer (≈0 for one device). */
  inputDriftPpm: number;
  /** Times the output reopened by itself after the device or driver stopped it (reason in `note`). */
  restarts: number;
}
/** Result of `audioMeasureLatency`. */
export interface LatencyReport {
  /** Measured round trip: a sound played reaches the recording this much later. */
  roundTripMs: number;
  /** What the driver timestamps report (what takes use without an offset). */
  reportedMs: number;
  /** roundTripMs − reportedMs: the `recOffsetMs` that makes takes land on the beat. */
  suggestedOffsetMs: number;
  /** 0..1 — share of clicks agreeing within 1 ms × how clearly the peak beats echoes/noise; below ~0.5 measure again. */
  confidence: number;
}

/** A MIDI input port. `id` is stable per port and is what `midiSelectDevice` takes. */
export interface MidiDevice { id: string; name: string }
/** The last key event, for an activity light. `velocity` is 1..127 (0 on a release). */
export interface MidiLastNote { key: number; velocity: number; on: boolean }
export interface MidiStatus {
  /** The device that is open and feeding notes right now. */
  connected: MidiDevice | null;
  /** The device the user chose, open or not (it may be unplugged; it reopens when it returns). */
  selected: MidiDevice | null;
  /** Why the chosen device is not open (unplugged, busy), or the last error. */
  error: string | null;
  lastNote: MidiLastNote | null;
  /** Key events received since the app started: a change means new activity (poll this). */
  noteCount: number;
  /** Channel (instrument) the keyboard plays; null = the first pitched channel. */
  target: Id | null;
  /** Every key plays at this velocity (1..127); null = the keyboard's own velocity. */
  fixedVelocity: number | null;
}
/** Event `midi-note`: one key down/up as it happens. */
export interface MidiNoteEvent { note: MidiLastNote; count: number }

export interface Kit { id: string; name: string; description: string; bytes: number; count: number; installed: boolean }
export interface LibraryList { kits: Kit[]; folders: string[] }
/** `root`: the MIDI key at which the file sounds at its own pitch, when the library knows it; `pitched`: it plays a note there (drums and noises do not). */
export interface LibFile { name: string; path: string; group: string; root?: number; pitched?: boolean }
/** A library listing: the files, and whether a bigger folder was cut off at the walk's cap. */
export interface LibraryFiles { files: LibFile[]; truncated: boolean }
export interface LibraryProgress { id: string; done: number; total: number; error?: string }
/** The song's key as its notes and audio sound now (engine `project_key`). `suggestion`: a key that fits
 *  clearly better than the one in use (`current`: the project key, else a Pitch Correct's); null = keep it. */
export interface ProjectKey {
  key: { root: number; minor: boolean; confidence: number } | null;
  suggestion: { root: number; minor: boolean } | null;
  current: { root: number; minor: boolean } | null;
  /** pitched notes counted, audio clips listened to */
  notes: number; audioClips: number;
}
/** Where a library file's tempo or key came from: its name, or listening to it. */
export type SampleOrigin = 'name' | 'audio';
export interface SampleTempo { bpm: number; /** the file's length in beats at `bpm` */ beats: number; from: SampleOrigin }
export interface SampleKey { /** pitch class, 0 = C */ root: number; minor: boolean; from: SampleOrigin }
/** What a library file is (engine `sample_info::SampleInfo`): `tempo`/`key` only on loops; `feat` = timbre fingerprint. */
export interface SampleInfo { dur: number; kind: 'loop' | 'oneShot'; tempo?: SampleTempo; key?: SampleKey; feat: number[] }
/** One file's analysis: `info`, or `error` when it could not be analysed. */
export interface SampleAnalyzed { path: string; info?: SampleInfo; error?: string }
/** `library-analysis`: files just analysed, and how many still wait. */
export interface SampleAnalysisBatch { items: SampleAnalyzed[]; pending: number }

/** `wavBits`: 16 or 24 = signed PCM, 32 = float (default); `dither` (TPDF, ±1 LSB) only for PCM.
 *  The same `wavBits`/`dither` fields drive FLAC (16/24 only, default 24; no wrap tail). */
export interface WavExportOptions { wavBits?: 16 | 24 | 32; dither?: boolean; wrapTail?: boolean }
export interface ExportRangeOptions {
  useLoop: boolean; tail: number; sampleRate: number;
  /** Render this pattern alone, as PAT mode plays it (FL's pattern export), instead of the song. */
  pattern?: Id | null;
}
export type ExportAudioOptions = ExportRangeOptions & (
  | ({ format?: 'wav' } & WavExportOptions)
  | ({ format: 'flac' } & WavExportOptions)
  | { format: 'mp3'; mp3Kbps?: number }
);
export type ExportStemsOptions = ExportAudioOptions & { includeMaster: boolean };

/** Level stats returned by an offline master bounce. */
export interface ExportStats {
  seconds: number; sampleRate: number; peakDbfs: number; rmsDbfs: number;
  crestDb: number; clippedSamples: number; silent: boolean;
}
/** Result of `exportAudio`; `{ cancelled: true }` when the save dialog or render was aborted. */
export type ExportResult =
  | { cancelled: true }
  | { cancelled?: false; out: string; fromBeat: number; toBeat: number; tail: number; stats: ExportStats };

/** One file of a stem export: an insert's stem, or `Master` (the mix with the master's effects). */
export interface StemFile { name: string; file: string; master: boolean; stats: ExportStats }
/** An FX chain preset in the user's library (`fx_chains.rs`): its effects in order. `error`: the
 *  file cannot be read (listed so it can be renamed or deleted, but it cannot be loaded). */
export interface FxChainPreset { name: string; effects: { type: FxKind; name: string }[]; plugins: number; error?: string }
/** `fxChainLoad`: the new effects' ids in chain order, and plugins that would not load (their slots stay). */
export interface FxChainLoadResult { revision: number; fxIds: Id[]; replaced: boolean; failed: { fxId: Id; name: string; error: string }[] }

/** `export-progress` while a mix or stems export runs (throttled to ~20 per second while rendering).
 *  `done` files finished of `total`; `name` the file in progress ('' at the end); `stage`:
 *  time-stretching audio (`prepare`), rendering, encoding (`write`), or `done`; `frac` 0‥1 through
 *  that stage; `beat` the song position just rendered (past the end in the tail); `peak` the
 *  current file's largest |sample| so far; `wave` its peak per slice, 0‥255 (`WAVE_SLICES` long). */
export interface ExportProgress {
  done: number; total: number; name: string;
  stage: 'prepare' | 'render' | 'write' | 'done'; frac: number; beat: number; peak: number; wave: number[];
}
/** Result of `exportStems`; `{ cancelled: true }` when the folder dialog or the render was aborted.
 *  `skipped`: inserts that looked busy but rendered silent, so got no file. */
export type ExportStemsResult =
  | { cancelled: true }
  | { cancelled?: false; dir: string; fromBeat: number; toBeat: number; tail: number; format: 'wav' | 'flac' | 'mp3'; files: StemFile[]; skipped: string[] };

/** Result of `projectOpen`; `{ cancelled: true }` when the file dialog was dismissed. */
export type OpenResult =
  | { cancelled: true }
  | { cancelled?: false; state: StateDto; warnings: string[] };
/** Result of `projectSave`; `{ cancelled: true }` when the save dialog was dismissed. */
export type SaveResult = { cancelled: true } | { cancelled?: false; path: string };
/** File → Open recent: a project opened or saved lately; `exists` false = moved or deleted since. */
export interface RecentDraft { id: string; savedMs: number; details: { bpm: number; tracks: number } | null }
/** A user template (`File → New from template`): a named snapshot of a whole project. */
export interface ProjectTemplate { name: string; savedMs: number; bpm: number | null; tracks: number | null }
export interface RecentProject { path: string; name: string; dir: string; exists: boolean }
/** An unsaved project a Synkopa that crashed or was killed left behind (`recovery_list`). */
/** `project`: the file the unsaved changes belong to (absent: a project that was never saved). */
export interface RecoveredProject { id: string; savedMs: number; project?: string }

export interface ImportResult { sourceIds: Id[]; clipIds: Id[]; /** The files that did not load (the rest did). */
  errors: { path: string; error: string }[];
  /** Loop clips an import with `fit` stretched from their own tempo (`from`) to the song's (`to`). */
  fitted?: { clipId: Id; from: number; to: number }[] }

/** One relink (`relinkSources`): `error` = why it was not done (the source is unchanged). */
export interface Relinked { sourceId: Id; path: string; error: string | null; lengthDiffers: boolean }
/** A file that may be a missing source's (best first): `exactName` false = only the name without the extension matches. */
export interface RelinkCandidate { path: string; exactName: boolean; sharedFolders: number }
/** `relinkSearch`: what was relinked (one undo step), what needs the user's choice, what was not found. */
export interface RelinkSearch {
  relinked: Relinked[];
  candidates: Record<string, RelinkCandidate[]>;
  notFound: Id[];
  scanned: number;
  /** The search stopped at its limit before seeing the whole folder. */
  truncated: boolean;
}
/** What an imported MIDI part becomes: GM drums (one library sampler per drum), Synkopa Instruments or a synth preset. */
export type MidiBecomes =
  | { kind: 'drums'; drums: { key: number; name: string; notes: number }[] }
  | { kind: 'keys' }
  | { kind: 'synth'; preset: string };
/** One MIDI channel of one track of a file. `channel` is 1..16 (10 = drums). */
export interface MidiPart {
  index: number; track: number; channel: number; name: string; program: number | null; gmName: string;
  drums: boolean; notes: number; lowest: number; highest: number; end: number; becomes: MidiBecomes;
}
/** One tempo change a MIDI file sets after tick 0, for the project's tempo map. */
export interface MidiTempoPoint { beat: number; bpm: number }
/** `midiInspect`: a file's parts, its tick-0 tempo (null = the MIDI default of 120 governs until `tempoPoints`' first change) and what the import cannot keep. */
export interface MidiInfo {
  path: string; format: number; ppq: number; bpm: number | null; tempoChanges: number; tempoPoints: MidiTempoPoint[]; end: number;
  /** The file's meter map (empty: 4/4 throughout, or only the opener). */
  sigPoints?: SigPoint[];
  warnings: string[]; parts: MidiPart[]; projectBpm: number;
}
export interface MidiImportArgs {
  path: string; parts: number[]; setTempo?: boolean; beat?: number; track?: number;
  /** FL's auto routing (Settings → Editing): every new channel also lands on a mixer insert of its own. */
  routeFree?: boolean;
  /** One part's notes into a channel of a pattern instead of a new pattern. */
  into?: { pattern: Id; ch: Id; replace: boolean };
}
export interface MidiImportResult {
  patternId: Id; channelIds: Id[]; clipId?: Id | null; track?: number; beat?: number; len?: number; bar?: number; notes?: number;
  revision: number; warnings?: string[]; tempoSet?: boolean;
}
export interface MidiExportResult { out: string; what: string; tracks: number; notes: number; bpm: number }

/** One installed effect (`plugin_scan`). `unsupported`: why it cannot be used here (an LV2 host feature it needs). */
export interface PluginInfo { format: PluginFormat; path: string; cid: string; name: string; vendor: string; category: string; unsupported?: string }
/**
 * `plugin_scan`: the effects, the VST3 instruments (Channel Rack), and per format why it is unavailable on this
 * machine (LV2 without liblilv). `instruments` is absent from an older backend.
 */
export interface PluginFolders { supported: boolean; standard: string[]; custom: string[] }
export interface PluginScan { plugins: PluginInfo[]; instruments?: PluginInfo[]; unavailable: Partial<Record<PluginFormat, string>> }
/** A plugin that was loaded when the last session ended without exiting: one of these may be why Synkopa died. */
export interface PluginCrashSuspect { format: string; cid: string; name: string; path: string }
/**
 * One parameter of a hosted plugin. `value`/`def` are normalized 0..1 (what `pluginSetParam` and automation take),
 * `display` the plugin's text for the value. LV2 adds the port's own range and kind: `real` within `min..max` in
 * `unit`, `steps` for discrete controls, `toggle`, `integer`, `log`, and `options` (scale points) for an enumeration.
 */
export interface PluginParam {
  id: number; name: string; value: number; display: string; def: number;
  symbol?: string; real?: number; min?: number; max?: number; unit?: string;
  steps?: number; toggle?: boolean; integer?: boolean; log?: boolean;
  options?: { value: number; label: string }[];
}

export interface CliStatus { installed: boolean; command: string; path: string | null; note?: string | null }

/** Marks an `fxErrors` entry of a plugin Synkopa's safety check refused (it crashed or hung in a worker process): the UI offers "Load anyway". */
export const UNSAFE_PLUGIN = 'UNSAFE_PLUGIN: ';
/** The plugin was refused by the safety check: the sentence without the marker, else null. */
export function unsafeReason(err: string | undefined): string | null {
  if (!err) return null;
  const i = err.indexOf(UNSAFE_PLUGIN);
  return i < 0 ? null : (err.slice(0, i) + err.slice(i + UNSAFE_PLUGIN.length)).trim();
}

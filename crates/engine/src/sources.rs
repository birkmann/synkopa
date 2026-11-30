//! Audio the project plays: decoded once, shared by `Arc` with the audio thread.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use crate::content::ContentFeatures;
use crate::pitch::{F0Estimator, PitchAnalysis};
use crate::reference::{Alignment, PitchTarget};

/// Interleaved stereo at the file's own rate, padded for cubic interpolation
/// (`wave_audio_file::PAD_LEAD` frames before, `PAD_TRAIL` after).
pub struct Audio {
    pub data: Vec<f32>,
    pub frames: usize,
    pub sr: u32,
    pub channels: u16,
    /// [min,max] pairs, 100 per second, mono (max of both channels).
    pub peaks: Vec<f32>,
}

pub const PEAK_RATE: f64 = 100.0;

impl Audio {
    pub fn from_stereo(interleaved: Vec<f32>, sr: u32, channels: u16) -> Self {
        let frames = interleaved.len() / 2;
        let peaks = peaks_of(&interleaved, sr);
        let mut data = Vec::with_capacity((frames + wave_audio_file::PAD_LEAD + wave_audio_file::PAD_TRAIL) * 2);
        data.extend(std::iter::repeat_n(0.0, wave_audio_file::PAD_LEAD * 2));
        data.extend_from_slice(&interleaved);
        data.extend(std::iter::repeat_n(0.0, wave_audio_file::PAD_TRAIL * 2));
        Self { data, frames, sr, channels, peaks }
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        // cap at 30 minutes so a stray podcast cannot eat the machine
        let d = wave_audio_file::decode_stereo(path, |sr| Some((sr * 1800.0) as usize)).map_err(|e| e.to_string())?;
        let sr = d.sample_rate.round() as u32;
        let mono = d.data.as_chunks::<2>().0.iter().all(|f| f[0] == f[1]);
        Ok(Self::from_stereo(d.data, sr, if mono { 1 } else { 2 }))
    }

    /// Loads a project source by its stored path: a `lib:` path of the sample library (the
    /// standard library is decoded from the program itself, so it is never missing), an
    /// absolute path, or one relative to `base` (the project's folder).
    pub fn load_path(path: &str, base: &Path) -> Result<Self, String> {
        if let Some(f) = crate::factory::embedded(path) {
            let d = wave_audio_file::decode_stereo_bytes(f.bytes, Path::new(f.file), |_| None).map_err(|e| e.to_string())?;
            let sr = d.sample_rate.round() as u32;
            return Ok(Self::from_stereo(d.data, sr, f.ch));
        }
        if path.starts_with(crate::factory::SCHEME) {
            let abs = crate::factory::resolve(path).ok_or_else(|| format!("{path}: not a library path"))?;
            return Self::load(&abs).map_err(|e| format!("{e} (a sample of a library kit that is not installed on this computer)"));
        }
        let p = Path::new(path);
        if p.is_absolute() {
            Self::load(p)
        } else {
            Self::load(&base.join(p))
        }
    }

    pub fn seconds(&self) -> f64 {
        self.frames as f64 / self.sr as f64
    }

    /// Unpadded interleaved content.
    pub fn content(&self) -> &[f32] {
        let a = wave_audio_file::PAD_LEAD * 2;
        &self.data[a..a + self.frames * 2]
    }

    /// Stereo frame `pos` (fractional, in the file's frames), cubic-interpolated. RT-safe.
    #[inline]
    pub fn sample(&self, pos: f64) -> (f32, f32) {
        if pos < 0.0 || pos >= self.frames as f64 {
            return (0.0, 0.0);
        }
        let i = pos as usize;
        let x = (pos - i as f64) as f32;
        let idx = i;
        (
            wave_audio_file::cubic(wave_audio_file::taps(&self.data, idx, 0), x),
            wave_audio_file::cubic(wave_audio_file::taps(&self.data, idx, 1), x),
        )
    }

    pub fn peak(&self) -> f32 {
        self.content().iter().fold(0f32, |a, b| a.max(b.abs()))
    }

    /// Normalised (to −0.3 dBFS) and/or reversed copy.
    pub fn derived(&self, norm: bool, rev: bool) -> Audio {
        let mut c = self.content().to_vec();
        if rev {
            let frames: Vec<[f32; 2]> = c.as_chunks::<2>().0.iter().rev().copied().collect();
            c = frames.into_iter().flatten().collect();
        }
        if norm {
            let pk = self.peak();
            if pk > 1e-6 {
                let g = 10f32.powf(-0.3 / 20.0) / pk;
                c.iter_mut().for_each(|x| *x *= g);
            }
        }
        Audio::from_stereo(c, self.sr, self.channels)
    }
}

/// The most [min,max] pairs `Audio::wave` returns (a 4K screen at 2x is under this).
pub const MAX_WAVE_BINS: usize = 8192;

impl Audio {
    /// [min,max] pairs over the whole sound in exactly `bins` columns (1..=`MAX_WAVE_BINS`),
    /// from the samples themselves: a waveform as sharp as the screen for a short sample, where
    /// the 100/s `peaks` give a one-shot only a few dozen columns (a lo-fi staircase when
    /// stretched over the sampler's width). Columns narrower than a sample repeat it.
    pub fn wave(&self, bins: usize) -> Vec<f32> {
        let bins = bins.clamp(1, MAX_WAVE_BINS);
        let off = wave_audio_file::PAD_LEAD;
        let mut out = Vec::with_capacity(bins * 2);
        if self.frames == 0 {
            out.resize(bins * 2, 0.0);
            return out;
        }
        for b in 0..bins {
            let a = b * self.frames / bins;
            let e = ((b + 1) * self.frames / bins).max(a + 1).min(self.frames);
            let (mut mn, mut mx) = (0f32, 0f32);
            for f in a..e {
                for c in 0..2 {
                    let v = self.data[(off + f) * 2 + c];
                    mn = mn.min(v);
                    mx = mx.max(v);
                }
            }
            out.push(mn);
            out.push(mx);
        }
        out
    }
}

fn peaks_of(interleaved: &[f32], sr: u32) -> Vec<f32> {
    let per = ((sr as f64 / PEAK_RATE) as usize).max(1);
    let frames = interleaved.len() / 2;
    let bins = frames.div_ceil(per);
    let mut out = Vec::with_capacity(bins * 2);
    for b in 0..bins {
        let (mut mn, mut mx) = (0f32, 0f32);
        for f in b * per..((b + 1) * per).min(frames) {
            for c in 0..2 {
                let v = interleaved[f * 2 + c];
                mn = mn.min(v);
                mx = mx.max(v);
            }
        }
        out.push(mn);
        out.push(mx);
    }
    out
}

type Variant = (u64, bool, bool);
/// (take variant, reference variant, first and last analysis frame of the take's region)
pub type AlignKey = (Variant, Variant, usize, usize);
/// Alignments kept (each is a few floats per 5 ms of the take).
const MAX_ALIGNMENTS: usize = 32;
/// Audio parked by relinks, in bytes (least recently parked dropped first): about an hour of
/// 48 kHz stereo per gigabyte, same budget as the stretch cache.
const PARKED_CACHE_BYTES: usize = 1 << 30;

/// Every loaded source, plus normalised/reversed variants built on demand.
#[derive(Default)]
pub struct SourceStore {
    pub audio: HashMap<u64, Arc<Audio>>,
    derived: HashMap<Variant, Arc<Audio>>,
    analysis: HashMap<Variant, Arc<PitchAnalysis>>,
    content: HashMap<Variant, Arc<ContentFeatures>>,
    aligned: HashMap<AlignKey, (u64, Arc<Alignment>)>,
    align_tick: u64,
    music: HashMap<Variant, Arc<crate::music::SourceMusic>>,
    /// What the chord model heard in each variant (dropped when the model changes).
    chords: HashMap<Variant, Arc<crate::chords::ChordFrames>>,
    /// Chord recognizer (`None` until its model is installed).
    chord_model: Option<Arc<dyn crate::chords::ChordModel>>,
    /// clip id → (hash of its edits, rendered audio)
    tuned: HashMap<u64, (u64, Arc<Audio>)>,
    /// Pitch-preserving time-stretches of clips' audio.
    stretch: Stretcher,
    /// Pitch detector for analysis (`None` = built-in YIN).
    estimator: Option<Arc<dyn F0Estimator>>,
    /// Note segmenter for analysis (`None` = the built-in note tracker).
    note_model: Option<Arc<dyn crate::pitch::NoteEstimator>>,
    /// The path a relinked source's audio was decoded from (only relinked sources).
    origin: HashMap<u64, String>,
    /// Audio a relink replaced, by (source id, path), so undo and redo of a relink play the
    /// file the restored path names. Bounded in bytes ([`PARKED_CACHE_BYTES`], least recently
    /// parked dropped first): an entry evicted before its undo makes the restored path play
    /// silence (the source goes missing, as when a file never loaded).
    parked: HashMap<(u64, String), (u64, Arc<Audio>)>,
    /// Growing counter ordering the parked cache by age (the stretch cache's trick).
    tick: u64,
    /// Bytes of decoded audio the parked cache holds.
    parked_bytes: usize,
    /// The parking budget in bytes (0 = [`PARKED_CACHE_BYTES`]; tests shrink it).
    park_cap: usize,
}

/// (source id, identity of the audio before stretching, render ratio bits, `Clip::pitch`
/// bits, warp-map bits)
pub type StretchKey = (u64, u64, u64, u32, u64);
type StretchDone = (StretchKey, Result<Arc<Audio>, String>);
/// Stretched audio kept, in bytes (least recently played dropped first).
const STRETCH_CACHE_BYTES: usize = 1 << 30;

/// A time-stretch and/or transposition to render.
pub struct StretchJob {
    pub key: StretchKey,
    pub audio: Arc<Audio>,
    /// Output length / input length.
    pub ratio: f64,
    /// Transposition, semitones.
    pub semis: f32,
    /// The warp map to render through (empty = the plain [`Self::ratio`] stretch).
    pub anchors: Vec<wave_stretch::WarpAnchor>,
    /// The rate the clip reads the render at (`Clip::rendered_rate`), and the one it reads
    /// `audio` at when there is no render (resampled, at its own pitch).
    pub rate: f64,
    pub fallback_rate: f64,
}

impl StretchJob {
    fn of(c: &crate::model::Clip, ident: u64, audio: Arc<Audio>) -> Self {
        let anchors = if c.warp_active() {
            c.warp_anchors(audio.frames, audio.sr).into_iter().map(|(at, to)| wave_stretch::WarpAnchor { at, to }).collect()
        } else {
            vec![]
        };
        StretchJob {
            key: stretch_key(c, ident),
            audio,
            ratio: c.render_ratio(),
            semis: c.pitch,
            anchors,
            rate: c.rendered_rate(),
            fallback_rate: 1.0 / c.stretch,
        }
    }
}

fn stretch_key(c: &crate::model::Clip, ident: u64) -> StretchKey {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for w in &c.warp {
        (w.at.to_bits(), w.to.to_bits()).hash(&mut h);
    }
    (c.source, ident, c.render_ratio().to_bits(), c.pitch.to_bits(), h.finish())
}

/// Renders a stretch job (slow: run it off the engine lock).
pub fn render_stretch(j: &StretchJob) -> Result<Arc<Audio>, String> {
    let out = if j.anchors.is_empty() {
        wave_stretch::stretch_shift_stereo(j.audio.content(), j.audio.sr, j.ratio, j.semis)?
    } else {
        wave_stretch::stretch_warp_stereo(j.audio.content(), j.audio.sr, &j.anchors, j.semis)?
    };
    Ok(Arc::new(Audio::from_stereo(out, j.audio.sr, j.audio.channels)))
}

/// Cache of rendered time-stretches and the background thread that renders them.
#[derive(Default)]
struct Stretcher {
    cache: HashMap<StretchKey, (u64, Arc<Audio>)>,
    bytes: usize,
    tick: u64,
    pending: std::collections::HashSet<StretchKey>,
    failed: HashMap<StretchKey, String>,
    /// clip id → the stretch it last asked for and did not have
    waiting: HashMap<u64, StretchKey>,
    jobs: Option<std::sync::mpsc::Sender<StretchJob>>,
    done: Option<std::sync::mpsc::Receiver<StretchDone>>,
}

impl Stretcher {
    fn get(&mut self, k: &StretchKey) -> Option<Arc<Audio>> {
        self.tick += 1;
        let t = self.tick;
        self.cache.get_mut(k).map(|e| {
            e.0 = t;
            e.1.clone()
        })
    }

    fn put(&mut self, k: StretchKey, a: Arc<Audio>) {
        self.tick += 1;
        self.bytes += a.data.len() * 4;
        if let Some((_, old)) = self.cache.insert(k, (self.tick, a)) {
            self.bytes -= old.data.len() * 4;
        }
        // keep the newest entry even if it alone is over the budget
        while self.bytes > STRETCH_CACHE_BYTES && self.cache.len() > 1 {
            let oldest = *self.cache.iter().min_by_key(|e| e.1 .0).map(|e| e.0).unwrap();
            if let Some((_, a)) = self.cache.remove(&oldest) {
                self.bytes -= a.data.len() * 4;
            }
        }
    }

    fn forget_source(&mut self, id: u64) {
        let gone: Vec<StretchKey> = self.cache.keys().filter(|k| k.0 == id).copied().collect();
        for k in gone {
            if let Some((_, a)) = self.cache.remove(&k) {
                self.bytes -= a.data.len() * 4;
            }
        }
        self.failed.retain(|k, _| k.0 != id);
    }

    /// Queues a render on the background thread (started on first use).
    fn submit(&mut self, job: StretchJob) {
        if self.jobs.is_none() {
            let (jtx, jrx) = std::sync::mpsc::channel::<StretchJob>();
            let (dtx, drx) = std::sync::mpsc::channel::<StretchDone>();
            let spawned = std::thread::Builder::new().name("wave-stretch".into()).spawn(move || {
                // ends when the store (holding the job sender) is dropped
                while let Ok(j) = jrx.recv() {
                    let r = render_stretch(&j);
                    if dtx.send((j.key, r)).is_err() {
                        break;
                    }
                }
            });
            if let Err(e) = spawned {
                self.failed.insert(job.key, format!("cannot start the stretch renderer: {e}"));
                return;
            }
            self.jobs = Some(jtx);
            self.done = Some(drx);
        }
        let key = job.key;
        if self.jobs.as_ref().is_some_and(|tx| tx.send(job).is_ok()) {
            self.pending.insert(key);
        } else {
            self.failed.insert(key, "the stretch renderer stopped".into());
        }
    }
}

/// Mono mix of a variant.
pub fn mono_of(audio: &Audio) -> Vec<f32> {
    audio.content().as_chunks::<2>().0.iter().map(|f| (f[0] + f[1]) * 0.5).collect()
}

/// The part of the audio [`SourceStore::clip_audio`] returned that clip `c` plays, in
/// seconds of that audio (read at `rate`), clamped to its `seconds`.
pub fn clip_region(c: &crate::model::Clip, bpm: f64, rate: f64, seconds: f64) -> (f64, f64) {
    let spb = 60.0 / bpm.max(1.0);
    let a = (c.offset * spb * rate).clamp(0.0, seconds);
    (a, ((c.offset + c.len) * spb * rate).clamp(a, seconds))
}

impl SourceStore {
    pub fn insert(&mut self, id: u64, a: Arc<Audio>) {
        self.derived.retain(|k, _| k.0 != id);
        self.analysis.retain(|k, _| k.0 != id);
        self.content.retain(|k, _| k.0 != id);
        self.aligned.retain(|k, _| k.0 .0 != id && k.1 .0 != id);
        self.music.retain(|k, _| k.0 != id);
        self.chords.retain(|k, _| k.0 != id);
        self.stretch.forget_source(id);
        self.audio.insert(id, a);
    }

    /// The source's file did not decode: it goes missing (plays silence) until relinked.
    pub fn drop_audio(&mut self, id: u64) {
        self.forget(id);
    }

    /// Drops a source's audio and everything derived from it (the source goes missing).
    fn forget(&mut self, id: u64) {
        self.derived.retain(|k, _| k.0 != id);
        self.analysis.retain(|k, _| k.0 != id);
        self.content.retain(|k, _| k.0 != id);
        self.aligned.retain(|k, _| k.0 .0 != id && k.1 .0 != id);
        self.music.retain(|k, _| k.0 != id);
        self.chords.retain(|k, _| k.0 != id);
        self.stretch.forget_source(id);
        self.audio.remove(&id);
    }

    /// The parking budget in bytes.
    fn cap(&self) -> usize {
        if self.park_cap == 0 {
            PARKED_CACHE_BYTES
        } else {
            self.park_cap
        }
    }

    /// Plays `audio` (decoded from `path`) for source `id` from now on. The audio it replaces,
    /// decoded from `old_path`, is kept for undo. Pitch renders of clips are redone.
    pub fn relink(&mut self, id: u64, old_path: &str, path: &str, audio: Arc<Audio>) {
        // the path it now plays leaves the parking first: parking the old audio must not evict
        // the entry this relink's own undo will want back
        self.unpark(&(id, path.to_string()));
        if let Some(prev) = self.audio.get(&id).cloned() {
            self.park(id, old_path, prev);
        }
        self.insert(id, audio);
        self.origin.insert(id, path.to_string());
        self.tuned.clear();
    }

    /// Keeps an audio a relink replaced, so undo of the relink plays it again. An entry that
    /// alone is over the whole budget (a half-hour 96 kHz take is ~1.3 GiB) is not parked at
    /// all: parking it would evict every smaller one and still not fit. Otherwise the least
    /// recently parked go first.
    fn park(&mut self, id: u64, path: &str, audio: Arc<Audio>) {
        let bytes = audio.data.len() * 4;
        if bytes > self.cap() {
            return;
        }
        self.tick += 1;
        let t = self.tick;
        self.parked_bytes += bytes;
        if let Some((_, old)) = self.parked.insert((id, path.to_string()), (t, audio)) {
            self.parked_bytes -= old.data.len() * 4;
        }
        self.park_under(self.cap());
    }

    /// Takes one parked entry out, accounting for its bytes.
    fn unpark(&mut self, key: &(u64, String)) -> Option<Arc<Audio>> {
        let (_, a) = self.parked.remove(key)?;
        self.parked_bytes -= a.data.len() * 4;
        Some(a)
    }

    fn park_under(&mut self, cap: usize) {
        while self.parked_bytes > cap && self.parked.len() > 1 {
            let oldest = self.parked.iter().min_by_key(|(_, (t, _))| *t).map(|(k, _)| k.clone()).unwrap();
            self.unpark(&oldest);
        }
    }

    /// After undo/redo: a relinked source whose path changed plays the audio of the path it
    /// has now (kept by [`Self::relink`]), or nothing when that path never loaded. Returns
    /// the (id, path) pairs whose parked copy had aged out of the budget: their files still
    /// exist, so the caller decodes them again without the lock and adopts the results with
    /// [`Self::adopt`].
    pub fn reconcile(&mut self, sources: &[crate::model::Source]) -> Vec<(u64, String)> {
        let mut changed = false;
        let mut need = vec![];
        for s in sources {
            let Some(from) = self.origin.get(&s.id).cloned() else { continue };
            if from == s.path {
                continue;
            }
            // the path it now plays leaves the parking first: parking the old audio must not
            // evict the entry this undo/redo wants back
            let restored = self.unpark(&(s.id, s.path.clone()));
            if let Some(prev) = self.audio.get(&s.id).cloned() {
                self.park(s.id, &from, prev);
            }
            match restored {
                Some(a) => self.insert(s.id, a),
                None => {
                    self.forget(s.id);
                    need.push((s.id, s.path.clone()));
                }
            }
            self.origin.insert(s.id, s.path.clone());
            changed = true;
        }
        if changed {
            self.tuned.clear();
        }
        need
    }

    /// Adopts a re-decoded audio for `id` (from [`Self::reconcile`]'s list): it plays from
    /// now on, or — on a decode error — the source stays missing and the error answers.
    pub fn adopt(&mut self, id: u64, r: Result<Audio, String>) -> Result<(), String> {
        match r {
            Ok(a) => {
                self.insert(id, Arc::new(a));
                Ok(())
            }
            Err(e) => {
                self.drop_audio(id);
                Err(e)
            }
        }
    }

    /// Drops everything kept for sources and clips no part of the history can reach any more
    /// (`sources` and `clips` are every id the project, its undo and redo snapshots and the
    /// open gesture hold): decoded audio, norm/reverse variants, analyses, relink parking.
    /// History entries beyond the undo limit are gone, so what only they referenced is
    /// unreachable and its room is freed; undoing to them is impossible anyway.
    pub fn gc(&mut self, sources: &HashSet<u64>, clips: &HashSet<u64>) {
        self.audio.retain(|k, _| sources.contains(k));
        self.derived.retain(|k, _| sources.contains(&k.0));
        self.analysis.retain(|k, _| sources.contains(&k.0));
        self.content.retain(|k, _| sources.contains(&k.0));
        self.aligned.retain(|k, _| sources.contains(&k.0 .0) && sources.contains(&k.1 .0));
        self.music.retain(|k, _| sources.contains(&k.0));
        self.chords.retain(|k, _| sources.contains(&k.0));
        self.origin.retain(|k, _| sources.contains(k));
        let mut freed = 0;
        self.parked.retain(|(id, _), (_, a)| {
            let keep = sources.contains(id);
            if !keep {
                freed += a.data.len() * 4;
            }
            keep
        });
        self.parked_bytes -= freed;
        self.tuned.retain(|k, _| clips.contains(k));
    }

    /// Switches the pitch detector; every analysis (and what depends on it) is redone.
    pub fn set_estimator(&mut self, e: Option<Arc<dyn F0Estimator>>) {
        self.estimator = e;
        self.analysis.clear();
        self.aligned.clear();
        self.tuned.clear();
    }
    pub fn estimator(&self) -> Option<Arc<dyn F0Estimator>> {
        self.estimator.clone()
    }
    pub fn backend(&self) -> &'static str {
        self.estimator.as_ref().map(|e| e.name()).unwrap_or("yin")
    }
    /// Switches the note segmenter; every analysis (and what depends on it) is redone. Clips
    /// with pitch edits keep their own notes.
    pub fn set_note_model(&mut self, m: Option<Arc<dyn crate::pitch::NoteEstimator>>) {
        self.note_model = m;
        self.analysis.clear();
        self.aligned.clear();
        self.tuned.clear();
    }
    pub fn note_model(&self) -> Option<Arc<dyn crate::pitch::NoteEstimator>> {
        self.note_model.clone()
    }
    pub fn note_backend(&self) -> &'static str {
        self.note_model.as_ref().map(|m| m.name()).unwrap_or("tracker")
    }
    pub fn get(&self, id: u64) -> Option<&Arc<Audio>> {
        self.audio.get(&id)
    }
    pub fn variant(&mut self, id: u64, norm: bool, rev: bool) -> Option<Arc<Audio>> {
        let base = self.audio.get(&id)?.clone();
        if !norm && !rev {
            return Some(base);
        }
        Some(self.derived.entry((id, norm, rev)).or_insert_with(|| Arc::new(base.derived(norm, rev))).clone())
    }
}

impl SourceStore {
    /// Pitch analysis of a source variant (cached).
    pub fn analysis(&mut self, id: u64, norm: bool, rev: bool) -> Option<Arc<PitchAnalysis>> {
        if let Some(a) = self.analysis.get(&(id, norm, rev)) {
            return Some(a.clone());
        }
        let audio = self.variant(id, norm, rev)?;
        let a =
            Arc::new(crate::pitch::analyze_full(&mono_of(&audio), audio.sr as f32, self.estimator.as_deref(), self.note_model.as_deref()));
        self.analysis.insert((id, norm, rev), a.clone());
        Some(a)
    }
    pub fn cached_analysis(&self, id: u64, norm: bool, rev: bool) -> Option<Arc<PitchAnalysis>> {
        self.analysis.get(&(id, norm, rev)).cloned()
    }
    /// Stores an analysis made outside the store with the note model `notes`, unless the
    /// detector or the note model changed meanwhile. (A note model that failed leaves the
    /// tracker's notes: kept, so a broken model is not run again on every request.)
    pub fn put_analysis(
        &mut self,
        id: u64,
        norm: bool,
        rev: bool,
        a: Arc<PitchAnalysis>,
        notes: Option<&Arc<dyn crate::pitch::NoteEstimator>>,
    ) {
        let notes_ok = match (notes, &self.note_model) {
            (None, None) => true,
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            _ => false,
        };
        if notes_ok && (a.backend == self.backend() || (a.backend == "yin" && self.estimator.is_none())) {
            self.analysis.insert((id, norm, rev), a);
        }
    }

    /// Content features (MFCC) of a source variant (cached).
    pub fn content(&mut self, id: u64, norm: bool, rev: bool) -> Option<Arc<ContentFeatures>> {
        if let Some(c) = self.content.get(&(id, norm, rev)) {
            return Some(c.clone());
        }
        let audio = self.variant(id, norm, rev)?;
        let c = Arc::new(crate::content::mfcc(&mono_of(&audio), audio.sr as f32));
        self.content.insert((id, norm, rev), c.clone());
        Some(c)
    }
    pub fn cached_content(&self, id: u64, norm: bool, rev: bool) -> Option<Arc<ContentFeatures>> {
        self.content.get(&(id, norm, rev)).cloned()
    }
    pub fn put_content(&mut self, id: u64, norm: bool, rev: bool, c: Arc<ContentFeatures>) {
        self.content.insert((id, norm, rev), c);
    }

    pub fn cached_alignment(&mut self, k: &AlignKey) -> Option<Arc<Alignment>> {
        self.align_tick += 1;
        let t = self.align_tick;
        self.aligned.get_mut(k).map(|e| {
            e.0 = t;
            e.1.clone()
        })
    }
    /// Keeps at most `MAX_ALIGNMENTS`, dropping the least recently used.
    pub fn put_alignment(&mut self, k: AlignKey, a: Arc<Alignment>) {
        self.align_tick += 1;
        self.aligned.insert(k, (self.align_tick, a));
        while self.aligned.len() > MAX_ALIGNMENTS {
            let oldest = *self.aligned.iter().min_by_key(|e| e.1 .0).map(|e| e.0).unwrap();
            self.aligned.remove(&oldest);
        }
    }

    /// Alignment key of a clip's region against its reference, if it has one.
    pub fn align_key(&mut self, c: &crate::model::Clip, bpm: f64, reference: u64) -> Option<AlignKey> {
        let audio = self.variant(c.source, c.norm, c.rev)?;
        let (a, b) = c.source_span(bpm);
        let (a, b) = (a.clamp(0.0, audio.seconds()), b.clamp(0.0, audio.seconds()));
        let (a, b) = (a, b.max(a));
        let r = crate::pitch::ANALYSIS_RATE as f64;
        Some(((c.source, c.norm, c.rev), (reference, false, false), (a * r).round() as usize, (b * r).round() as usize))
    }

    /// Tune to Reference target of a clip with `params` (computed here if not cached).
    pub fn pitch_target(&mut self, c: &crate::model::Clip, bpm: f64, params: &crate::model::RefTune) -> Option<Arc<PitchTarget>> {
        let key = self.align_key(c, bpm, params.source)?;
        let take = self.analysis(c.source, c.norm, c.rev)?;
        if let Some(m) = &params.melody {
            // the timeline places the melody: nothing to align, nothing worth caching
            let r = crate::pitch::ANALYSIS_RATE as f64;
            let al = crate::melody::alignment(&take, (key.2 as f64 / r, key.3 as f64 / r), &note_spans(c, &take), &m.notes);
            return Some(Arc::new(crate::reference::target(&take, &note_spans(c, &take), &al, params)));
        }
        let al = match self.cached_alignment(&key) {
            Some(a) => a,
            None => {
                let reference = self.analysis(params.source, false, false)?;
                let (tc, rc) = (self.content(c.source, c.norm, c.rev)?, self.content(params.source, false, false)?);
                let r = crate::pitch::ANALYSIS_RATE as f64;
                let al = Arc::new(crate::reference::align(
                    &crate::reference::Performance { pitch: &take, content: &tc },
                    (key.2 as f64 / r, key.3 as f64 / r),
                    &crate::reference::Performance { pitch: &reference, content: &rc },
                ));
                self.put_alignment(key, al.clone());
                al
            }
        };
        Some(Arc::new(target_for(c, &take, &al, params)))
    }

    /// Switches the chord recognizer; what the old one heard is forgotten.
    pub fn set_chord_model(&mut self, m: Option<Arc<dyn crate::chords::ChordModel>>) {
        self.chord_model = m;
        self.chords.clear();
    }
    pub fn chord_model(&self) -> Option<Arc<dyn crate::chords::ChordModel>> {
        self.chord_model.clone()
    }
    pub fn cached_chords(&self, id: u64, norm: bool, rev: bool) -> Option<Arc<crate::chords::ChordFrames>> {
        self.chords.get(&(id, norm, rev)).cloned()
    }
    /// Stores frames heard outside the store, unless the model changed meanwhile.
    pub fn put_chords(
        &mut self,
        id: u64,
        norm: bool,
        rev: bool,
        model: &Arc<dyn crate::chords::ChordModel>,
        f: Arc<crate::chords::ChordFrames>,
    ) {
        if self.chord_model.as_ref().is_some_and(|m| Arc::ptr_eq(m, model)) {
            self.chords.insert((id, norm, rev), f);
        }
    }

    pub fn cached_music(&self, id: u64, norm: bool, rev: bool) -> Option<Arc<crate::music::SourceMusic>> {
        self.music.get(&(id, norm, rev)).cloned()
    }

    pub fn put_music(&mut self, id: u64, norm: bool, rev: bool, m: Arc<crate::music::SourceMusic>) {
        self.music.insert((id, norm, rev), m);
    }

    /// What a clip plays before stretching: source variant plus its pitch edits, in source
    /// time. While `allow_stale` (a drag is in progress) a previous render is reused rather
    /// than re-rendering the whole clip on every mouse move.
    pub fn clip_source_audio(&mut self, c: &crate::model::Clip, allow_stale: bool, bpm: f64) -> Option<Arc<Audio>> {
        self.pre_stretch(c, allow_stale, bpm).map(|x| x.0)
    }

    /// [`Self::clip_source_audio`] with an identity of that audio (for the stretch cache).
    fn pre_stretch(&mut self, c: &crate::model::Clip, allow_stale: bool, bpm: f64) -> Option<(Arc<Audio>, u64)> {
        use std::hash::{Hash, Hasher};
        let base = self.variant(c.source, c.norm, c.rev)?;
        let Some(_) = c.tune.as_ref().filter(|t| t.is_active()) else {
            return Some((base, (c.norm as u64) | (c.rev as u64) << 1));
        };
        let a = self.tuned_audio(c, base, allow_stale, bpm)?;
        // the hash of the edits the returned render was made with (a stale one in a drag)
        let edits = self.tuned.get(&c.id).map(|t| t.0).unwrap_or_default();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (c.id, edits).hash(&mut h);
        Some((a, h.finish() | 1 << 63))
    }

    /// What a clip plays, in clip time, and the rate to read it at (source seconds per clip
    /// second: 1 unless the clip is resampled, or its time-stretch is not rendered yet).
    /// Never blocks: a missing time-stretch is queued for the background renderer (unless a
    /// drag is in progress) and the clip plays resampled meanwhile.
    pub fn clip_play(&mut self, c: &crate::model::Clip, allow_stale: bool, bpm: f64) -> Option<(Arc<Audio>, f64)> {
        let (pre, ident) = self.pre_stretch(c, allow_stale, bpm)?;
        if c.kind != crate::model::ClipKind::Audio {
            self.stretch.waiting.remove(&c.id);
            return Some((pre, 1.0));
        }
        let rate = 1.0 / c.stretch;
        if !c.needs_stretch() {
            self.stretch.waiting.remove(&c.id);
            return Some((pre, rate));
        }
        let key = stretch_key(c, ident);
        if let Some(a) = self.stretch.get(&key) {
            self.stretch.waiting.remove(&c.id);
            return Some((a, c.rendered_rate()));
        }
        self.stretch.waiting.insert(c.id, key);
        if !allow_stale && !self.stretch.pending.contains(&key) && !self.stretch.failed.contains_key(&key) {
            self.stretch.submit(StretchJob::of(c, ident, pre.clone()));
        }
        Some((pre, rate))
    }

    /// [`Self::clip_play`] that renders a missing time-stretch now (offline renders,
    /// analysis). Slow for long audio. Falls back to resampling if the stretch fails.
    pub fn clip_audio(&mut self, c: &crate::model::Clip, allow_stale: bool, bpm: f64) -> Option<(Arc<Audio>, f64)> {
        match self.stretch_request(c, allow_stale, bpm)? {
            Ok(x) => Some(x),
            Err(job) => {
                let r = render_stretch(&job);
                let ok = r.is_ok();
                self.put_stretch(job.key, r);
                if ok {
                    self.clip_play(c, allow_stale, bpm)
                } else {
                    Some((job.audio, job.fallback_rate))
                }
            }
        }
    }

    /// What [`Self::clip_audio`] returns if it is ready, else the stretch to render (outside
    /// any lock) and hand back through [`Self::put_stretch`].
    pub fn stretch_request(
        &mut self,
        c: &crate::model::Clip,
        allow_stale: bool,
        bpm: f64,
    ) -> Option<Result<(Arc<Audio>, f64), StretchJob>> {
        let (pre, ident) = self.pre_stretch(c, allow_stale, bpm)?;
        if !c.needs_stretch() {
            return Some(Ok((pre, if c.kind == crate::model::ClipKind::Audio { 1.0 / c.stretch } else { 1.0 })));
        }
        let key = stretch_key(c, ident);
        if let Some(a) = self.stretch.get(&key) {
            return Some(Ok((a, c.rendered_rate())));
        }
        if self.stretch.failed.contains_key(&key) {
            return Some(Ok((pre, 1.0 / c.stretch)));
        }
        Some(Err(StretchJob::of(c, ident, pre)))
    }

    /// Whether this clip's warp render sits in the failed cache (its audio would play
    /// unwarped). Offline paths that cannot fall back honestly (a bounce) refuse instead.
    pub fn warp_render_failed(&mut self, c: &crate::model::Clip, allow_stale: bool, bpm: f64) -> bool {
        if !c.warp_active() {
            return false;
        }
        let Some((_, ident)) = self.pre_stretch(c, allow_stale, bpm) else {
            return false;
        };
        self.stretch.failed.contains_key(&stretch_key(c, ident))
    }

    /// Stores a finished (or failed) stretch render.
    pub fn put_stretch(&mut self, key: StretchKey, r: Result<Arc<Audio>, String>) {
        self.stretch.pending.remove(&key);
        match r {
            Ok(a) => self.stretch.put(key, a),
            Err(e) => {
                log::warn!("time-stretch failed: {e}");
                self.stretch.failed.insert(key, e);
            }
        }
    }

    /// Collects stretches the background renderer finished. True if any did (the timeline
    /// should be rebuilt to play them).
    pub fn poll_stretch(&mut self) -> bool {
        let done: Vec<StretchDone> = match self.stretch.done.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return false,
        };
        let any = !done.is_empty();
        for (k, r) in done {
            self.put_stretch(k, r);
        }
        any
    }

    /// Clips whose time-stretch is being rendered (they play resampled meanwhile), and
    /// clips whose time-stretch failed (they play resampled) with the reason.
    pub fn stretch_status(&self, clips: &[crate::model::Clip]) -> (Vec<u64>, HashMap<u64, String>) {
        let mut busy = vec![];
        let mut failed = HashMap::new();
        for c in clips.iter().filter(|c| c.needs_stretch()) {
            let Some(k) = self.stretch.waiting.get(&c.id) else { continue };
            if k.2 != c.render_ratio().to_bits() || k.3 != c.pitch.to_bits() || k.0 != c.source {
                continue;
            }
            if let Some(e) = self.stretch.failed.get(k) {
                failed.insert(c.id, e.clone());
            } else if self.stretch.pending.contains(k) {
                busy.push(c.id);
            }
        }
        (busy, failed)
    }

    /// Source variant plus pitch edits (cached per clip).
    fn tuned_audio(&mut self, c: &crate::model::Clip, base: Arc<Audio>, allow_stale: bool, bpm: f64) -> Option<Arc<Audio>> {
        let tune = c.tune.as_ref()?;
        let region = tune.reference.as_ref().and_then(|r| self.align_key(c, bpm, r.source)).map(|k| (k.2, k.3));
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (c.source, c.norm, c.rev, region).hash(&mut h);
            serde_json::to_string(tune).unwrap_or_default().hash(&mut h);
            h.finish()
        };
        if let Some((hh, a)) = self.tuned.get(&c.id) {
            if *hh == hash || allow_stale {
                return Some(a.clone());
            }
        }
        let an = self.analysis(c.source, c.norm, c.rev)?;
        let target = tune.reference.as_ref().and_then(|r| self.pitch_target(c, bpm, r));
        let out = Arc::new(crate::tune_render::render(&base, &an, tune, target.as_deref()));
        self.tuned.insert(c.id, (hash, out.clone()));
        Some(out)
    }
}

/// The target for clip `c` from a ready alignment. The note spans are the editor's
/// segmentation when the clip has one, else the analysis'.
pub fn target_for(c: &crate::model::Clip, take: &PitchAnalysis, al: &Alignment, params: &crate::model::RefTune) -> PitchTarget {
    crate::reference::target(take, &note_spans(c, take), al, params)
}

/// The take's notes (seconds of the source): the editor's segmentation, else the analysis'.
pub fn note_spans(c: &crate::model::Clip, take: &PitchAnalysis) -> Vec<(f64, f64)> {
    match c.tune.as_ref().filter(|t| !t.notes.is_empty()) {
        Some(t) => t.notes.iter().map(|n| (n.start, n.end)).collect(),
        None => take.notes.iter().map(|n| (n.start, n.end)).collect(),
    }
}

/// Writes interleaved stereo float to a 32-bit float WAV.
pub fn write_wav(path: &Path, interleaved: &[f32], sr: u32) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let spec = hound::WavSpec { channels: 2, sample_rate: sr, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for &x in interleaved {
        w.write_sample(x).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

/// Quantizes interleaved stereo to signed 24-bit PCM. TPDF is applied once, just before rounding.
pub fn write_wav_pcm24(path: &Path, interleaved: &[f32], sr: u32, dither: bool) -> Result<(), String> {
    write_wav_pcm(path, interleaved, sr, 24, dither)
}

/// Quantizes interleaved stereo to signed 16-bit PCM (CD audio). TPDF is applied once, just
/// before rounding; full scale is clipped to the 16-bit limits.
pub fn write_wav_pcm16(path: &Path, interleaved: &[f32], sr: u32, dither: bool) -> Result<(), String> {
    write_wav_pcm(path, interleaved, sr, 16, dither)
}

/// Signed PCM WAV of `bits` (16 or 24): ±1 LSB TPDF dither when `dither`, a fresh noise sequence
/// per file, non-finite samples written as silence.
fn write_wav_pcm(path: &Path, interleaved: &[f32], sr: u32, bits: u16, dither: bool) -> Result<(), String> {
    use std::hash::{BuildHasher, RandomState};

    if bits != 16 && bits != 24 {
        return Err("PCM WAV must be 16 or 24 bits".into());
    }
    if !interleaved.len().is_multiple_of(2) {
        return Err("stereo WAV needs complete frames".into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let spec = hound::WavSpec { channels: 2, sample_rate: sr, bits_per_sample: bits, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    // Give each file its own sequence so stems don't sum correlated dither noise.
    let mut noise = tpdf((RandomState::new().hash_one(path) as u32).max(1));
    let scale = f64::from(1u32 << (bits - 1));
    for &x in interleaved {
        let sample = if x.is_finite() { f64::from(x) } else { 0.0 };
        let d = if dither { f64::from(noise()) } else { 0.0 };
        let pcm = (sample * scale + d).round().clamp(-scale, scale - 1.0);
        if bits == 16 {
            writer.write_sample(pcm as i16).map_err(|e| e.to_string())?;
        } else {
            writer.write_sample(pcm as i32).map_err(|e| e.to_string())?;
        }
    }
    writer.finalize().map_err(|e| e.to_string())
}

fn tpdf(mut state: u32) -> impl FnMut() -> f32 {
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    };
    move || uniform() - uniform()
}

/// Float stereo → 16-bit with TPDF dither (±1 LSB triangular) and hard clip protection.
pub fn to_i16_dithered(interleaved: &[f32]) -> Vec<i16> {
    let mut noise = tpdf(0x9E37_79B9);
    interleaved
        .iter()
        .map(|&x| {
            let x = if x.is_finite() { x.clamp(-1.0, 1.0) } else { 0.0 };
            let d = noise();
            (x * 32767.0 + d).round().clamp(-32768.0, 32767.0) as i16
        })
        .collect()
}

/// Encodes interleaved stereo float to a CBR MP3 (LAME) with an optional ID3v2 title.
/// `kbps` must be one of 128, 192, 256, 320; `sr` 44100 or 48000.
pub fn write_mp3(path: &Path, interleaved: &[f32], sr: u32, kbps: u32, title: Option<&str>) -> Result<(), String> {
    use mp3lame_encoder::{Bitrate, Builder, FlushGap, Id3Tag, InterleavedPcm, Mode, Quality};
    let brate = match kbps {
        128 => Bitrate::Kbps128,
        192 => Bitrate::Kbps192,
        256 => Bitrate::Kbps256,
        320 => Bitrate::Kbps320,
        _ => return Err("mp3 bitrate must be 128, 192, 256 or 320 kbps".into()),
    };
    if !(sr == 44_100 || sr == 48_000) {
        return Err("mp3 sample rate must be 44100 or 48000".into());
    }
    let mut b = Builder::new().ok_or("mp3 encoder unavailable")?;
    b.set_num_channels(2).map_err(|e| format!("mp3: {e:?}"))?;
    b.set_sample_rate(sr).map_err(|e| format!("mp3: {e:?}"))?;
    b.set_brate(brate).map_err(|e| format!("mp3: {e:?}"))?;
    b.set_mode(Mode::JointStereo).map_err(|e| format!("mp3: {e:?}"))?;
    b.set_quality(Quality::Best).map_err(|e| format!("mp3: {e:?}"))?;
    b.set_to_write_vbr_tag(true).map_err(|e| format!("mp3: {e:?}"))?;
    if let Some(t) = title.filter(|t| !t.is_empty()) {
        let t = t.as_bytes();
        b.set_id3_tag(Id3Tag { title: t, artist: b"", album: b"", album_art: b"", year: b"", comment: b"" })
            .map_err(|e| format!("mp3: {e:?}"))?;
    }
    let mut enc = b.build().map_err(|e| format!("mp3: {e:?}"))?;
    let pcm = to_i16_dithered(interleaved);
    let mut out: Vec<u8> = Vec::with_capacity(pcm.len() / 2 + 16_384);
    // The ID3v2 tag has to lead the stream; LAME emits it with the first encode call.
    for chunk in pcm.chunks(2 * 8192) {
        out.reserve(chunk.len() * 5 / 8 + 7200);
        enc.encode_to_vec(InterleavedPcm(chunk), &mut out).map_err(|e| format!("mp3: {e:?}"))?;
    }
    out.reserve(7200);
    enc.flush_to_vec::<FlushGap>(&mut out).map_err(|e| format!("mp3: {e:?}"))?;
    // Replace the reserved Info frame with the final frame count and encoder delay/padding.
    // Decoders that read it recover the original bounce length and alignment.
    let mut tag = Vec::with_capacity(enc.lame_tag_size());
    enc.lame_tag_encode_to_vec(&mut tag).ok_or("mp3: cannot write the seek and padding tag")?;
    let tag_start = enc.id3v2_tag_size();
    let tag_frame = out.get_mut(tag_start..tag_start + tag.len()).ok_or("mp3: missing reserved tag frame")?;
    tag_frame.copy_from_slice(&tag);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, out).map_err(|e| e.to_string())
}

/// Lossless FLAC of interleaved stereo float at `bits` (16 or 24). Optional ±1 LSB TPDF
/// dither at the quantization depth, a fresh noise sequence per file, non-finite samples
/// written as silence — the same quantization law as the PCM WAV writers.
pub fn write_flac(path: &Path, interleaved: &[f32], sr: u32, bits: u16, dither: bool) -> Result<(), String> {
    use flacenc::component::BitRepr as _;
    use flacenc::error::Verify as _;
    use std::hash::{BuildHasher, RandomState};

    if bits != 16 && bits != 24 {
        return Err("FLAC bit depth must be 16 or 24".into());
    }
    if !interleaved.len().is_multiple_of(2) {
        return Err("stereo FLAC needs complete frames".into());
    }
    if interleaved.is_empty() {
        return Err("FLAC export needs audio".into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let scale = f64::from(1u32 << (bits - 1));
    let mut noise = tpdf((RandomState::new().hash_one(path) as u32).max(1));
    let mut samples = Vec::with_capacity(interleaved.len());
    for &x in interleaved {
        let sample = if x.is_finite() { f64::from(x) } else { 0.0 };
        let d = if dither { f64::from(noise()) } else { 0.0 };
        let pcm = (sample * scale + d).round().clamp(-scale, scale - 1.0);
        samples.push(pcm as i32);
    }
    let config = flacenc::config::Encoder::default().into_verified().map_err(|e| format!("encoder settings: {e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(&samples, 2, usize::from(bits), sr as usize);
    let mut stream =
        flacenc::encode_with_fixed_block_size(&config, source, config.block_size).map_err(|e| format!("FLAC encoding failed: {e:?}"))?;
    // flacenc counts the short last block in the minimum block size. The format excludes
    // that, and symphonia (the app's decoder) refuses such a file, so this fixed-block
    // stream says min = max as it should.
    let max_block = stream.stream_info().max_block_size();
    stream.stream_info_mut().set_block_sizes(max_block, max_block).map_err(|e| format!("FLAC header: {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("FLAC writing failed: {e:?}"))?;
    std::fs::write(path, sink.as_slice()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn wave_draws_a_short_sample_at_the_screen_resolution() {
        // a 30 ms click at 48 kHz: 3 overview pairs, but every column of the sampler is its own
        let frames = 1440;
        let mut d = vec![0f32; frames * 2];
        for f in 0..frames {
            let v = (f as f32 / 20.0).sin() * (1.0 - f as f32 / frames as f32);
            d[f * 2] = v;
            d[f * 2 + 1] = v * 0.5;
        }
        let a = Audio::from_stereo(d.clone(), 48_000, 2);
        assert_eq!(a.peaks.len() / 2, 3);
        let w = a.wave(480);
        assert_eq!(w.len(), 960);
        // each column covers exactly its 3 frames, padding excluded
        for b in [0usize, 100, 479] {
            let s = &d[b * 6..b * 6 + 6];
            assert_eq!(w[b * 2], s.iter().cloned().fold(0f32, f32::min));
            assert_eq!(w[b * 2 + 1], s.iter().cloned().fold(0f32, f32::max));
        }
        // the decay reads left to right
        assert!(w[1] > w[959]);
    }

    #[test]
    fn wave_with_more_columns_than_frames_repeats_samples_and_is_bounded() {
        let a = Audio::from_stereo(vec![0.5, 0.5, -0.5, -0.5], 48_000, 1);
        let w = a.wave(4);
        assert_eq!(w, vec![0.0, 0.5, 0.0, 0.5, -0.5, 0.0, -0.5, 0.0]);
        assert_eq!(a.wave(1_000_000).len(), MAX_WAVE_BINS * 2);
        assert_eq!(a.wave(0).len(), 2);
        assert_eq!(Audio::from_stereo(vec![], 48_000, 1).wave(3), vec![0.0; 6]);
    }

    use super::*;

    fn audio(frames: usize) -> Arc<Audio> {
        Arc::new(Audio::from_stereo(vec![0.0; frames * 2], 48000, 2))
    }

    #[test]
    fn the_parked_cache_drops_the_oldest_first_under_its_budget() {
        let mut s = SourceStore::default();
        let one = audio(2).data.len() * 4;
        for k in 0..4 {
            s.park(1, &format!("p{k}"), audio(2));
        }
        assert_eq!(s.parked.len(), 4);
        s.park_under(one * 2); // the two oldest go, the two newest stay
        assert_eq!(s.parked.len(), 2);
        assert!(s.parked.contains_key(&(1, "p2".into())) && s.parked.contains_key(&(1, "p3".into())));
        // one entry survives even when it alone is over the budget
        s.park_under(0);
        assert_eq!(s.parked.len(), 1);
    }

    #[test]
    fn gc_drops_only_what_no_history_can_reach() {
        let mut s = SourceStore::default();
        s.insert(1, audio(8));
        s.insert(2, audio(8));
        s.variant(1, true, false).unwrap();
        s.origin.insert(2, "old".into());
        s.audio.insert(3, audio(8)); // a source the project let go of long ago
        s.tuned.insert(77, (0, audio(8)));
        let sources: HashSet<u64> = [1, 2].into_iter().collect();
        let clips: HashSet<u64> = [77].into_iter().collect();
        s.gc(&sources, &clips);
        assert!(s.get(1).is_some() && s.get(2).is_some());
        assert!(s.get(3).is_none(), "audio of a source nothing references goes");
        assert!(s.variant(1, true, false).is_some(), "variants of a reachable source stay");
        assert_eq!(s.tuned.len(), 1);
        // a reachable source's relink parking survives; unreachable parking goes with it
        s.audio.insert(2, audio(8));
        s.park(2, "p", audio(8));
        s.park(3, "p", audio(8));
        s.gc(&sources, &clips);
        assert!(s.parked.contains_key(&(2, "p".into())));
        assert!(!s.parked.contains_key(&(3, "p".into())));
    }

    #[test]
    fn an_entry_over_the_whole_budget_is_not_parked() {
        let mut s = SourceStore { park_cap: 256, ..Default::default() };
        s.park(1, "small", audio(2));
        // it alone is over the budget: parking it would evict the small one and still not fit
        s.park(1, "big", audio(64));
        assert_eq!(s.parked.len(), 1);
        assert!(s.parked.contains_key(&(1, "small".into())));
    }

    #[test]
    fn parking_bytes_stay_true_over_churn_gc_and_restores() {
        let mut s = SourceStore::default();
        s.insert(1, audio(8));
        s.relink(1, "a", "b", audio(8));
        for _ in 0..25 {
            s.relink(1, "b", "a", audio(8)); // undo direction: restores (1, "a") from the parking
            s.relink(1, "a", "b", audio(8));
        }
        let sum = || s.parked.values().map(|(_, a)| a.data.len() * 4).sum::<usize>();
        assert_eq!(s.parked_bytes, sum(), "every removal path must debit the bytes it freed");
        s.gc(&HashSet::from([7u64]), &HashSet::new()); // the source goes: its parking is freed
        assert_eq!(s.parked_bytes, 0);
        assert!(s.parked.is_empty());
    }

    #[test]
    fn reconcile_restores_from_parking_and_names_what_aged_out() {
        let mut s = SourceStore::default();
        let src = |path: &str| crate::model::Source {
            id: 1,
            name: "x".into(),
            color: "#fff".into(),
            path: path.into(),
            dur: 1.0,
            sr: 48000,
            ch: 2,
            peak_db: 0.0,
        };
        s.insert(1, audio(8));
        s.relink(1, "a", "b", audio(8));
        // the parked copy of "a" is there: the undo restores it without a re-decode
        let need = s.reconcile(&[src("a")]);
        assert_eq!(need, vec![]);
        assert!(s.get(1).is_some());
        // again, but this time the parked copy aged out: the source is unloaded and the
        // caller is told which file to decode again
        s.relink(1, "a", "b", audio(8));
        s.unpark(&(1, "a".into()));
        let need = s.reconcile(&[src("a")]);
        assert_eq!(need, vec![(1, "a".to_string())]);
        assert!(s.get(1).is_none(), "no parked copy: silent until the caller adopts a re-decode");
        let adopted = s.adopt(1, Ok(Audio::from_stereo(vec![0.0; 16], 48000, 2)));
        assert!(adopted.is_ok() && s.get(1).is_some());
        let adopted = s.adopt(1, Err("gone".into()));
        assert_eq!(adopted.unwrap_err(), "gone");
        assert!(s.get(1).is_none());
    }
}

//! The library's sample analysis (`wave_engine::sample_info`: loop or one-shot, tempo, key,
//! fingerprint), done in the background and remembered on disk.
//!
//! The browser asks for the files of the lists it shows; what is cached and still current
//! answers at once, the rest is queued, newest request first, and analysed by a few
//! low-count worker threads that report in batches (`library-analysis`). An entry is current
//! while its file has the same size and modification time and the analysis the same
//! [`wave_engine::sample_info::VERSION`]; anything else is analysed again. The cache keeps at
//! most [`CAP`] files (the least recently asked for go first) and is written when the queue
//! runs dry.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use wave_engine::sample_info::{self, SampleInfo};

/// Most files the cache remembers.
const CAP: usize = 100_000;
const CACHE_VERSION: u32 = sample_info::VERSION + 1;
/// Files bigger than this are not decoded for analysis (an album rip, a long recording).
const MAX_BYTES: u64 = 200 * 1024 * 1024;
/// Finished analyses wait at most this long before they are reported.
const BATCH_MS: u128 = 200;

/// One file's answer: what it is, or why it could not be analysed.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Analyzed {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<SampleInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A progress report: the files just analysed and how many are still waiting.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub items: Vec<Analyzed>,
    pub pending: usize,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    size: u64,
    mtime: i128,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    info: Option<SampleInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// When it was last asked for (a counter): the least recent go first past the cap.
    #[serde(default)]
    used: u64,
}

#[derive(Serialize, Deserialize)]
struct Disk {
    version: u32,
    entries: HashMap<String, Entry>,
}

type Analyze = dyn Fn(&Path) -> Result<SampleInfo, String> + Send + Sync;
type Emit = Arc<dyn Fn(Batch) + Send + Sync>;

#[derive(Default)]
struct State {
    loaded: bool,
    cache: HashMap<String, Entry>,
    queue: VecDeque<String>,
    queued: HashSet<String>,
    /// Analysed, not reported yet.
    out: Vec<Analyzed>,
    last_emit: Option<Instant>,
    workers: usize,
    dirty: bool,
    clock: u64,
    emit: Option<Emit>,
}

pub struct Index {
    file: Option<PathBuf>,
    analyze: Arc<Analyze>,
    threads: usize,
    state: Arc<Mutex<State>>,
}

/// Size and full modification time (nanoseconds) of a file, or why it cannot be read.
fn stamp(path: &Path) -> Result<(u64, i128), String> {
    let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let modified = m.modified().map_err(|e| e.to_string())?;
    let mtime = match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    };
    Ok((m.len(), mtime))
}

/// Decodes a file and analyses it.
pub fn analyze_file(path: &Path) -> Result<SampleInfo, String> {
    let a = wave_engine::sources::Audio::load(path)?;
    Ok(sample_info::analyze(&a, path))
}

impl Index {
    /// The app's index: cached next to the settings, a worker per four cores (one to three).
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let file = wave_engine::engine::scratch_dir().parent().map(|d| d.join("sample-analysis.json"));
        Self::with(file, Arc::new(analyze_file), (cores / 4).clamp(1, 3))
    }

    pub fn with(file: Option<PathBuf>, analyze: Arc<Analyze>, threads: usize) -> Self {
        Self { file, analyze, threads: threads.max(1), state: Arc::default() }
    }

    fn load(&self, s: &mut State) {
        if s.loaded {
            return;
        }
        s.loaded = true;
        let Some(f) = &self.file else { return };
        let Ok(text) = std::fs::read_to_string(f) else { return };
        // another analysis version (or a damaged file) is simply forgotten: everything is redone
        if let Ok(d) = serde_json::from_str::<Disk>(&text) {
            if d.version == CACHE_VERSION {
                s.clock = d.entries.values().map(|e| e.used).max().unwrap_or(0);
                s.cache = d.entries;
            }
        }
    }

    /// The files' current answers, and the rest queued (reported through `emit` as they finish).
    pub fn request(&self, paths: &[String], emit: Emit) -> Vec<Analyzed> {
        // stat outside the lock: a slow network folder must not hold up the workers
        let stamps: Vec<_> = paths.iter().map(|p| stamp(Path::new(p))).collect();
        let mut s = self.state.lock();
        self.load(&mut s);
        s.emit = Some(emit);
        s.clock += 1;
        let now = s.clock;
        let mut ready = vec![];
        let mut fresh = vec![];
        for (p, st) in paths.iter().zip(stamps) {
            match st {
                Err(e) => ready.push(Analyzed { path: p.clone(), info: None, error: Some(e) }),
                Ok((size, mtime)) => match s.cache.get_mut(p) {
                    Some(e) if e.size == size && e.mtime == mtime => {
                        e.used = now;
                        ready.push(Analyzed { path: p.clone(), info: e.info.clone(), error: e.error.clone() });
                    }
                    _ if size > MAX_BYTES => {
                        ready.push(Analyzed { path: p.clone(), info: None, error: Some("too long to analyse".into()) })
                    }
                    _ => fresh.push(p.clone()),
                },
            }
        }
        // the newest request first: it is the list the user is looking at
        for p in fresh.into_iter().rev() {
            if s.queued.contains(&p) {
                if let Some(i) = s.queue.iter().position(|q| *q == p) {
                    s.queue.remove(i);
                } else {
                    continue; // already being analysed
                }
            } else {
                s.queued.insert(p.clone());
            }
            s.queue.push_front(p);
        }
        while s.workers < self.threads && s.workers < s.queue.len() {
            s.workers += 1;
            let (state, analyze, file) = (self.state.clone(), self.analyze.clone(), self.file.clone());
            let spawned =
                std::thread::Builder::new().name("sample-analysis".into()).spawn(move || work(&state, &*analyze, file.as_deref()));
            if spawned.is_err() {
                s.workers -= 1;
                break;
            }
        }
        ready
    }

    /// The `n` files among `among` (with current answers) that sound most like `path`.
    pub fn similar(&self, path: &str, among: &[String], n: usize) -> Vec<(String, f32)> {
        let paths: Vec<String> = std::iter::once(path.to_string()).chain(among.iter().cloned()).collect();
        let stamps: Vec<_> = paths.iter().map(|p| stamp(Path::new(p))).collect();
        let mut s = self.state.lock();
        self.load(&mut s);
        let mut names: Vec<&String> = vec![];
        let mut pool: Vec<&SampleInfo> = vec![];
        let mut query = None;
        let mut seen = HashSet::new();
        for (p, st) in paths.iter().zip(stamps) {
            let Ok((size, mtime)) = st else { continue };
            if !seen.insert(p.as_str()) {
                continue;
            }
            if let Some((k, info)) = s
                .cache
                .get_key_value(p)
                .filter(|(_, e)| e.size == size && e.mtime == mtime)
                .and_then(|(k, e)| e.info.as_ref().map(|i| (k, i)))
            {
                if k.as_str() == path {
                    query = Some(pool.len());
                }
                names.push(k);
                pool.push(info);
            }
        }
        let Some(q) = query else { return vec![] };
        sample_info::similar(q, &pool, n).into_iter().map(|(i, d)| (names[i].clone(), d)).collect()
    }
}

fn work(state: &Mutex<State>, analyze: &Analyze, file: Option<&Path>) {
    loop {
        let next = {
            let mut s = state.lock();
            match s.queue.pop_front() {
                Some(p) => p,
                None => {
                    if s.workers > 1 {
                        s.workers -= 1;
                        return;
                    }
                    let batch = flush(&mut s, true);
                    let save = s.dirty;
                    if batch.is_none() && !save {
                        s.workers -= 1;
                        return;
                    }
                    let disk = save.then(|| {
                        s.dirty = false;
                        trim(&mut s.cache, CAP);
                        serde_json::to_string(&Disk { version: CACHE_VERSION, entries: s.cache.clone() }).ok()
                    });
                    drop(s);
                    if let Some((emit, b)) = batch {
                        emit(b);
                    }
                    if let (Some(f), Some(Some(text))) = (file, disk) {
                        let tmp = f.with_extension("tmp");
                        if std::fs::write(&tmp, text).is_ok() {
                            let _ = std::fs::rename(&tmp, f);
                        }
                    }
                    continue;
                }
            }
        };
        let p = Path::new(&next);
        let st = stamp(p);
        let res = st.clone().and_then(|(size, _)| {
            if size > MAX_BYTES {
                return Err("too long to analyse".into());
            }
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| analyze(p))).unwrap_or_else(|_| Err("the analysis failed".into()))
        });
        let changed = stamp(p) != st;
        let res = if changed { Err("file changed during analysis".into()) } else { res };
        let mut s = state.lock();
        s.queued.remove(&next);
        let (info, error) = match res {
            Ok(i) => (Some(i), None),
            Err(e) => (None, Some(e)),
        };
        if let (false, Ok((size, mtime))) = (changed, st) {
            let used = s.clock;
            s.cache.insert(next.clone(), Entry { size, mtime, info: info.clone(), error: error.clone(), used });
            if s.cache.len() > CAP {
                trim(&mut s.cache, CAP - 1000);
            }
            s.dirty = true;
        }
        s.out.push(Analyzed { path: next, info, error });
        let done = s.queued.is_empty();
        let batch = flush(&mut s, done);
        drop(s);
        if let Some((emit, b)) = batch {
            emit(b);
        }
    }
}

/// The finished analyses to report, when it is time (or `now`).
fn flush(s: &mut State, now: bool) -> Option<(Emit, Batch)> {
    if s.out.is_empty() {
        return None;
    }
    if !now && s.last_emit.is_some_and(|t| t.elapsed().as_millis() < BATCH_MS) {
        return None;
    }
    s.last_emit = Some(Instant::now());
    let emit = s.emit.clone()?;
    Some((emit, Batch { items: std::mem::take(&mut s.out), pending: s.queued.len() }))
}

/// Forgets the least recently asked-for files past `cap`.
fn trim(cache: &mut HashMap<String, Entry>, cap: usize) {
    if cache.len() <= cap {
        return;
    }
    let mut keys: Vec<(u64, String)> = cache.iter().map(|(k, e)| (e.used, k.clone())).collect();
    keys.sort();
    for (_, k) in keys.into_iter().take(cache.len() - cap) {
        cache.remove(&k);
    }
}

#[cfg(test)]
#[path = "sample_index_tests.rs"]
mod tests;

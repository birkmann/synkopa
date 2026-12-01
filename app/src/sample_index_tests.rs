use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use wave_engine::sample_info::SampleKind;

fn info(feat: f32) -> SampleInfo {
    SampleInfo { dur: 1.0, kind: SampleKind::OneShot, tempo: None, key: None, feat: vec![feat; sample_info::FEATURES] }
}

struct Fixture {
    dir: PathBuf,
    calls: Arc<AtomicUsize>,
    batches: Arc<Mutex<Vec<Batch>>>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wave-sample-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir, calls: Arc::default(), batches: Arc::default() }
    }
    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let p = self.dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p.display().to_string()
    }
    /// An index whose "analysis" counts its calls, fails on `bad`, and fingerprints by file size.
    fn index(&self) -> Index {
        let calls = self.calls.clone();
        Index::with(
            Some(self.dir.join("cache.json")),
            Arc::new(move |p: &Path| {
                calls.fetch_add(1, Ordering::SeqCst);
                if p.to_string_lossy().contains("bad") {
                    return Err("cannot decode".into());
                }
                Ok(info(std::fs::metadata(p).unwrap().len() as f32))
            }),
            2,
        )
    }
    fn emit(&self) -> Emit {
        let b = self.batches.clone();
        Arc::new(move |x| b.lock().push(x))
    }
    /// Waits until the index has nothing queued or running and reported everything.
    fn settle(&self, ix: &Index) {
        for _ in 0..500 {
            if ix.state.lock().workers == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the analysis never finished");
    }
    fn reported(&self) -> Vec<Analyzed> {
        self.batches.lock().iter().flat_map(|b| b.items.clone()).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn analyses_in_the_background_and_answers_from_the_cache_next_time() {
    let fx = Fixture::new("cache");
    let a = fx.file("a.wav", b"1");
    let b = fx.file("b.wav", b"22");
    let bad = fx.file("bad.wav", b"333");
    let ix = fx.index();
    // nothing known yet: nothing answers at once, everything is reported
    assert!(ix.request(&[a.clone(), b.clone(), bad.clone()], fx.emit()).is_empty());
    fx.settle(&ix);
    let got = fx.reported();
    assert_eq!(got.len(), 3);
    assert_eq!(got.iter().find(|x| x.path == bad).unwrap().error.as_deref(), Some("cannot decode"));
    assert_eq!(fx.batches.lock().last().unwrap().pending, 0);
    assert_eq!(fx.calls.load(Ordering::SeqCst), 3);
    // asked again: from the cache, failures too, nothing re-analysed
    let again = ix.request(&[a.clone(), b.clone(), bad.clone()], fx.emit());
    assert_eq!(again.len(), 3);
    assert!(again.iter().find(|x| x.path == a).unwrap().info.is_some());
    // a fresh index (the next start) reads the file the queue wrote when it ran dry
    let ix2 = fx.index();
    assert_eq!(ix2.request(&[a.clone(), b.clone()], fx.emit()).len(), 2);
    assert_eq!(fx.calls.load(Ordering::SeqCst), 3);
}

#[test]
fn a_changed_file_or_a_new_analysis_version_is_analysed_again() {
    let fx = Fixture::new("stale");
    let a = fx.file("a.wav", b"1");
    let ix = fx.index();
    ix.request(std::slice::from_ref(&a), fx.emit());
    fx.settle(&ix);
    // the size change alone is enough to invalidate the entry
    fx.file("a.wav", b"4444");
    assert!(ix.request(std::slice::from_ref(&a), fx.emit()).is_empty(), "stale entry is not answered");
    fx.settle(&ix);
    assert_eq!(fx.calls.load(Ordering::SeqCst), 2);
    assert_eq!(fx.reported().last().unwrap().info.as_ref().unwrap().feat[0], 4.0);
    // a cache written by another analysis version is forgotten whole
    let cache = fx.dir.join("cache.json");
    let text = std::fs::read_to_string(&cache).unwrap().replace(&format!("\"version\":{}", CACHE_VERSION), "\"version\":0");
    std::fs::write(&cache, text).unwrap();
    let ix2 = fx.index();
    assert!(ix2.request(std::slice::from_ref(&a), fx.emit()).is_empty());
    fx.settle(&ix2);
    assert_eq!(fx.calls.load(Ordering::SeqCst), 3);
    // a damaged cache file is the same as none
    std::fs::write(&cache, "{not json").unwrap();
    assert!(fx.index().request(std::slice::from_ref(&a), fx.emit()).is_empty());
}

#[test]
fn missing_files_answer_with_an_error_at_once() {
    let fx = Fixture::new("missing");
    let ix = fx.index();
    let gone = fx.dir.join("gone.wav").display().to_string();
    let r = ix.request(std::slice::from_ref(&gone), fx.emit());
    assert_eq!(r.len(), 1);
    assert!(r[0].error.is_some() && r[0].info.is_none());
    assert!(ix.state.lock().queue.is_empty());
}

#[test]
fn similar_ranks_among_the_listed_files_with_answers() {
    let fx = Fixture::new("similar");
    let files: Vec<String> = (1..=5).map(|n| fx.file(&format!("f{n}.wav"), &vec![0u8; n * 10])).collect();
    let ix = fx.index();
    ix.request(&files, fx.emit());
    fx.settle(&ix);
    let near = ix.similar(&files[1], &files, 2);
    let names: Vec<&str> = near.iter().map(|(p, _)| p.as_str()).collect();
    // sizes 10..50: the nearest to 20 are 10 and 30 (tie kept in list order), never itself
    assert_eq!(names, [files[0].as_str(), files[2].as_str()]);
    // an unknown query or pool answers nothing
    assert!(ix.similar("nowhere.wav", &files, 3).is_empty());
}

#[test]
fn the_cache_forgets_the_least_recently_asked_for_past_its_cap() {
    let mut c: HashMap<String, Entry> =
        (0..10).map(|i| (format!("f{i}"), Entry { size: 1, mtime: 1, info: None, error: None, used: i as u64 })).collect();
    trim(&mut c, 4);
    let mut kept: Vec<_> = c.keys().cloned().collect();
    kept.sort();
    assert_eq!(kept, ["f6", "f7", "f8", "f9"]);
}

#[test]
fn similarity_excludes_changed_and_deleted_files() {
    let fx = Fixture::new("similar-stale");
    let a = fx.file("a.wav", b"1");
    let b = fx.file("b.wav", b"22");
    let c = fx.file("c.wav", b"333");
    let ix = fx.index();
    let files = vec![a.clone(), b.clone(), c.clone()];
    ix.request(&files, fx.emit());
    fx.settle(&ix);
    assert_eq!(ix.similar(&a, &files, 2).len(), 2);
    fx.file("b.wav", b"4444");
    std::fs::remove_file(&c).unwrap();
    assert!(ix.similar(&a, &files, 2).is_empty());
    assert!(ix.similar(&b, &files, 2).is_empty());
}

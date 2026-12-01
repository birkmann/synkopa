//! A loop placed with `fit` plays at the song tempo: stretched (pitch kept) from its own tempo,
//! exactly its beats long, following later tempo changes; one-shots and songs with a tempo
//! map are placed as they are.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use wave_engine::*;

const SR: u32 = 44_100;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wave-loopfit-{}-{}", std::process::id(), name));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A drum loop of `beats` at `bpm`: a noise hit on every eighth, louder on the beat.
fn drum_loop(path: &Path, bpm: f64, beats: f64) {
    let n = (beats * 60.0 / bpm * SR as f64).round() as usize;
    let mut x = vec![0f32; n];
    let mut seed = 3u32;
    let eighth = 30.0 / bpm * SR as f64;
    for k in 0..(beats as usize * 2) {
        let at = (k as f64 * eighth) as usize;
        for i in 0..(SR as usize / 20).min(n - at) {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 9) as f32 / (1u32 << 23) as f32 - 0.5;
            x[at + i] += if k % 2 == 0 { 0.9 } else { 0.4 } * noise * (-(i as f32) / 600.0).exp();
        }
    }
    let spec = hound::WavSpec { channels: 1, sample_rate: SR, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for v in x {
        w.write_sample(v).unwrap();
    }
    w.finalize().unwrap();
}

fn engine(bpm: f64) -> Arc<Engine> {
    let e = Engine::new(Project::routed(), Arc::new(NoPlugins));
    e.apply(&[ops::Op::SetBpm { bpm }], false, None).unwrap();
    e
}

#[test]
fn a_dropped_loop_is_stretched_to_the_song_tempo() {
    let d = tmp("fit");
    let named = d.join("Drums 124 bpm.wav");
    drum_loop(&named, 124.0, 8.0);
    let e = engine(128.0);
    let ((_, clips, errors), fitted) = e.import_audio_fit(std::slice::from_ref(&named), Some((0, 4.0)), true, true).unwrap();
    assert!(errors.is_empty());
    assert_eq!(fitted, vec![engine::Fitted { clip_id: clips[0], from: 124.0, to: 128.0 }]);
    let p = e.project();
    let c = p.clips.iter().find(|c| c.id == clips[0]).unwrap();
    assert!((c.stretch - 124.0 / 128.0).abs() < 1e-9, "{}", c.stretch);
    assert!(c.follow_tempo);
    assert_eq!(c.len, 8.0, "exactly the loop's beats");
    assert_eq!(c.start, 4.0);
    // a later tempo change keeps it in time (the clip follows the tempo, not the seconds)
    e.apply(&[ops::Op::SetBpm { bpm: 140.0 }], false, None).unwrap();
    let c = e.project().clips.into_iter().find(|c| c.id == clips[0]).unwrap();
    assert_eq!(c.len, 8.0);
    assert!((c.stretch - 124.0 / 140.0).abs() < 1e-9);
    // one undo step takes the whole drop back
    assert!(e.undo());
    assert!(e.undo());
    assert!(e.project().clips.iter().all(|c| c.id != clips[0]));
}

#[test]
fn half_time_loops_play_at_the_nearest_octave_and_unknown_tempo_stays_unstretched() {
    let d = tmp("octave");
    let slow = d.join("Groove 70.wav");
    drum_loop(&slow, 70.0, 4.0);
    let e = engine(140.0);
    let ((_, clips, _), fitted) = e.import_audio_fit(std::slice::from_ref(&slow), Some((0, 0.0)), true, true).unwrap();
    assert_eq!(fitted.len(), 1);
    let c = e.project().clips.into_iter().find(|c| c.id == clips[0]).unwrap();
    // played as a 140 BPM loop of 8 beats, not slowed to half speed
    assert!((c.stretch - 1.0).abs() < 1e-9 && c.len == 8.0, "stretch {} len {}", c.stretch, c.len);

    // a hit is a one-shot: placed as it is, even with `fit`
    let hit = d.join("Kick.wav");
    drum_loop(&hit, 120.0, 0.5);
    let ((_, clips, _), fitted) = e.import_audio_fit(&[hit], Some((1, 0.0)), true, true).unwrap();
    assert!(fitted.is_empty());
    let c = e.project().clips.into_iter().find(|c| c.id == clips[0]).unwrap();
    assert_eq!(c.stretch, 1.0);
    assert!(!c.follow_tempo);

    // without `fit` (the rack, the CLI's default) nothing changes
    let ((_, clips, _), fitted) = e.import_audio_fit(std::slice::from_ref(&slow), Some((2, 0.0)), true, false).unwrap();
    assert!(fitted.is_empty());
    assert_eq!(e.project().clips.into_iter().find(|c| c.id == clips[0]).unwrap().stretch, 1.0);
}

#[test]
fn a_song_with_a_tempo_map_places_loops_as_they_are() {
    let d = tmp("map");
    let named = d.join("Top 124 bpm.wav");
    drum_loop(&named, 124.0, 8.0);
    let e = engine(128.0);
    let points = vec![model::TempoPoint { beat: 0.0, bpm: 128.0, ramp: false }, model::TempoPoint { beat: 16.0, bpm: 100.0, ramp: false }];
    e.apply(&[ops::Op::SetTempoPoints { points }], false, None).unwrap();
    let ((_, _, _), fitted) = e.import_audio_fit(&[named], Some((0, 0.0)), true, true).unwrap();
    assert!(fitted.is_empty());
}

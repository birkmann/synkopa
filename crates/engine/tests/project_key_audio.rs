//! The song key heard in the audio clips follows a clip's transposition.

use std::path::PathBuf;
use std::sync::Arc;

use wave_engine::*;

const SR: u32 = 44_100;

/// Eight seconds of A minor: i–iv–v–i chords, two seconds each.
fn a_minor(path: &PathBuf) {
    let chords: [&[f32]; 4] =
        [&[220.0, 261.63, 329.63], &[146.83, 220.0, 293.66, 349.23], &[164.81, 246.94, 329.63, 415.30], &[220.0, 261.63, 329.63, 440.0]];
    let spec = hound::WavSpec { channels: 1, sample_rate: SR, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for (c, ch) in chords.iter().enumerate() {
        for i in 0..SR as usize * 2 {
            let t = (c * SR as usize * 2 + i) as f32 / SR as f32;
            let env = (1.0 - (i as f32 / (SR as f32 * 2.0))).max(0.2);
            w.write_sample(ch.iter().map(|f| (std::f32::consts::TAU * f * t).sin()).sum::<f32>() * 0.15 * env).unwrap();
        }
    }
    w.finalize().unwrap();
}

#[test]
fn a_transposed_clip_is_heard_in_its_new_key() {
    let dir = std::env::temp_dir().join(format!("wave-projkey-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("chords.wav");
    a_minor(&wav);
    let e = Engine::new(Project::routed(), Arc::new(NoPlugins));
    let (_, clips, _) = e.import_audio(&[wav], Some((0, 0.0))).unwrap();
    let k = e.project_key();
    assert_eq!(k.suggestion.map(|s| (s.root, s.minor)), Some((9, true)), "{k:?}");
    assert_eq!(k.audio_clips, 1);
    // up two semitones: the clip plays B minor now
    let mut p = e.project();
    p.clips.iter_mut().find(|c| c.id == clips[0]).unwrap().pitch = 2.0;
    e.set_project(p, None, None).unwrap();
    let k = e.project_key();
    assert_eq!(k.suggestion.map(|s| (s.root, s.minor)), Some((11, true)), "{k:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

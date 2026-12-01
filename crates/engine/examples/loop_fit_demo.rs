//! Listening check for loops dropped with `fit`: a 110 BPM song (a kick on every beat) with
//! two standard-library loops at their own tempos (Hat Top 128, Piano Trippy 123 Fm), placed
//! once stretched to the song (`fitted.wav`) and once as they are (`raw.wav`).
//! `cargo run --release -p wave-engine --example loop_fit_demo -- OUT_DIR`

use std::path::PathBuf;
use std::sync::Arc;

use wave_engine::*;

const SR: u32 = 44_100;
const BEATS: f64 = 32.0;

fn render(fit: bool, out: &std::path::Path) {
    let e = Engine::new(Project::routed(), Arc::new(NoPlugins));
    e.apply(&[ops::Op::SetBpm { bpm: 110.0 }], false, None).unwrap();
    let kick = PathBuf::from(factory::lib_path("kick-studio.flac"));
    for b in 0..BEATS as u32 {
        e.import_audio_fit(std::slice::from_ref(&kick), Some((0, b as f64)), true, false).unwrap();
    }
    let hat = PathBuf::from(factory::lib_path("loop-perc-hat-top-128.ogg"));
    let keys = PathBuf::from(factory::lib_path("loop-piano-trippy-123-fmin.ogg"));
    let mut b = 0.0;
    while b < BEATS {
        let ((_, clips, _), fitted) = e.import_audio_fit(std::slice::from_ref(&hat), Some((1, b)), true, fit).unwrap();
        let len = e.project().clips.iter().find(|c| c.id == clips[0]).unwrap().len;
        eprintln!("hat at {b}: {len} beats, fitted {fitted:?}");
        b += len;
    }
    let ((_, clips, _), fitted) = e.import_audio_fit(std::slice::from_ref(&keys), Some((2, 0.0)), true, fit).unwrap();
    eprintln!("keys: {} beats, fitted {fitted:?}", e.project().clips.iter().find(|c| c.id == clips[0]).unwrap().len);
    let audio = e.render(0.0, BEATS, 1.0, SR).unwrap();
    let spec = hound::WavSpec { channels: 2, sample_rate: SR, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(out, spec).unwrap();
    let peak = audio.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-6);
    let g = if peak > 0.89 { 0.89 / peak } else { 1.0 };
    for v in audio {
        w.write_sample(((v * g).clamp(-1.0, 1.0) * 32767.0) as i16).unwrap();
    }
    w.finalize().unwrap();
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&dir).unwrap();
    render(true, &dir.join("fitted.wav"));
    render(false, &dir.join("raw.wav"));
}

//! Listening demos for Bloom (docs/bloom.md):
//! `cargo run -p wave-engine --release --example bloom_demos -- <audio file> <out dir> <key 0-11> <scale 0-4> [bpm] [start s] [seconds]`
//!
//! Writes one MP3 per factory preset: the excerpt dry, 0.5 s of silence, then the excerpt
//! through the preset (at full mix, the song in the given key) with 4 s more for its tail.
//! Prints each preset's level against the dry excerpt and the CPU cost of the heaviest ones.

use std::path::Path;

use wave_engine::catalog::{load_preset, new_fx, param_block_in, presets};
use wave_engine::dsp::create;
use wave_engine::{sources, FxKind, ProcessCtx};

#[allow(clippy::too_many_arguments)]
fn render(fx: &wave_engine::Fx, l: &[f32], r: &[f32], sr: f32, bpm: f64, key: u8, scale: u32, block: usize) -> (Vec<f32>, Vec<f32>, f64) {
    let mut p = create(FxKind::Bloom).unwrap();
    p.prepare(sr, block);
    p.set_params(&param_block_in(fx, Some(key), scale));
    let (mut l, mut r) = (l.to_vec(), r.to_vec());
    let t0 = std::time::Instant::now();
    let mut at = 0usize;
    for (a, b) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
        let ctx = ProcessCtx { sample_rate: sr, bpm, beat: at as f64 * bpm / 60.0 / sr as f64, playing: true };
        p.process(a, b, &ctx);
        at += a.len();
    }
    (l, r, t0.elapsed().as_secs_f64())
}

fn interleave(segs: &[(Vec<f32>, Vec<f32>)], sr: f32) -> Vec<f32> {
    let gap = (sr * 0.5) as usize;
    let mut out = Vec::new();
    for (i, (l, r)) in segs.iter().enumerate() {
        if i > 0 {
            out.extend(std::iter::repeat_n(0.0, gap * 2));
        }
        for (a, b) in l.iter().zip(r) {
            out.push(a.clamp(-1.0, 1.0));
            out.push(b.clamp(-1.0, 1.0));
        }
    }
    out
}

fn slug(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' | 'ż' => 'z',
            c if c.is_ascii_alphanumeric() => c.to_ascii_lowercase(),
            _ => '-',
        })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let src = Path::new(a.get(1).expect("audio file"));
    let out = Path::new(a.get(2).expect("out dir"));
    let key: u8 = a.get(3).and_then(|s| s.parse().ok()).expect("key 0-11");
    let scale: u32 = a.get(4).and_then(|s| s.parse().ok()).expect("scale 0-4");
    let bpm: f64 = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(120.0);
    let start: f64 = a.get(6).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let secs: f64 = a.get(7).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    std::fs::create_dir_all(out).unwrap();
    let d = wave_audio_file::decode_stereo(src, |_| None).expect("decode");
    let sr = d.sample_rate as f32;
    let s0 = (start * d.sample_rate) as usize;
    let n = ((secs * d.sample_rate) as usize).min(d.frames.saturating_sub(s0));
    let (mut l, mut r) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for i in s0..s0 + n {
        l.push(d.data[i * 2]);
        r.push(d.data[i * 2 + 1]);
    }
    let dry = (l.clone(), r.clone());
    let tail = (sr * 4.0) as usize;
    let (mut lt, mut rt) = (l.clone(), r.clone());
    lt.extend(std::iter::repeat_n(0.0, tail));
    rt.extend(std::iter::repeat_n(0.0, tail));
    let rms = |a: &[f32], b: &[f32]| ((a.iter().chain(b).map(|v| v * v).sum::<f32>()) / (a.len() + b.len()).max(1) as f32).sqrt();
    let mut costs = vec![];
    for (i, pr) in presets(FxKind::Bloom).iter().enumerate() {
        let mut fx = new_fx(1, FxKind::Bloom, bpm);
        load_preset(&mut fx, i, bpm);
        let (wl, wr, _) = render(&fx, &lt, &rt, sr, bpm, key, scale, 512);
        let lvl = 20.0 * (rms(&wl[..n], &wr[..n]) / rms(&l, &r)).log10();
        let path = out.join(format!("{:02}-{}.mp3", i, slug(pr.name)));
        sources::write_mp3(&path, &interleave(&[dry.clone(), (wl, wr)], sr), sr as u32, 192, None).unwrap();
        println!("{:>+5.1} dB  {}", lvl, path.display());
        // CPU at 128-sample blocks
        let (_, _, el) = render(&fx, &l, &r, sr, bpm, key, scale, 128);
        costs.push((100.0 * el / (n as f64 / sr as f64), pr.name));
    }
    costs.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (pct, name) in costs.iter().take(4) {
        println!("cpu: {pct:.2} % of one core in real time ({name})");
    }
    println!("cpu: {:.2} % average over all presets", costs.iter().map(|c| c.0).sum::<f64>() / costs.len() as f64);
}

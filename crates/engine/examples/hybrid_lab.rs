//! Measurements and demo renders of the Hybrid's factory presets. They play recordings, so the
//! instruments' kits must be on disk (`node scripts/keys-kits.mjs` fills `target/keys-kits`).
//!   cargo run --release -p wave-engine --example hybrid_lab -- levels <kits folder>
//!   cargo run --release -p wave-engine --example hybrid_lab -- demos <kits folder> <out folder> [preset ...]
//! `levels`: the loudness of each preset's probe note and the `fx_out` that brings it to the
//! target (the synth's: −18 LUFS, pads −19, 12 dB lower for polyphonic patches).
//! `demos`: four bars on each preset (chords and a melody) as WAV.

use std::collections::HashMap;
use std::path::Path;

use wave_engine::keys::{instrument, KeysBank};
use wave_engine::poly::hybrid::{self, Preset};
use wave_engine::poly::params::ix;
use wave_engine::poly::{lab, SynthInst, POLY_HEADROOM};
use wave_engine::synth::Dest;

const SR: f32 = 48000.0;

fn banks(kits: &Path, want: &[&Preset]) -> HashMap<&'static str, KeysBank> {
    let mut out = HashMap::new();
    for p in want {
        if out.contains_key(p.instrument) {
            continue;
        }
        let info = instrument(p.instrument).expect("catalog instrument");
        let dir = kits.join(info.kit);
        if !KeysBank::present(info, &dir) {
            eprintln!("{}: not on disk ({})", info.id, dir.display());
            continue;
        }
        out.insert(p.instrument, KeysBank::load_instrument(info, &dir).unwrap_or_else(|e| panic!("{}: {e}", info.id)));
    }
    out
}

fn run(s: &mut SynthInst, bank: &KeysBank, secs: f32, bpm: f64) -> (Vec<f32>, Vec<f32>) {
    let n = (secs * SR) as usize;
    let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
    let mut i = 0;
    while i < n {
        let m = 64.min(n - i);
        s.render_layered(&mut l[i..i + m], &mut r[i..i + m], bpm, Some(bank));
        i += m;
    }
    (l, r)
}

/// Sustained presets sit lower than struck ones: a held chord of them is as loud as a line of plucks.
fn target(cat: &str) -> f64 {
    match cat {
        "Pads" => -21.0,
        "Flutes" => -20.0,
        _ => -18.0,
    }
}

/// The key a preset is probed at: C4, or the nearest C inside its instrument's range.
fn probe_key(p: &Preset) -> u8 {
    let (lo, hi) = instrument(p.instrument).map_or((0, 127), |i| i.range);
    let mut k = 60u8;
    while k < lo {
        k += 12;
    }
    while k > hi {
        k -= 12;
    }
    k
}

fn levels(kits: &Path) {
    let all: Vec<&Preset> = hybrid::all().iter().collect();
    let banks = banks(kits, &all);
    println!("| preset | category | instrument | LUFS-I | dBTP | trim now | trim suggested |");
    println!("|---|---|---|---|---|---|---|");
    for p in all {
        let Some(bank) = banks.get(p.instrument) else { continue };
        let mut s = SynthInst::new(1, p.patch, SR);
        s.note(0, (2.0 * SR) as u32, probe_key(p), 100.0 / 127.0, Dest::Click);
        let (l, r) = run(&mut s, bank, 4.0, 120.0);
        let (lu, tp) = lab::loudness(&l, &r, SR);
        let now = p.patch[ix::FX_OUT] as f64;
        let hr = if p.patch[ix::V_MODE] == 0.0 { 20.0 * (POLY_HEADROOM as f64).log10() } else { 0.0 };
        let mut delta = target(p.category) + hr - lu;
        if tp + delta > -3.0 + hr {
            delta = -3.0 + hr - tp;
        }
        println!("| {} | {} | {} | {:.1} | {:.1} | {:.1} | {:.1} |", p.name, p.category, p.instrument, lu, tp, now, now + delta);
    }
}

fn write_wav(path: &Path, l: &[f32], r: &[f32]) {
    let data: Vec<u8> =
        l.iter().zip(r).flat_map(|(a, b)| [*a, *b]).flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut h = vec![];
    h.extend(b"RIFF");
    h.extend((36 + data.len() as u32).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend((SR as u32).to_le_bytes());
    h.extend((SR as u32 * 4).to_le_bytes());
    h.extend(4u16.to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data");
    h.extend((data.len() as u32).to_le_bytes());
    h.extend(data);
    std::fs::write(path, h).unwrap();
}

/// Four bars at 100 BPM in A minor (Am F C G): held chords for the pads and keys, a melody of
/// eighths over them, placed in the preset's range.
fn demo(p: &Preset, bank: &KeysBank) -> (Vec<f32>, Vec<f32>) {
    let bpm = 100.0;
    let beat = (60.0 / bpm * SR as f64) as u32;
    let (lo, hi) = instrument(p.instrument).map_or((0, 127), |i| i.range);
    let mut root = 57u8;
    while root < lo.saturating_add(3) {
        root += 12;
    }
    let fit = |k: i32| -> u8 {
        let mut k = k;
        while k > hi as i32 {
            k -= 12;
        }
        while k < lo as i32 {
            k += 12;
        }
        k as u8
    };
    let mut s = SynthInst::new(1, p.patch, SR);
    let chords: [[i32; 3]; 4] = [[0, 3, 7], [-4, 0, 3], [3, 7, 10], [-2, 2, 5]];
    let melody: [[i32; 8]; 4] = [
        [12, 15, 19, 15, 12, 15, 19, 22],
        [20, 19, 15, 12, 15, 12, 8, 12],
        [15, 19, 22, 19, 24, 22, 19, 15],
        [14, 17, 19, 22, 19, 17, 14, 10],
    ];
    let plucked = matches!(p.category, "Bells" | "Plucks");
    for bar in 0..4u32 {
        let v = 0.55 + 0.1 * bar as f32;
        if !plucked || bar % 2 == 0 {
            for iv in chords[bar as usize] {
                s.note(bar * 4 * beat, beat * 4 - beat / 8, fit(root as i32 + iv), v, Dest::Click);
            }
        }
        if p.category != "Pads" {
            for (j, iv) in melody[bar as usize].iter().enumerate() {
                let accent = if j % 2 == 0 { 0.12 } else { 0.0 };
                s.note(
                    bar * 4 * beat + j as u32 * beat / 2,
                    beat / 2 - beat / 16,
                    fit(root as i32 + iv),
                    (v + 0.1 + accent).min(1.0),
                    Dest::Click,
                );
            }
        }
    }
    run(&mut s, bank, 16.0 * 60.0 / bpm as f32 + 3.0, bpm)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("levels") => levels(Path::new(&a[1])),
        Some("demos") => {
            let out = Path::new(&a[2]);
            std::fs::create_dir_all(out).unwrap();
            let want: Vec<&Preset> = hybrid::all().iter().filter(|p| a.len() < 4 || a[3..].iter().any(|n| n == p.name)).collect();
            let banks = banks(Path::new(&a[1]), &want);
            for p in want {
                let Some(bank) = banks.get(p.instrument) else { continue };
                let (l, r) = demo(p, bank);
                let pk = l.iter().chain(&r).fold(0f32, |m, v| m.max(v.abs()));
                println!("{:<16} {:<14} peak {:>6.1} dBFS", p.name, p.instrument, 20.0 * pk.log10());
                write_wav(&out.join(format!("{}.wav", p.name.to_lowercase().replace(' ', "-"))), &l, &r);
            }
        }
        _ => eprintln!("hybrid_lab levels <kits> | demos <kits> <out> [preset ...]"),
    }
}

//! When each layer of a Hybrid preset starts: the recording alone and the oscillators alone, per key.
//!   cargo run --release -p wave-engine --example hybrid_probe -- <kits folder> <preset> [velocity 0..1]
//! Prints, for each, the time its level first passes −30 dB, −12 dB and −3 dB of its own peak.

use std::path::Path;

use wave_engine::keys::{instrument, KeysBank};
use wave_engine::poly::hybrid;
use wave_engine::poly::params::ix;
use wave_engine::poly::SynthInst;
use wave_engine::synth::Dest;

const SR: f32 = 48000.0;

fn render(patch: &wave_engine::poly::Patch, bank: &KeysBank, key: u8, vel: f32) -> Vec<f32> {
    let mut p = *patch;
    // dry: the effects smear the onset
    for i in [ix::FX_CHORUS, ix::FX_DELAY, ix::FX_REVERB, ix::FX_DRIVE] {
        p[i] = 0.0;
    }
    let mut s = SynthInst::new(1, p, SR);
    s.note(0, SR as u32, key, vel, Dest::Click);
    let n = SR as usize;
    let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
    let mut i = 0;
    while i < n {
        let m = 64.min(n - i);
        s.render_layered(&mut l[i..i + m], &mut r[i..i + m], 120.0, Some(bank));
        i += m;
    }
    l
}

fn times(x: &[f32]) -> String {
    let pk = x.iter().fold(0f32, |m, v| m.max(v.abs()));
    if pk < 1e-6 {
        return "silent".into();
    }
    let at = |db: f32| x.iter().position(|v| v.abs() >= pk * 10f32.powf(db / 20.0)).unwrap_or(0) as f32 / SR * 1000.0;
    format!(
        "-30 dB {:>6.1} ms   -12 dB {:>6.1} ms   -3 dB {:>6.1} ms   peak {:>6.1} dBFS",
        at(-30.0),
        at(-12.0),
        at(-3.0),
        20.0 * pk.log10()
    )
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let p = hybrid::by_name(&a[1]).expect("preset");
    let vel: f32 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.7);
    let info = instrument(p.instrument).unwrap();
    let bank = KeysBank::load_instrument(info, &Path::new(&a[0]).join(info.kit)).unwrap();
    for key in [48u8, 60, 72, 84] {
        if key < info.range.0 || key > info.range.1 {
            continue;
        }
        let mut layer = p.patch;
        for i in [ix::O1_LEVEL, ix::O2_LEVEL, ix::SUB_LEVEL, ix::NOISE_LEVEL] {
            layer[i] = 0.0;
        }
        let mut osc = p.patch;
        osc[ix::SMP_LEVEL] = 0.0;
        println!("key {key}  recording   {}", times(&render(&layer, &bank, key, vel)));
        println!("key {key}  oscillators {}", times(&render(&osc, &bank, key, vel)));
    }
}

use super::*;
use crate::model::FxKind;
use crate::processor::MAX_PARAMS;
use std::f32::consts::TAU;

fn defs() -> &'static [crate::catalog::ParamDef] {
    crate::catalog::params(FxKind::Bloom)
}

/// Parameter values: the catalog defaults with `kv` on top.
fn values(kv: &[(&str, f32)]) -> [f32; MAX_PARAMS] {
    let mut v = [0.0f32; MAX_PARAMS];
    for (i, d) in defs().iter().enumerate() {
        v[i] = d.def as f32;
    }
    for (k, x) in kv {
        let i = defs().iter().position(|d| d.id == *k).unwrap_or_else(|| panic!("no param {k}"));
        v[i] = *x;
    }
    v
}

/// Runs stereo `x` through Bloom in blocks of `block`, the song playing at 120 BPM from beat 0.
fn run_with(v: [f32; MAX_PARAMS], xl: &[f32], xr: &[f32], sr: f32, block: usize) -> (Vec<f32>, Vec<f32>) {
    let mut p = Bloom::default();
    p.prepare(sr, block);
    p.set_params(&ParamBlock { values: v, ..Default::default() });
    let mut l = xl.to_vec();
    let mut r = xr.to_vec();
    let mut at = 0usize;
    for (a, b) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
        let beat = at as f64 * 2.0 / sr as f64;
        let ctx = ProcessCtx { sample_rate: sr, bpm: 120.0, beat, playing: true };
        p.process(a, b, &ctx);
        at += a.len();
    }
    (l, r)
}

fn run(kv: &[(&str, f32)], x: &[f32], sr: f32) -> (Vec<f32>, Vec<f32>) {
    run_with(values(kv), x, x, sr, 256)
}

fn sine(f: f32, amp: f32, sr: f32, n: usize) -> Vec<f32> {
    // f64 phase: an f32 argument this large carries phase noise near −60 dB
    (0..n).map(|i| ((std::f64::consts::TAU * f as f64 * i as f64 / sr as f64).sin() as f32) * amp).collect()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-12).log10()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

/// Deterministic noise.
fn noise(n: usize, seed: u32) -> Vec<f32> {
    let mut r = Rng(seed.max(1));
    (0..n).map(|_| r.bi()).collect()
}

/// Pink-ish noise (Paul Kellet's economy filter) at about −18 dBFS RMS.
fn pink(n: usize) -> Vec<f32> {
    let mut r = Rng(7);
    let (mut b0, mut b1, mut b2) = (0.0f32, 0.0f32, 0.0f32);
    let x: Vec<f32> = (0..n)
        .map(|_| {
            let w = r.bi();
            b0 = 0.99765 * b0 + w * 0.0990460;
            b1 = 0.96300 * b1 + w * 0.2965164;
            b2 = 0.57000 * b2 + w * 1.0526913;
            b0 + b1 + b2 + w * 0.1848
        })
        .collect();
    let g = 0.126 / rms(&x);
    x.into_iter().map(|v| v * g).collect()
}

/// A strummed chord progression (C, Am, F, G), one chord per second: each string a decaying
/// harmonic tone with a pick noise burst, strummed 12 ms apart. About −18 dBFS RMS.
fn chords(sr: f32, secs: f32) -> Vec<f32> {
    let prog: [[f32; 4]; 4] = [[48.0, 55.0, 60.0, 64.0], [45.0, 52.0, 57.0, 60.0], [41.0, 48.0, 53.0, 57.0], [43.0, 50.0, 55.0, 59.0]];
    let n = (secs * sr) as usize;
    let mut x = vec![0.0f32; n];
    let mut rng = Rng(99);
    let mut t0 = 0usize;
    let mut c = 0;
    while t0 < n {
        for (s, &m) in prog[c % 4].iter().enumerate() {
            let f = 440.0 * 2f32.powf((m - 69.0) / 12.0);
            let start = t0 + (s as f32 * 0.012 * sr) as usize;
            for i in 0..(sr as usize) {
                let k = start + i;
                if k >= n {
                    break;
                }
                let t = i as f32 / sr;
                let mut v = 0.0;
                for h in 1..8 {
                    v += (TAU * f * h as f32 * t).sin() * (-t * (1.5 + h as f32 * 0.8)).exp() / h as f32;
                }
                if i < (0.004 * sr) as usize {
                    v += rng.bi() * 0.3 * (1.0 - i as f32 / (0.004 * sr));
                }
                x[k] += v * 0.12;
            }
        }
        t0 += sr as usize;
        c += 1;
    }
    let g = 0.126 / rms(&x);
    x.into_iter().map(|v| v * g).collect()
}

/// Magnitude spectrum (Hann-windowed DFT at the given frequencies).
fn level_at(x: &[f32], sr: f32, f: f32) -> f32 {
    let n = x.len();
    let (mut re, mut im, mut wsum) = (0.0f64, 0.0f64, 0.0f64);
    for (i, &v) in x.iter().enumerate() {
        let w = 0.5 - 0.5 * (TAU as f64 * i as f64 / n as f64).cos();
        let ph = TAU as f64 * f as f64 * i as f64 / sr as f64;
        re += v as f64 * w * ph.cos();
        im += v as f64 * w * ph.sin();
        wsum += w;
    }
    (2.0 * (re * re + im * im).sqrt() / wsum) as f32
}

/// Grains alone, nothing after them: (left) bus output for `x`.
fn grains_only(e: &Eff, x: &[f32], sr: f32) -> Vec<f32> {
    let mut g = Grains::new();
    g.prepare(sr);
    let norm = Grains::norm_target(e, 120.0);
    let mut next = 0.0f64;
    let mut out = Vec::with_capacity(x.len());
    let mut rng = Rng(3);
    for &v in x {
        g.record([v, v], 0.0);
        next -= 1.0;
        if next <= 0.0 {
            next += (sr / e.g_rate * (1.0 + 0.2 * rng.bi())) as f64;
            g.spawn(e, sr, 0.0, 0.0);
        }
        out.push(g.play()[0] * norm);
    }
    out
}

// ---------------------------------------------------------------------------------------------

#[test]
fn parameter_list_matches_the_dsp() {
    assert_eq!(defs().len(), idx::COUNT);
    const { assert!(idx::COUNT <= MAX_PARAMS) };
    let id = |i: usize| defs()[i].id;
    assert_eq!(
        (id(idx::ROUTE), id(idx::G_HOLD), id(idx::R_KEY), id(idx::S_DAMP), id(idx::M_SPACE), id(idx::HIGHCUT)),
        ("route", "ghold", "rkey", "sdamp", "space", "highcut")
    );
}

#[test]
fn macros_at_zero_leave_the_preset_alone_and_move_the_right_way() {
    let base = effective(&values(&[("gdens", 8.0)]));
    assert!((base.g_rate - 8.0).abs() < 1e-4 && (base.r_decay - 1.5).abs() < 1e-4 && (base.s_fb - 0.75).abs() < 1e-4);
    let dense = effective(&values(&[("gdens", 8.0), ("density", 100.0)]));
    assert!(dense.g_rate > base.g_rate * 3.9 && dense.r_decay > base.r_decay * 2.9 && dense.g_fb > base.g_fb);
    let pitch = effective(&values(&[("pitch", 100.0)]));
    assert!(pitch.g_pspray > base.g_pspray && pitch.s_amt > base.s_amt && pitch.r_bright > base.r_bright);
    let still = effective(&values(&[("motion", -100.0)]));
    assert!(still.g_spray < base.g_spray && still.g_rev < base.g_rev && still.drift == 0.0);
    let wide = effective(&values(&[("space", 100.0)]));
    assert!(wide.s_mix > base.s_mix && wide.s_fb > base.s_fb && wide.s_fb <= 0.98 && wide.s_diff >= base.s_diff);
    // a synced grain rate steps by whole divisions
    let synced = effective(&values(&[("gsync", 2.0), ("density", 100.0)]));
    assert_eq!(synced.g_beats, 0.0625);
}

#[test]
fn voicings_follow_key_and_scale() {
    let mut n = [0u8; 16];
    let k = voicing_notes(0, 1, 1, &mut n); // C major triad
    assert_eq!(&n[..k], &[48, 52, 55, 60, 64, 67]);
    let k = voicing_notes(9, 2, 1, &mut n); // A minor triad
    assert_eq!(&n[..k], &[57, 60, 64, 69, 72, 76]);
    let k = voicing_notes(2, 1, 2, &mut n); // D major scale, one octave from D4
    assert_eq!(&n[..k], &[62, 64, 66, 67, 69, 71, 73]);
    let k = voicing_notes(-1, 1, 2, &mut n); // no song key: chromatic from C4
    assert_eq!(k, 12);
    let k = voicing_notes(7, 1, 0, &mut n); // G fifths
    assert_eq!(&n[..k], &[55, 62, 67, 74, 79]);
}

#[test]
fn partials_morph_from_string_to_bell_to_bar() {
    assert!((partial_ratio(1, 0.0) - 2.0).abs() < 1e-5, "a flexible string is harmonic");
    for h in [0.0, 0.2, 0.4, 0.6, 0.9, 1.0] {
        assert!((partial_ratio(0, h) - 1.0).abs() < 1e-6, "the fundamental stays on the note at {h}");
    }
    assert!(partial_ratio(3, 0.4) > 4.05, "a stiff string's partials are stretched");
    assert!((partial_ratio(1, 0.75) - 1.2).abs() < 1e-4, "bell: minor-third tierce");
    assert!((partial_ratio(1, 1.0) - 2.756).abs() < 1e-3, "free bar");
    let e = effective(&values(&[("rvoice", 0.0), ("rinharm", 100.0)]));
    let mut m = [ModeSpec::default(); MAX_MODES];
    let n = plan_modes(&e, 44_100.0, &mut m);
    assert!((10..=MAX_MODES).contains(&n));
    assert!(m[..n].iter().all(|s| s.hz < 0.45 * 44_100.0 && s.t60 > 0.0));
}

#[test]
fn song_key_is_resolved_by_the_engine() {
    let fx = crate::catalog::new_fx(1, FxKind::Bloom, 120.0);
    let pb = crate::catalog::param_block_in(&fx, Some(9), 2);
    let e = effective(&pb.values);
    assert_eq!((e.r_key, e.r_scale), (9, 2), "Song → A minor");
    let pb = crate::catalog::param_block_in(&fx, None, 1);
    assert_eq!(effective(&pb.values).r_key, -1, "no song key: chromatic on C");
    let mut fx2 = fx.clone();
    fx2.params.insert("rkey".into(), 3.0); // D
    fx2.params.insert("rscale".into(), 4.0); // major pentatonic
    let e = effective(&crate::catalog::param_block_in(&fx2, Some(9), 2).values);
    assert_eq!((e.r_key, e.r_scale), (2, 3), "a chosen key wins over the song's");
    // automation writes the raw choice into the block on the audio thread: Song still resolves
    let mut pb = crate::catalog::param_block_in(&fx2, Some(9), 2);
    pb.values[idx::R_KEY] = 0.0;
    pb.values[idx::R_SCALE] = 0.0;
    let e = effective(&pb.values);
    assert_eq!((e.r_key, e.r_scale), (9, 2), "automated back to Song → A minor");
}

/// A reverse grain pitched up two octaves runs away from the write head while the head runs
/// on: over its whole life it must stay inside the ring (never read audio being overwritten).
#[test]
fn long_reverse_grains_never_read_overwritten_audio() {
    let sr = 48_000.0;
    let e = effective(&values(&[("gsize", 800.0), ("gpitch", 24.0), ("gpmode", 3.0), ("gpspray", 0.0), ("grev", 100.0), ("gspray", 4.0)]));
    let mut g = Grains::new();
    g.prepare(sr);
    let ring = (g.mask + 1) as f64;
    // a full record
    for i in 0..g.mask + 1000 {
        g.record([(i as f32 * 0.01).sin(), 0.0], 0.0);
    }
    let mut checked = 0;
    for _ in 0..400 {
        g.voices = [Grain::default(); MAX_GRAINS];
        g.spawn(&e, sr, 1.0, 0.0);
        for v in g.voices.iter().filter(|v| v.on) {
            assert!(v.step < 0.0, "reverse");
            let back = g.w as f64 - v.pos;
            // the head moves len samples while the grain moves |step| · len the other way
            let worst = back + (v.step.abs() + 1.0) * v.len as f64;
            assert!(worst < ring, "grain reaches {worst:.0} samples back, ring {ring}");
            checked += 1;
        }
    }
    assert!(checked > 100, "grains spawned: {checked}");
}

/// +24 st reads a ¼-band copy of the record: an 8 kHz and a 12 kHz tone would land above
/// Nyquist, so nothing may come out (raw Hermite reads alias them back at full level).
#[test]
fn pitched_up_grains_do_not_alias() {
    let sr = 44_100.0;
    let n = (sr * 3.0) as usize;
    let e = effective(&values(&[("gpitch", 24.0), ("gpspray", 0.0), ("gspray", 0.0), ("gsize", 100.0), ("gdens", 20.0)]));
    for f in [8000.0, 12_000.0] {
        let x = sine(f, 0.5, sr, n);
        let y = grains_only(&e, &x, sr);
        let tail = &y[(sr as usize)..];
        let rel = db(rms(tail)) - db(rms(&x));
        assert!(rel < -65.0, "{f} Hz at +24 st: {rel:.1} dB of alias");
    }
    // and the band that should pass does: 1 kHz comes out near 4 kHz
    let x = sine(1000.0, 0.5, sr, n);
    let y = grains_only(&e, &x, sr);
    let tail = &y[(sr as usize)..];
    assert!(level_at(tail, sr, 4000.0) > 0.05, "pitched content passes");
}

/// Voice stealing and the record head: a low sine through crowded, short, pitched, half
/// reversed grains has no clicks (nothing above 8 kHz).
#[test]
fn crowded_grains_do_not_click() {
    let sr = 48_000.0;
    let x = sine(100.0, 0.5, sr, (sr * 3.0) as usize);
    for st in [12.0, -12.0] {
        let e = effective(&values(&[("gpitch", st), ("grev", 50.0), ("gdens", 48.0), ("gsize", 800.0), ("gpspray", 0.0)]));
        let y = grains_only(&e, &x, sr);
        let mut hp = [Biquad::default(); 4];
        for f in &mut hp {
            f.set(sr, 8000.0, std::f32::consts::FRAC_1_SQRT_2, true);
        }
        let hf: Vec<f32> = y.iter().map(|&v| hp.iter_mut().fold(v, |a, f| f.tick(a))).collect();
        let worst = db(peak(&hf[(sr as usize)..]));
        assert!(worst < -60.0, "{st:+} st: peak above 8 kHz {worst:.1} dBFS");
    }
}

/// The bus stays level across densities and sizes that overlap (pink noise in).
#[test]
fn grain_bus_is_normalized() {
    let sr = 44_100.0;
    let x = pink((sr * 4.0) as usize);
    let mut levels = vec![];
    for dens in [4.0, 8.0, 16.0, 32.0] {
        for size in [100.0, 250.0, 500.0] {
            if dens * size / 1000.0 < 0.8 {
                continue;
            }
            let e = effective(&values(&[("gdens", dens), ("gsize", size), ("gspray", 0.5), ("gpspray", 0.0), ("gpitch", 0.0)]));
            let y = grains_only(&e, &x, sr);
            levels.push((dens, size, db(rms(&y[(sr as usize)..]))));
        }
    }
    let ref_db = db(rms(&x));
    for (d, s, l) in &levels {
        assert!((l - ref_db).abs() < 3.0, "density {d}/s, size {s} ms: {:.1} dB vs input", l - ref_db);
    }
}

/// One mode: an impulse rings at its pitch (±0.5 cent) and decays by 60 dB in its T60 (±5 %),
/// at 44.1 and 192 kHz, low and long (where f32 direct-form filters drift).
#[test]
fn resonator_modes_are_in_tune_and_decay_on_time() {
    for sr in [44_100.0f32, 192_000.0] {
        for (hz, t60) in [(130.81f32, 12.0f32), (440.0, 2.0)] {
            let mut m = Mode { state: 1, hz, t60, gain: 1.0, inp: 1.0, ..Mode::default() };
            m.coefs(sr);
            let n = (sr * t60.min(4.0)) as usize;
            let mut y = Vec::with_capacity(n);
            for i in 0..n {
                y.push(m.tick(0, if i == 0 { 1.0 } else { 0.0 }));
            }
            // pitch from zero crossings over the second half
            let a = n / 2;
            let zc: Vec<f64> = (a + 1..n)
                .filter(|&i| y[i - 1] <= 0.0 && y[i] > 0.0)
                .map(|i| (i - 1) as f64 + (-y[i - 1] as f64) / (y[i] as f64 - y[i - 1] as f64))
                .collect();
            let f = (zc.len() - 1) as f64 / (zc[zc.len() - 1] - zc[0]) * sr as f64;
            let cents = 1200.0 * (f / hz as f64).log2();
            assert!(cents.abs() < 0.5, "{hz} Hz at {sr}: {cents:.3} cents");
            // decay rate from the envelope of two windows
            let w = (sr * 0.05) as usize;
            let (p1, p2) = (peak(&y[w..2 * w]), peak(&y[n - 2 * w..n - w]));
            let dt = (n - 3 * w) as f32 / sr;
            let measured = 60.0 * dt / (db(p1) - db(p2));
            assert!((measured / t60 - 1.0).abs() < 0.05, "{hz} Hz at {sr}: T60 {measured:.2} s, want {t60}");
        }
    }
}

/// Changing key under a long, ringing bank (noise in) stays finite and bounded.
#[test]
fn retuning_a_ringing_bank_is_stable() {
    let sr = 48_000.0;
    let mut p = Bloom::default();
    p.prepare(sr, 512);
    let mut v = values(&[("gmix", 0.0), ("smix", 0.0), ("rmix", 100.0), ("rdecay", 12.0), ("rkey", 1.0), ("rscale", 2.0)]);
    p.set_params(&ParamBlock { values: v, ..Default::default() });
    let x = noise((sr * 6.0) as usize, 5);
    let ctx = ProcessCtx { sample_rate: sr, bpm: 120.0, beat: 0.0, playing: false };
    let mut worst = 0.0f32;
    for (k, chunk) in x.chunks(512).enumerate() {
        if k % 40 == 39 {
            // C major ↔ F# minor, voicing cycling
            v[idx::R_KEY] = if v[idx::R_KEY] == 1.0 { 7.0 } else { 1.0 };
            v[idx::R_SCALE] = if v[idx::R_SCALE] == 2.0 { 3.0 } else { 2.0 };
            v[idx::R_VOICE] = ((v[idx::R_VOICE] as i32 + 1) % 3) as f32;
            p.set_params(&ParamBlock { values: v, ..Default::default() });
        }
        let mut l: Vec<f32> = chunk.iter().map(|s| s * 0.25).collect();
        let mut r = l.clone();
        p.process(&mut l, &mut r, &ctx);
        assert!(l.iter().chain(&r).all(|s| s.is_finite()));
        worst = worst.max(peak(&l)).max(peak(&r));
    }
    assert!(worst <= 1.0, "peak {worst}");
}

/// At the highest feedback, octave up and down, a noise burst dies away: no runaway, no DC,
/// never past 0 dBFS.
#[test]
fn shimmer_loop_decays_at_max_feedback() {
    let sr = 44_100.0;
    let n = (sr * 30.0) as usize;
    let mut x = vec![0.0f32; n];
    for (i, s) in noise((sr * 0.1) as usize, 11).into_iter().enumerate() {
        x[i] = s * 0.5;
    }
    for sel in [4.0, 0.0, 6.0] {
        let kv = [
            ("gmix", 0.0),
            ("rmix", 0.0),
            ("smix", 100.0),
            ("spitch", sel),
            ("samt", 100.0),
            ("sfb", 98.0),
            ("sdiff", 90.0),
            ("lowcut", 20.0),
        ];
        let (l, r) = run(&kv, &x, sr);
        assert!(peak(&l).max(peak(&r)) <= 1.0);
        let win = sr as usize * 2;
        let e: Vec<f32> = (0..n / win).map(|k| rms(&l[k * win..(k + 1) * win])).collect();
        // after the first seconds every 2 s window is quieter than the one before
        for k in 3..e.len() {
            assert!(e[k] <= e[k - 1] * 1.05 || e[k] < 1e-5, "interval {sel}: window {k} {:.2e} > {:.2e}", e[k], e[k - 1]);
        }
        assert!(e[e.len() - 1] < e[2] * 0.5, "interval {sel}: the tail decays");
        let dc = l[n / 2..].iter().sum::<f32>() / (n / 2) as f32;
        assert!(db(dc.abs()) < -70.0, "interval {sel}: DC {:.1} dBFS", db(dc.abs()));
    }
}

/// The host's block size changes nothing.
#[test]
fn output_does_not_depend_on_block_size() {
    let sr = 48_000.0;
    let x = chords(sr, 3.0);
    // the Pulse sweeping the colour filter too, and block sizes off the 8- and 32-sample clocks
    let v = values(&[
        ("rmix", 50.0),
        ("gsync", 2.0),
        ("smix", 50.0),
        ("samt", 60.0),
        ("lrate", 2.0),
        ("ldepth", 80.0),
        ("ltarget", 0.0),
        ("fcut", 6000.0),
        ("fres", 40.0),
        ("drive", 30.0),
    ]);
    let (base, _) = run_with(v, &x, &x, sr, 32);
    for block in [33, 100, 128, 512, 2048] {
        let (y, _) = run_with(v, &x, &x, sr, block);
        let diff = base.iter().zip(&y).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(db(diff) < -90.0, "block {block}: residual {:.1} dBFS", db(diff));
    }
}

/// Every factory preset, on a strummed progression: finite, never past 0 dBFS, and within
/// a few dB of the input's level with the ducker off (the leveler holds them together).
#[test]
fn presets_are_clean_and_level_matched() {
    let sr = 44_100.0;
    let x = chords(sr, 8.0);
    let dry = db(rms(&x[(sr as usize * 2)..]));
    let presets = crate::catalog::presets(FxKind::Bloom);
    assert!(presets.len() >= 20);
    for pr in &presets {
        let mut v = values(&[]);
        for (k, val) in &pr.params {
            let i = defs().iter().position(|d| d.id == *k).unwrap_or_else(|| panic!("{}: no param {k}", pr.name));
            v[i] = *val as f32;
        }
        // the ducker lowers the effect on purpose while the input plays: level-match without it
        v[idx::DUCK] = 0.0;
        // as the engine sends it: the song in C major
        v[idx::R_KEY] = if v[idx::R_KEY] < 0.5 { 1.0 } else { v[idx::R_KEY] };
        v[idx::R_SCALE] = if v[idx::R_SCALE] < 0.5 { 2.0 } else { v[idx::R_SCALE] };
        let (l, r) = run_with(v, &x, &x, sr, 512);
        assert!(l.iter().chain(&r).all(|s| s.is_finite()), "{}", pr.name);
        assert!(peak(&l).max(peak(&r)) <= 1.0, "{}: peak {}", pr.name, peak(&l).max(peak(&r)));
        let wet = db(rms(&l[(sr as usize * 2)..]).max(rms(&r[(sr as usize * 2)..])));
        assert!((wet - dry).abs() < 3.0, "{}: {:.1} dB vs the input", pr.name, wet - dry);
    }
}

#[test]
fn silence_in_silence_out_and_the_tail_ends() {
    let sr = 48_000.0;
    let mut p = Bloom::default();
    p.prepare(sr, 256);
    p.set_params(&ParamBlock { values: values(&[("rmix", 50.0), ("rdecay", 1.0)]), ..Default::default() });
    let ctx = ProcessCtx { sample_rate: sr, bpm: 120.0, beat: 0.0, playing: false };
    // never fed: nothing comes out
    let mut l = vec![0.0f32; 4800];
    let mut r = l.clone();
    p.process(&mut l, &mut r, &ctx);
    assert_eq!(peak(&l), 0.0);
    // fed a burst, then silence for the reported tail: the output has died away
    let mut l = sine(440.0, 0.5, sr, 4800);
    let mut r = l.clone();
    p.process(&mut l, &mut r, &ctx);
    let tail = p.tail_samples().expect("not held");
    let mut z = vec![0.0f32; 256];
    let mut zr = z.clone();
    let mut last = 0.0f32;
    for _ in 0..tail / 256 {
        z.iter_mut().for_each(|v| *v = 0.0);
        zr.iter_mut().for_each(|v| *v = 0.0);
        p.process(&mut z, &mut zr, &ctx);
        last = peak(&z).max(peak(&zr));
    }
    assert!(db(last) < -100.0, "after the tail: {:.1} dBFS", db(last));
}

/// Scale spray and the Pitch pulse only ever move grains by steps of the tuning's scale.
#[test]
fn scale_steps_stay_in_the_scale() {
    // C major (rkey 1 = C, rscale 2 = major)
    let e = effective(&values(&[("rkey", 1.0), ("rscale", 2.0), ("gpmode", 4.0), ("gpspray", 100.0), ("gpitch", 0.0)]));
    let major = [0, 2, 4, 5, 7, 9, 11];
    for k in 0..=120 {
        let st = snap_down(&e, k as f32 / 10.0);
        assert!(major.contains(&((st as i32).rem_euclid(12))) || st == 12.0, "{st}");
    }
    let mut g = Grains::new();
    g.prepare(48_000.0);
    for _ in 0..48_000 {
        g.record([0.1, 0.1], 0.0);
    }
    for _ in 0..400 {
        g.spawn(&e, 48_000.0, 0.0, 0.0);
        for v in g.voices.iter_mut().filter(|v| v.on) {
            let st = v.st.round() as i32;
            assert!(major.contains(&st.rem_euclid(12)), "grain at {st} st");
            v.on = false;
        }
    }
}

/// The Pulse on Pump makes the level follow the beat; on Filter it moves the top end.
#[test]
fn pulse_pumps_and_sweeps_on_the_beat() {
    let sr = 48_000.0;
    let x = pink((sr * 6.0) as usize);
    let env = |y: &[f32], on: bool| -> f32 {
        // RMS in the first vs the second half of each beat (120 BPM: 24000 samples a beat)
        let beat = 24_000usize;
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for k in 2..10 {
            let s = k * beat;
            a += rms(&y[s..s + beat / 2]);
            b += rms(&y[s + beat / 2..s + beat]);
        }
        if on {
            db(a) - db(b)
        } else {
            0.0
        }
    };
    let base = [("gmix", 0.0), ("rmix", 0.0), ("smix", 0.0), ("lowcut", 20.0)];
    let mut pump = base.to_vec();
    pump.extend([("lrate", 3.0), ("lshape", 2.0), ("ldepth", 80.0), ("ltarget", 1.0)]);
    let (y, _) = run(&pump, &x, sr);
    let d = env(&y, true);
    assert!(d > 4.0, "ramp pump: first half of the beat {d:.1} dB louder");
    let mut sweep = base.to_vec();
    sweep.extend([("lrate", 3.0), ("lshape", 3.0), ("ldepth", 100.0), ("ltarget", 0.0), ("fcut", 8000.0)]);
    let (y, _) = run(&sweep, &x, sr);
    let mut hp = [Biquad::default(); 2];
    for f in &mut hp {
        f.set(sr, 3000.0, std::f32::consts::FRAC_1_SQRT_2, true);
    }
    let top: Vec<f32> = y.iter().map(|&v| hp.iter_mut().fold(v, |a, f| f.tick(a))).collect();
    let d = env(&top, true);
    assert!(d > 10.0, "square filter sweep: top end {d:.1} dB higher while the pulse is up");
}

/// Colour edits glide: switching drive, cutoff and the cuts mid-signal leaves no step.
#[test]
fn colour_changes_do_not_click() {
    let sr = 48_000.0;
    let n = (sr * 1.0) as usize;
    let x = sine(220.0, 0.5, sr, n);
    let base = [("gmix", 0.0), ("rmix", 0.0), ("smix", 0.0), ("lowcut", 20.0), ("drive", 0.0), ("fcut", 20000.0)];
    let mut p = Bloom::default();
    p.prepare(sr, 64);
    p.set_params(&ParamBlock { values: values(&base), ..Default::default() });
    let (mut l, mut r) = (x.clone(), x.clone());
    let ctx = ProcessCtx { sample_rate: sr, bpm: 120.0, beat: 0.0, playing: true };
    let half = n / 2;
    p.process(&mut l[..half], &mut r[..half], &ctx);
    let jump = [("gmix", 0.0), ("rmix", 0.0), ("smix", 0.0), ("lowcut", 400.0), ("drive", 100.0), ("fcut", 300.0), ("fres", 80.0)];
    p.set_params(&ParamBlock { values: values(&jump), ..Default::default() });
    p.process(&mut l[half..], &mut r[half..], &ctx);
    // a click is a broadband step: above 6 kHz the edit adds nothing over the settled sound
    // (a 220 Hz sine, driven to at most its 27th harmonic, keeps little there)
    let mut hp = [Biquad::default(); 4];
    for f in &mut hp {
        f.set(sr, 6000.0, std::f32::consts::FRAC_1_SQRT_2, true);
    }
    let top: Vec<f32> = l.iter().map(|&v| hp.iter_mut().fold(v, |a, f| f.tick(a))).collect();
    let settled = peak(&top[half - 4000..half]).max(peak(&top[n - 4000..]));
    let glide = peak(&top[half..half + 4000]);
    assert!(db(glide) < db(settled).max(-70.0) + 6.0, "edit: {:.1} dBFS above 6 kHz vs settled {:.1}", db(glide), db(settled));
}

#[test]
fn parking_keeps_the_leveler_and_skips_the_delay_line_memsets() {
    let sr = 48_000.0;
    let mut p = Bloom::default();
    p.prepare(sr, 256);
    p.set_params(&ParamBlock { values: values(&[]), ..Default::default() });
    let x = chords(sr, 4.0);
    let (mut l, mut r) = (x.clone(), x.clone());
    for (a, b) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
        p.process(a, b, &ProcessCtx { sample_rate: sr, bpm: 120.0, beat: 0.0, playing: true });
    }
    let learnt = p.lev;
    assert!((learnt - 1.0).abs() > 1e-3, "the leveler moved while chords played: {learnt}");
    // mark the record and the shimmer loop: a park must leave them (no memset), a reset clears
    p.grains.buf[0][0][1] = 0.5;
    p.shim.loop_buf[0][1] = 0.5;
    p.park();
    assert_eq!(p.lev, learnt, "a park keeps the learnt level (silence would not have moved it)");
    assert_eq!(p.grains.hist, 0, "the grains never read what was recorded before the park");
    assert_eq!(p.grains.buf[0][0][1], 0.5);
    assert_eq!(p.shim.loop_buf[0][1], 0.5);
    p.reset();
    assert_eq!(p.lev, 1.0);
    assert_eq!(p.grains.buf[0][0][1], 0.0);
    assert_eq!(p.shim.loop_buf[0][1], 0.0);
}

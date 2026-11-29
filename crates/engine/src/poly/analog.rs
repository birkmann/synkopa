//! The synth's analog filter models: **Ladder** (a transistor ladder: four saturating stages,
//! resonance that thins the low end), **Cascade** (four OTA stages with bass-compensated
//! resonance: smoother, cleaner) and **Bite** (a two-pole whose resonance runs through an
//! asymmetric diode-like limiter: a peak that screams instead of whistling). The **Clean** model
//! is the linear SVF in `voice.rs`.
//!
//! All three are zero-delay-feedback (topology-preserving trapezoidal) filters with their
//! nonlinearities inside the loop, solved per sample by linearising each `tanh` around the
//! previous sample (tanh(x) ≈ x·T(x̂), T = tanh(x)/x): the loop is then a linear equation in the
//! current input, solved exactly, so resonance and cutoff stay tuned at any cutoff (no unit
//! delay in the feedback) while the saturation shapes level, harmonics and the self-oscillation
//! amplitude. Every model runs at twice the sample rate inside the voice's oversampler (see
//! `voice::Os2`), so a saturating resonance near the top of the band does not alias, and its
//! cutoff may go to 0.9·fs (a four-pole fully open at 20 kHz is still 12 dB down there: the
//! analog models can open well above it when the envelope or key tracking pushes them).
//!
//! The cost is fixed (no iteration count that depends on the signal): five rational `tanh(x)/x`
//! evaluations and one division per stage per sub-sample. Nothing allocates.

/// Filter models (see `params::MODELS`).
pub mod model {
    pub const CLEAN: u8 = 0;
    pub const LADDER: u8 = 1;
    pub const CASCADE: u8 = 2;
    pub const BITE: u8 = 3;
}

/// Filter modes, shared with the Clean SVF (`params::FILTERS`).
pub mod mode {
    pub const LP12: u8 = 0;
    pub const LP24: u8 = 1;
    pub const BP: u8 = 2;
    pub const HP: u8 = 3;
    pub const NOTCH: u8 = 4;
}

/// tanh(x)/x, from the [5/4] Padé approximant of tanh (exact at 0, within 0.1 % of tanh/x up
/// to |x| = 3.65, where it reaches 1 and meets 1/|x| continuously).
#[inline(always)]
pub fn tanh_ratio(x: f32) -> f32 {
    let x2 = x * x;
    if x2 < 13.2987 {
        (945.0 + x2 * (105.0 + x2)) / (945.0 + x2 * (420.0 + 15.0 * x2))
    } else {
        1.0 / x.abs()
    }
}

/// Level the models' nonlinearities see: the signal is scaled by this before a `tanh` (a voice
/// at full level, about ±1, saturates gently; the drive knob pushes it harder).
///
/// These constants and the loop gains below were matched to u-he's published resonance sweeps
/// of Diva's filters (a saw at 46 Hz, 100 % resonance, cutoff swept down and up): the level of
/// the resonant peak over the fundamental at 400 Hz is +9.5 dB here (Diva's ladder +9.6),
/// Cascade +6.2 (+6.8), Bite +6.9 (+5.9). See `synth_lab sweep` and docs/synth.md.
const LADDER_V: f32 = 0.3;
const CASCADE_V: f32 = 0.3;
/// Cascade: scale of the feedback limiter (sets the self-oscillation level).
const CASCADE_FB: f32 = 1.0;
/// Bite: input level, and the scale of the feedback clipper (the band level where it gives).
const BITE_IN: f32 = 0.3;
const BITE_V: f32 = 1.6;
/// Loop gains at 100 % resonance (small-signal self-oscillation at 4 for Ladder and Cascade,
/// 2 for Bite: from about 83 %, 87 % and 77 % of the knob the filters sing on their own).
const LADDER_K: f32 = 4.8;
const CASCADE_K: f32 = 4.6;
/// Cascade's bass make-up: input gain 1 + this × k.
const CASCADE_COMP: f32 = 0.7;
const BITE_K: f32 = 2.6;
/// Bite's limiter is asymmetric (a diode pair of unequal forward drops): the negative side
/// gives later, which adds the even harmonics of its honk.
const BITE_ASYM: f32 = 0.6;

/// Largest state a model may hold. Never reached by a finite input under any modulation the
/// patch can make (tested); a guard so a pathological input can never run away.
const GUARD: f32 = 64.0;

/// Coefficients of one model for one sub-sample: `g` = tan(π·fc / (2·fs)), `res` 0..1.
#[derive(Clone, Copy)]
pub struct Coef {
    pub g: f32,
    /// Loop gain (Ladder / Cascade: 4 = the small-signal self-oscillation threshold; Bite: 2).
    k: f32,
    /// Cascade: input gain restoring the low end the feedback takes away (low-pass modes only:
    /// a high pass or band pass has no low end to restore, and would only get louder).
    comp: f32,
}

impl Coef {
    #[inline(always)]
    pub fn new(model: u8, mode: u8, g: f32, res: f32) -> Self {
        let res = res.clamp(0.0, 1.0);
        match model {
            model::BITE => {
                // the clipped oscillation runs 42 cents flat at every pitch: past the threshold
                // the corner is raised to match, so the whistle stays in tune
                let over = ((BITE_K * res - 2.0) / (BITE_K - 2.0)).clamp(0.0, 1.0);
                Self { g: g * (1.0 + 0.0245 * over), k: BITE_K * res, comp: 1.0 }
            }
            model::CASCADE => {
                let k = CASCADE_K * res;
                let lp = mode == mode::LP12 || mode == mode::LP24;
                Self { g, k, comp: if lp { 1.0 + CASCADE_COMP * k } else { 1.0 } }
            }
            _ => Self { g, k: LADDER_K * res, comp: 1.0 },
        }
    }
}

/// One channel of an analog model's state.
#[derive(Clone, Copy, Default)]
pub struct Analog {
    /// Integrator states (trapezoidal: s = 2y − s after each step).
    s: [f32; 4],
    /// Last outputs of the stages and the loop input, for the next linearisation.
    y: [f32; 4],
    u: f32,
    /// Bite's second (clean) pole pair for LP24.
    z: [f32; 2],
}

impl Analog {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Flushes denormals and applies the guard (call once per block).
    pub fn flush(&mut self) {
        for v in self.s.iter_mut().chain(self.y.iter_mut()).chain(self.z.iter_mut()).chain(std::iter::once(&mut self.u)) {
            if !v.is_finite() || v.abs() < 1e-20 {
                *v = 0.0;
            } else {
                *v = v.clamp(-GUARD, GUARD);
            }
        }
    }

    /// One sub-sample of `model` in `mode`.
    #[inline(always)]
    pub fn tick(&mut self, x: f32, c: &Coef, model: u8, mode: u8) -> f32 {
        match model {
            model::CASCADE => self.ota(x, c, mode),
            model::BITE => self.bite(x, c, mode),
            _ => self.ladder(x, c, mode),
        }
    }

    /// The four-stage loop shared by Ladder and Cascade once every stage is linearised to
    /// y = G·in + S: solves the feedback, steps the stages, returns the mode's mix of
    /// (loop input, stage outputs).
    #[inline(always)]
    fn solve(&mut self, x: f32, c: &Coef, gs: [f32; 4], ss: [f32; 4], mode: u8) -> f32 {
        let gt = gs[0] * gs[1] * gs[2] * gs[3];
        let st = ((ss[0] * gs[1] + ss[1]) * gs[2] + ss[2]) * gs[3] + ss[3];
        let y4 = (gt * c.comp * x + st) / (1.0 + c.k * gt);
        let u = c.comp * x - c.k * y4;
        let y1 = gs[0] * u + ss[0];
        let y2 = gs[1] * y1 + ss[1];
        let y3 = gs[2] * y2 + ss[2];
        let ys = [y1, y2, y3, y4];
        for i in 0..4 {
            self.s[i] = (2.0 * ys[i] - self.s[i]).clamp(-GUARD, GUARD);
        }
        self.y = ys;
        self.u = u;
        match mode {
            mode::LP12 => y2,
            mode::BP => 4.0 * (y2 - 2.0 * y3 + y4),
            mode::HP => u - 2.0 * y1 + y2,
            mode::NOTCH => u - 2.0 * y1 + 2.0 * y2,
            _ => y4,
        }
    }

    /// Transistor ladder: each stage dy/dt = ωc·(tanh(in) − tanh(y)), one shared tanh per node,
    /// with the stage's rate scaled by 1/T(y): the saturation shapes each stage's gain but never
    /// its corner, so a self-oscillating ladder stays in tune however hard it is driven (an
    /// uncorrected one drops by half a semitone at full resonance).
    #[inline(always)]
    fn ladder(&mut self, x: f32, c: &Coef, mode: u8) -> f32 {
        let lv = LADDER_V;
        let x = x * lv;
        let g = c.g;
        let a = [tanh_ratio(self.u), tanh_ratio(self.y[0]), tanh_ratio(self.y[1]), tanh_ratio(self.y[2])];
        let mut gs = [0f32; 4];
        let mut ss = [0f32; 4];
        let d = 1.0 / (1.0 + g);
        let mut b_prev = a[0];
        for i in 0..4 {
            let b = if i < 3 { a[i + 1] } else { tanh_ratio(self.y[3]) };
            // y = s + g·(T(in)/T(y)·in − y)
            // (bounded: a stage whose output sits deep in saturation must not amplify its input)
            gs[i] = g * (b_prev / b.max(0.6)) * d;
            ss[i] = self.s[i] * d;
            b_prev = b;
        }
        self.solve(x, c, gs, ss, mode) * (1.0 / lv)
    }

    /// OTA cascade: four clean stages (an OTA's own saturation only slows a stage, which would
    /// detune the whistle), the loop's feedback through a soft limiter, and the input raised to
    /// make up the bass the feedback takes.
    #[inline(always)]
    fn ota(&mut self, x: f32, c: &Coef, mode: u8) -> f32 {
        let cv = CASCADE_V;
        let x = x * cv;
        let g = c.g;
        // the feedback saturates too (an OTA stage's slew alone does not cap the loop gain:
        // without this the self-oscillation grows until it slews and drops in pitch)
        let c = &Coef { k: c.k * tanh_ratio(self.y[3] * CASCADE_FB), ..*c };
        let d = 1.0 / (1.0 + g);
        let gs = [g * d; 4];
        let ss = [self.s[0] * d, self.s[1] * d, self.s[2] * d, self.s[3] * d];
        self.solve(x, c, gs, ss, mode) * (1.0 / cv)
    }

    /// Two one-pole stages whose resonance is positive feedback of their band (y1 − y2) through
    /// an asymmetric diode-like clipper, as in the MS-20's filter: the clipped feedback is what
    /// makes the peak scream and growl rather than whistle, and since the band has no DC the low
    /// end passes at full level whatever the resonance.
    #[inline(always)]
    fn bite(&mut self, x: f32, c: &Coef, mode: u8) -> f32 {
        let bi = BITE_IN;
        let x = x * bi;
        let g = c.g;
        let d = 1.0 / (1.0 + g);
        let gg = g * d;
        let (s1, s2) = (self.s[0] * d, self.s[1] * d);
        // z = y1 − y2 = a·u + b, linear in the loop input u
        let a = gg * (1.0 - gg);
        let b = s1 - gg * s1 - s2;
        let lim = |z: f32| {
            let ze = z * BITE_V;
            if ze >= 0.0 {
                tanh_ratio(ze)
            } else {
                tanh_ratio(ze * BITE_ASYM)
            }
        };
        // a ≤ 1/4, k ≤ 2.6 and t ≤ 1: the denominator stays above 0.35. Two passes: the
        // clipper linearised at the last sample, then again at this one (a one-sample-old
        // estimate detunes a high whistle by a semitone)
        let kt = c.k * lim(self.u);
        let u0 = (x + kt * b) / (1.0 - kt * a);
        let kt = c.k * lim(a * u0 + b);
        let u = (x + kt * b) / (1.0 - kt * a);
        let y1 = gg * u + s1;
        let y2 = gg * y1 + s2;
        self.s[0] = (2.0 * y1 - self.s[0]).clamp(-GUARD, GUARD);
        self.s[1] = (2.0 * y2 - self.s[1]).clamp(-GUARD, GUARD);
        self.u = y1 - y2;
        let out = match mode {
            mode::BP => 2.0 * (y1 - y2),
            mode::HP => u - 2.0 * y1 + y2,
            mode::NOTCH => u - 2.0 * y1 + 2.0 * y2,
            mode::LP24 => {
                // a second, clean pole pair (Butterworth's other pair) after the biting one
                let k2 = 1.0 / 0.5412;
                let b1 = 1.0 / (1.0 + g * (g + k2));
                let b2 = g * b1;
                let b3 = g * b2;
                let (z1, z2) = (self.z[0], self.z[1]);
                let w3 = y2 - z2;
                let w1 = b1 * z1 + b2 * w3;
                let w2 = z2 + b2 * z1 + b3 * w3;
                self.z[0] = 2.0 * w1 - z1;
                self.z[1] = 2.0 * w2 - z2;
                w2
            }
            _ => y2,
        };
        out * (1.0 / bi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const FS: f32 = 96_000.0;

    fn g(fc: f32) -> f32 {
        (PI * fc / FS).tan()
    }

    /// Steady-state gain of a small sine at `f` through `model`/`mode` (linear region).
    fn gain(model: u8, mode: u8, fc: f32, res: f32, f: f32) -> f32 {
        let c = Coef::new(model, mode, g(fc), res);
        let mut st = Analog::default();
        let amp = 1e-3;
        let n = (FS * 0.5) as usize;
        let mut peak = 0f32;
        for i in 0..n {
            let ph = (f as f64 * i as f64 / FS as f64).fract();
            let y = st.tick(amp * (std::f64::consts::TAU * ph).sin() as f32, &c, model, mode);
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak / amp
    }

    fn db(x: f32) -> f32 {
        20.0 * x.log10()
    }

    #[test]
    fn tanh_ratio_is_close_and_continuous() {
        for i in -600..=600 {
            let x = i as f32 * 0.01;
            let want = if x == 0.0 { 1.0 } else { x.tanh() / x };
            assert!((tanh_ratio(x) - want).abs() < 0.002, "x {x}: {} vs {want}", tanh_ratio(x));
        }
        assert!((tanh_ratio(3.6466) - tanh_ratio(3.6468)).abs() < 1e-4);
    }

    #[test]
    fn ladder_is_a_four_pole_lowpass_with_bass_loss() {
        let fc = 1000.0;
        // pass band, at the cutoff (−12 dB: four poles at fc), an octave and two above
        assert!(db(gain(model::LADDER, mode::LP24, fc, 0.0, 50.0)).abs() < 0.2);
        assert!((db(gain(model::LADDER, mode::LP24, fc, 0.0, fc)) + 12.0).abs() < 0.5);
        let o1 = db(gain(model::LADDER, mode::LP24, fc, 0.0, 4.0 * fc));
        let o2 = db(gain(model::LADDER, mode::LP24, fc, 0.0, 8.0 * fc));
        assert!((o1 - o2 - 24.0).abs() < 2.5, "slope {o1} → {o2}");
        // resonance thins the bass (DC gain 1/(1+k)) and peaks at the cutoff
        let bass = db(gain(model::LADDER, mode::LP24, fc, 0.8, 50.0));
        assert!(bass < -9.0, "bass at 80 % resonance: {bass} dB");
        assert!(gain(model::LADDER, mode::LP24, fc, 0.8, fc) > gain(model::LADDER, mode::LP24, fc, 0.8, 50.0) * 3.0);
        // two poles
        assert!((db(gain(model::LADDER, mode::LP12, fc, 0.0, fc)) + 6.0).abs() < 0.5);
    }

    #[test]
    fn cascade_keeps_the_bass_under_resonance() {
        let fc = 1000.0;
        let ladder = db(gain(model::LADDER, mode::LP24, fc, 0.8, 50.0));
        let cascade = db(gain(model::CASCADE, mode::LP24, fc, 0.8, 50.0));
        assert!(cascade > ladder + 6.0, "cascade {cascade} dB vs ladder {ladder} dB");
        assert!(cascade.abs() < 3.0, "cascade bass {cascade} dB");
    }

    #[test]
    fn cascade_compensates_only_the_low_pass_modes() {
        // a high pass at high resonance keeps its pass band near unity (it used to get the
        // low-pass modes' bass make-up gain: +13 dB)
        let hp = db(gain(model::CASCADE, mode::HP, 1000.0, 0.8, 10_000.0));
        assert!(hp.abs() < 2.0, "cascade HP pass band at 80 % resonance: {hp} dB");
        let bp = db(gain(model::CASCADE, mode::BP, 1000.0, 0.5, 10_000.0));
        let bp_ladder = db(gain(model::LADDER, mode::BP, 1000.0, 0.5, 10_000.0));
        assert!((bp - bp_ladder).abs() < 3.0, "cascade BP {bp} vs ladder {bp_ladder}");
    }

    #[test]
    fn multimode_taps_have_their_shapes() {
        let fc = 1000.0;
        for model in [model::LADDER, model::CASCADE, model::BITE] {
            // band pass: unity-ish at fc, down a decade either side
            let bp = gain(model, mode::BP, fc, 0.0, fc);
            assert!(bp > 0.3, "model {model} bp at fc {bp}");
            assert!(gain(model, mode::BP, fc, 0.0, fc / 10.0) < bp * 0.25);
            assert!(gain(model, mode::BP, fc, 0.0, fc * 10.0) < bp * 0.25);
            // high pass: lows gone, highs pass
            assert!(gain(model, mode::HP, fc, 0.0, fc / 10.0) < 0.05, "model {model} hp low");
            assert!(gain(model, mode::HP, fc, 0.0, fc * 10.0) > 0.85, "model {model} hp high");
            // notch: a hole at fc
            assert!(gain(model, mode::NOTCH, fc, 0.0, fc) < 0.1, "model {model} notch");
            assert!(gain(model, mode::NOTCH, fc, 0.0, fc / 10.0) > 0.8);
        }
    }

    /// Frequency (zero crossings) and peak of a self-oscillation started by an impulse.
    fn self_osc(model: u8, mode: u8, fc: f32) -> (f32, f32) {
        let c = Coef::new(model, mode, g(fc), 1.0);
        let mut st = Analog::default();
        let n = FS as usize;
        let (mut cross, mut first, mut last, mut prev, mut peak) = (0, 0usize, 0usize, 0f32, 0f32);
        for i in 0..n {
            let y = st.tick(if i == 0 { 1.0 } else { 0.0 }, &c, model, mode);
            if i % 512 == 0 {
                st.flush();
            }
            if i > n / 2 {
                peak = peak.max(y.abs());
                if prev <= 0.0 && y > 0.0 {
                    if cross == 0 {
                        first = i;
                    }
                    last = i;
                    cross += 1;
                }
            }
            prev = y;
        }
        let f = if cross > 1 { (cross - 1) as f32 * FS / (last - first) as f32 } else { 0.0 };
        (f, peak)
    }

    #[test]
    fn full_resonance_self_oscillates_in_tune_at_a_bounded_level() {
        for model in [model::LADDER, model::CASCADE, model::BITE] {
            let mode = if model == model::BITE { mode::LP12 } else { mode::LP24 };
            for fc in [110.0, 440.0, 1760.0, 7040.0] {
                let (f, peak) = self_osc(model, mode, fc);
                let cents = 1200.0 * (f / fc).log2();
                // the saturation moves the pitch a little as it compresses (Ladder −40 cents at
                // 110 Hz to +33 at 7 kHz, Cascade within 20, Bite within 20): the cutoff knob
                // tunes the whistle
                let tol = if fc > 5000.0 { 60.0 } else { 45.0 };
                assert!(cents.abs() < tol, "model {model} fc {fc}: {f} Hz ({cents} cents)");
                assert!(peak > 0.05 && peak < 4.0, "model {model} fc {fc}: peak {peak}");
            }
        }
    }

    #[test]
    fn extreme_input_and_modulation_stay_finite_and_bounded() {
        let mut rng = 0x1234_5678u32;
        let mut rnd = || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng as f32 / u32::MAX as f32
        };
        for model in [model::LADDER, model::CASCADE, model::BITE] {
            for mode in 0..5 {
                let mut st = Analog::default();
                let mut worst = 0f32;
                for i in 0..200_000 {
                    // cutoff and resonance jumping every sample, a ±20 input
                    let fc = 16.0 * 2f32.powf(rnd() * 11.4);
                    let c = Coef::new(model, mode, (PI * fc.min(0.45 * FS) / FS).tan(), rnd());
                    let x = (rnd() * 2.0 - 1.0) * 20.0;
                    let y = st.tick(x, &c, model, mode);
                    assert!(y.is_finite(), "model {model} mode {mode} sample {i}");
                    worst = worst.max(y.abs());
                    if i % 64 == 0 {
                        st.flush();
                    }
                }
                assert!(worst < 400.0, "model {model} mode {mode}: {worst}");
            }
        }
    }

    #[test]
    fn saturation_adds_harmonics_with_level() {
        // a 200 Hz sine through the open ladder: at a whisper it is clean, hot it gains
        // odd harmonics (the 3rd grows faster than the fundamental)
        let third = |amp: f32| {
            let c = Coef::new(model::LADDER, mode::LP24, g(8000.0), 0.0);
            let mut st = Analog::default();
            let n = FS as usize / 2;
            let (mut h1, mut h3) = ((0f32, 0f32), (0f32, 0f32));
            for i in 0..n {
                let t = i as f32 / FS;
                let y = st.tick(amp * (2.0 * PI * 200.0 * t).sin(), &c, model::LADDER, mode::LP24);
                if i >= n / 2 {
                    h1.0 += y * (2.0 * PI * 200.0 * t).sin();
                    h1.1 += y * (2.0 * PI * 200.0 * t).cos();
                    h3.0 += y * (2.0 * PI * 600.0 * t).sin();
                    h3.1 += y * (2.0 * PI * 600.0 * t).cos();
                }
            }
            (h3.0.hypot(h3.1) / h1.0.hypot(h1.1)).max(1e-9)
        };
        let quiet = db(third(0.01));
        let hot = db(third(2.0));
        assert!(quiet < -70.0, "quiet 3rd {quiet} dB");
        assert!(hot > -50.0, "hot 3rd {hot} dB");
    }
}

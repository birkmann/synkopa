//! The synth's global effects after the voice sum: drive → chorus → ping-pong delay → reverb.
//! Buffers are allocated in [`Fx::new`] (off the audio thread); processing never allocates.
//! The drive is the engine's character saturator (`dsp::saturator`, triode voicing, auto
//! gain) and the reverb is the engine's own `reverb_v2`.

use std::f32::consts::TAU;

use super::params::{ix, Patch, DELAY_BEATS};
use crate::dsp::flush;
use crate::dsp::reverb_v2::{idx, ReverbV2};
use crate::dsp::saturator::{self, Settings as SatSettings};
use crate::processor::{ParamBlock, ProcessCtx, Processor};

/// A delay line with linear-interpolated reads (power-of-two ring).
struct Line {
    buf: Vec<f32>,
    mask: usize,
    w: usize,
}

impl Line {
    fn new(min_len: usize) -> Self {
        let n = min_len.next_power_of_two();
        Self { buf: vec![0.0; n], mask: n - 1, w: 0 }
    }
    #[inline(always)]
    fn push(&mut self, x: f32) {
        self.buf[self.w] = x;
        self.w = (self.w + 1) & self.mask;
    }
    /// `d` samples behind the newest (d ≥ 1).
    #[inline(always)]
    fn read(&self, d: f32) -> f32 {
        let pos = self.w as f32 - d + self.buf.len() as f32;
        let i = pos as usize;
        let fr = pos - i as f32;
        let a = self.buf[i & self.mask];
        let b = self.buf[(i + 1) & self.mask];
        a + (b - a) * fr
    }
    fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

/// Stereo chorus, three types (`params::CHORUSES`):
/// * **Classic**: two voices per side, quadrature modulation between the sides.
/// * **Juno**: one bucket-brigade-style voice per side, a triangle LFO (0.6 Hz) moving the two
///   sides in opposite directions around 3.5 ms: the wide, liquid chorus of the classic Roland
///   polysynths.
/// * **Ensemble**: three voices per side 120° apart, each moved by a slow (0.6 Hz) and a fast
///   (6.1 Hz) sine, the right side 60° on: the shimmering, multiplied sound of a string machine.
///
/// A type change crossfades the wet signal over 30 ms, so it never clicks on a held note.
struct Chorus {
    l: Line,
    r: Line,
    ph1: f32,
    ph2: f32,
    /// Juno / Ensemble slow LFO and Ensemble fast LFO.
    ph_s: f32,
    ph_f: f32,
    mode: u8,
    from: u8,
    /// Crossfade from `from` to `mode`, 0 → 1.
    xf: f32,
}

const ENS_PH: [f32; 3] = [0.0, 1.0 / 3.0, 2.0 / 3.0];

impl Chorus {
    fn new(len: usize) -> Self {
        Self { l: Line::new(len), r: Line::new(len), ph1: 0.0, ph2: 0.25, ph_s: 0.0, ph_f: 0.0, mode: 0, from: 0, xf: 1.0 }
    }

    /// The wet left/right of chorus type `mode` at the current phases.
    #[inline(always)]
    fn wet(&self, mode: u8, ms: f32) -> (f32, f32) {
        match mode {
            1 => {
                // triangle −1..1
                let tri = 1.0 - 4.0 * (self.ph_s - 0.5).abs();
                let (d, m) = (3.5 * ms, 1.8 * ms);
                (self.l.read(d + m * tri), self.r.read(d - m * tri))
            }
            2 => {
                let (d, ms_, mf) = (6.0 * ms, 1.3 * ms, 0.14 * ms);
                let (mut wl, mut wr) = (0.0, 0.0);
                for k in ENS_PH {
                    let sl = (TAU * (self.ph_s + k)).sin();
                    let fl = (TAU * (self.ph_f + k)).sin();
                    let sr_ = (TAU * (self.ph_s + k + 1.0 / 6.0)).sin();
                    let fr = (TAU * (self.ph_f + k + 1.0 / 6.0)).sin();
                    wl += self.l.read(d + ms_ * sl + mf * fl);
                    wr += self.r.read(d + ms_ * sr_ + mf * fr);
                }
                (wl * (1.0 / 3.0), wr * (1.0 / 3.0))
            }
            _ => {
                let (d1, m1, d2, m2) = (11.0 * ms, 2.2 * ms, 17.0 * ms, 3.1 * ms);
                let (a, b) = ((TAU * self.ph1).sin(), (TAU * self.ph2).sin());
                let (ac, bc) = ((TAU * self.ph1).cos(), (TAU * self.ph2).cos());
                (0.5 * (self.l.read(d1 + m1 * a) + self.l.read(d2 + m2 * b)), 0.5 * (self.r.read(d1 + m1 * ac) + self.r.read(d2 - m2 * bc)))
            }
        }
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32], mix: f32, mode: u8, sr: f32) {
        let ms = sr / 1000.0;
        if mode != self.mode {
            // a change during a crossfade restarts it from the type that sounds most
            self.from = if self.xf < 0.5 { self.from } else { self.mode };
            self.mode = mode;
            self.xf = 0.0;
        }
        let xf_step = 1.0 / (0.03 * sr);
        let (s1, s2, ss, sf) = (0.43 / sr, 0.27 / sr, 0.6 / sr, 6.1 / sr);
        for i in 0..l.len() {
            self.l.push(l[i]);
            self.r.push(r[i]);
            let (mut wl, mut wr) = self.wet(self.mode, ms);
            if self.xf < 1.0 {
                let (ol, or) = self.wet(self.from, ms);
                wl = ol + (wl - ol) * self.xf;
                wr = or + (wr - or) * self.xf;
                self.xf = (self.xf + xf_step).min(1.0);
            }
            l[i] = l[i] * (1.0 - 0.35 * mix) + wl * mix;
            r[i] = r[i] * (1.0 - 0.35 * mix) + wr * mix;
            self.ph1 = (self.ph1 + s1).fract();
            self.ph2 = (self.ph2 + s2).fract();
            self.ph_s = (self.ph_s + ss).fract();
            self.ph_f = (self.ph_f + sf).fract();
        }
    }
}

/// Ping-pong delay: the mono input enters the left line, each line feeds the other, so the
/// repeats alternate sides. The feedback path is band-limited (dark, thin repeats).
struct PingPong {
    l: Line,
    r: Line,
    d: f32,
    lp: f32,
    hp: f32,
}

impl PingPong {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], mix: f32, fb: f32, target: f32, sr: f32) {
        let max = (self.l.buf.len() - 4) as f32;
        let target = target.clamp(1.0, max);
        let kd = 1.0 - (-1.0 / (0.06 * sr)).exp();
        let alp = 1.0 - (-TAU * 5500.0 / sr).exp();
        let ahp = 1.0 - (-TAU * 140.0 / sr).exp();
        for i in 0..l.len() {
            self.d += (target - self.d) * kd;
            let yl = self.l.read(self.d);
            let yr = self.r.read(self.d);
            let x = 0.5 * (l[i] + r[i]) + yr * fb;
            self.lp = flush(self.lp + (x - self.lp) * alp);
            self.hp = flush(self.hp + (self.lp - self.hp) * ahp);
            self.l.push(self.lp - self.hp);
            self.r.push(flush(yl));
            l[i] += yl * mix;
            r[i] += yr * mix;
        }
    }
}

pub struct Fx {
    sr: f32,
    sat: saturator::Core,
    sat_set: SatSettings,
    chorus: Chorus,
    delay: PingPong,
    reverb: ReverbV2,
    rv_vals: [f32; crate::processor::MAX_PARAMS],
}

impl Fx {
    /// Allocates for `sr` and chunks of at most `max_chunk` samples.
    pub fn new(sr: f32, max_chunk: usize) -> Self {
        let mut reverb = ReverbV2::default();
        reverb.prepare(sr, max_chunk);
        let delay_len = (sr * 2.6) as usize + 8;
        let sat_set = SatSettings { style: saturator::TRIODE, drive: 0.0, auto: true, mix: 0.0, ..Default::default() };
        let mut sat = saturator::Core::default();
        sat.set(&sat_set);
        sat.prepare(sr, 2);
        Self {
            sr,
            sat,
            sat_set,
            chorus: Chorus::new((sr * 0.03) as usize + 8),
            delay: PingPong { l: Line::new(delay_len), r: Line::new(delay_len), d: 0.0, lp: 0.0, hp: 0.0 },
            reverb,
            rv_vals: [f32::NAN; crate::processor::MAX_PARAMS],
        }
    }

    /// Longest time the effects can keep sounding after silence comes in, in samples.
    pub fn tail(&self, p: &Patch, bpm: f64) -> usize {
        let mut t = 0.05f32;
        if p[ix::FX_DELAY] > 0.0 {
            let d = Self::delay_secs(p, bpm);
            let fb = (p[ix::FX_DFB] * 0.01).max(0.01);
            t = t.max(d * (1.0 + (-6.9 / fb.ln()).min(40.0)));
        }
        if p[ix::FX_REVERB] > 0.0 {
            t = t.max(p[ix::FX_RSIZE] * 1.5);
        }
        (t * self.sr) as usize
    }

    fn delay_secs(p: &Patch, bpm: f64) -> f32 {
        let beats = DELAY_BEATS[(p[ix::FX_DTIME] as usize).min(DELAY_BEATS.len() - 1)];
        (beats * 60.0 / bpm.max(20.0) as f32).min(2.5)
    }

    pub fn reset(&mut self) {
        self.sat.reset();
        self.chorus.l.clear();
        self.chorus.r.clear();
        self.delay.l.clear();
        self.delay.r.clear();
        self.delay.lp = 0.0;
        self.delay.hp = 0.0;
        self.reverb.reset();
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], p: &Patch, bpm: f64) {
        let sr = self.sr;
        // drive: the saturator always runs (its latency stays put when the knob leaves 0);
        // the first 5 % of the knob blends it in, so leaving 0 is continuous
        let dr = (p[ix::FX_DRIVE] * 0.01).clamp(0.0, 1.0);
        let want = SatSettings { drive: dr, mix: (dr * 20.0).min(1.0), ..self.sat_set };
        if want != self.sat_set {
            self.sat_set = want;
            self.sat.set(&want);
        }
        self.sat.process(l, Some(r));
        // Chorus, delay and reverb always run (while the instance is not idle) even at zero
        // mix: their lines then hold the recent signal, so turning a mix up (a preset change
        // on a held note) fades in a continuous wet signal instead of a wet signal that
        // starts with a jump.
        let ch = p[ix::FX_CHORUS] * 0.01;
        self.chorus.process(l, r, ch, p[ix::FX_CMODE] as u8, sr);
        let dm = p[ix::FX_DELAY] * 0.01;
        let dsec = Self::delay_secs(p, bpm);
        if self.delay.d == 0.0 {
            self.delay.d = dsec * sr;
        }
        self.delay.process(l, r, dm, (p[ix::FX_DFB] * 0.01).min(0.9), dsec * sr, sr);
        let rm = p[ix::FX_REVERB];
        {
            let mut v = [0f32; crate::processor::MAX_PARAMS];
            v[idx::SIZE] = p[ix::FX_RSIZE];
            v[idx::PRE] = 12.0;
            v[idx::LO] = 220.0;
            v[idx::HI] = 7500.0;
            v[idx::WIDTH] = 100.0;
            v[idx::MIX] = rm;
            v[idx::TONE] = -10.0;
            v[idx::SPACE] = 2.0;
            v[idx::DUCK] = 0.0;
            v[idx::EARLY] = 40.0;
            v[idx::BASS] = 0.85;
            v[idx::MOD] = 60.0;
            if v != self.rv_vals {
                self.rv_vals = v;
                self.reverb.set_params(&ParamBlock { values: v, ..Default::default() });
            }
            self.reverb.process(l, r, &ProcessCtx { sample_rate: sr, bpm, beat: 0.0, playing: false });
        }
    }
}

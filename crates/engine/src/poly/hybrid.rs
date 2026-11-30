//! The Hybrid instrument (Channel Rack channels of kind `hybrid`): a Synkopa Instruments
//! recording layered with the synth's oscillators in one voice, through one filter, one set of
//! envelopes and the synth's effects. The engine is the synth's ([`super::SynthInst`] with the
//! sample layer of [`super::voice::Layer`]); what is the Hybrid's own is here: its factory
//! presets, each naming the instrument it plays, and its part of the catalog.
//!
//! Every preset's `fx_out` was set by measurement, like the synth's (`hybrid_lab levels`, which
//! needs the instruments' recordings on disk).

use std::sync::LazyLock;

use serde::Serialize;

use super::params::{self, defaults, ix, Patch, HYBRID_BASE};
use crate::model::{HybridState, SynthState};

pub const CATEGORIES: &[&str] = &["Bells", "Keys", "Plucks", "Flutes", "Pads"];

pub struct Preset {
    pub name: &'static str,
    pub category: &'static str,
    /// The Synkopa Instruments instrument of the sample layer ([`crate::keys::CATALOG`] id).
    pub instrument: &'static str,
    pub patch: Patch,
}

// choices (see `params`)
const SINE: f32 = 0.0;
const TRI: f32 = 1.0;
const SAW: f32 = 2.0;
const AIR: f32 = 5.0;
const DIGITAL: f32 = 6.0;
const LP24: f32 = 1.0;
const UNI3: f32 = 1.0;
const UNI5: f32 = 2.0;
const JUNO: f32 = 1.0;
const ENSEMBLE: f32 = 2.0;
const D_1_8: f32 = 2.0;
const D_1_8D: f32 = 3.0;
// matrix sources and destinations
const MENV: f32 = 1.0;
const LFO1: f32 = 2.0;
const LFO2: f32 = 3.0;
const VEL: f32 = 4.0;
const MAC1: f32 = 9.0;
const MAC2: f32 = 10.0;
const PITCH: f32 = 0.0;
const L1: f32 = 5.0;
const CUT: f32 = 7.0;
const AMP: f32 = 12.0;
/// Pitch destinations: ±100 % = ±48 st.
const fn st(semis: f32) -> f32 {
    semis / 48.0 * 100.0
}
/// Cutoff destination: ±100 % = ±8 octaves.
const fn oct(o: f32) -> f32 {
    o / 8.0 * 100.0
}

type Slot = (f32, f32, f32);

fn pr(name: &'static str, category: &'static str, instrument: &'static str, kv: &[(usize, f32)], slots: &[Slot]) -> Preset {
    assert!(crate::keys::instrument(instrument).is_some(), "{name}: no instrument {instrument}");
    let mut patch = defaults();
    for (i, v) in HYBRID_BASE {
        patch[i] = v;
    }
    for &(i, v) in kv {
        patch[i] = v;
    }
    assert!(slots.len() <= params::SLOTS, "{name}: too many matrix slots");
    for (s, &(src, dst, amt)) in slots.iter().enumerate() {
        patch[ix::M1_SRC + 3 * s] = src;
        patch[ix::M1_DST + 3 * s] = dst;
        patch[ix::M1_AMT + 3 * s] = amt;
    }
    Preset { name, category, instrument, patch }
}

/// Each preset's output trim (`fx_out`, dB), set by measurement: `hybrid_lab levels` prints the
/// value that brings the preset's probe note to the loudness target.
const TRIMS: &[(&str, f32)] = &[
    ("Glass Bell", 5.8),
    ("Dark Chime", -0.1),
    ("Vibe Haze", 7.6),
    ("Felt Dream", 1.1),
    ("Tape Piano", 5.9),
    ("FM Glow", 4.5),
    ("Kalimba Sky", 4.1),
    ("Marimba Sub", 5.5),
    ("Harp Glass", 8.5),
    ("Lo-Fi Flute", 7.2),
    ("Breath Pad", 3.5),
    ("String Machine", 0.7),
    ("Piano Pad", 5.7),
];

/// Every factory preset, in menu order.
pub fn all() -> &'static [Preset] {
    static ALL: LazyLock<Vec<Preset>> = LazyLock::new(|| {
        let mut v = build();
        for p in v.iter_mut() {
            let trim = TRIMS.iter().find(|(n, _)| *n == p.name).unwrap_or_else(|| panic!("{}: no trim", p.name)).1;
            p.patch[ix::FX_OUT] = trim;
        }
        v
    });
    &ALL
}

pub fn by_name(name: &str) -> Option<&'static Preset> {
    all().iter().find(|p| p.name == name)
}

/// In every preset Macro 1 opens the filter and Macro 2 brings in more of the oscillator layer.
fn build() -> Vec<Preset> {
    use ix::*;
    vec![
        // ------------------------------------------------ bells
        // the glockenspiel played below its bars: dark, music-box like, over a quiet sine an octave down
        pr(
            "Glass Bell",
            "Bells",
            "glockenspiel",
            &[
                (SMP_OSCFADE, 30.0),
                (O1_WAVE, SINE),
                (O1_LEVEL, 24.0),
                (O1_COARSE, -12.0),
                (AN_DRIFT, 20.0),
                (FLT_CUTOFF, 3600.0),
                (FLT_HPF, 240.0),
                (AMP_A, 1.0),
                (AMP_D, 1900.0),
                (AMP_S, 0.0),
                (AMP_R, 900.0),
                (FX_CHORUS, 20.0),
                (FX_REVERB, 34.0),
                (FX_RSIZE, 2.8),
            ],
            &[(VEL, CUT, oct(1.2)), (MAC1, CUT, oct(2.5)), (MAC2, L1, 50.0)],
        ),
        pr(
            "Dark Chime",
            "Bells",
            "tubular-bells",
            &[
                (SMP_OSCFADE, 60.0),
                (O1_WAVE, TRI),
                (O1_LEVEL, 16.0),
                (AN_DRIFT, 30.0),
                (FLT_TYPE, LP24),
                (FLT_CUTOFF, 1900.0),
                (FLT_HPF, 180.0),
                (AMP_A, 8.0),
                (AMP_D, 3600.0),
                (AMP_S, 0.0),
                (AMP_R, 1800.0),
                (FX_DELAY, 12.0),
                (FX_DTIME, D_1_8D),
                (FX_REVERB, 44.0),
                (FX_RSIZE, 4.2),
            ],
            &[(VEL, CUT, oct(1.0)), (MAC1, CUT, oct(2.5)), (MAC2, L1, 45.0)],
        ),
        pr(
            "Vibe Haze",
            "Bells",
            "vibraphone",
            &[
                (SMP_OSCFADE, 60.0),
                (O1_WAVE, SINE),
                (O1_LEVEL, 26.0),
                (O1_COARSE, 12.0),
                (AN_DRIFT, 35.0),
                (AN_VAR, 20.0),
                (FLT_CUTOFF, 4200.0),
                (FLT_HPF, 160.0),
                (AMP_A, 2.0),
                (AMP_D, 2600.0),
                (AMP_S, 0.0),
                (AMP_R, 900.0),
                (L1_RATE, 5.2),
                (FX_CHORUS, 45.0),
                (FX_CMODE, JUNO),
                (FX_REVERB, 40.0),
                (FX_RSIZE, 3.0),
            ],
            &[(LFO1, AMP, 22.0), (VEL, CUT, oct(1.0)), (MAC1, CUT, oct(2.0)), (MAC2, L1, 45.0)],
        ),
        // ------------------------------------------------ keys
        pr(
            "Felt Dream",
            "Keys",
            "upright-piano",
            &[
                (SMP_OSCFADE, 120.0),
                (O1_WAVE, SINE),
                (O1_LEVEL, 20.0),
                (AN_DRIFT, 15.0),
                (FLT_CUTOFF, 1700.0),
                (FLT_KEY, 40.0),
                (FLT_HPF, 120.0),
                (AMP_A, 4.0),
                (AMP_D, 5000.0),
                (AMP_S, 0.0),
                (AMP_R, 600.0),
                (FX_CHORUS, 12.0),
                (FX_REVERB, 44.0),
                (FX_RSIZE, 3.6),
            ],
            &[(VEL, CUT, oct(2.0)), (MAC1, CUT, oct(2.5)), (MAC2, L1, 50.0)],
        ),
        // the grand through a worn tape: slow pitch wander, soft saturation, the top rolled off
        pr(
            "Tape Piano",
            "Keys",
            "grand-piano",
            &[
                (SMP_OSCFADE, 80.0),
                (AN_DRIFT, 35.0),
                (AN_VAR, 30.0),
                (FLT_CUTOFF, 3200.0),
                (FLT_HPF, 140.0),
                (AMP_A, 2.0),
                (AMP_D, 6000.0),
                (AMP_S, 0.0),
                (AMP_R, 450.0),
                (L2_RATE, 0.6),
                (FX_DRIVE, 18.0),
                (FX_CHORUS, 22.0),
                (FX_REVERB, 14.0),
                (O1_WAVE, TRI),
            ],
            &[(LFO2, PITCH, st(0.035)), (VEL, CUT, oct(1.0)), (MAC1, CUT, oct(2.0)), (MAC2, L1, 35.0)],
        ),
        pr(
            "FM Glow",
            "Keys",
            "fm-piano",
            &[
                (SMP_OSCFADE, 250.0),
                (O1_WAVE, SAW),
                (O1_LEVEL, 7.0),
                (UNI_VOICES, UNI3),
                (UNI_DETUNE, 30.0),
                (FLT_TYPE, LP24),
                (FLT_CUTOFF, 1800.0),
                (FLT_ENV, 1.5),
                (FLT_HPF, 110.0),
                (AMP_A, 2.0),
                (AMP_D, 4500.0),
                (AMP_S, 35.0),
                (AMP_R, 500.0),
                (MOD_D, 900.0),
                (FX_CHORUS, 50.0),
                (FX_CMODE, ENSEMBLE),
                (FX_REVERB, 32.0),
            ],
            &[(VEL, CUT, oct(1.0)), (MAC1, CUT, oct(2.5)), (MAC2, L1, 40.0)],
        ),
        // ------------------------------------------------ plucks
        pr(
            "Kalimba Sky",
            "Plucks",
            "kalimba",
            &[
                (SMP_OSCFADE, 25.0),
                (O1_WAVE, TRI),
                (O1_LEVEL, 12.0),
                (O1_COARSE, 12.0),
                (FLT_CUTOFF, 6000.0),
                (FLT_HPF, 220.0),
                (AMP_A, 1.0),
                (AMP_D, 1400.0),
                (AMP_S, 0.0),
                (AMP_R, 500.0),
                (FX_DELAY, 16.0),
                (FX_DTIME, D_1_8D),
                (FX_DFB, 30.0),
                (FX_REVERB, 36.0),
            ],
            &[(VEL, CUT, oct(1.0)), (MAC1, CUT, oct(1.5)), (MAC2, L1, 45.0)],
        ),
        pr(
            "Marimba Sub",
            "Plucks",
            "marimba",
            &[
                (SMP_OSCFADE, 15.0),
                (SUB_LEVEL, 18.0),
                (FLT_CUTOFF, 5000.0),
                (AMP_A, 1.0),
                (AMP_D, 700.0),
                (AMP_S, 0.0),
                (AMP_R, 250.0),
                (FX_DRIVE, 8.0),
                (FX_REVERB, 24.0),
                (FX_CHORUS, 10.0),
                (O1_WAVE, SINE),
            ],
            &[(VEL, CUT, oct(1.0)), (MAC1, CUT, oct(2.0)), (MAC2, L1, 40.0)],
        ),
        pr(
            "Harp Glass",
            "Plucks",
            "harp",
            &[
                (SMP_OSCFADE, 25.0),
                (O1_WAVE, DIGITAL),
                (O1_SHAPE, 30.0),
                (O1_LEVEL, 14.0),
                (O1_COARSE, 12.0),
                (FLT_CUTOFF, 5600.0),
                (FLT_HPF, 150.0),
                (AMP_A, 1.0),
                (AMP_D, 2600.0),
                (AMP_S, 0.0),
                (AMP_R, 900.0),
                (FX_CHORUS, 18.0),
                (FX_DELAY, 14.0),
                (FX_DTIME, D_1_8),
                (FX_REVERB, 38.0),
            ],
            &[(VEL, CUT, oct(1.0)), (MAC1, CUT, oct(1.5)), (MAC2, L1, 45.0)],
        ),
        // ------------------------------------------------ flutes
        // a breathy lead: vibrato that comes in on held notes, a slow tape wander, echoes
        pr(
            "Lo-Fi Flute",
            "Flutes",
            "flute",
            &[
                (SMP_OSCFADE, 80.0),
                // the flute's recordings are quiet next to a struck instrument's
                (SMP_LEVEL, 200.0),
                (NOISE_LEVEL, 2.0),
                (AN_DRIFT, 45.0),
                (FLT_CUTOFF, 2600.0),
                (FLT_HPF, 260.0),
                (AMP_A, 20.0),
                (AMP_D, 300.0),
                (AMP_S, 100.0),
                (AMP_R, 260.0),
                (L1_RATE, 5.3),
                (L1_RISE, 350.0),
                (L2_RATE, 0.5),
                (FX_DRIVE, 14.0),
                (FX_DELAY, 12.0),
                (FX_DTIME, D_1_8),
                (FX_DFB, 30.0),
                (FX_REVERB, 22.0),
                (O1_WAVE, SINE),
            ],
            &[(LFO1, PITCH, st(0.12)), (LFO2, PITCH, st(0.06)), (MAC1, CUT, oct(2.0)), (MAC2, L1, 35.0)],
        ),
        pr(
            "Breath Pad",
            "Flutes",
            "flute",
            &[
                (SMP_LEVEL, 80.0),
                (O1_WAVE, AIR),
                (O1_LEVEL, 30.0),
                (UNI_VOICES, UNI5),
                (UNI_DETUNE, 35.0),
                (FLT_CUTOFF, 2300.0),
                (FLT_HPF, 180.0),
                (AMP_A, 380.0),
                (AMP_D, 2000.0),
                (AMP_S, 80.0),
                (AMP_R, 2000.0),
                (FX_CHORUS, 40.0),
                (FX_CMODE, ENSEMBLE),
                (FX_REVERB, 48.0),
                (FX_RSIZE, 4.0),
            ],
            &[(MAC1, CUT, oct(2.5)), (MAC2, L1, 40.0)],
        ),
        // ------------------------------------------------ pads
        pr(
            "String Machine",
            "Pads",
            "strings",
            &[
                (SMP_LEVEL, 85.0),
                (O1_WAVE, SAW),
                (O1_LEVEL, 26.0),
                (UNI_VOICES, UNI5),
                (UNI_DETUNE, 28.0),
                (UNI_WIDTH, 80.0),
                (AN_DRIFT, 25.0),
                (FLT_TYPE, LP24),
                (FLT_CUTOFF, 2800.0),
                (FLT_HPF, 200.0),
                (AMP_A, 260.0),
                (AMP_D, 1500.0),
                (AMP_S, 100.0),
                (AMP_R, 900.0),
                (FX_CHORUS, 55.0),
                (FX_CMODE, ENSEMBLE),
                (FX_REVERB, 34.0),
            ],
            &[(MAC1, CUT, oct(2.0)), (MAC2, L1, 40.0)],
        ),
        // the grand's attack swelled away, a detuned saw holding the chord after the strings fade
        pr(
            "Piano Pad",
            "Pads",
            "grand-piano",
            &[
                (O1_WAVE, SAW),
                (O1_LEVEL, 14.0),
                (UNI_VOICES, UNI3),
                (UNI_DETUNE, 26.0),
                (FLT_TYPE, LP24),
                (FLT_CUTOFF, 1400.0),
                (FLT_ENV, 1.0),
                (FLT_HPF, 120.0),
                (AMP_A, 90.0),
                (AMP_D, 4000.0),
                (AMP_S, 55.0),
                (AMP_R, 1800.0),
                (MOD_A, 400.0),
                (MOD_D, 3000.0),
                (FX_CHORUS, 30.0),
                (FX_REVERB, 50.0),
                (FX_RSIZE, 4.5),
            ],
            &[(MENV, CUT, oct(0.5)), (MAC1, CUT, oct(2.5)), (MAC2, L1, 40.0)],
        ),
    ]
}

/// One factory preset as the UI and the CLI see it: its instrument and its complete parameter set.
#[derive(Clone, Debug, Serialize)]
pub struct HybridPreset {
    pub name: &'static str,
    pub category: &'static str,
    pub instrument: &'static str,
    pub params: std::collections::BTreeMap<&'static str, f64>,
}

/// The Hybrid's part of the catalog. Its parameters are the synth's (`Catalog.synth.sections`)
/// plus `layer`; `base` holds the values a Hybrid starts from where they differ from the synth's
/// defaults ([`HYBRID_BASE`]).
#[derive(Clone, Debug, Serialize)]
pub struct HybridCatalog {
    pub layer: params::SectionDef,
    pub base: std::collections::BTreeMap<&'static str, f64>,
    pub categories: &'static [&'static str],
    pub presets: Vec<HybridPreset>,
}

pub fn catalog() -> HybridCatalog {
    HybridCatalog {
        layer: params::layer_section(),
        base: HYBRID_BASE.iter().map(|&(i, v)| (params::PARAMS[i].id, v as f64)).collect(),
        categories: CATEGORIES,
        presets: all()
            .iter()
            .map(|p| HybridPreset {
                name: p.name,
                category: p.category,
                instrument: p.instrument,
                params: super::rounded_params(&p.patch, true).collect(),
            })
            .collect(),
    }
}

/// A Hybrid state holding preset `name`: its instrument and its full parameter set.
pub fn preset_state(name: &str) -> Option<HybridState> {
    let p = by_name(name)?;
    Some(HybridState {
        instrument: p.instrument.to_owned(),
        synth: SynthState {
            preset: Some(p.name.to_owned()),
            params: super::rounded_params(&p.patch, true).map(|(k, v)| (k.to_owned(), v)).collect(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_complete_and_named_once() {
        let mut names: Vec<&str> = all().iter().map(|p| p.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all().len(), "duplicate preset names");
        for p in all() {
            assert!(CATEGORIES.contains(&p.category), "{}: category {}", p.name, p.category);
            assert!(p.patch[ix::SMP_LEVEL] > 0.0, "{}: no sample layer", p.name);
            // a preset is a state the ops accept and that resolves back to its patch
            let s = preset_state(p.name).unwrap();
            let back = params::resolve_hybrid(&s);
            for (i, (a, b)) in back.iter().zip(p.patch.iter()).enumerate() {
                assert!((a - b).abs() < 1e-3 * b.abs().max(1.0), "{}: {} {a} != {b}", p.name, params::PARAMS[i].id);
            }
        }
        // every category has a preset
        for c in CATEGORIES {
            assert!(all().iter().any(|p| p.category == *c), "no preset in {c}");
        }
    }
}

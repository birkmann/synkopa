# Hybrid

Channel Rack channels of kind `hybrid`: the recordings of a Synkopa Instruments instrument layered
with the built-in synth's oscillators in one voice. The recording is one more source of the synth
voice, so it goes through the same filter, envelopes, mod matrix, macros and effects as the
oscillators: a kalimba through a dotted delay, a piano under a tape wobble, a flute with a
low-pass and a vibrato that comes in on held notes. Add it from the Channel Rack's **+** menu
(**Hybrid**, presets by what the sound is for) or with `synkopa channels --hybrid "Glass Bell"`.

Project format:

```json
{"kind": "hybrid", "hybrid": {"instrument": "glockenspiel", "preset": "Glass Bell", "params": {"smp_level": 100, "flt_cutoff": 3600}}}
```

`instrument` is a Synkopa Instruments catalog id (default `grand-piano`); `preset` is the factory
preset the values came from, or `null` once edited. `params` are the synth's
parameter ids (see `docs/synth.md`) plus the sample layer's below. A missing id plays the Hybrid's
starting value (`Catalog.hybrid.base`: the layer at 100 %, oscillator 1 at 0, so a new Hybrid
plays its instrument alone), else the synth's default.

## The sample layer

| id | range | what it does |
| --- | --- | --- |
| `smp_level` | 0 – 200 %, default 100 % | level of the recordings (100 % = as the instrument is levelled) |
| `smp_coarse` | ±24 st | tuning of the recordings against the oscillators |
| `smp_fine` | ±100 cents | |
| `smp_start` | 0 – 500 ms | skips the start of each recording (its attack) |
| `smp_oscfade` | 0 – 2000 ms | the oscillators (and sub and noise) fade in over this time, so the recording speaks first |

These five exist only on a Hybrid: `putChannel` rejects them on a `synth` channel, and the synth's
catalog and presets do not carry them.

**Which recording plays.** At note-on the voice asks the instrument's bank for the regions of the
key and velocity, as Synkopa Instruments does, and reads up to two of them (the loudest: velocity
layers that crossfade). The velocity picks the recording; its level comes from the voice's own
velocity curve, the same for the oscillators. The instrument's first articulation plays; a keyswitch
key starts no recording. Key-release recordings and a guitar's string logic are Synkopa
Instruments' alone.

**Pitch.** The recording follows the voice's pitch, so glide, slide notes, pitch bend and matrix
pitch modulation (vibrato, tape wow) move it with the oscillators. A legato note re-pitches the
recording that is sounding instead of starting the new key's.

**Length.** A recording plays to its end (a looped region loops while the key is held). A pad
whose recording ends after a few seconds goes on with its oscillators.

**The oscillator fade.** A struck string or bar takes 10–20 ms to reach its level and an
oscillator none; layered at the same instant, the oscillator is heard ahead of the recording, as
a flam. `smp_oscfade` brings the oscillators in under the attack (`hybrid_probe` prints when each
layer of a preset reaches −30, −12 and −3 dB of its peak).

## How it works

A Hybrid channel is a `poly::SynthInst` like a synth channel (`VoiceKind::Synth`): automation,
slides, mono and legato, the parallel render and the offline bounce are the synth's. The
instrument's `KeysBank` is the one Synkopa Instruments loads (`Engine::keys_instruments` lists a
Hybrid's instrument too, so the app loads it when a channel needs it, drops it when none does and
refuses a bounce while it is missing). The instance never owns the bank: `SynthBank::render`
borrows it from the channel table for the block (`ChanRt.keys`), so a 100 MB bank is never
dropped on the audio thread. A voice keeps plain indices into the bank; when the bank's address
changes (another instrument, a reload) the sounding layers stop.

No allocation, lock or I/O in the callback: `KeysBank::pick` and `Pcm::sample` are the calls
Synkopa Instruments' voices make.

## Presets

13 factory presets (`crates/engine/src/poly/hybrid.rs`), each naming its instrument:

| category | presets |
| --- | --- |
| Bells | Glass Bell (glockenspiel), Dark Chime (tubular bells), Vibe Haze (vibraphone) |
| Keys | Felt Dream (upright piano), Tape Piano (grand piano), FM Glow (FM electric piano) |
| Plucks | Kalimba Sky (kalimba), Marimba Sub (marimba), Harp Glass (harp) |
| Flutes | Lo-Fi Flute, Breath Pad (flute) |
| Pads | String Machine (string section), Piano Pad (grand piano) |

In every preset Macro 1 opens the filter and Macro 2 brings in more of oscillator 1. Only the
grand piano ships in the app: a preset on another instrument shows **Download** in the window's
sample-layer strip, and until the kit is there only its oscillators sound.

Levels: `fx_out` of every preset is set by measurement, like the synth's. `hybrid_lab levels
<kits>` renders one note (velocity 100, 2 s held, C4 or the nearest C in the instrument's range)
and prints the trim that brings it to the target: −18 LUFS for struck and plucked categories,
−20 for Flutes, −21 for Pads (a held chord of a sustained sound is as loud as a line of plucks),
12 dB lower for polyphonic patches (`POLY_HEADROOM`), and never above −3 dBTP before that
headroom. The tool needs the instruments' recordings on disk (`node scripts/keys-kits.mjs`), so
the trims are not checked in CI. `hybrid_lab demos <kits> <out>` renders four bars on each preset.

The presets were reviewed by ear over two rounds on those demos (an audio model's notes, then the
author's): the first round's oscillator layers were too loud and too early, which the lower
levels and the oscillator fade answer.

## CLI

```sh
synkopa channels --hybrid "Glass Bell"                  # "" = the grand piano's recordings alone
synkopa channels --hybrid "" --instrument kalimba       # another instrument under the plain patch
synkopa channels --ch "Glass Bell" --preset "Dark Chime"
synkopa channels --ch "Glass Bell" --instrument vibraphone
synkopa channels --ch "Glass Bell" --param smp_oscfade --value 60
synkopa catalog                                          # "hybrid": the layer's parameters, base values and presets
```

## Not there (yet)

- A choice of articulation for the layer (a flute plays its sustain, not its staccato).
- The layer's level as a matrix destination, and an envelope of its own.
- More than one instrument per patch.
- Sustain loops in the catalog's instruments: a held string or flute note of the layer lasts as
  long as its recording.

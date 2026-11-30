# Bloom

A creative effect that turns recorded chords into something new: pads, drones, bells, shimmer,
rhythmic patterns. Three stages, each with its own mix, under four macros and a tempo-synced
Pulse. Code: `crates/engine/src/dsp/bloom.rs` (tests in `bloom_tests.rs`); window:
`ui/src/views/fx/bloom.ts` (picture) and `ui/src/views/fx/BloomPanel.tsx` (controls); the macro
mapping and voicing are mirrored in `ui/src/lib/bloom.ts`.

```text
 Serial:   in ─ Grains ─ Resonate ─ Shimmer ─┐
 Modal:    in ─ Resonate ─ Grains ─ Shimmer ─┼─ low/high cut ─ filter ─ drive ─ duck ─ leveler ─ pump ─ safety ─ out
 Parallel: in ─ (Grains ∥ Resonate) ─ Shimmer┘
```

## Stages

| Stage | What it is | Key details |
|---|---|---|
| **Grains** | Up to 32 windowed grains reading a 4 s record of the input | Pitch-up grains read ½-band (≤ +12 st) or ¼-band (≤ +24 st) Kaiser-filtered copies of the record, so nothing aliases (a raw Hermite read at +24 st folds everything above fs/8 back at full level). Pitch jumps are quantized: octaves, octaves + fifths, a ±0.3 st detune, free, or scale steps. Every grain starts at least 15 ms back with a few cents of detune, so zero spray never combs. The bus is normalized by the expected overlap (rate × size × window energy), more strongly when grains are coherent. Hold stops recording. |
| **Resonate** | 24 slots of zero-delay-feedback state-variable band-passes (≤ 16 ringing), normalized to 0 dB at their centre | Tuned to the song's key and scale (`Song`: the engine writes them into two slots after the parameters, `catalog::param_block_in`, so automating the choices still resolves Song) or a chosen one; with no song key the bank is on C, chromatic (Fifths = C and G, Triad = C major, Scale = all 12 notes). Voicing: root and fifth, tonic triad, or the scale, in C3–C5, each note with 1–4 partials. Inharmonicity morphs stiff string → church bell (1, 1.2, 1.5, 2) → free bar (1, 2.756, 5.404, 8.933). Retuning keeps common modes ringing, rings the rest out in 250 ms. Makeup: half the dB a long decay loses on plucked input, plus up to +12 dB for off-scale bell partials. |
| **Shimmer** | 8-line feedback delay network (Householder feedback, 4-step Hadamard diffuser on the input) with a two-tap splice pitch shifter in every line | Diffusion spreads the line lengths: low = pitched echoes, high = a wash. Each pass is low-passed before the shifter (at 0.45 fs / ratio), damped, high-passed at 150 Hz and soft-clipped; feedback ≤ 0.98. Intervals +12, +7, −12, +24, ±12, ±12 ct detune, reversed +12. Splice heads start a random few ms back each cycle, so the splice rate never repeats exactly. |

## Macros

Bipolar, −100…+100 %, 0 = the preset as designed (`dsp::bloom::effective`):

| Macro | Moves |
|---|---|
| **Density** | grain rate ×4^d (synced: halves the note value per half of its travel), resonator decay ×3^d, grain feedback +0.3 d |
| **Pitch** | pitch-jump probability +0.5 p, shimmer shift +0.5 p, brightness +0.3 p |
| **Motion** | spray ×2^(1.5 m) (+0.3 s above 0), reverse +0.4 m, pan +0.4 m, drift |
| **Space** | shimmer mix +0.4 s, feedback toward 1 (×2^(−1.5 s) of what is left), diffusion +0.3 s |

## Pulse, colour, level

- **Pulse**: a tempo-synced LFO (sine, triangle, ramp, square, stepped random; 1/16 … 2 bars; on
  the song's beat while it plays) on one target: the filter cutoff (down to 4 octaves below its
  setting), the wet level (pump), whether grains may start (gate), or the grains' pitch in scale
  steps up to an octave (a melody over the chord).
- **Colour**: a resonant ZDF low-pass (Q 0.5 … ≈12) and a tanh drive, unity for small signals.
- **Duck** lowers the effect by up to 12 dB while the input plays. The **leveler** holds the
  output's power near the input's (−12 … +18 dB, 0.4 s down / 0.8 s up, only while there is
  input), so presets and macro moves stay level-matched. A soft clip above −1 dBFS never passes 0.

## Verification

`cargo test -p wave-engine --lib dsp::bloom`: no aliasing at +24 st (8 and 12 kHz tones: < −65 dB),
no clicks from crowded, stolen, pitched grains (nothing above 8 kHz over −60 dBFS), the grain bus
within ±3 dB across densities and sizes, resonator modes within ±0.5 cent and T60 within ±5 % at
44.1 and 192 kHz, retuning a ringing 12 s bank stays finite, the shimmer decays at feedback 98 %
(no DC), output independent of block size (< −90 dBFS), every preset finite, ≤ 0 dBFS and within
±3 dB of the input on a strummed progression, scale steps stay in the scale, the Pulse pumps and
sweeps on the beat.

Listening demos and CPU: `cargo run -p wave-engine --release --example bloom_demos -- <audio>
<out dir> <key 0-11> <scale 0-4> [bpm] [start s] [seconds]` writes one MP3 per preset (dry, then
wet with a 4 s tail) and prints levels and CPU. On an acoustic-guitar loop the presets sit within
−3.8 … +0.6 dB of the input; CPU averages 2.7 % of one core (worst preset 3.9 %, 128-sample
blocks, 44.1 kHz).

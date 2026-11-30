use wave_engine::sources::{write_flac, write_wav};

fn sine(sr: u32, secs: f32, amp: f32) -> Vec<f32> {
    let n = (sr as f32 * secs) as usize;
    (0..n)
        .flat_map(|i| {
            let v = amp * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin();
            [v, v]
        })
        .collect()
}

#[test]
fn flac_header_size_and_decode_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    for (sr, bits, secs) in [(44_100u32, 16u16, 2.0f32), (48_000, 24, 2.0)] {
        let path = dir.path().join(format!("t_{sr}_{bits}.flac"));
        let audio = sine(sr, secs, 0.5);
        write_flac(&path, &audio, sr, bits, false).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"fLaC", "FLAC magic leads the file");
        // A pure 440 Hz tone compresses to under one byte per stereo sample.
        assert!(bytes.len() < audio.len(), "FLAC {} bytes vs {} samples", bytes.len(), audio.len());
        let d = wave_audio_file::decode_stereo(&path, |_| None).unwrap();
        assert!((d.seconds() - f64::from(secs)).abs() < 0.01, "decoded {} s", d.seconds());
    }
}

#[test]
fn flac_roundtrip_precision_per_bit_depth() {
    let dir = tempfile::tempdir().unwrap();
    let audio = sine(48_000, 0.5, 0.5);
    for (bits, tol) in [(16u16, 2.0f32 / 32768.0), (24, 2.0 / 8_388_608.0)] {
        let path = dir.path().join(format!("q_{bits}.flac"));
        write_flac(&path, &audio, 48_000, bits, false).unwrap();
        let d = wave_audio_file::decode_stereo(&path, |_| None).unwrap();
        let out = d.data;
        assert_eq!(out.len(), audio.len(), "frame count preserved at {bits} bits");
        let err = audio.iter().zip(out.iter()).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(err <= tol, "max error {err} exceeds {tol} at {bits} bits");
    }
}

#[test]
fn flac_short_file_survives_the_last_block_fix() {
    // flacenc's short last block lands in the STREAMINFO min block size, which symphonia
    // refuses; the writer pins min = max. Anything under one block must still decode.
    let dir = tempfile::tempdir().unwrap();
    for frames in [1usize, 100, 4_095] {
        let path = dir.path().join(format!("short_{frames}.flac"));
        write_flac(&path, &vec![0.25f32; frames * 2], 44_100, 16, false).unwrap();
        let d = wave_audio_file::decode_stereo(&path, |_| None).unwrap();
        assert_eq!(d.data.len(), frames * 2, "{frames} frames decode whole");
    }
}

#[test]
fn flac_dither_and_validation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dith.flac");
    // Non-finite samples become silence, dither stays within ±1 LSB of the 16-bit depth.
    let audio = [2.0f32, -2.0, f32::NAN, 0.0];
    write_flac(&path, &audio, 44_100, 16, true).unwrap();
    let d = wave_audio_file::decode_stereo(&path, |_| None).unwrap();
    // The ±2.0 pair clips to full scale; NaN and the true zero decode back as silence.
    assert!(d.data[0].abs() <= 1.0 && d.data[1].abs() <= 1.0, "clipped pair stays full scale");
    for v in &d.data[2..] {
        assert!(v.abs() <= 2.0 / 32768.0, "silence left at {v}");
    }
    assert!(write_flac(&path, &audio, 44_100, 32, false).is_err(), "32-bit refused");
    assert!(write_flac(&path, &[0.0f32, 0.0, 0.0], 44_100, 16, false).is_err(), "odd sample count refused");
    assert!(write_flac(&path, &[], 44_100, 16, false).is_err(), "empty audio refused");
}

#[test]
fn flac_is_smaller_than_a_wav_of_the_same_audio() {
    let dir = tempfile::tempdir().unwrap();
    let audio = sine(44_100, 3.0, 0.6);
    let wav = dir.path().join("same.wav");
    let flac = dir.path().join("same.flac");
    write_wav(&wav, &audio, 44_100).unwrap();
    write_flac(&flac, &audio, 44_100, 16, false).unwrap();
    assert!(
        std::fs::metadata(&flac).unwrap().len() * 2 < std::fs::metadata(&wav).unwrap().len(),
        "tonal 16-bit FLAC should be well under half the float WAV"
    );
}

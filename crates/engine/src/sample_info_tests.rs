use super::*;

fn tags(s: &str) -> NameTags {
    name_tags(s, "")
}

#[test]
fn names_give_tempo_key_and_kind() {
    assert_eq!(tags("SO_Drums_124_Am").bpm, Some((124.0, false)));
    assert_eq!(tags("SO_Drums_124_Am").key, Some((9, true)));
    assert_eq!(tags("pad 128bpm C#m").bpm, Some((128.0, true)));
    assert_eq!(tags("pad 128bpm C#m").key, Some((1, true)));
    assert_eq!(tags("bpm90_guitar").bpm, Some((90.0, true)));
    assert_eq!(tags("loop-keys-sinister-148-cmin").key, Some((0, true)));
    assert_eq!(tags("loop-rhodes-suspense-70-csharpmin").key, Some((1, true)));
    assert_eq!(tags("loop-piano-ambient-104-dsharp").key, Some((3, false)));
    assert_eq!(tags("loop-piano-arp-165-ebmin").key, Some((3, true)));
    assert_eq!(tags("Strings Bb 100").key, Some((10, false)));
    assert_eq!(tags("Chords A minor 120").key, Some((9, true)));
    assert_eq!(tags("Chords Fmaj").key, Some((5, false)));
    assert_eq!(tags("Rhodes key E 95").key, Some((4, false)));
    // a lone letter is a variation, `bpm` is not B flat, a drum machine is not a tempo
    assert_eq!(tags("Kick A").key, None);
    assert_eq!(tags("Snare e 02").key, None);
    assert_eq!(tags("Top 120bpm").key, None);
    assert_eq!(tags("808 Kick 01").bpm, None);
    assert_eq!(tags("drum_loop_01").kind, Some(SampleKind::Loop));
    assert_eq!(tags("Clap One Shot").kind, Some(SampleKind::OneShot));
    assert_eq!(tags("Brass_Stab_C").kind, Some(SampleKind::OneShot));
    assert_eq!(name_tags("Kick Hard", "Drum One Shots").kind, Some(SampleKind::OneShot));
    assert_eq!(name_tags("Groove 3", "Top Loops").kind, Some(SampleKind::Loop));
    // the file's own word beats its folder's
    assert_eq!(name_tags("Fill Loop", "One Shots").kind, Some(SampleKind::Loop));
}

#[test]
fn a_tempo_folds_to_the_song() {
    assert_eq!(fold_tempo(70.0, 140.0), 140.0);
    assert_eq!(fold_tempo(170.0, 85.0), 85.0);
    assert_eq!(fold_tempo(124.0, 128.0), 124.0);
    assert_eq!(fold_tempo(100.0, 128.0), 100.0);
    assert_eq!(fold_tempo(110.0, 220.0), 220.0);
    assert_eq!(fold_tempo(60.0, 175.0), 240.0); // two octaves up: 1.37 vs 0.69 ratio
}

const SR: u32 = 44_100;

/// A drum loop: decaying noise hits on every beat, `beats` long at `bpm`.
fn drum_loop(bpm: f64, beats: f64) -> Vec<f32> {
    let n = (beats * 60.0 / bpm * SR as f64).round() as usize;
    let mut x = vec![0f32; n];
    let mut seed = 7u32;
    let beat = 60.0 / bpm * SR as f64;
    for k in 0..beats as usize * 2 {
        let at = (k as f64 * beat / 2.0) as usize;
        let amp = if k % 2 == 0 { 1.0 } else { 0.4 };
        for i in 0..(SR as usize / 20).min(n - at) {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 9) as f32 / (1u32 << 23) as f32 - 0.5;
            x[at + i] += amp * noise * (-(i as f32) / 600.0).exp();
        }
    }
    x
}

/// A held A-minor chord with a soft pulse on every beat, so it is a loop and tonal.
fn chord_loop(bpm: f64, beats: f64) -> Vec<f32> {
    let n = (beats * 60.0 / bpm * SR as f64).round() as usize;
    let beat = 60.0 / bpm * SR as f64;
    let freqs = [220.0f32, 261.63, 329.63, 110.0];
    (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            let ph = (i as f64 % beat) as f32 / SR as f32;
            let env = 0.35 + 0.65 * (-ph * 9.0).exp();
            env * freqs.iter().map(|f| (std::f32::consts::TAU * f * t).sin()).sum::<f32>() * 0.2
        })
        .collect()
}

#[test]
fn a_bar_cut_drum_loop_gets_its_exact_tempo_and_no_key() {
    for (bpm, beats) in [(124.0, 8.0), (90.0, 4.0), (174.0, 16.0)] {
        let info = analyze_mono(&drum_loop(bpm, beats), SR, Path::new("untitled 3.wav"));
        assert_eq!(info.kind, SampleKind::Loop, "{bpm}");
        let t = info.tempo.unwrap();
        assert!(near_octave(t.bpm, bpm, 0.001), "{bpm}: heard {}", t.bpm);
        assert_eq!(t.from, Origin::Audio);
        assert_eq!(info.key, None, "noise has no key");
        assert_eq!(info.feat.len(), FEATURES);
    }
}

#[test]
fn a_tonal_loop_gets_its_key() {
    let info = analyze_mono(&chord_loop(100.0, 8.0), SR, Path::new("keys.wav"));
    assert_eq!(info.kind, SampleKind::Loop);
    let k = info.key.expect("a clear chord has a key");
    assert_eq!((k.root, k.minor), (9, true));
}

#[test]
fn the_name_wins_over_the_audio_and_a_bare_number_must_fit() {
    let x = drum_loop(120.0, 8.0);
    // the length says 120 (or 60/240): a name saying 120 is confirmed and kept
    let a = analyze_mono(&x, SR, Path::new("Top_120_Am.wav"));
    assert_eq!(a.tempo.map(|t| (t.bpm, t.from)), Some((120.0, Origin::Name)));
    assert_eq!(a.key.map(|k| (k.root, k.minor, k.from)), Some((9, true, Origin::Name)));
    // a bare number the length does not fit is not a tempo (a take number, a pack id)
    let b = analyze_mono(&x, SR, Path::new("Top_97.wav"));
    assert_eq!(b.tempo.map(|t| (t.bpm, t.from)), Some((120.0, Origin::Audio)));
    // written with "bpm" it is trusted as is
    let c = analyze_mono(&x, SR, Path::new("Top 97bpm.wav"));
    assert_eq!(c.tempo.map(|t| t.bpm), Some(97.0));
}

#[test]
fn hits_and_short_sounds_are_one_shots() {
    let hit: Vec<f32> = drum_loop(120.0, 1.0)[..SR as usize / 4].to_vec();
    assert_eq!(analyze_mono(&hit, SR, Path::new("kick.wav")).kind, SampleKind::OneShot);
    // two seconds is one bar at 120, but a single decaying chord stab is not a loop
    let stab: Vec<f32> = (0..SR as usize * 2).map(|i| (i as f32 * 0.03).sin() * (-(i as f32) / 8000.0).exp()).collect();
    assert_eq!(analyze_mono(&stab, SR, Path::new("stab.wav")).kind, SampleKind::OneShot);
    // the name says so
    assert_eq!(analyze_mono(&drum_loop(120.0, 8.0), SR, Path::new("Perc One Shot.wav")).kind, SampleKind::OneShot);
    assert!(analyze_mono(&[], SR, Path::new("empty.wav")).tempo.is_none());
}

/// The standard library is labelled ground truth: every file in a `Loops` group is a loop cut
/// to whole bars at the tempo in its name, and every other file is a one-shot. Measures the
/// audio alone (the files analysed under a name that says nothing) and with their names.
#[test]
fn standard_library_is_classified_like_its_labels() {
    let (mut loops, mut loop_ok, mut shots, mut shot_ok, mut keyed, mut key_ok, mut perc_keyed) = (0, 0, 0, 0, 0, 0, 0);
    let mut misses = vec![];
    for f in crate::factory::listed_files() {
        let a = Audio::load_path(&crate::factory::lib_path(f.file), Path::new(".")).unwrap();
        let named = analyze(&a, Path::new(f.file));
        let blind = analyze(&a, Path::new("sample.wav"));
        if f.group.ends_with("Loops") {
            loops += 1;
            let stem = f.file.trim_end_matches(".ogg");
            let truth: f64 = stem.split('-').find_map(|p| p.parse().ok()).unwrap();
            // with its name: always right
            assert_eq!(named.kind, SampleKind::Loop, "{}", f.file);
            assert_eq!(named.tempo.unwrap().bpm, truth, "{}", f.file);
            // by ear: the tempo or its half / double
            if blind.kind == SampleKind::Loop && near_octave(blind.tempo.unwrap().bpm, truth, 0.005) {
                loop_ok += 1;
            } else {
                misses.push(format!("{} heard {:?}", f.file, blind.tempo.map(|t| t.bpm)));
            }
            if let Some((root, minor)) = name_tags(stem, "").key {
                keyed += 1;
                if blind.key.is_some_and(|k| k.root == root && k.minor == minor) {
                    key_ok += 1;
                } else {
                    misses.push(format!("{} key heard {:?}", f.file, blind.key));
                }
            }
            if f.group == "Perc Loops" && blind.key.is_some() {
                perc_keyed += 1;
                misses.push(format!("{} drums with a key {:?}", f.file, blind.key));
            }
        } else {
            shots += 1;
            if named.kind == SampleKind::OneShot {
                shot_ok += 1;
            } else {
                misses.push(format!("{} ({}) taken for a loop at {:?}", f.file, f.group, named.tempo.map(|t| t.bpm)));
            }
        }
    }
    eprintln!(
        "loops by ear {loop_ok}/{loops}, one-shots {shot_ok}/{shots}, keys by ear {key_ok}/{keyed}, drum loops with a key {perc_keyed}\n{}",
        misses.join("\n")
    );
    assert!(loop_ok * 100 >= loops * 85, "loops by ear {loop_ok}/{loops}");
    assert!(shot_ok * 100 >= shots * 98, "one-shots {shot_ok}/{shots}");
    assert!(key_ok * 10 >= keyed * 6, "keys {key_ok}/{keyed}");
    assert!(perc_keyed <= 1, "drum loops given a key: {perc_keyed}");
}

/// "Find similar" on the standard library: the nearest files to a one-shot are mostly of its
/// own group (kicks for a kick, hats for a hat), measured as precision of the five nearest.
#[test]
fn similar_sounds_come_from_the_same_group() {
    let files: Vec<_> = crate::factory::listed_files().filter(|f| !f.group.ends_with("Loops")).collect();
    let infos: Vec<SampleInfo> = files
        .iter()
        .map(|f| analyze(&Audio::load_path(&crate::factory::lib_path(f.file), Path::new(".")).unwrap(), Path::new("sample.wav")))
        .collect();
    let pool: Vec<&SampleInfo> = infos.iter().collect();
    let mut per_group: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
    for (i, f) in files.iter().enumerate() {
        let near = similar(i, &pool, 5);
        assert!(near.iter().all(|(j, _)| *j != i && pool[*j].kind == pool[i].kind));
        assert!(near.windows(2).all(|w| w[0].1 <= w[1].1));
        let e = per_group.entry(f.group).or_default();
        e.0 += near.iter().filter(|(j, _)| files[*j].group == f.group).count();
        e.1 += near.len();
    }
    let (hit, all) = per_group.values().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    let chance: f32 = per_group
        .keys()
        .map(|g| {
            let n = files.iter().filter(|f| f.group == *g).count() as f32;
            n * n
        })
        .sum::<f32>()
        / (files.len() as f32).powi(2);
    eprintln!(
        "precision@5 {:.2} (chance {:.2}): {:?}",
        hit as f32 / all as f32,
        chance,
        per_group.iter().map(|(g, (h, a))| format!("{g} {:.2}", *h as f32 / *a as f32)).collect::<Vec<_>>()
    );
    assert!(hit as f32 / all as f32 >= 0.5, "precision@5 {hit}/{all}");
    assert!(similar(99_999, &pool, 5).is_empty());
}

#[test]
fn the_tempo_only_path_decides_like_the_full_analysis() {
    for (x, name) in [
        (drum_loop(124.0, 8.0), "untitled.wav"),
        (drum_loop(97.0, 8.0), "Top 97bpm.wav"),
        (drum_loop(120.0, 1.0)[..SR as usize / 4].to_vec(), "kick.wav"),
    ] {
        let full = analyze_mono(&x, SR, Path::new(name));
        let a = Audio::from_stereo(x.iter().flat_map(|v| [*v, *v]).collect(), SR, 1);
        let quick = loop_tempo(&a, Path::new(name));
        assert_eq!(quick, (full.kind == SampleKind::Loop).then(|| full.tempo.unwrap().bpm), "{name}");
    }
}

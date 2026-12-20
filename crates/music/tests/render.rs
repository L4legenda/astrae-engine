use astrae_music::{Draft, RATE, Score, Style, render, write_wav};

fn score(style: Style) -> Score {
    Draft {
        style,
        bars: Some(2),
        root: None,
        bpm: Some(128.),
        seed: 42,
    }
    .compose()
    .unwrap()
}

#[test]
fn studio_publishes_only_complete_renders_and_cleans_up_on_cancel() {
    use astrae_music::studio::{self, Progress};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let score = score(Style::NightRoom);
    let mut seen = false;
    let name = "После смены 01";
    let aborted = studio::save(root, name, &score, |stage| {
        assert!(!root.join(name).exists());
        if stage == Progress::Reverb {
            let pending = studio::pending(root);
            assert_eq!(pending.len(), 1);
            let (path, job) = &pending[0];
            assert_eq!(job.name, name);
            assert!(matches!(job.progress, Progress::Synth { .. }));
            assert_eq!(
                studio::read_score(&path.join("score.json"))?.seed,
                score.seed
            );
            seen = true;
            anyhow::bail!("cancel");
        }
        Ok(())
    });
    assert!(aborted.is_err() && seen);
    assert_eq!(root.read_dir().unwrap().count(), 0);
    let mut steps = Vec::new();
    let saved = studio::save(root, name, &score, |step| {
        steps.push(step);
        Ok(())
    })
    .unwrap();
    assert!(steps.ends_with(&[
        Progress::Reverb,
        Progress::Master,
        Progress::Writing,
        Progress::Writing
    ]));
    assert!(studio::pending(root).is_empty());
    assert!(saved.directory.join("track.wav").is_file());
    assert!(saved.directory.join("score.json").is_file());
    assert!(studio::save(root, name, &score, |_| Ok(())).is_err());
    assert_eq!(root.read_dir().unwrap().count(), 1);
}

#[test]
fn studio_names_are_single_portable_path_components() {
    use astrae_music::studio::validate_name;
    for bad in [
        "", "  ", "a/b", "a\\b", "X:foo", "track.", ".", "..", "nul", "cOn", "COM¹", "lPt7",
        "ending ", " leading",
    ] {
        assert!(validate_name(bad).is_err(), "{bad:?}");
    }
    for ok in ["Тёмный кабинет", "夜 02", "Ночь-2", "piano_01"] {
        validate_name(ok).unwrap();
    }
    assert!(validate_name(&"ы".repeat(65)).is_err());
}

#[test]
fn drafts_produce_valid_looping_pcm() {
    for style in [
        Style::QuietPiano,
        Style::Suspense,
        Style::NightRoom,
        Style::Pulse,
    ] {
        let song = score(style);
        let audio = render(&song).unwrap();
        assert_eq!(audio.len(), (3.75 * RATE as f64).round() as usize);
        assert!(
            audio
                .iter()
                .flatten()
                .all(|x| x.is_finite() && x.abs() < 1.)
        );
        assert!(audio.iter().flatten().any(|x| x.abs() > 0.06));
        assert!(audio.iter().any(|[l, r]| (l - r).abs() > 0.001));
        let mut wav = Vec::new();
        write_wav(&mut wav, &audio, true).unwrap();
        let reader = hound::WavReader::new(&wav[..]).unwrap();
        assert_eq!(reader.spec().sample_rate, RATE as u32);
        assert_eq!(reader.duration() as usize, audio.len());
        assert_eq!(&wav[36..40], b"smpl");
        assert_eq!(&wav[92..96], &(audio.len() as u32 - 1).to_le_bytes());
        assert_eq!(
            u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize,
            wav.len() - 8
        );
    }
}

#[test]
fn repeated_drafts_are_stable_and_parameters_are_checked() {
    let mut s = score(Style::NightRoom);
    let a = render(&s).unwrap();
    let saved = serde_json::to_vec(&s).unwrap();
    assert_eq!(a, render(&serde_json::from_slice(&saved).unwrap()).unwrap());
    s.seed += 1;
    assert_ne!(a[100], render(&s).unwrap()[100]);
    s.tracks[0].repeat = Some(0.);
    assert!(render(&s).is_err());
    s.tracks[0].repeat = None;
    s.tracks[0].notes[0].pitch = 120;
    assert!(s.validate().is_err());
    s.bpm = f64::NAN;
    assert!(s.validate().is_err());
}

#[test]
fn last_note_wraps_with_its_reverb_only_for_loops() {
    let mut s: Score = serde_json::from_str(
        r#"{"bpm":120,"bars":1,"reverb":0.7,
        "tracks":[{"instrument":"pad","notes":[{"pitch":52,"at":3,"beats":2}]}]}"#,
    )
    .unwrap();
    let a = render(&s).unwrap();
    assert!(a[..500].iter().flatten().any(|x| x.abs() > 0.01));
    for c in 0..2 {
        assert!((a[0][c] - a.last().unwrap()[c]).abs() < 0.02);
    }
    s.looping = false;
    let a = render(&s).unwrap();
    assert!(a[..RATE].iter().flatten().all(|x| *x == 0.));
    assert_eq!(a.last(), Some(&[0., 0.]));
}

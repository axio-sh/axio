use super::*;
#[test]
fn pcm_is_bounded_and_non_audio_is_rejected() {
    assert!(pcm(b"unknown").is_none());
    let mut wave = vec![0u8; 44];
    wave[..4].copy_from_slice(b"RIFF");
    wave[8..16].copy_from_slice(b"WAVEfmt ");
    wave[16] = 16;
    wave[20] = 1;
    wave[22] = 1;
    wave[24..28].copy_from_slice(&16000u32.to_le_bytes());
    wave[34] = 16;
    wave[36..40].copy_from_slice(b"data");
    wave[40] = 4;
    wave.extend_from_slice(&[1, 0, 255, 255]);
    assert_eq!(pcm(&wave), Some(vec![1, -1]));
    wave[22] = 2;
    assert!(pcm(&wave).is_none());
}
#[test]
fn only_the_active_released_turn_can_finish() {
    let (mut trial, tx) = Listening::sample(12, false);
    tx.send(Event::Words("workspace status".into())).unwrap();
    let mut buffer = [0; 24];
    assert_eq!(trial.poll(11, &mut buffer, false), -1);
    assert_eq!(trial.poll(12, &mut buffer, false), 0);
    trial.release();
    assert_eq!(trial.poll(12, &mut buffer, false), 17);
    assert_eq!(&buffer[..16], b"workspace status");
    assert!(trial.poll(12, &mut buffer, false) < 0);
    let (mut trial, tx) = Listening::sample(15, true);
    tx.send(Event::Words("end".into())).unwrap();
    assert_eq!(trial.poll(15, &mut buffer, false), -6);
    trial.release();
    assert_eq!(trial.poll(15, &mut buffer, false), 4);
}
#[test]
fn sample_sources_never_open_capture_and_unprocessed_overlap_is_refused() {
    assert_eq!(input_kind(5), Some(Input::Microphone));
    assert_eq!(input_kind(0), Some(Input::Microphone));
    for i in [1, 2, 3, 4, 6, 7, 9, 10] {
        assert_ne!(input_kind(i), Some(Input::Microphone));
    }
    assert_eq!(input_kind(8), None);
    assert_eq!(input_kind(-1), None);
}
#[test]
fn local_prompt_is_one_stdin_line_with_prior_turns_kept_as_data() {
    let line = prompt_line(br#"[["why","rain"]]"#, "again?\n--help").unwrap();
    assert_eq!(line.lines().count(), 1);
    assert!(line.contains("rain"));
    assert!(line.contains(r"again?\n--help"));
    assert!(prompt_line(b"bad", "why").is_none());
}

#[test]
fn voice_components_cannot_resolve_into_a_project_opened_in_this_process() {
    let root = crate::project::fixture();
    let trusted = crate::project::fixture();
    let project = crate::project::Project::open(&root).unwrap();
    assert!(component(trusted.join("README.md"), false).is_some());
    assert!(component(project.root.join("src/clock.rs"), false).is_none());
    assert!(component(project.root.join("src"), true).is_none());
    assert!(component(project.root.clone(), true).is_none());
    #[cfg(unix)]
    {
        let alias = trusted.join("alias");
        std::os::unix::fs::symlink(&project.root, &alias).unwrap();
        assert!(component(alias.join("README.md"), false).is_none());
        assert!(component(alias.join("src"), true).is_none());
    }
    drop(project);
    assert!(
        std::thread::spawn(move || component(root.join("README.md"), false))
            .join()
            .unwrap()
            .is_none()
    );
}

#[test]
fn components_require_explicit_absolute_paths_of_the_expected_kind() {
    assert!(component("bin/shared".into(), false).is_none());
    assert!(component(std::env::current_dir().unwrap(), false).is_none());
    assert!(component(std::env::current_dir().unwrap(), true).is_some());
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    assert_eq!(component(exe.clone(), false), Some(exe));
}

#[test]
fn a_completed_decoder_can_leave_audio_queued_but_overflow_must_stop_the_turn() {
    let (tx, rx) = mpsc::sync_channel(1);
    assert!(audio::enqueue(&tx, vec![12]).is_some());
    assert!(audio::enqueue(&tx, vec![13]).is_none());
    drop(rx);
    assert!(audio::enqueue(&tx, vec![14]).is_some());
}

#[test]
fn ready_after_release_never_opens_a_device() {
    let (mut trial, tx) = Listening::sample(52, false);
    trial.release();
    tx.send(Event::Ready).unwrap();
    assert_eq!(trial.poll(52, &mut [0; 16], true), -3);
    assert!(trial.device.is_none());
}

#[test]
fn reordering_or_releasing_a_prepared_reply_never_opens_audio() {
    let (mut trial, tx) = Listening::sample(39, true);
    tx.send(Event::Prepared("answer".into(), vec![0; 320]))
        .unwrap();
    assert_eq!(trial.poll(38, &mut [0; 16], true), -1);
    trial.release();
    assert_eq!(trial.poll(39, &mut [0; 16], true), -3);
    assert!(trial.device.is_none() && trial.duplex.is_none());

    let mut unpaired = Listening::start(40, 8, None);
    assert_eq!(unpaired.poll(40, &mut [0; 16], true), -8);
    assert!(unpaired.device.is_none() && unpaired.duplex.is_none());
}

#[test]
fn muting_or_skipping_a_reply_during_render_keeps_ordinary_listening() {
    let ready = || Event::Prepared("answer".into(), vec![0; 320]);
    assert!(matches!(ready().for_playback(false), Event::Ready));
    assert!(matches!(ready().for_playback(true), Event::Prepared(..)));
    assert!(matches!(
        Event::Failed(-2).for_playback(false),
        Event::Failed(-2)
    ));
}

fn tone() -> Vec<i16> {
    (0..3200)
        .map(|n| ((n as f32 * 0.08).sin() * 4000.) as i16)
        .collect()
}

#[test]
fn batch_speech_ignores_quiet_and_brief_clicks_and_keeps_the_first_word() {
    let mut idle = batch::Utterance::default();
    let mut quiet = vec![0; 16_000];
    quiet[100] = 12000;
    assert_eq!(idle.push(&quiet, true), Some(false));
    assert!(idle.wav().is_none());

    let mut turn = batch::Utterance::default();
    let mut input = tone();
    input.extend([0; 16_000]);
    let end = input
        .chunks(257)
        .position(|slice| turn.push(slice, true) == Some(true))
        .unwrap();
    assert!((50..=70).contains(&end));
    let wav = turn.wav().unwrap();
    let decoded = pcm(&wav).unwrap();
    assert!(decoded.starts_with(&tone()));
    assert_eq!(
        u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize,
        wav.len() - 8
    );
    assert_eq!(
        u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize,
        wav.len() - 44
    );
}

#[test]
fn held_batch_audio_waits_through_a_pause_and_never_exceeds_the_turn_limit() {
    let mut turn = batch::Utterance::default();
    assert_eq!(turn.push(&tone(), false), Some(false));
    assert_eq!(turn.push(&[0; 16000], false), Some(false));
    assert_eq!(turn.push(&tone(), false), Some(false));
    assert!(pcm(&turn.wav().unwrap()).unwrap().ends_with(&tone()));
    let mut too_long = batch::Utterance::default();
    assert_eq!(too_long.push(&vec![1; 30 * 16000 + 1], false), None);
}

#[test]
fn batch_endpoint_releases_only_the_current_turn_before_the_final_arrives() {
    let (mut trial, tx) = Listening::sample(71, true);
    tx.send(Event::Endpoint).unwrap();
    let mut out = [0; 32];
    assert_eq!(trial.poll(70, &mut out, false), -1);
    assert_eq!(trial.poll(71, &mut out, false), -6);
    trial.release();
    assert_eq!(trial.poll(71, &mut out, false), 0);
    tx.send(Event::Words("workspace status".into())).unwrap();
    assert_eq!(trial.poll(71, &mut out, false), 17);
    assert!(trial.poll(71, &mut out, false) < 0);
}

#[test]
fn dropping_a_listener_cancels_a_pending_offline_decode_but_release_keeps_it_alive() {
    let (mut trial, _) = Listening::sample(74, false);
    let cancelled = trial.cancelled.clone();
    trial.release();
    assert!(!cancelled.load(std::sync::atomic::Ordering::Relaxed));
    drop(trial);
    assert!(cancelled.load(std::sync::atomic::Ordering::Relaxed));
}

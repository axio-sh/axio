//! On-demand smoke check against installed local programs and models.
//! Only generated sample sources are admitted. No playback device is opened.
use super::*;
use crate::{
    local,
    voice::{Effect, Mode, Session, Target},
};
use std::thread;

const HERE: Target = Target {
    project: 0,
    chat: 0,
    stamp: 1,
    turn: Some(7),
    project_turn: Some(7),
};

fn sample(id: u64, source: i32) -> String {
    assert!(matches!(source, 1..=3 | 6 | 7));
    assert_eq!(std::env::var("AXIO_TEST_MODELS").as_deref(), Ok("1"));
    let start = Instant::now();
    local::start(id, source, None);
    let mut released = source < 5;
    if released {
        local::end(id, true);
    }
    let mut bytes = [0; 4096];
    let count = loop {
        let n = local::poll(id, &mut bytes, false);
        if n == -6 && !released {
            released = true;
            local::end(id, true);
            continue;
        }
        if n != 0 || start.elapsed() >= crate::speech::BATCH_TIMEOUT {
            break n;
        }
        thread::sleep(Duration::from_millis(10));
    };
    local::end(id, false);
    assert!(released);
    assert!(count > 1, "offline sample {source} returned {count}");
    eprintln!("generated sample {source} elapsed {:?}", start.elapsed());
    String::from_utf8(bytes[..count as usize - 1].to_vec()).unwrap()
}

#[test]
#[ignore = "requires explicitly configured offline models"]
fn generated_words_preserve_the_command_boundary() {
    let mut s = Session::conversational();
    for source in 1..=3 {
        let mode = if source == 1 {
            Mode::Dictate
        } else {
            Mode::Question
        };
        let id = s.begin(mode, HERE, false).unwrap();
        let words = sample(id, source);
        s.release(mode, HERE, false);
        let action = s.event(id, 1, true, HERE, &words);
        match source {
            1 => {
                assert!(words.to_lowercase().contains("cancellation"));
                assert_eq!(action, Effect::Insert(HERE.stamp, &words));
            }
            2 => assert_eq!(action, Effect::Status),
            _ => assert_eq!(action, Effect::ConfirmStop(7)),
        }
        assert_eq!(s.event(id, 2, true, HERE, &words), Effect::None);
    }
}

#[test]
#[ignore = "requires explicitly configured offline models"]
fn generated_two_turn_conversation_renders_spoken_answers() {
    let mut session = Session::conversational();
    let mut dialogue = Dialogue::default();
    let mut id = session.start_conversation(HERE).unwrap();
    for source in [6, 7] {
        let question = sample(id, source);
        session.release(Mode::Conversation, HERE, false);
        assert_eq!(
            session.event(id, 1, true, HERE, &question),
            Effect::Talk(&question)
        );
        let prompt = CString::new(question.as_str()).unwrap();
        let previous = serde_json::to_vec(&dialogue.context()).unwrap();
        dialogue.begin(id, &question, 0);
        let req = Request {
            id,
            project: 0,
            chat: 0,
        };
        let start = Instant::now();
        local::reply(id, &previous, &prompt);
        let mut buf = vec![0; 16384];
        let answer = loop {
            thread::sleep(Duration::from_millis(20));
            let Some((state, text)) = req.poll(start, &mut buf) else {
                continue;
            };
            assert!(!text.contains("<think") && !text.contains("[end of text]"));
            assert!(dialogue.update(id, &text, state));
            if state == State::Streaming {
                continue;
            }
            assert!(
                state == State::Complete,
                "local generation did not complete"
            );
            break text;
        };
        if source == 7 {
            assert!(
                answer.to_lowercase().contains("topaz"),
                "missing remembered name"
            );
        }
        let speech = local::generated_audio(&answer).expect("rendered answer");
        assert!(speech.iter().any(|v| v.unsigned_abs() > 500));
        eprintln!(
            "sample turn {source} elapsed {:?}, {} rendered samples",
            start.elapsed(),
            speech.len()
        );
        if source == 6 {
            id = session.resume_conversation(id, HERE).unwrap();
        }
    }
    assert_eq!(dialogue.context().len(), 2);
}

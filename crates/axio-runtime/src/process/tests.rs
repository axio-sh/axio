//! Capture tests: what the door keeps of a child's output.

use std::sync::{Arc, Mutex};

use super::capture::Capture;
use super::{Keep, Kept, Limits, Output};

fn captured(limits: Limits, pieces: &[&[u8]]) -> Output {
    let mut capture = Capture::new(limits);
    for piece in pieces {
        capture.push(piece);
    }
    capture.output()
}

#[test]
fn output_within_the_limits_is_kept_whole() {
    let limits = Limits { bytes: 8, lines: 4 };
    let output = captured(limits, &[b"a\nb", b"\nc\nd\n"]);
    assert_eq!(output.head(), b"a\nb\nc\nd\n");
    assert_eq!(output.tail(), b"");
    assert!(!output.is_cut());
    assert!(captured(limits, &[]).is_empty());
}

#[test]
fn the_line_cap_keeps_whole_lines_from_each_end() {
    let lines: Vec<String> = (1..=10).map(|n| format!("{n}\n")).collect();
    let pieces: Vec<&[u8]> = lines.iter().map(|line| line.as_bytes()).collect();
    let output = captured(
        Limits {
            bytes: 1000,
            lines: 4,
        },
        &pieces,
    );
    assert_eq!(output.head(), b"1\n2\n");
    assert_eq!(output.tail(), b"9\n10\n");
    assert_eq!(output.omitted_lines(), 6);
    assert_eq!(output.omitted_bytes(), 12);
    // A last line without a line break counts as a line.
    let output = captured(
        Limits {
            bytes: 1000,
            lines: 2,
        },
        &[b"1\n2\n3\n4"],
    );
    assert_eq!((output.head(), output.tail()), (&b"1\n"[..], &b"4"[..]));
}

#[test]
fn the_byte_cap_bounds_memory_however_much_is_written() {
    let limits = Limits {
        bytes: 1024,
        lines: usize::MAX,
    };
    let mut capture = Capture::new(limits);
    let chunk: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
    for _ in 0..1024 {
        capture.push(&chunk);
        assert!(capture.retained() <= limits.bytes);
    }
    let output = capture.output();
    assert_eq!(output.head(), &chunk[..512]);
    assert_eq!(output.tail(), &chunk[chunk.len() - 512..]);
    assert_eq!(output.omitted_bytes(), 4096 * 1024 - 1024);
}

#[test]
fn a_cut_never_splits_a_character() {
    let text = "é".repeat(100);
    let output = captured(
        Limits {
            bytes: 7,
            lines: 10,
        },
        &[text.as_bytes()],
    );
    assert_eq!(output.head(), "é".as_bytes());
    assert_eq!(output.tail(), "éé".as_bytes());
    assert_eq!(output.omitted_bytes(), 200 - 6);
}

#[test]
fn the_latest_output_is_kept_across_the_start_and_the_end() {
    let limits = Limits {
        bytes: 8,
        lines: 100,
    };
    let mut capture = Capture::new(limits);
    let mut recent = Vec::new();
    capture.push(b"ab");
    capture.recent(3, &mut recent);
    assert_eq!((capture.written(), recent.as_slice()), (2, &b"ab"[..]));
    capture.push(b"cdefgh");
    capture.recent(3, &mut recent);
    assert_eq!((capture.written(), recent.as_slice()), (8, &b"fgh"[..]));
    capture.push(b"0123456789");
    capture.recent(6, &mut recent);
    assert_eq!((capture.written(), recent.as_slice()), (18, &b"6789"[..]));
}

/// A keeper that records what it is given.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<u8>>>);

impl Recorder {
    fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().clone()
    }
}

impl Keep for Recorder {
    fn write(&mut self, bytes: &[u8]) {
        self.0.lock().unwrap().extend_from_slice(bytes);
    }

    fn finish(self: Box<Self>) -> Kept {
        Kept::Saved {
            handle: "recorded".into(),
            bytes: self.bytes().len() as u64,
            complete: true,
        }
    }
}

#[test]
fn output_within_the_limits_is_never_kept() {
    let recorder = Recorder::default();
    let limits = Limits {
        bytes: 64,
        lines: 10,
    };
    let mut capture = Capture::keeping(limits, Box::new(recorder.clone()));
    capture.push(b"short\n");
    assert!(!capture.output().is_cut());
    assert!(capture.take_keep().is_none());
    assert!(recorder.bytes().is_empty());
}

#[test]
fn cut_output_is_kept_whole_while_memory_stays_bounded() {
    let recorder = Recorder::default();
    let limits = Limits {
        bytes: 1024,
        lines: usize::MAX,
    };
    let mut capture = Capture::keeping(limits, Box::new(recorder.clone()));
    let chunk: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
    let mut written = Vec::new();
    for _ in 0..256 {
        capture.push(&chunk);
        written.extend_from_slice(&chunk);
        // The keeper takes the output as it arrives, so memory holds only
        // the two ends and at most one early stretch.
        assert!(capture.retained() <= 2 * limits.bytes + chunk.len());
    }
    assert!(capture.output().is_cut());
    let keep = capture.take_keep().expect("a keeper for cut output");
    assert_eq!(recorder.bytes(), written);
    // Output after the keeper is taken, as after a cancellation, is not
    // kept.
    capture.push(b"later");
    assert_eq!(recorder.bytes(), written);
    assert!(matches!(keep.finish(), Kept::Saved { bytes, .. } if bytes == written.len() as u64));
}

#[test]
fn output_cut_by_the_line_cap_alone_is_kept_too() {
    let recorder = Recorder::default();
    let limits = Limits {
        bytes: 1000,
        lines: 4,
    };
    let mut capture = Capture::keeping(limits, Box::new(recorder.clone()));
    let lines: Vec<u8> = (1..=10)
        .flat_map(|n| format!("{n}\n").into_bytes())
        .collect();
    capture.push(&lines);
    assert!(recorder.bytes().is_empty(), "nothing is written early");
    assert!(capture.take_keep().is_some());
    assert_eq!(recorder.bytes(), lines);
}

#[test]
fn fresh_output_is_taken_once_and_cut_within_the_limits() {
    let limits = Limits { bytes: 8, lines: 4 };
    let mut capture = Capture::new(limits).tracking(limits);
    assert!(!capture.has_fresh());
    capture.push(b"one\n");
    assert!(capture.has_fresh());
    assert_eq!(capture.take_fresh().head(), b"one\n");
    assert!(!capture.has_fresh());
    assert!(capture.take_fresh().is_empty());
    capture.push(b"two\nthree\nfour\nfive\n");
    let fresh = capture.take_fresh();
    assert!(fresh.is_cut());
    assert_eq!(fresh.head(), b"two\n");
    assert_eq!(fresh.tail(), b"ive\n");
    // The whole output still keeps its own start.
    assert_eq!(capture.output().head(), b"one\n");
    assert!(Capture::new(limits).take_fresh().is_empty());
}

#[test]
fn saved_regression_cancelled_capture_freezes_inline_and_kept_bytes_together() {
    for prefix in [&b"abc"[..], &b"abcdefghi"[..]] {
        let recorder = Recorder::default();
        let limits = Limits {
            bytes: 8,
            lines: 10,
        };
        let mut capture = Capture::keeping(limits, Box::new(recorder.clone()));
        capture.push(prefix);
        let handoff = super::Handoff::new(capture);
        let (output, keeper) = handoff.cancelled_output();
        handoff.capture.lock().unwrap().push(b"drained later");
        assert_eq!(output.is_cut(), keeper.is_some());
        if let Some(keeper) = keeper {
            keeper.finish();
            assert_eq!(recorder.bytes(), prefix);
        } else {
            assert_eq!(output.head(), prefix);
            assert!(recorder.bytes().is_empty());
        }
    }
}

#[test]
fn an_exit_just_after_a_poll_leaves_the_final_bytes_for_the_next_poll() {
    use super::{Background, Cleanup, End, Handoff, Outcome};
    use crate::{Cancel, background::Processes};
    use std::time::Duration;

    let limits = Limits {
        bytes: 128,
        lines: 8,
    };
    let mut capture = Capture::new(limits).tracking(limits);
    capture.push(b"first\n");
    let child = Background {
        handoff: Arc::new(Handoff::new(capture)),
        stop: Cancel::new(),
        input: Mutex::new(None),
        queued: Arc::default(),
        after_take: Some(|handoff| {
            if handoff.slot.lock().unwrap().result.is_some() {
                return;
            }
            let output = {
                let mut capture = handoff.capture.lock().unwrap();
                capture.push(b"last\n");
                capture.output()
            };
            handoff.publish(Ok(Outcome {
                end: End::Exited(0),
                elapsed: Duration::ZERO,
                output,
                cleanup: Cleanup::Done,
                kept: None,
            }));
        }),
    };
    let processes = Processes::new();
    processes.add(child, "fixture", Duration::ZERO);
    let poll = || {
        processes
            .call(r#"{"handle":"bg-1","action":"poll"}"#, &Cancel::new())
            .unwrap()
    };
    let first = poll();
    assert!(
        first.contains("first\n") && !first.contains("last\n"),
        "{first}"
    );
    assert_eq!(processes.handles(), ["bg-1"], "{first}");
    let last = poll();
    assert!(
        last.starts_with("bg-1 exited with code 0") && last.ends_with("\n\nlast\n"),
        "{last}"
    );
    assert!(processes.handles().is_empty());
}

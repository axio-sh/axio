//! Capture tests: what the door keeps of a child's output.

use super::capture::Capture;
use super::{Limits, Output};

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

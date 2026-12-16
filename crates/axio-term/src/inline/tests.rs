use std::io::{self, Write};
use std::num::NonZeroU16;

use super::*;
use crate::style::{Capabilities, Colours};
use crate::text::width;
use crate::transcript::{Notice, Outcome, Transcript};

fn size(cols: u16, rows: u16) -> Size {
    Size { cols, rows }
}

fn draw(inline: &mut Inline, transcript: &mut Transcript) -> Vec<u8> {
    let mut out = Vec::new();
    let drawn = inline.draw(transcript, &mut out).unwrap();
    assert_ne!(drawn, Drawn::Pending);
    assert_eq!(drawn == Drawn::Unchanged, out.is_empty());
    out
}

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count()
}

/// The emulator's screen and scrollback, oldest first, after `bytes`.
fn emulate(bytes: &[u8], size: Size) -> Vec<String> {
    let rows = NonZeroU16::new(size.rows).unwrap();
    let cols = NonZeroU16::new(size.cols).unwrap();
    let mut parser = vt100::Parser::new(rows, cols, 10_000);
    parser.process(bytes);
    let screen = parser.screen_mut();
    screen.set_scrollback(usize::MAX);
    let back = screen.scrollback();
    let mut lines = Vec::new();
    for offset in (1..=back).rev() {
        screen.set_scrollback(offset);
        lines.push(screen.rows(0, size.cols).next().unwrap());
    }
    screen.set_scrollback(0);
    lines.extend(screen.rows(0, size.cols));
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// Accepts `room` bytes, then reports that it would block.
struct Slow {
    written: Vec<u8>,
    room: usize,
}

impl Write for Slow {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.room == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let count = bytes.len().min(self.room);
        self.room -= count;
        self.written.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn one_changed_cell_writes_only_that_cell_and_cursor_movement() {
    let mut transcript = Transcript::new();
    let first = transcript.activity("Reading 6 files");
    let second = transcript.activity("Searching for main");
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    draw(&mut inline, &mut transcript);

    transcript.set_title(first, "Reading 7 files");
    assert_eq!(
        draw(&mut inline, &mut transcript),
        b"\x1b[?7l\x1b[11G7\r\x1b[?7h"
    );

    transcript.set_title(second, "Searching for mail");
    assert_eq!(
        draw(&mut inline, &mut transcript),
        b"\x1b[?7l\x1b[B\x1b[20Gl\x1b[A\r\x1b[?7h"
    );
}

#[test]
fn an_unchanged_transcript_writes_nothing() {
    let mut transcript = Transcript::new();
    transcript.prompt("Fix the build");
    let text = transcript.text();
    transcript.append(text, "Looking");
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    assert!(!draw(&mut inline, &mut transcript).is_empty());
    assert!(draw(&mut inline, &mut transcript).is_empty());
    assert!(draw(&mut inline, &mut transcript).is_empty());
}

#[test]
fn frames_are_synchronized_only_when_the_terminal_supports_it() {
    for supported in [false, true] {
        let caps = Capabilities {
            synchronized_output: supported,
            ..Capabilities::default()
        };
        let mut transcript = Transcript::new();
        let read = transcript.activity("Reading 6 files");
        let mut inline = Inline::new(size(40, 10), caps);
        let mut frames = vec![draw(&mut inline, &mut transcript)];
        transcript.set_title(read, "Read 6 files");
        transcript.finish(read, Outcome::Done);
        frames.push(draw(&mut inline, &mut transcript));
        assert!(
            draw(&mut inline, &mut transcript).is_empty(),
            "no empty brackets"
        );
        for frame in frames {
            assert_eq!(frame.starts_with(b"\x1b[?2026h"), supported);
            assert_eq!(frame.ends_with(b"\x1b[?2026l"), supported);
            assert_eq!(count(&frame, b"\x1b[?2026"), if supported { 2 } else { 0 });
        }
    }
}

#[test]
fn finished_lines_are_committed_once_in_order() {
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    let mut out = Vec::new();
    transcript.prompt("Fix the build");
    let text = transcript.text();
    transcript.append(text, "First line\nSecond");
    out.extend(draw(&mut inline, &mut transcript));
    let read = transcript.activity("Reading 6 files");
    transcript.append(text, " line\nThird line");
    out.extend(draw(&mut inline, &mut transcript));
    transcript.finish(text, Outcome::Done);
    out.extend(draw(&mut inline, &mut transcript));
    transcript.set_title(read, "Read 6 files");
    transcript.finish(read, Outcome::Done);
    out.extend(draw(&mut inline, &mut transcript));
    assert!(transcript.is_empty());
    assert_eq!(
        emulate(&out, inline.size()),
        [
            "› Fix the build",
            "",
            "First line",
            "Second line",
            "Third line",
            "",
            "• Read 6 files"
        ]
    );
}

#[test]
fn the_live_region_folds_to_half_the_window() {
    let mut transcript = Transcript::new();
    let first = transcript.activity("Running cargo test");
    let text = transcript.text();
    transcript.append(
        text,
        &(1..=12).map(|n| format!("line {n}\n")).collect::<String>(),
    );
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    let out = draw(&mut inline, &mut transcript);
    let screen = emulate(&out, inline.size());
    assert_eq!(
        screen,
        ["… 10 more lines", "line 9", "line 10", "line 11", "line 12"]
    );

    // The rows fold back in once the activity finishes and the text commits.
    transcript.finish(first, Outcome::Done);
    let mut all = out;
    all.extend(draw(&mut inline, &mut transcript));
    let mut expected = vec!["• Running cargo test".to_owned(), String::new()];
    expected.extend((1..=12).map(|n| format!("line {n}")));
    assert_eq!(emulate(&all, inline.size()), expected);
}

#[test]
fn the_footer_stays_at_the_bottom_of_the_live_region() {
    let mut transcript = Transcript::new();
    let text = transcript.text();
    transcript.append(text, "streaming");
    let mut inline = Inline::new(size(30, 6), Capabilities::default());
    let status = [Span::new("read-only · ctx 38%", Style::PLAIN.dim())];
    inline.set_footer(&[&status]);
    let mut out = draw(&mut inline, &mut transcript);
    assert_eq!(
        emulate(&out, inline.size()),
        ["streaming", "read-only · ctx 38%"]
    );

    transcript.append(
        text,
        " a very long line that wraps over several rows of the live region",
    );
    out.extend(draw(&mut inline, &mut transcript));
    assert_eq!(
        emulate(&out, inline.size()),
        [
            "… 2 more lines",
            "of the live region",
            "read-only · ctx 38%"
        ]
    );
}

#[test]
fn resizing_redraws_only_the_live_region() {
    let mut transcript = Transcript::new();
    transcript.prompt("Explain the build");
    let read = transcript.activity("Reading 6 files");
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    draw(&mut inline, &mut transcript);

    inline.resize(size(20, 10));
    let frame = draw(&mut inline, &mut transcript);
    assert!(frame.starts_with(b"\r\x1b[J"), "{frame:?}");
    assert_eq!(
        count(&frame, b"Explain"),
        0,
        "committed rows are not written again"
    );
    assert_eq!(count(&frame, b"Reading 6 files"), 1);
    for forbidden in [&b"\x1b[2J"[..], b"\x1b[3J", b"\x1b[1J", b"\x1bc", b"\x1b[H"] {
        assert_eq!(count(&frame, forbidden), 0);
    }

    inline.resize(size(20, 10));
    assert!(
        draw(&mut inline, &mut transcript).is_empty(),
        "same size, no redraw"
    );
    transcript.finish(read, Outcome::Done);
    assert_eq!(
        count(&draw(&mut inline, &mut transcript), b"Reading 6 files"),
        1
    );
}

#[test]
fn a_slow_writer_coalesces_frames_and_keeps_every_committed_line() {
    let lines: Vec<String> = (1..=40)
        .map(|n| format!("line {n} of the answer\n"))
        .collect();

    let mut fast = Vec::new();
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    let text = transcript.text();
    for line in &lines {
        transcript.append(text, line);
        fast.extend(draw(&mut inline, &mut transcript));
    }
    transcript.finish(text, Outcome::Done);
    fast.extend(draw(&mut inline, &mut transcript));

    let mut slow = Slow {
        written: Vec::new(),
        room: 10,
    };
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    let text = transcript.text();
    let mut frames = 0;
    for (index, line) in lines.iter().enumerate() {
        transcript.append(text, line);
        let before = slow.written.len();
        let drawn = inline.draw(&mut transcript, &mut slow).unwrap();
        if index == 0 {
            assert_eq!(drawn, Drawn::Pending);
            assert!(inline.is_pending());
        } else {
            assert_eq!(
                drawn,
                Drawn::Pending,
                "no new frame while the writer is behind"
            );
            assert_eq!(slow.written.len(), before);
        }
        if index == 19 {
            // The terminal catches up once, mid-stream.
            slow.room = usize::MAX;
            assert_eq!(
                inline.draw(&mut transcript, &mut slow).unwrap(),
                Drawn::Frame
            );
            frames += 1;
            slow.room = 0;
        }
    }
    transcript.finish(text, Outcome::Done);
    slow.room = usize::MAX;
    while inline.draw(&mut transcript, &mut slow).unwrap() != Drawn::Unchanged {
        frames += 1;
    }
    assert!(frames <= 3, "{frames} frames for 40 updates");
    assert!(slow.written.len() < fast.len());
    assert_eq!(
        emulate(&slow.written, inline.size()),
        emulate(&fast, inline.size())
    );
}

#[test]
fn plain_mode_prints_each_change_once_without_escape_sequences() {
    let caps = Capabilities {
        plain: true,
        ..Capabilities::default()
    };
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 10), caps);
    let mut out = Vec::new();
    transcript.prompt("Fix the build");
    let read = transcript.activity("Reading 6 files");
    out.extend(draw(&mut inline, &mut transcript));
    transcript.set_title(read, "Reading 6 files · 2 s");
    assert!(draw(&mut inline, &mut transcript).is_empty(), "no counters");
    transcript.set_title(read, "Read 6 files");
    transcript.finish(read, Outcome::Done);
    let test = transcript.output("Running cargo test");
    transcript.append(test, "test result: FAILED");
    out.extend(draw(&mut inline, &mut transcript));
    transcript.set_title(test, "Ran cargo test · failed in 4.2 s");
    transcript.finish(test, Outcome::Failed);
    let text = transcript.text();
    transcript.append(text, "The test \x1b[31mfails\x1b[0m.\nI will look");
    out.extend(draw(&mut inline, &mut transcript));
    transcript.finish(text, Outcome::Done);
    out.extend(draw(&mut inline, &mut transcript));

    assert!(!out.contains(&0x1b), "{:?}", String::from_utf8_lossy(&out));
    assert!(!out.contains(&b'\r'));
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "› Fix the build\n\
         \n\
         • Reading 6 files\n\
         • Read 6 files\n\
         • Running cargo test\n\
         ✗ Ran cargo test · failed in 4.2 s\n  \
         test result: FAILED\n\
         \n\
         The test fails.\n\
         I will look\n"
    );
}

#[test]
fn without_colour_only_attributes_are_written() {
    let caps = Capabilities {
        colours: Colours::None,
        ..Capabilities::default()
    };
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 10), caps);
    transcript.prompt("Fix the build");
    transcript.notice(Notice::Failure, "Network unreachable.");
    let read = transcript.activity("Reading 6 files");
    let mut out = draw(&mut inline, &mut transcript);
    transcript.finish(read, Outcome::Failed);
    out.extend(draw(&mut inline, &mut transcript));
    assert!(count(&out, b"\x1b[0;1m") > 0, "bold stays");
    assert_eq!(count(&out, b";3"), 0, "no colour parameter");
    assert!(
        count(&out, "✗ Network".as_bytes()) == 1,
        "the mark carries the meaning"
    );
}

#[test]
fn fold_counts_read_as_words() {
    assert_eq!(fold(1), "… 1 more line");
    assert_eq!(fold(214), "… 214 more lines");
    assert_eq!(fold(1_240), "… 1,240 more lines");
    assert_eq!(fold(1_000_000), "… 1,000,000 more lines");
}

#[test]
fn tails_skip_the_empty_piece_after_a_final_line_feed() {
    let collect = |text, count| {
        let (skip, lines) = tail(text, count);
        (skip, lines.collect::<Vec<_>>())
    };
    assert_eq!(collect("", 5), (0, vec![]));
    assert_eq!(collect("a\n", 5), (0, vec!["a"]));
    assert_eq!(collect("a\nb\nc", 2), (1, vec!["b", "c"]));
    assert_eq!(collect("a\nb\nc\n", 1), (2, vec!["c"]));
    assert_eq!(collect("a\n\nc", 5), (0, vec!["a", "", "c"]));
}

/// Fails if a line ends, or the output ends, with a style still set.
fn assert_styles_closed(bytes: &[u8]) {
    let mut open = false;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index..].starts_with(b"\x1b[") {
            let end = index
                + bytes[index..]
                    .iter()
                    .position(|b| b.is_ascii_alphabetic())
                    .unwrap();
            if bytes[end] == b'm' {
                open = &bytes[index..=end] != b"\x1b[0m";
            }
            index = end + 1;
            continue;
        }
        if bytes[index] == b'\n' {
            assert!(
                !open,
                "a style is open at a line end: {:?}",
                String::from_utf8_lossy(&bytes[..=index])
            );
        }
        index += 1;
    }
    assert!(!open, "a style is open at the end of the output");
}

#[test]
fn every_style_is_closed_at_line_ends_and_frame_ends() {
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    let mut out = Vec::new();
    transcript.prompt("Fix the build");
    let test = transcript.output("Running cargo test with a sentence too long for one row");
    transcript.append(test, "test case_1 ... ok\n");
    transcript.notice(Notice::Failure, "Network unreachable.");
    out.extend(draw(&mut inline, &mut transcript));
    assert_styles_closed(&out);
    transcript.finish(test, Outcome::Failed);
    let frame = draw(&mut inline, &mut transcript);
    assert_styles_closed(&frame);
    out.extend(frame);
    assert!(
        count(&out, b"\x1b[0;1;31m") > 0,
        "the failure style was used"
    );
}

/// The emulator's screen rows and cursor after `bytes`.
fn screen(bytes: &[u8], size: Size) -> (Vec<String>, (u16, u16)) {
    let rows = NonZeroU16::new(size.rows).unwrap();
    let cols = NonZeroU16::new(size.cols).unwrap();
    let mut parser = vt100::Parser::new(rows, cols, 0);
    parser.process(bytes);
    let screen = parser.screen();
    let mut lines: Vec<String> = screen.rows(0, size.cols).collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    (lines, screen.cursor_position())
}

#[test]
fn the_cursor_rests_at_the_edit_point_between_frames() {
    let mut transcript = Transcript::new();
    let read = transcript.activity("Reading 6 files");
    let mut inline = Inline::new(size(30, 10), Capabilities::default());
    let editor = [
        Span::new("› ", Style::PLAIN),
        Span::new("漢字 ok", Style::PLAIN),
    ];
    let status = [Span::new("idle", Style::PLAIN.dim())];
    inline.set_footer(&[&editor, &status]);
    inline.set_cursor(Some(Cursor { row: 0, column: 6 }));
    let mut out = draw(&mut inline, &mut transcript);
    assert_eq!(
        screen(&out, inline.size()),
        (
            vec![
                "• Reading 6 files".into(),
                "› 漢字 ok".into(),
                "idle".into()
            ],
            (1, 6)
        )
    );

    // Moving the cursor alone writes only cursor movement.
    inline.set_cursor(Some(Cursor { row: 0, column: 2 }));
    let frame = draw(&mut inline, &mut transcript);
    assert!(
        frame
            .iter()
            .all(|&byte| byte != b' ' && !byte.is_ascii_lowercase())
    );
    out.extend(frame);
    assert_eq!(screen(&out, inline.size()).1, (1, 2));
    assert!(draw(&mut inline, &mut transcript).is_empty());

    // A change above the footer returns to it afterwards.
    transcript.set_title(read, "Reading 7 files");
    out.extend(draw(&mut inline, &mut transcript));
    assert_eq!(
        screen(&out, inline.size()),
        (
            vec![
                "• Reading 7 files".into(),
                "› 漢字 ok".into(),
                "idle".into()
            ],
            (1, 2)
        )
    );

    // Committed lines go above the live region; the cursor follows it.
    transcript.finish(read, Outcome::Done);
    let text = transcript.text();
    transcript.append(text, "one\ntwo\nthr");
    out.extend(draw(&mut inline, &mut transcript));
    assert_eq!(
        screen(&out, inline.size()),
        (
            vec![
                "• Reading 7 files".into(),
                "".into(),
                "one".into(),
                "two".into(),
                "thr".into(),
                "› 漢字 ok".into(),
                "idle".into()
            ],
            (5, 2)
        )
    );

    // Without a cursor it rests at the start of the live region again.
    inline.set_cursor(None);
    out.extend(draw(&mut inline, &mut transcript));
    assert_eq!(screen(&out, inline.size()).1, (4, 0));
}

#[test]
fn a_cursor_in_a_folded_footer_row_rests_at_the_region_start() {
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(30, 4), Capabilities::default());
    let rows: Vec<[Span; 1]> = ["a", "b", "c"]
        .iter()
        .map(|text| [Span::new(text, Style::PLAIN)])
        .collect();
    let rows: Vec<&[Span]> = rows.iter().map(|row| &row[..]).collect();
    inline.set_footer(&rows);
    inline.set_cursor(Some(Cursor { row: 2, column: 1 }));
    let out = draw(&mut inline, &mut transcript);
    assert_eq!(
        screen(&out, inline.size()),
        (vec!["b".into(), "c".into()], (1, 1))
    );
    inline.set_cursor(Some(Cursor { row: 0, column: 1 }));
    let mut all = out;
    all.extend(draw(&mut inline, &mut transcript));
    assert_eq!(screen(&all, inline.size()).1, (0, 0));
    // A column past the edge stays on the last one.
    inline.set_cursor(Some(Cursor { row: 1, column: 99 }));
    all.extend(draw(&mut inline, &mut transcript));
    assert_eq!(screen(&all, inline.size()).1, (0, 29));
}

#[test]
fn a_resize_with_the_cursor_in_the_footer_never_moves_above_the_region() {
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 10), Capabilities::default());
    let mut out = b"$ earlier shell output\r\n".to_vec();
    let text = transcript.text();
    transcript.append(text, "streaming answer");
    let editor = [Span::new("› draft", Style::PLAIN)];
    inline.set_footer(&[&editor]);
    inline.set_cursor(Some(Cursor { row: 0, column: 7 }));
    out.extend(draw(&mut inline, &mut transcript));

    inline.resize(size(30, 10));
    let frame = draw(&mut inline, &mut transcript);
    assert!(frame.starts_with(b"\x1b[A\r\r\x1b[J"), "{frame:?}");
    out.extend(frame);
    let narrow = Size { cols: 30, rows: 10 };
    assert_eq!(
        screen(&out, narrow),
        (
            vec![
                "$ earlier shell output".into(),
                "streaming answer".into(),
                "› draft".into()
            ],
            (2, 7)
        )
    );
}

#[test]
fn leaving_erases_the_live_region_and_the_next_draw_starts_again() {
    let mut transcript = Transcript::new();
    transcript.prompt("committed");
    let read = transcript.activity("Reading 6 files");
    let mut inline = Inline::new(size(30, 10), Capabilities::default());
    let editor = [Span::new("› draft", Style::PLAIN)];
    inline.set_footer(&[&editor]);
    inline.set_cursor(Some(Cursor { row: 0, column: 7 }));
    let mut out = draw(&mut inline, &mut transcript);

    inline.leave();
    assert!(inline.is_pending());
    assert!(inline.flush(&mut out).unwrap());
    assert_eq!(
        screen(&out, inline.size()),
        (vec!["› committed".into()], (1, 0))
    );
    assert!(inline.flush(&mut out).unwrap(), "nothing more to send");

    // The shell prints while Axio is suspended; then it draws again.
    out.extend(b"[1]+ Stopped\r\n$ fg\r\n");
    transcript.set_title(read, "Reading 7 files");
    out.extend(draw(&mut inline, &mut transcript));
    assert_eq!(
        screen(&out, inline.size()),
        (
            vec![
                "› committed".into(),
                "[1]+ Stopped".into(),
                "$ fg".into(),
                "".into(),
                "• Reading 7 files".into(),
                "› draft".into()
            ],
            (5, 7)
        )
    );
}

#[test]
fn plain_mode_ignores_the_cursor_and_leaving() {
    let caps = Capabilities {
        plain: true,
        ..Capabilities::default()
    };
    let mut transcript = Transcript::new();
    transcript.prompt("Fix the build");
    let mut inline = Inline::new(size(40, 10), caps);
    inline.set_cursor(Some(Cursor { row: 0, column: 4 }));
    let out = draw(&mut inline, &mut transcript);
    assert_eq!(out, b"\xe2\x80\xba Fix the build\n");
    inline.leave();
    assert!(!inline.is_pending());
    assert!(draw(&mut inline, &mut transcript).is_empty());
}

#[test]
fn replaced_output_shows_its_last_lines_live_and_folds_when_cleared() {
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 20), Capabilities::default());
    let mut out = Vec::new();
    let tool = transcript.output("Running make");
    transcript.replace(tool, "1\n2\n3\n4\n5\n6\n7");
    out.extend(draw(&mut inline, &mut transcript));
    assert_eq!(
        emulate(&out, inline.size()),
        ["• Running make", "  3", "  4", "  5", "  6", "  7"]
    );
    transcript.replace(tool, "");
    transcript.set_title(tool, "Ran make · done in 1.0 s");
    transcript.finish(tool, Outcome::Done);
    out.extend(draw(&mut inline, &mut transcript));
    assert!(transcript.is_empty());
    assert_eq!(emulate(&out, inline.size()), ["• Ran make · done in 1.0 s"]);
}

/// Streams `source` as assistant text in pieces of `piece` bytes, drawing
/// after each, and returns every byte written.
fn stream_text(inline: &mut Inline, source: &str, piece: usize) -> Vec<u8> {
    let mut transcript = Transcript::new();
    let text = transcript.text();
    let mut out = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        let mut end = piece.min(rest.len());
        while !rest.is_char_boundary(end) {
            end += 1;
        }
        transcript.append(text, &rest[..end]);
        rest = &rest[end..];
        out.extend(draw(inline, &mut transcript));
    }
    transcript.finish(text, Outcome::Done);
    while !transcript.is_empty() {
        out.extend(draw(inline, &mut transcript));
    }
    out
}

const MARKDOWN: &str = "# Build notes\n\
Some **bold**, *italic* and `code` text with a [link](https://example.org/a).\n\
- first item that is long enough to wrap onto a second row\n  \
1. nested\n\
- [x] done\n\
> quoted text\n\
---\n\
| Name | Size |\n\
| :--- | ---: |\n\
| a.txt | 12 |\n\
| long-name.rs | 1,024 |\n\
```rust\n\
fn main() {}\n\
```\n\
After";

#[test]
fn markdown_renders_as_it_streams_and_commits_once_in_order() {
    let rule = "─".repeat(40);
    let expected = [
        "Build notes",
        "Some bold, italic and `code` text with a",
        "link (https://example.org/a).",
        "• first item that is long enough to wrap",
        "  onto a second row",
        "  1. nested",
        "• [✓] done",
        "│ quoted text",
        rule.as_str(),
        "Name         │  Size",
        "─────────────┼──────",
        "a.txt        │    12",
        "long-name.rs │ 1,024",
        "```rust",
        "fn main() {}",
        "```",
        "After",
    ];
    for piece in [1, 7, 30, MARKDOWN.len()] {
        let mut inline = Inline::new(size(40, 10), Capabilities::default());
        let out = stream_text(&mut inline, MARKDOWN, piece);
        assert_eq!(emulate(&out, inline.size()), expected, "pieces of {piece}");
        assert_styles_closed(&out);
    }
}

#[test]
fn markdown_styles_its_text_and_keeps_marks_without_colour() {
    let mut inline = Inline::new(size(80, 10), Capabilities::default());
    let out = stream_text(&mut inline, MARKDOWN, MARKDOWN.len());
    assert!(count(&out, b"\x1b[0;1;4mBuild notes") == 1, "a title");
    assert!(count(&out, b"\x1b[0;1mbold") == 1, "strong text");
    assert!(count(&out, b"\x1b[0;3mitalic") == 1, "emphasis");
    assert!(count(&out, b"\x1b[0;36mcode") == 1, "code in its colour");
    assert!(
        count(&out, b"\x1b[0;4mhttps://example.org/a") == 1,
        "a link"
    );

    let caps = Capabilities {
        colours: Colours::None,
        ..Capabilities::default()
    };
    let mut inline = Inline::new(size(80, 10), caps);
    let out = stream_text(&mut inline, MARKDOWN, MARKDOWN.len());
    for colour in [b";31", b";32", b";33", b";34", b";35", b";36"] {
        assert_eq!(count(&out, colour), 0, "no colour parameter");
    }
    assert!(count(&out, b"\x1b[0;3mitalic") == 1, "attributes stay");
    assert_eq!(count(&out, b"`"), 8, "code keeps its marks");
}

#[test]
fn two_thousand_markdown_lines_in_30_byte_chunks_commit_once_in_order() {
    // Interaction scenario 3: a long answer that mixes every block.
    let mut source = String::new();
    let mut expected = Vec::new();
    for n in 1..=400 {
        source.push_str(&format!("## Step {n}\n"));
        expected.push(format!("Step {n}"));
        source.push_str(&format!("- item **{n}** uses `crate_{n}`\n"));
        expected.push(format!("• item {n} uses `crate_{n}`"));
        source.push_str("```\n");
        expected.push("```".to_owned());
        source.push_str(&format!("let step = {n};\n"));
        expected.push(format!("let step = {n};"));
        source.push_str("```\n");
        expected.push("```".to_owned());
    }
    assert_eq!(source.lines().count(), 2_000);
    let mut inline = Inline::new(size(80, 24), Capabilities::default());
    let out = stream_text(&mut inline, &source, 30);
    assert_eq!(emulate(&out, inline.size()), expected);
}

#[test]
fn a_table_wider_than_the_window_wraps_within_it() {
    let source = "| Path | What it holds | Lines |\n\
                  | --- | --- | ---: |\n\
                  | crates/axio-term/src/markdown.rs | Rendering of Markdown in replies | 1,024 |\n\
                  | src/main.rs | The command line | 12 |\n";
    for cols in [24, 40, 80] {
        let mut inline = Inline::new(size(cols, 10), Capabilities::default());
        let out = stream_text(&mut inline, source, 30);
        let rows = emulate(&out, inline.size());
        for row in &rows {
            assert!(width(row) <= usize::from(cols), "{row:?} at {cols}");
        }
        assert_eq!(rows.iter().filter(|row| row.contains('┼')).count(), 1);
        // Each column, read down, holds its cells in order.
        let column = |index: usize| -> String {
            rows.iter()
                .filter(|row| !row.contains('┼'))
                .filter_map(|row| row.split('│').nth(index))
                .collect::<String>()
                .replace(' ', "")
        };
        assert_eq!(
            column(0),
            "Pathcrates/axio-term/src/markdown.rssrc/main.rs",
            "{rows:#?}"
        );
        assert_eq!(
            column(1),
            "WhatitholdsRenderingofMarkdowninrepliesThecommandline",
            "{rows:#?}"
        );
        assert_eq!(column(2), "Lines1,02412", "{rows:#?}");
    }
}

#[test]
fn escapes_in_markdown_never_reach_the_terminal() {
    let source = "[click](https://example.org/\x1b]8;;https://evil.test\x07a) and \
                  `code\x1b[2J` and **bold\x1b]52;c;c2VjcmV0\x07**\n\
                  ```\n\x1b]0;title\x07fn main() {}\n```\n";
    for piece in [1, 30] {
        let mut inline = Inline::new(size(80, 10), Capabilities::default());
        let out = stream_text(&mut inline, source, piece);
        assert_eq!(count(&out, b"\x1b]"), 0, "no OSC");
        assert_eq!(count(&out, b"\x1b[2J"), 0, "no erase");
        assert_eq!(
            emulate(&out, inline.size()),
            [
                "click (https://example.org/a) and `code` and bold",
                "```",
                "fn main() {}",
                "```",
            ]
        );
    }
}

#[test]
fn plain_mode_renders_markdown_without_wrapping_or_escapes() {
    let caps = Capabilities {
        plain: true,
        ..Capabilities::default()
    };
    let mut inline = Inline::new(size(40, 10), caps);
    let out = stream_text(&mut inline, MARKDOWN, 7);
    let text = String::from_utf8(out).unwrap();
    assert!(!text.contains('\x1b'), "{text}");
    assert_eq!(
        text,
        "Build notes\n\
         Some bold, italic and `code` text with a link (https://example.org/a).\n\
         • first item that is long enough to wrap onto a second row\n  \
         1. nested\n\
         • [✓] done\n\
         │ quoted text\n\
         ───\n\
         Name         │  Size\n\
         ─────────────┼──────\n\
         a.txt        │    12\n\
         long-name.rs │ 1,024\n\
         ```rust\n\
         fn main() {}\n\
         ```\n\
         After\n"
    );
}

#[test]
fn a_blank_line_separates_prompts_answers_and_activity() {
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 20), Capabilities::default());
    let mut out = Vec::new();
    transcript.prompt("Fix the build");
    let read = transcript.activity("Reading 6 files");
    let test = transcript.output("Running cargo test");
    let text = transcript.text();
    transcript.append(text, "It builds.");
    out.extend(draw(&mut inline, &mut transcript));
    // The live region shows the same separators it will commit.
    assert_eq!(
        emulate(&out, inline.size()),
        [
            "› Fix the build",
            "",
            "• Reading 6 files",
            "• Running cargo test",
            "",
            "It builds."
        ]
    );
    transcript.finish(read, Outcome::Done);
    transcript.append(test, "ok\n");
    transcript.finish(test, Outcome::Done);
    transcript.finish(text, Outcome::Done);
    let empty = transcript.text();
    transcript.finish(empty, Outcome::Done);
    transcript.prompt("Thanks");
    out.extend(draw(&mut inline, &mut transcript));
    assert!(transcript.is_empty());
    assert_eq!(
        emulate(&out, inline.size()),
        [
            "› Fix the build",
            "",
            "• Reading 6 files",
            "• Running cargo test",
            "  ok",
            "",
            "It builds.",
            "",
            "› Thanks"
        ]
    );
}

#[test]
fn plain_mode_separates_turns_with_a_blank_line() {
    let caps = Capabilities {
        plain: true,
        ..Capabilities::default()
    };
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(40, 10), caps);
    transcript.prompt("Fix the build");
    let text = transcript.text();
    transcript.append(text, "Done.");
    transcript.finish(text, Outcome::Done);
    transcript.prompt("Thanks");
    let out = draw(&mut inline, &mut transcript);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "› Fix the build\n\nDone.\n\n› Thanks\n"
    );
}

#[test]
fn notices_commit_wrapped_between_words_in_a_narrow_window() {
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(20, 10), Capabilities::default());
    transcript.notice(Notice::Failure, "The network is unreachable right now.");
    transcript.notice(Notice::Info, "Retrying in 2 seconds with backoff.");
    let out = draw(&mut inline, &mut transcript);
    assert!(transcript.is_empty());
    assert_eq!(
        emulate(&out, inline.size()),
        [
            "✗ The network is",
            "  unreachable right",
            "  now.",
            "Retrying in 2",
            "seconds with",
            "backoff."
        ]
    );
}

/// Whether the emulator shows its cursor after `bytes`.
fn cursor_shown(bytes: &[u8], size: Size) -> bool {
    let rows = NonZeroU16::new(size.rows).unwrap();
    let cols = NonZeroU16::new(size.cols).unwrap();
    let mut parser = vt100::Parser::new(rows, cols, 0);
    parser.process(bytes);
    !parser.screen().hide_cursor()
}

#[test]
fn the_cursor_shows_only_at_an_edit_point_and_after_leaving() {
    let monochrome = Capabilities {
        colours: Colours::None,
        ..Capabilities::default()
    };
    for caps in [Capabilities::default(), monochrome] {
        let mut transcript = Transcript::new();
        let read = transcript.activity("Reading 6 files");
        let mut inline = Inline::new(size(40, 10), caps);
        let editor = [Span::new("› draft", Style::PLAIN)];
        inline.set_footer(&[&editor]);

        // Without an edit point the cursor is hidden from the first frame.
        let mut out = draw(&mut inline, &mut transcript);
        assert!(!cursor_shown(&out, inline.size()));
        assert!(draw(&mut inline, &mut transcript).is_empty());

        // An edit point shows it there.
        inline.set_cursor(Some(Cursor { row: 0, column: 7 }));
        out.extend(draw(&mut inline, &mut transcript));
        assert_eq!(screen(&out, inline.size()).1, (1, 7));
        assert!(cursor_shown(&out, inline.size()));
        assert!(draw(&mut inline, &mut transcript).is_empty());

        // A change elsewhere keeps it shown without asking again.
        transcript.set_title(read, "Reading 7 files");
        let frame = draw(&mut inline, &mut transcript);
        assert_eq!(count(&frame, b"\x1b[?25"), 0, "{frame:?}");
        out.extend(frame);
        assert!(cursor_shown(&out, inline.size()));

        // A resize redraws with the cursor still at the edit point.
        inline.resize(size(30, 10));
        out.extend(draw(&mut inline, &mut transcript));
        assert_eq!(screen(&out, inline.size()).1, (1, 7));
        assert!(cursor_shown(&out, inline.size()));

        // Clearing the edit point hides it again.
        inline.set_cursor(None);
        out.extend(draw(&mut inline, &mut transcript));
        assert!(!cursor_shown(&out, inline.size()));

        // Leaving hands the terminal back with the cursor shown.
        inline.leave();
        assert!(inline.flush(&mut out).unwrap());
        assert!(cursor_shown(&out, inline.size()));
        out.extend(draw(&mut inline, &mut transcript));
        assert!(!cursor_shown(&out, inline.size()), "hidden again on return");
    }
}

#[test]
fn a_cursor_in_a_folded_footer_row_is_hidden() {
    let mut transcript = Transcript::new();
    let mut inline = Inline::new(size(30, 4), Capabilities::default());
    let rows: Vec<[Span; 1]> = ["a", "b", "c"]
        .iter()
        .map(|text| [Span::new(text, Style::PLAIN)])
        .collect();
    let rows: Vec<&[Span]> = rows.iter().map(|row| &row[..]).collect();
    inline.set_footer(&rows);
    inline.set_cursor(Some(Cursor { row: 0, column: 1 }));
    let out = draw(&mut inline, &mut transcript);
    assert!(!cursor_shown(&out, inline.size()));
}

#[test]
fn plain_mode_never_hides_the_cursor() {
    let caps = Capabilities {
        plain: true,
        ..Capabilities::default()
    };
    let mut transcript = Transcript::new();
    transcript.prompt("Fix the build");
    let mut inline = Inline::new(size(40, 10), caps);
    let out = draw(&mut inline, &mut transcript);
    assert_eq!(count(&out, b"\x1b"), 0);
}

const LONG: &str = "The renderer wraps assistant prose between words at a comfortable \
measure, so a wide window never stretches a paragraph into lines too long to read, \
while code and tables keep the full width for whatever they need to show at once.";

/// The widths of the rows `source` commits at `cols`, and those the live
/// region showed for its unfinished last paragraph.
fn prose_rows(source: &str, cols: u16) -> Vec<String> {
    let mut inline = Inline::new(size(cols, 40), Capabilities::default());
    let out = stream_text(&mut inline, source, source.len());
    assert_styles_closed(&out);
    emulate(&out, inline.size())
}

#[test]
fn assistant_prose_wraps_at_a_comfortable_measure_on_wide_windows() {
    for cols in [40u16, 80, 120, 220] {
        let measure = usize::from(cols).min(100);
        let source = format!("{LONG}\n- {LONG}\n> {LONG}");
        let lines = prose_rows(&source, cols);
        assert!(lines.len() > 3, "{cols}: {lines:?}");
        let widest = lines.iter().map(|line| width(line)).max().unwrap();
        assert!(widest <= measure, "{cols}: {lines:?}");
        assert!(widest > measure - 20, "{cols} fills the measure: {lines:?}");
        // Wrapped between words: joining the paragraph's rows gives it back.
        let first: Vec<&str> = lines
            .iter()
            .take_while(|line| !line.starts_with('•'))
            .map(String::as_str)
            .collect();
        assert_eq!(first.join(" "), LONG, "{cols}");
        assert!(
            lines.iter().any(|line| line.starts_with("  ")),
            "list hangs"
        );
    }
}

#[test]
fn live_prose_matches_what_commits_at_every_width() {
    for cols in [40u16, 80, 120, 220] {
        let mut transcript = Transcript::new();
        let text = transcript.text();
        transcript.append(text, LONG);
        let mut inline = Inline::new(size(cols, 40), Capabilities::default());
        let live = draw(&mut inline, &mut transcript);
        let (shown, _) = screen(&live, inline.size());
        transcript.finish(text, Outcome::Done);
        let mut out = live;
        while !transcript.is_empty() {
            out.extend(draw(&mut inline, &mut transcript));
        }
        assert_eq!(emulate(&out, inline.size()), shown, "{cols}");
    }
}

#[test]
fn wide_windows_keep_code_and_tables_at_full_width() {
    let code = format!("let path = \"{}\";", "segment/".repeat(16));
    let source = format!(
        "```\n{code}\n```\n\
         | Path | What it holds |\n| --- | --- |\n| {} | {} |\n\
         {LONG}",
        "a".repeat(70),
        "b".repeat(70),
    );
    let lines = prose_rows(&source, 220);
    assert!(lines.contains(&code), "code stays one row: {lines:?}");
    assert!(
        lines.iter().any(|line| width(line) > 140),
        "the table uses the window: {lines:?}"
    );
    assert!(lines.last().is_some_and(|line| width(line) <= 100));

    // Narrower than the code, it stays one logical line to copy.
    let mut inline = Inline::new(size(40, 40), Capabilities::default());
    let out = stream_text(&mut inline, &format!("```\n{code}\n```\n"), 1000);
    assert_eq!(count(&out, code.as_bytes()), 1);
}

#[test]
fn prose_rewraps_at_the_measure_after_a_resize() {
    let mut transcript = Transcript::new();
    let text = transcript.text();
    transcript.append(text, &format!("{LONG}\n"));
    let mut inline = Inline::new(size(220, 40), Capabilities::default());
    let mut out = draw(&mut inline, &mut transcript);
    transcript.append(text, LONG);
    inline.resize(size(60, 40));
    out.extend(draw(&mut inline, &mut transcript));
    inline.resize(size(220, 40));
    transcript.finish(text, Outcome::Done);
    while !transcript.is_empty() {
        out.extend(draw(&mut inline, &mut transcript));
    }
    let lines = emulate(&out, inline.size());
    let widest = lines.iter().map(|line| width(line)).max().unwrap();
    assert!(widest <= 100 && widest > 80, "{lines:?}");
}

#[test]
fn themed_footer_degrades_without_losing_text_or_attributes() {
    use crate::{Appearance, Theme};
    let size = size(64, 16);
    let style = Appearance::new(Theme::Lagoon).composer().bold();
    for (depth, expected) in [
        (
            Colours::TrueColour,
            "\x1b[0;1;38;2;133;226;204;48;2;27;41;45m",
        ),
        (Colours::Indexed, "\x1b[0;1;38;5;116;48;5;235m"),
        (Colours::Palette, "\x1b[0;1;36m"),
        (Colours::None, "\x1b[0;1m"),
    ] {
        let mut inline = Inline::new(
            size,
            Capabilities {
                colours: depth,
                ..Capabilities::default()
            },
        );
        let mut transcript = Transcript::default();
        inline.set_footer(&[&[Span::new("› draft", style)]]);
        let bytes = draw(&mut inline, &mut transcript);
        assert_eq!(count(&bytes, expected.as_bytes()), 1, "{depth:?}");
        assert_eq!(emulate(&bytes, size), ["› draft"]);
        assert!(draw(&mut inline, &mut transcript).is_empty());
    }
}

#[test]
fn theme_changes_preserve_scrollback_and_do_not_leak_styles() {
    use crate::{Appearance, Theme};
    for cols in [12, 40, 80, 160] {
        let size = size(cols, 12);
        for depth in [
            Colours::None,
            Colours::Palette,
            Colours::Indexed,
            Colours::TrueColour,
        ] {
            let mut inline = Inline::new(
                size,
                Capabilities {
                    colours: depth,
                    ..Capabilities::default()
                },
            );
            let mut transcript = Transcript::new();
            transcript.prompt("first");
            let mut tape = Vec::new();
            for theme in [
                Theme::Native,
                Theme::Lagoon,
                Theme::Ember,
                Theme::Iris,
                Theme::Rose,
                Theme::Paper,
                Theme::Ink,
                Theme::Native,
            ] {
                let appearance = Appearance::new(theme);
                inline.set_footer(&[&[
                    Span::new("› 界", appearance.composer()),
                    Span::new(" ok", Style::PLAIN),
                ]]);
                let frame = draw(&mut inline, &mut transcript);
                assert_styles_closed(&frame);
                tape.extend(frame);
                let lines = emulate(&tape, size);
                assert_eq!(lines.iter().filter(|l| l.contains("first")).count(), 1);
                assert_eq!(lines.last().unwrap(), "› 界 ok");
            }
        }
    }
}

#[test]
fn compact_conversation_changes_only_future_blocks() {
    let size = size(60, 24);
    let mut inline = Inline::new(size, Capabilities::default());
    let mut transcript = Transcript::new();
    transcript.prompt("First");
    let id = transcript.text();
    transcript.append(id, "Answer");
    transcript.finish(id, Outcome::Done);
    let mut tape = draw(&mut inline, &mut transcript);
    transcript.presentation(crate::Appearance::new(crate::Theme::Ember), true);
    transcript.prompt("Again");
    tape.extend(draw(&mut inline, &mut transcript));
    assert_eq!(emulate(&tape, size), ["› First", "", "Answer", "› Again"]);
}

#[test]
fn prompt_marks_follow_committed_prompts_once_and_never_enter_plain_text() {
    for plain in [false, true] {
        let mut transcript = Transcript::new();
        let mut inline = Inline::new(
            size(32, 12),
            Capabilities {
                plain,
                ..Capabilities::default()
            },
        );
        let mark = b"\x1b]133;A\x07";
        transcript.prompt("one\ncontinued");
        let mut bytes = draw(&mut inline, &mut transcript);
        assert_eq!(count(&bytes, mark), usize::from(!plain));
        inline.resize(size(24, 12));
        bytes.extend(draw(&mut inline, &mut transcript));
        let reply = transcript.text();
        transcript.append(reply, "reply\x1b]133;A\x1b\\\n");
        transcript.finish(reply, Outcome::Done);
        transcript.prompt("two");
        bytes.extend(draw(&mut inline, &mut transcript));
        assert_eq!(count(&bytes, mark), if plain { 0 } else { 2 });
        if !plain {
            let visible = emulate(&bytes, inline.size());
            assert_eq!(visible, ["› one", "  continued", "", "reply", "", "› two"]);
        }
    }
}

#[test]
fn committed_links_keep_the_exact_visible_target_and_plain_mode_stays_plain() {
    let source = "[docs](https://example.org/docs)\nhttps://user@example.org\nhttps://example.org/very-long-address-that-wraps\n";
    for plain in [true, false] {
        let mut inline = Inline::new(
            size(32, 12),
            Capabilities {
                plain,
                ..Default::default()
            },
        )
        .with_links(None);
        let bytes = stream_text(&mut inline, source, 1);
        let raw = String::from_utf8_lossy(&bytes);
        assert_eq!(raw.matches("\x1b]8;;").count(), if plain { 0 } else { 2 });
        if !plain {
            assert!(raw.contains(
                "\x1b]8;;https://example.org/docs\x1b\\https://example.org/docs\x1b]8;;\x1b\\"
            ));
        }
    }
}

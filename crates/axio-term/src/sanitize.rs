//! Terminal-safe text. Model output, tool output and file contents pass
//! through a [`Sanitizer`] before anything is laid out, so no byte from
//! them can move the cursor, change a mode, set the clipboard or the
//! title, or hide a link.

/// Removes control characters and escape sequences from text that
/// arrives in pieces, and shows bidirectional controls as visible
/// escapes such as `<U+202E>`.
///
/// It keeps line feeds and tabs. A carriage return at the start of a line
/// or before a line feed is dropped; any other carriage return becomes a
/// line feed, so text that redraws a line in place reads as separate
/// lines. U+2028 and U+2029
/// also become line feeds.
///
/// Escape sequences are recognised as ECMA-48 describes them, whether
/// introduced by ESC or by a C1 control, and removed whole even when a
/// sequence is split across pieces. A control string (OSC, DCS, SOS, PM
/// or APC) ends at its terminator, at CAN or SUB, or at a line feed,
/// which is kept, so an unterminated string hides at most one line.
#[derive(Clone, Debug, Default)]
pub struct Sanitizer {
    state: State,
    /// Whether text follows the last line feed.
    mid_line: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum State {
    #[default]
    Ground,
    /// After a carriage return, which waits to see whether a line feed
    /// follows.
    Return,
    /// After ESC, possibly with intermediate bytes.
    Escape,
    /// Inside a control sequence: parameters and intermediates until a
    /// final byte.
    Csi,
    /// Inside a control string, until its terminator.
    String,
    /// After ESC inside a control string: `\` ends it.
    StringEscape,
}

impl Sanitizer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends the safe form of `input` to `out`.
    pub fn push(&mut self, input: &str, out: &mut String) {
        for c in input.chars() {
            self.char(c, out);
        }
    }

    /// Ends the text. A carriage return still waiting for a line feed
    /// becomes one, and an unfinished sequence is dropped.
    pub fn finish(&mut self, out: &mut String) {
        if self.state == State::Return {
            self.line_feed(out);
        }
        self.state = State::Ground;
    }

    fn char(&mut self, c: char, out: &mut String) {
        match self.state {
            State::Ground => self.ground(c, out),
            State::Return => {
                self.state = State::Ground;
                if c != '\n' {
                    self.line_feed(out);
                }
                self.ground(c, out);
            }
            State::Escape => match c {
                '[' => self.state = State::Csi,
                ']' | 'P' | 'X' | '^' | '_' => self.state = State::String,
                // Intermediate bytes continue the sequence.
                '\u{20}'..='\u{2f}' => {}
                // A final byte ends it.
                '\u{30}'..='\u{7e}' => self.state = State::Ground,
                _ => self.abort(c, out),
            },
            State::Csi => match c {
                '\u{20}'..='\u{3f}' => {}
                '\u{40}'..='\u{7e}' => self.state = State::Ground,
                _ => self.abort(c, out),
            },
            State::String => match c {
                '\u{07}' | '\u{9c}' | '\u{18}' | '\u{1a}' => self.state = State::Ground,
                '\u{1b}' => self.state = State::StringEscape,
                '\n' => {
                    self.state = State::Ground;
                    self.line_feed(out);
                }
                _ => {}
            },
            State::StringEscape => match c {
                '\\' => self.state = State::Ground,
                _ => {
                    // ESC starts a new sequence and ends the string.
                    self.state = State::Escape;
                    self.char(c, out);
                }
            },
        }
    }

    /// Leaves a malformed sequence. A control character that ended it is
    /// handled on its own; anything else is dropped with the sequence.
    fn abort(&mut self, c: char, out: &mut String) {
        self.state = State::Ground;
        if c.is_control() {
            self.ground(c, out);
        }
    }

    fn line_feed(&mut self, out: &mut String) {
        out.push('\n');
        self.mid_line = false;
    }

    fn ground(&mut self, c: char, out: &mut String) {
        match c {
            '\n' | '\u{2028}' | '\u{2029}' => self.line_feed(out),
            '\r' if self.mid_line => self.state = State::Return,
            '\r' => {}
            '\u{1b}' => self.state = State::Escape,
            '\u{9b}' => self.state = State::Csi,
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => self.state = State::String,
            c if is_bidi_control(c) => {
                use std::fmt::Write;
                let _ = write!(out, "<U+{:04X}>", u32::from(c));
                self.mid_line = true;
            }
            '\t' => {
                out.push(c);
                self.mid_line = true;
            }
            c if c.is_control() => {}
            c => {
                out.push(c);
                self.mid_line = true;
            }
        }
    }
}

/// Characters that reorder text: embeddings, overrides, isolates and
/// directional marks. A [`Sanitizer`] shows them as escapes; an encoder
/// with escapes of its own, such as JSON, can use this to do the same.
pub fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

/// The safe form of a complete piece of text.
pub fn sanitize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut sanitizer = Sanitizer::new();
    sanitizer.push(input, &mut out);
    sanitizer.finish(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(parts: &[&str]) -> String {
        let mut out = String::new();
        let mut sanitizer = Sanitizer::new();
        for part in parts {
            sanitizer.push(part, &mut out);
        }
        sanitizer.finish(&mut out);
        out
    }

    #[test]
    fn plain_text_line_feeds_and_tabs_pass_through() {
        assert_eq!(sanitize("plain\ttext\nnext line"), "plain\ttext\nnext line");
        assert_eq!(sanitize("CJK 漢字 and e\u{301}"), "CJK 漢字 and e\u{301}");
    }

    #[test]
    fn clipboard_title_and_link_sequences_leave_no_escape_byte() {
        let hostile = concat!(
            "a\x1b]52;c;c2VjcmV0\x07b",         // OSC 52 clipboard, BEL
            "\x1b]0;owned title\x1b\\c",        // OSC 0 title, ST
            "\x1b]8;;https://example.org\x07d", // OSC 8 hidden link
            "\x1b]8;;\x07e",
            "\u{9d}2;c1 title\u{9c}f", // C1 OSC with C1 ST
            "\x1bP+q544e\x1b\\g",      // DCS query
            "\x1b_apc\x1b\\h\x1b^pm\x1b\\i\x1bXsos\x1b\\j",
        );
        let safe = sanitize(hostile);
        assert_eq!(safe, "abcdefghij");
    }

    #[test]
    fn control_sequences_and_single_escapes_are_removed() {
        let hostile = concat!(
            "\x1b[31mred\x1b[0m ",
            "\x1b[2J\x1b[3J\x1b[H",  // erase screen and scrollback, home
            "\x1b[?1049h\x1b[?25l",  // alternate screen, hide cursor
            "\u{9b}6n",              // C1 CSI cursor report request
            "\x1bc\x1b7\x1b8\x1b(B", // reset, save, restore, charset
            "done",
        );
        assert_eq!(sanitize(hostile), "red done");
    }

    #[test]
    fn other_controls_are_dropped_and_carriage_returns_become_lines() {
        assert_eq!(sanitize("a\x07b\x08c\x00d\x7fe\u{85}f"), "abcdef");
        assert_eq!(sanitize("one\r\ntwo\r\n"), "one\ntwo\n");
        assert_eq!(sanitize("10%\r50%\r100%"), "10%\n50%\n100%");
        assert_eq!(sanitize("end\r"), "end\n");
        // A carriage return at the start of a line moves nothing.
        assert_eq!(sanitize("\rfirst\n\rsecond\r\n\r"), "first\nsecond\n");
        assert_eq!(sanitize("a\u{2028}b\u{2029}c"), "a\nb\nc");
    }

    #[test]
    fn bidirectional_controls_are_shown_escaped() {
        assert_eq!(sanitize("invoice\u{202e}fdp.exe"), "invoice<U+202E>fdp.exe");
        assert_eq!(
            sanitize("\u{2066}x\u{2069}\u{200f}"),
            "<U+2066>x<U+2069><U+200F>"
        );
    }

    #[test]
    fn a_sequence_split_across_pieces_is_removed_whole() {
        assert_eq!(pieces(&["a\x1b", "[3", "1m", "b"]), "ab");
        assert_eq!(pieces(&["a\x1b]52;c;", "c2Vj", "cmV0\x1b", "\\b"]), "ab");
        assert_eq!(pieces(&["one\r", "\ntwo"]), "one\ntwo");
        assert_eq!(pieces(&["one\r", "two"]), "one\ntwo");
    }

    #[test]
    fn an_unterminated_string_hides_at_most_one_line() {
        assert_eq!(sanitize("a\x1b]0;title never ends\nvisible"), "a\nvisible");
        assert_eq!(sanitize("a\x1b]0;cancelled\x18b"), "ab");
    }

    #[test]
    fn malformed_sequences_never_pass_an_escape_byte() {
        for input in [
            "\x1b",
            "\x1b[",
            "\x1b[1;2",
            "\x1b[\x1b[31m",
            "\x1b\x1b\x1b",
            "\x1b[1\u{e9}x",
            "\x1b]",
            "\x1b]\x1b",
            "\u{9b}",
            "\x1b[1\nnext",
        ] {
            let safe = sanitize(input);
            assert!(
                !safe
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t'),
                "{input:?} gave {safe:?}"
            );
        }
        assert_eq!(sanitize("\x1b[1\nnext"), "\nnext");
    }
}

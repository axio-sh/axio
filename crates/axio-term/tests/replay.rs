//! Replays recorded transcript streams through the renderer and a
//! terminal emulator, and compares the screens and scrollback with golden
//! files. The format and the update step are in `fixtures/README.md`.
//!
//! Every fixture also runs with synchronized output, which must not
//! change any screen, and, unless it resizes, through a writer that
//! accepts a few bytes per frame, which must reach the same final screen.
//! Each run checks that the renderer writes only the sequences it is
//! allowed to and that nothing reached the emulator's title, clipboard or
//! bell.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};

use axio_term::{
    BlockId, Capabilities, Colours, Drawn, Inline, Notice, Outcome, Size, Span, Style, Transcript,
};

const UPDATE: &str = "AXIO_UPDATE_GOLDEN";

macro_rules! fixtures {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                check(stringify!($name));
            }
        )*

        const NAMES: &[&str] = &[$(stringify!($name)),*];
    };
}

fixtures!(
    hostile, markdown, no_colour, plain, resize, streaming, tools, wide
);

#[test]
fn every_fixture_has_a_test() {
    let mut found: Vec<String> = std::fs::read_dir(fixtures())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "stream"))
        .map(|path| {
            path.file_stem()
                .unwrap()
                .to_string_lossy()
                .replace('-', "_")
        })
        .collect();
    found.sort();
    assert_eq!(found, NAMES);
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn check(name: &str) {
    let file = name.replace('_', "-");
    let path = fixtures().join(format!("{file}.stream"));
    let source = std::fs::read_to_string(&path).unwrap();
    let script = parse(&source).unwrap_or_else(|error| panic!("{}: {error}", path.display()));

    let plain = replay(&script, Mode::Plain);
    let synchronized = replay(&script, Mode::Synchronized);
    assert_eq!(
        plain.golden, synchronized.golden,
        "synchronized output changed a screen"
    );
    // Plain mode prints the state each frame finds, so a slow writer
    // prints fewer intermediate sentences, and a resize applies to the
    // emulator before the frames in flight reach it.
    if !script.resizes() && !script.caps.plain {
        let slow = replay(&script, Mode::Slow);
        assert_eq!(
            final_section(&plain.golden),
            final_section(&slow.golden),
            "a slow writer changed the final screen"
        );
    }

    let golden = fixtures().join(format!("{file}.golden"));
    if std::env::var_os(UPDATE).is_some_and(|value| value == "1") {
        assert!(
            std::env::var_os("CI").is_none(),
            "golden files are never updated in CI"
        );
        std::fs::write(&golden, &plain.golden).unwrap();
        eprintln!("updated {}", golden.display());
        return;
    }
    let expected = std::fs::read_to_string(&golden).unwrap_or_else(|_| {
        panic!(
            "{} is missing. Review the output, then run with {UPDATE}=1 to write it.",
            golden.display()
        )
    });
    if expected != plain.golden {
        let line = expected
            .lines()
            .zip(plain.golden.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| expected.lines().count().min(plain.golden.lines().count()));
        panic!(
            "{} differs from the replay at line {}:\n  golden: {:?}\n  replay: {:?}\n\
             Review the change, then run with {UPDATE}=1 to accept it.\n\nReplay:\n{}",
            golden.display(),
            line + 1,
            expected.lines().nth(line),
            plain.golden.lines().nth(line),
            plain.golden,
        );
    }
}

fn final_section(golden: &str) -> &str {
    &golden[golden.find("== final").unwrap()..]
}

// ---- Scripts -------------------------------------------------------------

#[derive(Debug)]
struct Script {
    size: Size,
    caps: Capabilities,
    shell: String,
    steps: Vec<Step>,
}

impl Script {
    fn resizes(&self) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step, Step::Resize(_)))
    }
}

#[derive(Debug)]
enum Step {
    Prompt(String, String),
    Text(String),
    Activity(String, String),
    Output(String, String),
    Notice(String, Notice, String),
    /// Appends each piece, drawing after each.
    Append(String, Vec<String>),
    Title(String, String),
    Finish(String, Outcome),
    Resize(Size),
    Footer(Vec<String>),
    Snapshot,
}

fn parse(source: &str) -> Result<Script, String> {
    let mut script = Script {
        size: Size { cols: 80, rows: 24 },
        caps: Capabilities::default(),
        shell: String::new(),
        steps: Vec::new(),
    };
    for (number, line) in source.lines().enumerate() {
        let words = words(line).map_err(|error| format!("line {}: {error}", number + 1))?;
        let Some((command, args)) = words.split_first() else {
            continue;
        };
        let arg = |index: usize| {
            args.get(index)
                .cloned()
                .ok_or_else(|| format!("line {}: `{command}` needs more arguments", number + 1))
        };
        let int = |index: usize| -> Result<usize, String> {
            arg(index)?
                .parse()
                .map_err(|_| format!("line {}: expected a number", number + 1))
        };
        let size = || -> Result<Size, String> {
            Ok(Size {
                cols: int(0)? as u16,
                rows: int(1)? as u16,
            })
        };
        let step = match command.as_str() {
            "size" => {
                script.size = size()?;
                continue;
            }
            "caps" => {
                for word in args {
                    match word.as_str() {
                        "plain" => script.caps.plain = true,
                        "no-colour" => script.caps.colours = Colours::None,
                        other => return Err(format!("unknown capability `{other}`")),
                    }
                }
                continue;
            }
            "shell" => {
                script.shell.push_str(&arg(0)?);
                continue;
            }
            "shell-lines" => {
                for n in int(0)?..=int(1)? {
                    script
                        .shell
                        .push_str(&arg(2)?.replace("{n}", &n.to_string()));
                }
                continue;
            }
            "prompt" => Step::Prompt(arg(0)?, arg(1)?),
            "text" => Step::Text(arg(0)?),
            "activity" => Step::Activity(arg(0)?, arg(1)?),
            "output" => Step::Output(arg(0)?, arg(1)?),
            "notice" => {
                let notice = match arg(1)?.as_str() {
                    "info" => Notice::Info,
                    "failure" => Notice::Failure,
                    other => return Err(format!("unknown notice `{other}`")),
                };
                Step::Notice(arg(0)?, notice, arg(2)?)
            }
            "append" => Step::Append(arg(0)?, vec![arg(1)?]),
            "chunks" => Step::Append(arg(0)?, pieces(&arg(2)?, int(1)?)),
            "lines" => {
                let text: Vec<String> = (int(1)?..=int(2)?)
                    .map(|n| arg(3).map(|template| template.replace("{n}", &n.to_string())))
                    .collect::<Result<_, _>>()?;
                match args.get(4) {
                    Some(_) => Step::Append(arg(0)?, pieces(&text.concat(), int(4)?)),
                    None => Step::Append(arg(0)?, text),
                }
            }
            "title" => Step::Title(arg(0)?, arg(1)?),
            "finish" => Step::Finish(arg(0)?, Outcome::Done),
            "fail" => Step::Finish(arg(0)?, Outcome::Failed),
            "resize" => Step::Resize(size()?),
            "footer" => Step::Footer(args.to_vec()),
            "snapshot" => Step::Snapshot,
            other => return Err(format!("line {}: unknown command `{other}`", number + 1)),
        };
        script.steps.push(step);
    }
    Ok(script)
}

/// Splits text into pieces of about `size` bytes on character boundaries.
fn pieces(text: &str, size: usize) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + size.max(1)).min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        pieces.push(text[start..end].to_owned());
        start = end;
    }
    pieces
}

/// Splits a line into words and quoted strings. `#` starts a comment.
/// Strings take `\n`, `\r`, `\t`, `\a`, `\e` (ESC), `\\`, `\"` and
/// `\u{…}`.
fn words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '#' {
            break;
        } else if c == '"' {
            chars.next();
            let mut word = String::new();
            loop {
                match chars.next().ok_or("unterminated string")? {
                    '"' => break,
                    '\\' => match chars.next().ok_or("unterminated escape")? {
                        'n' => word.push('\n'),
                        'r' => word.push('\r'),
                        't' => word.push('\t'),
                        'a' => word.push('\x07'),
                        'e' => word.push('\x1b'),
                        '\\' => word.push('\\'),
                        '"' => word.push('"'),
                        'u' => {
                            if chars.next() != Some('{') {
                                return Err("expected `{` after \\u".into());
                            }
                            let hex: String = chars.by_ref().take_while(|&c| c != '}').collect();
                            let code =
                                u32::from_str_radix(&hex, 16).map_err(|_| "bad \\u escape")?;
                            word.push(char::from_u32(code).ok_or("bad \\u escape")?);
                        }
                        other => return Err(format!("unknown escape `\\{other}`")),
                    },
                    c => word.push(c),
                }
            }
            words.push(word);
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                word.push(c);
                chars.next();
            }
            words.push(word);
        }
    }
    Ok(words)
}

// ---- Replay --------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Plain,
    Synchronized,
    /// The writer accepts 7 bytes per draw until the stream ends.
    Slow,
}

/// What the emulator was asked to do besides drawing.
#[derive(Default)]
struct Recorder {
    prompt_marks: usize,
    events: Vec<String>,
}

impl vt100::Callbacks for Recorder {
    fn audible_bell(&mut self, _: &mut vt100::Screen) {
        self.events.push("bell".into());
    }

    fn set_window_icon_name(&mut self, _: &mut vt100::Screen, _: &[u8]) {
        self.events.push("icon name".into());
    }

    fn set_window_title(&mut self, _: &mut vt100::Screen, _: &[u8]) {
        self.events.push("title".into());
    }

    fn copy_to_clipboard(&mut self, _: &mut vt100::Screen, _: &[u8], _: &[u8]) {
        self.events.push("clipboard".into());
    }

    fn paste_from_clipboard(&mut self, _: &mut vt100::Screen, _: &[u8]) {
        self.events.push("paste".into());
    }

    fn unhandled_char(&mut self, _: &mut vt100::Screen, c: char) {
        self.events.push(format!("char {c:?}"));
    }

    fn unhandled_control(&mut self, _: &mut vt100::Screen, byte: u8) {
        self.events.push(format!("control {byte:#x}"));
    }

    fn unhandled_escape(&mut self, _: &mut vt100::Screen, i1: Option<u8>, i2: Option<u8>, b: u8) {
        self.events.push(format!("escape {i1:?} {i2:?} {b}"));
    }

    fn unhandled_csi(
        &mut self,
        _: &mut vt100::Screen,
        i1: Option<u8>,
        i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        // The emulator models neither autowrap nor synchronized output.
        if i1 == Some(b'?')
            && i2.is_none()
            && matches!(params, [[7]] | [[2026]])
            && matches!(c, 'h' | 'l')
        {
            return;
        }
        self.events
            .push(format!("csi {i1:?} {i2:?} {params:?} {c}"));
    }

    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        if params == [b"133".as_slice(), b"A"] {
            self.prompt_marks += 1;
        } else {
            self.events.push("osc".into());
        }
    }
}

/// The emulated terminal, fed every byte the renderer writes.
struct Terminal {
    parser: vt100::Parser<Recorder>,
    written: Vec<u8>,
    plain: bool,
    room: usize,
}

impl Write for Terminal {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.room == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let bytes = &bytes[..bytes.len().min(self.room)];
        self.room -= bytes.len();
        self.written.extend_from_slice(bytes);
        if self.plain {
            // Plain mode leaves line endings to the terminal driver, which
            // turns a line feed into a carriage return and line feed.
            for &byte in bytes {
                if byte == b'\n' {
                    self.parser.process(b"\r");
                }
                self.parser.process(&[byte]);
            }
        } else {
            self.parser.process(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Run {
    golden: String,
}

fn replay(script: &Script, mode: Mode) -> Run {
    let caps = Capabilities {
        synchronized_output: mode == Mode::Synchronized,
        ..script.caps
    };
    let mut size = script.size;
    let mut terminal = Terminal {
        parser: vt100::Parser::new_with_callbacks(
            NonZeroU16::new(size.rows).unwrap(),
            NonZeroU16::new(size.cols).unwrap(),
            100_000,
            Recorder::default(),
        ),
        written: Vec::new(),
        plain: caps.plain,
        room: usize::MAX,
    };
    terminal
        .parser
        .process(script.shell.replace('\n', "\r\n").as_bytes());
    let shell: Vec<String> = script.shell.lines().map(str::to_owned).collect();

    let mut inline = Inline::new(size, caps);
    let mut transcript = Transcript::new();
    let mut ids: HashMap<&str, BlockId> = HashMap::new();
    let mut golden = String::new();
    let mut snapshots = 0;
    let slow_room = || if mode == Mode::Slow { 7 } else { usize::MAX };

    let draw = |inline: &mut Inline, transcript: &mut Transcript, terminal: &mut Terminal| {
        terminal.room = slow_room();
        inline.draw(transcript, terminal).unwrap();
    };
    for step in &script.steps {
        let id = |name: &String| {
            *ids.get(name.as_str())
                .unwrap_or_else(|| panic!("unknown block `{name}`"))
        };
        match step {
            Step::Prompt(name, text) => {
                ids.insert(name, transcript.prompt(text));
            }
            Step::Text(name) => {
                ids.insert(name, transcript.text());
            }
            Step::Activity(name, text) => {
                ids.insert(name, transcript.activity(text));
            }
            Step::Output(name, text) => {
                ids.insert(name, transcript.output(text));
            }
            Step::Notice(name, notice, text) => {
                ids.insert(name, transcript.notice(*notice, text));
            }
            Step::Append(name, pieces) => {
                let id = id(name);
                for piece in pieces {
                    assert!(transcript.append(id, piece), "append to `{name}`");
                    draw(&mut inline, &mut transcript, &mut terminal);
                }
                continue;
            }
            Step::Title(name, text) => assert!(transcript.set_title(id(name), text)),
            Step::Finish(name, outcome) => assert!(transcript.finish(id(name), *outcome)),
            Step::Resize(new) => {
                size = *new;
                terminal.parser.set_size(
                    NonZeroU16::new(size.rows).unwrap(),
                    NonZeroU16::new(size.cols).unwrap(),
                );
                inline.resize(size);
            }
            Step::Footer(rows) => {
                let spans: Vec<[Span; 1]> = rows
                    .iter()
                    .map(|row| [Span::new(row, Style::PLAIN.dim())])
                    .collect();
                let rows: Vec<&[Span]> = spans.iter().map(|row| &row[..]).collect();
                inline.set_footer(&rows);
            }
            Step::Snapshot => {
                snapshots += 1;
                if mode != Mode::Slow {
                    writeln!(golden, "== snapshot {snapshots}").unwrap();
                    screen(&terminal.parser, &mut golden);
                }
                continue;
            }
        }
        draw(&mut inline, &mut transcript, &mut terminal);
    }
    terminal.room = usize::MAX;
    let mut frames = 0;
    while inline.draw(&mut transcript, &mut terminal).unwrap() != Drawn::Unchanged {
        frames += 1;
        assert!(frames < 10_000, "the renderer never settles");
    }

    writeln!(golden, "== final").unwrap();
    let lines = scrollback(&mut terminal.parser, &mut golden);
    screen(&terminal.parser, &mut golden);

    let prompts = script
        .steps
        .iter()
        .filter(|s| matches!(s, Step::Prompt(..)))
        .count();
    assert_eq!(
        terminal.parser.callbacks().prompt_marks,
        if caps.plain { 0 } else { prompts }
    );
    let recorded = &terminal.parser.callbacks().events;
    assert!(recorded.is_empty(), "the emulator saw {recorded:?}");
    allowed(&terminal.written, caps);
    assert!(
        lines.starts_with(&shell),
        "output from before the renderer started changed:\n{lines:#?}"
    );
    Run { golden }
}

/// Appends the scrollback and returns every line, scrollback then screen.
fn scrollback(parser: &mut vt100::Parser<Recorder>, golden: &mut String) -> Vec<String> {
    let cols = parser.screen().size().1.get();
    let screen = parser.screen_mut();
    screen.set_scrollback(usize::MAX);
    let back = screen.scrollback();
    writeln!(golden, "scrollback {back}").unwrap();
    let mut lines = Vec::new();
    for offset in (1..=back).rev() {
        screen.set_scrollback(offset);
        let row = screen.rows(0, cols).next().unwrap();
        writeln!(golden, "|{}", row.trim_end()).unwrap();
        lines.push(row.trim_end().to_owned());
    }
    screen.set_scrollback(0);
    lines.extend(screen.rows(0, cols).map(|row| row.trim_end().to_owned()));
    lines
}

/// Appends the visible screen and the cursor.
fn screen(parser: &vt100::Parser<Recorder>, golden: &mut String) {
    let screen = parser.screen();
    let (rows, cols) = screen.size();
    let (row, col) = screen.cursor_position();
    writeln!(golden, "screen {cols}x{rows}, cursor {row},{col}").unwrap();
    for line in screen.rows(0, cols.get()) {
        writeln!(golden, "|{}", line.trim_end()).unwrap();
    }
}

/// Checks the renderer wrote only text, CR, LF and its own sequences.
fn allowed(bytes: &[u8], caps: Capabilities) {
    let text = std::str::from_utf8(bytes).expect("output is UTF-8");
    for c in text.chars() {
        assert!(
            !('\u{80}'..='\u{9f}').contains(&c)
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'),
            "control {c:?} in the output"
        );
    }
    if caps.plain {
        assert!(
            !bytes.iter().any(|&b| b == 0x1b || b == b'\r'),
            "plain mode wrote a sequence"
        );
    }
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        match byte {
            b'\r' | b'\n' => continue,
            0x1b => {}
            byte if byte < 0x20 || byte == 0x7f => panic!("control byte {byte:#x} in the output"),
            _ => continue,
        }
        let mark = b"]133;A\x07";
        if bytes[index..].starts_with(mark) {
            index += mark.len();
            continue;
        }
        assert_eq!(bytes.get(index), Some(&b'['), "unknown escape sequence");
        let start = index + 1;
        let end = start
            + bytes[start..]
                .iter()
                .position(|b| (0x40..=0x7e).contains(b))
                .expect("a complete sequence");
        let params = std::str::from_utf8(&bytes[start..end]).unwrap();
        let sequence = (params, bytes[end] as char);
        index = end + 1;
        let ok = match sequence {
            // Autowrap, cursor visibility and synchronized output, set
            // and reset.
            ("?7" | "?25" | "?2026", 'h' | 'l') => true,
            // Erase to the end of the line and below the cursor.
            ("", 'J' | 'K') => true,
            // Cursor up or down by one, or by a count.
            ("", 'A' | 'B') => true,
            (count, 'A' | 'B') => count.parse::<u16>().is_ok_and(|n| n > 1),
            // Cursor to a column after the first, which CR reaches.
            (column, 'G') => column.parse::<u16>().is_ok_and(|n| n > 1),
            (params, 'm') => params.split(';').all(|param| match param {
                "0" | "1" | "2" | "3" | "4" | "7" | "9" => true,
                "31" | "32" | "33" | "34" | "35" | "36" => caps.colours == Colours::Palette,
                _ => false,
            }),
            _ => false,
        };
        assert!(ok, "unexpected sequence ESC [ {params} {}", sequence.1);
    }
}

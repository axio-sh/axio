//! Replays recorded key tapes through the decoder. Each tape is decoded
//! whole, split in two at every byte, and one byte at a time, and every
//! way must give the events the tape lists. The format is in
//! `fixtures/README.md`.

use std::path::{Path, PathBuf};

use axio_term::{Decoder, Event, Reply};

macro_rules! tapes {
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

tapes!(kitty, legacy, modify_other_keys, stray);

#[test]
fn every_tape_has_a_test() {
    let mut found: Vec<String> = std::fs::read_dir(tapes_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "tape"))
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

fn tapes_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keys")
}

/// Bytes that arrive together, then the events they must produce. A
/// segment that ends in a timeout also lists the timeout's events.
#[derive(Default)]
struct Segment {
    bytes: Vec<u8>,
    events: Vec<String>,
    timeout: Option<Vec<String>>,
}

fn check(name: &str) {
    let path = tapes_dir().join(format!("{}.tape", name.replace('_', "-")));
    let source = std::fs::read_to_string(&path).unwrap();
    let segments = parse(&source).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut total = 0;
    for segment in &segments {
        total += segment.events.len();
        let whole = decode(&[&segment.bytes]);
        assert_eq!(whole, segment.events, "{}", path.display());
        for at in 0..=segment.bytes.len() {
            let (head, tail) = segment.bytes.split_at(at);
            assert_eq!(decode(&[head, tail]), whole, "split at {at}");
        }
        let bytes: Vec<&[u8]> = segment.bytes.chunks(1).collect();
        assert_eq!(decode(&bytes), whole, "one byte at a time");
        if let Some(expected) = &segment.timeout {
            let mut decoder = Decoder::new();
            let mut events = Vec::new();
            decoder.push(&segment.bytes, &mut events);
            assert!(
                decoder.is_waiting(),
                "a timeout follows a finished sequence"
            );
            events.clear();
            decoder.timeout(&mut events);
            assert_eq!(describe(&events), *expected);
        }
    }
    assert!(total > 0, "{} lists no events", path.display());
}

fn decode(pieces: &[&[u8]]) -> Vec<String> {
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    for piece in pieces {
        decoder.push(piece, &mut events);
    }
    describe(&events)
}

fn describe(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            Event::Focus(focused) => format!("focus {focused}"),
            Event::WheelUp => "wheel up".into(),
            Event::WheelDown => "wheel down".into(),
            Event::Key(key) => key.to_string(),
            Event::Paste(text) => format!("paste {text:?}"),
            Event::Resize(size) => format!("resize {}x{}", size.cols, size.rows),
            Event::Reply(reply @ (Reply::Colour { .. } | Reply::Scheme { .. })) => {
                format!("{reply:?}")
            }
            Event::Reply(Reply::Keyboard(flags)) => format!("keyboard {flags}"),
            Event::Reply(Reply::DeviceAttributes) => "attributes".into(),
            Event::Reply(Reply::Mode { mode, state }) => format!("mode {mode} {state}"),
        })
        .collect()
}

/// Splits a tape into segments: each `input` line's bytes join the
/// current segment, and `timeout` ends it.
fn parse(source: &str) -> Result<Vec<Segment>, String> {
    let mut segments = vec![Segment::default()];
    let mut in_timeout = false;
    for (number, line) in source.lines().enumerate() {
        let context = |error: String| format!("line {}: {error}", number + 1);
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let segment = segments.last_mut().unwrap();
        if let Some(expected) = line.strip_prefix("  ") {
            match (&mut segment.timeout, in_timeout) {
                (Some(events), true) => events.push(expected.to_owned()),
                _ => segment.events.push(expected.to_owned()),
            }
        } else if let Some(quoted) = line.strip_prefix("input ") {
            if in_timeout {
                segments.push(Segment::default());
                in_timeout = false;
            }
            let bytes = unquote(quoted).map_err(context)?;
            segments.last_mut().unwrap().bytes.extend(bytes);
        } else if line == "timeout" {
            segment.timeout = Some(Vec::new());
            in_timeout = true;
        } else {
            return Err(context(format!("unknown line {line:?}")));
        }
    }
    Ok(segments)
}

/// A double-quoted string as bytes. It takes `\e`, `\a`, `\r`, `\n`,
/// `\t`, `\\`, `\"` and `\xNN` for any byte.
fn unquote(quoted: &str) -> Result<Vec<u8>, String> {
    let inner = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or_else(|| format!("not a quoted string: {quoted}"))?;
    let mut bytes = Vec::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            bytes.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
            continue;
        }
        match chars.next() {
            Some('e') => bytes.push(0x1b),
            Some('a') => bytes.push(0x07),
            Some('r') => bytes.push(b'\r'),
            Some('n') => bytes.push(b'\n'),
            Some('t') => bytes.push(b'\t'),
            Some('\\') => bytes.push(b'\\'),
            Some('"') => bytes.push(b'"'),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                let byte = u8::from_str_radix(&hex, 16).map_err(|_| format!("bad \\x{hex}"))?;
                bytes.push(byte);
            }
            other => return Err(format!("unknown escape \\{other:?}")),
        }
    }
    Ok(bytes)
}

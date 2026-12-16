use super::*;

fn decode(bytes: &[u8]) -> Vec<Event> {
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    decoder.push(bytes, &mut events);
    events
}

/// Decodes `bytes` whole, split in two at every point and one byte at a
/// time, and checks that every way gives the same events.
fn split(bytes: &[u8]) -> Vec<Event> {
    let whole = decode(bytes);
    for at in 0..=bytes.len() {
        let mut decoder = Decoder::new();
        let mut events = Vec::new();
        decoder.push(&bytes[..at], &mut events);
        decoder.push(&bytes[at..], &mut events);
        assert_eq!(events, whole, "split at {at} of {bytes:?}");
    }
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    for byte in bytes {
        decoder.push(std::slice::from_ref(byte), &mut events);
    }
    assert_eq!(events, whole, "one byte at a time: {bytes:?}");
    whole
}

fn key(code: KeyCode, mods: Modifiers) -> Event {
    Event::Key(Key::new(code, mods))
}

fn char(c: char) -> Event {
    Event::Key(Key::char(c))
}

fn ctrl(c: char) -> Event {
    Event::Key(Key::ctrl(c))
}

const NONE: Modifiers = Modifiers::NONE;

#[test]
fn printable_text_and_utf8_become_characters() {
    assert_eq!(split(b"ab"), [char('a'), char('b')]);
    assert_eq!(
        split("é漢🙂".as_bytes()),
        [char('é'), char('漢'), char('🙂')]
    );
}

#[test]
fn control_bytes_are_ctrl_keys() {
    assert_eq!(split(b"\x01"), [ctrl('a')]);
    assert_eq!(split(b"\x03"), [ctrl('c')]);
    assert_eq!(split(b"\x0a"), [ctrl('j')]);
    assert_eq!(split(b"\x08"), [ctrl('h')]);
    assert_eq!(split(b"\x1f"), [ctrl('_')]);
    assert_eq!(split(b"\x00"), [ctrl(' ')]);
    assert_eq!(split(b"\r"), [key(KeyCode::Enter, NONE)]);
    assert_eq!(split(b"\t"), [key(KeyCode::Tab, NONE)]);
    assert_eq!(split(b"\x7f"), [key(KeyCode::Backspace, NONE)]);
}

#[test]
fn escape_then_a_key_is_alt_and_a_lone_escape_waits_for_the_timeout() {
    assert_eq!(split(b"\x1bb"), [key(KeyCode::Char('b'), Modifiers::ALT)]);
    assert_eq!(split(b"\x1b\r"), [key(KeyCode::Enter, Modifiers::ALT)]);
    assert_eq!(
        split(b"\x1b\x7f"),
        [key(KeyCode::Backspace, Modifiers::ALT)]
    );
    assert_eq!(
        split("\x1bé".as_bytes()),
        [key(KeyCode::Char('é'), Modifiers::ALT)]
    );

    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    decoder.push(b"\x1b", &mut events);
    assert!(events.is_empty());
    assert!(decoder.is_waiting());
    decoder.timeout(&mut events);
    assert_eq!(events, [key(KeyCode::Escape, NONE)]);
    assert!(!decoder.is_waiting());

    // Two escapes in one read are two presses.
    let mut events = Vec::new();
    decoder.push(b"\x1b\x1b", &mut events);
    decoder.timeout(&mut events);
    assert_eq!(
        events,
        [key(KeyCode::Escape, NONE), key(KeyCode::Escape, NONE)]
    );
}

#[test]
fn legacy_cursor_and_editing_keys_carry_their_modifiers() {
    assert_eq!(split(b"\x1b[A"), [key(KeyCode::Up, NONE)]);
    assert_eq!(split(b"\x1bOB"), [key(KeyCode::Down, NONE)]);
    assert_eq!(split(b"\x1b[1;5C"), [key(KeyCode::Right, Modifiers::CTRL)]);
    assert_eq!(split(b"\x1b[1;3D"), [key(KeyCode::Left, Modifiers::ALT)]);
    assert_eq!(split(b"\x1b[H"), [key(KeyCode::Home, NONE)]);
    assert_eq!(split(b"\x1bOF"), [key(KeyCode::End, NONE)]);
    assert_eq!(split(b"\x1b[3~"), [key(KeyCode::Delete, NONE)]);
    assert_eq!(split(b"\x1b[3;5~"), [key(KeyCode::Delete, Modifiers::CTRL)]);
    assert_eq!(split(b"\x1b[5~"), [key(KeyCode::PageUp, NONE)]);
    assert_eq!(split(b"\x1b[Z"), [key(KeyCode::Tab, Modifiers::SHIFT)]);
    assert_eq!(split(b"\x1bOP"), [key(KeyCode::F(1), NONE)]);
    assert_eq!(split(b"\x1b[24~"), [key(KeyCode::F(12), NONE)]);
}

#[test]
fn kitty_keys_are_unambiguous() {
    assert_eq!(split(b"\x1b[13u"), [key(KeyCode::Enter, NONE)]);
    assert_eq!(
        split(b"\x1b[13;2u"),
        [key(KeyCode::Enter, Modifiers::SHIFT)]
    );
    assert_eq!(split(b"\x1b[27u"), [key(KeyCode::Escape, NONE)]);
    assert_eq!(split(b"\x1b[99;5u"), [ctrl('c')]);
    assert_eq!(
        split(b"\x1b[127;3u"),
        [key(KeyCode::Backspace, Modifiers::ALT)]
    );
    // Shifted text uses its shifted form.
    assert_eq!(split(b"\x1b[97:65;2u"), [char('A')]);
    assert_eq!(split(b"\x1b[97;2u"), [char('A')]);
    // Releases are not presses, and lock modifiers are ignored.
    assert_eq!(split(b"\x1b[97;1:3u"), []);
    assert_eq!(split(b"\x1b[99;69u"), [ctrl('c')]);
    // Keypad keys read as what they type.
    assert_eq!(split(b"\x1b[57399u"), [char('0')]);
    assert_eq!(split(b"\x1b[57414u"), [key(KeyCode::Enter, NONE)]);
    // Modifier keys alone and other private codes are not keys.
    assert_eq!(split(b"\x1b[57441;2u"), []);
}

#[test]
fn modify_other_keys_is_decoded() {
    assert_eq!(
        split(b"\x1b[27;2;13~"),
        [key(KeyCode::Enter, Modifiers::SHIFT)]
    );
    assert_eq!(split(b"\x1b[27;5;105~"), [ctrl('i')]);
}

#[test]
fn bracketed_paste_is_literal_text() {
    assert_eq!(
        split(b"\x1b[200~y\rno\x1b[2Jsend\x1b[201~x"),
        [Event::Paste("y\nnosend".into()), char('x')]
    );
    // Line endings become line feeds and keep blank lines.
    assert_eq!(
        split(b"\x1b[200~a\r\n\r\nb\r\rc\x1b[201~"),
        [Event::Paste("a\n\nb\n\nc".into())]
    );
    // A paste is never cut short by the escape timeout.
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    decoder.push(b"\x1b[200~abc\x1b", &mut events);
    assert!(!decoder.is_waiting());
    decoder.timeout(&mut events);
    decoder.push(b"[201~", &mut events);
    assert_eq!(events, [Event::Paste("abc".into())]);
    // A stray end marker is not a key.
    assert_eq!(split(b"\x1b[201~"), []);
}

#[test]
fn an_unterminated_paste_gives_way_to_ctrl_c_next_to_a_pause() {
    // A paste whose end never comes would hold every later key. Ctrl+C
    // after it stalls ends it, and the text so far is the paste; part of
    // an end marker is an unfinished sequence, which is removed.
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    decoder.push(b"\x1b[200~abc\x1b[20", &mut events);
    assert_eq!(decoder.wait_for(), Some(PASTE_TIMEOUT));
    decoder.timeout(&mut events);
    assert_eq!(events, []);
    assert_eq!(decoder.wait_for(), None, "a stalled paste waits for keys");
    decoder.push(b"\x03x", &mut events);
    assert_eq!(events, [Event::Paste("abc".into()), ctrl('c'), char('x')]);

    // So does Ctrl+C followed by a pause, however often it is pressed.
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    decoder.push(b"\x1b[200~typed\x03\x03", &mut events);
    assert_eq!(events, []);
    assert_eq!(decoder.wait_for(), Some(PASTE_TIMEOUT));
    decoder.timeout(&mut events);
    assert_eq!(events, [Event::Paste("typed".into()), ctrl('c')]);
    assert_eq!(decoder.wait_for(), None);

    // Within a paste that keeps arriving, Ctrl+C is pasted text, which
    // is removed like any control, and text after a stall carries the
    // paste on to its end.
    assert_eq!(
        split(b"\x1b[200~a\x03b\x1b[201~"),
        [Event::Paste("ab".into())]
    );
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    decoder.push(b"\x1b[200~a", &mut events);
    decoder.timeout(&mut events);
    decoder.push(b"b", &mut events);
    assert_eq!(decoder.wait_for(), Some(PASTE_TIMEOUT));
    decoder.push(b"\x03c\x1b[201~", &mut events);
    assert_eq!(events, [Event::Paste("abc".into())]);
}

#[test]
fn a_paste_keeps_at_most_its_limit_and_still_finds_its_end() {
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    decoder.push(b"\x1b[200~", &mut events);
    let chunk = [b'a'; 4096];
    for _ in 0..(PASTE_LIMIT / chunk.len() + 2) {
        decoder.push(&chunk, &mut events);
    }
    assert!(
        decoder.paste.len() <= PASTE_LIMIT,
        "{}",
        decoder.paste.len()
    );
    decoder.push(b"\x1b[201~x", &mut events);
    let [Event::Paste(text), key] = &events[..] else {
        panic!("{} events", events.len());
    };
    assert_eq!(text.len(), PASTE_LIMIT);
    assert_eq!(*key, char('x'));
}

#[test]
fn replies_are_not_keys() {
    assert_eq!(
        split(b"\x1b[I\x1b[O"),
        [Event::Focus(true), Event::Focus(false)]
    );
    assert_eq!(
        split(b"\x1b[?1u\x1b[?62;22c"),
        [
            Event::Reply(Reply::Keyboard(1)),
            Event::Reply(Reply::DeviceAttributes)
        ]
    );
    assert_eq!(
        split(b"\x1b[?2026;2$y"),
        [Event::Reply(Reply::Mode {
            mode: 2026,
            state: 2
        })]
    );
    assert_eq!(
        split(b"\x1b[48;24;80;480;800t"),
        [Event::Resize(Size { cols: 80, rows: 24 })]
    );
}

#[test]
fn unknown_and_stray_sequences_never_become_keys() {
    let stray: &[&[u8]] = &[
        b"\x1b[<0;10;5M",                  // SGR mouse report
        b"\x1b]11;rgb:0000/0000/0000\x07", // colour reply
        b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\",
        b"\x1bP1$r0m\x1b\\",   // DCS reply
        b"\x1b_Gi=1;OK\x1b\\", // APC reply
        b"\x1b[1I",            // only bare CSI I and O report focus
        b"\x1b[?O",
        b"\x1b[99X",
        b"\x1b[?25$p",
        b"\x1b[1;2R", // cursor report
        b"\x1bOx",
        b"\x80\xbf\xff", // invalid UTF-8
    ];
    for bytes in stray {
        assert_eq!(split(bytes), [], "{bytes:?}");
    }
    // A sequence interrupted by a control drops the sequence, keeps the key.
    assert_eq!(split(b"\x1b[1;\x03"), [ctrl('c')]);
    assert_eq!(split(b"\x1b[1;\x1b[A"), [key(KeyCode::Up, NONE)]);
    // An overlong sequence is dropped whole.
    let mut long = b"\x1b[".to_vec();
    long.extend(std::iter::repeat_n(b'1', 500));
    long.extend(b"Ax");
    assert_eq!(split(&long), [char('x')]);
}

#[test]
fn unfinished_sequences_are_dropped_at_the_timeout() {
    for bytes in [
        &b"\x1b["[..],
        b"\x1b[1;5",
        b"\x1bO",
        b"\x1b]11;rgb",
        b"\xe6\xbc",
    ] {
        let mut decoder = Decoder::new();
        let mut events = Vec::new();
        decoder.push(bytes, &mut events);
        assert!(decoder.is_waiting(), "{bytes:?}");
        decoder.timeout(&mut events);
        assert_eq!(events, [], "{bytes:?}");
        decoder.push(b"A", &mut events);
        assert_eq!(events, [char('A')], "{bytes:?}");
    }
}

#[test]
fn modifiers_combine_and_name_themselves() {
    let mods = Modifiers::CTRL | Modifiers::SHIFT;
    assert!(mods.contains(Modifiers::CTRL));
    assert!(!mods.contains(Modifiers::ALT));
    assert_eq!(
        Key::new(KeyCode::Enter, mods).to_string(),
        "Ctrl+Shift+Enter"
    );
    assert_eq!(Key::ctrl('c').to_string(), "Ctrl+c");
    assert_eq!(Key::char(' ').to_string(), "Space");
    assert_eq!(
        Key::new(KeyCode::F(5), Modifiers::ALT).to_string(),
        "Alt+F5"
    );
}

#[test]
fn wheel_reports_survive_chunking_and_exclude_clicks_and_releases() {
    assert_eq!(
        split(b"\x1b[<64;2;3M\x1b[<65;80;2M\x1b[<0;3;4M\x1b[<64;2;3m\x1b[<65;3M\x1b[<64;0;1M"),
        [Event::WheelUp, Event::WheelDown]
    );
}

#[test]
fn colour_replies_are_bounded_and_separate_from_paste() {
    let mut decoder = Decoder::new().with_colours();
    let mut events = Vec::new();
    for byte in b"\x1b]4;6;rgb:f/800/0000\x1b\\\x1b]11;rgb:ff/00/ff\x07\x1b[?997;2n" {
        decoder.push(&[*byte], &mut events);
    }
    decoder.push(b"\x1bP11;rgb:f/f/f\x07\x1b]11;rgb:+f/f/f\x07\x1b]4;7;rgb:f/f/f\x07\x1b]10;rgb:0000000000000000000000000000000000/f/f\x07\x1b[?997;10n", &mut events);
    assert_eq!(
        events,
        [
            Event::Reply(Reply::Colour {
                slot: 6,
                rgb: [255, 128, 0]
            }),
            Event::Reply(Reply::Colour {
                slot: 11,
                rgb: [255, 0, 255]
            }),
            Event::Reply(Reply::Scheme { light: true }),
        ]
    );
    events.clear();
    decoder.push(
        b"\x1b[200~\x1b]11;rgb:f/f/f\x07\x1b[?997;2n\x1b[201~",
        &mut events,
    );
    assert!(matches!(events.as_slice(), [Event::Paste(_)]));
}

use super::*;

/// The modes a byte stream leaves set: private modes by number, and the
/// depth of the kitty keyboard stack.
#[derive(Debug, Default, PartialEq)]
struct Modes {
    set: Vec<u16>,
    keyboard: usize,
}

fn modes(bytes: &[u8]) -> Modes {
    let mut modes = Modes::default();
    let mut rest = bytes;
    while let Some(at) = rest.windows(2).position(|pair| pair == b"\x1b[") {
        rest = &rest[at + 2..];
        let end = rest
            .iter()
            .position(|byte| (0x40..=0x7e).contains(byte) || *byte == 0x18 || *byte == 0x1b)
            .unwrap();
        let (params, last) = (&rest[..end], rest[end]);
        if last == 0x18 || last == 0x1b {
            // CAN or a new ESC ends the sequence unfinished.
            rest = &rest[end..];
            continue;
        }
        match (params.first(), last) {
            (Some(b'?'), b'h' | b'l') => {
                let mode: u16 = std::str::from_utf8(&params[1..]).unwrap().parse().unwrap();
                modes.set.retain(|&set| set != mode);
                if last == b'h' {
                    modes.set.push(mode);
                }
            }
            (Some(b'>'), b'u') => modes.keyboard += 1,
            (Some(b'<'), b'u') => modes.keyboard = modes.keyboard.saturating_sub(1),
            _ => {}
        }
        rest = &rest[end + 1..];
    }
    modes.set.sort();
    modes
}

#[test]
fn the_keyboard_protocol_is_enabled_only_when_the_terminal_confirms_it() {
    let mut silent = Negotiation::default();
    assert_eq!(silent.reply(Reply::DeviceAttributes), None);

    let mut supported = Negotiation::default();
    assert_eq!(supported.reply(Reply::Keyboard(0)), None);
    assert_eq!(
        supported.reply(Reply::DeviceAttributes),
        Some(PUSH_KEYBOARD)
    );
    assert_eq!(supported.reply(Reply::Keyboard(0)), None, "settled once");
    assert_eq!(supported.reply(Reply::DeviceAttributes), None);

    // Flags a killed run left pushed are cleared first.
    let mut leftover = Negotiation::default();
    leftover.reply(Reply::Keyboard(1));
    assert_eq!(
        leftover.reply(Reply::DeviceAttributes),
        Some(RESET_KEYBOARD)
    );
    let mut mode = Negotiation::default();
    assert_eq!(
        mode.reply(Reply::Mode {
            mode: 2026,
            state: 2
        }),
        None
    );
}

#[test]
fn the_restore_sequence_resets_every_mode_axio_sets() {
    let enter = [ENTER, PUSH_KEYBOARD].concat();
    assert_eq!(
        modes(&enter),
        Modes {
            set: vec![7, 25, 1004, 2004],
            keyboard: 1
        }
    );
    // A frame cut short leaves autowrap off, synchronized output on and
    // the cursor hidden.
    let cut = [
        &enter[..],
        b"\x1b[?25l\x1b[?2026h\x1b[?7l\x1b[31mpartial\x1b[1",
    ]
    .concat();
    for (restore, pushed) in [(RESTORE, ENTER), (RESTORE_KEYBOARD, &enter)] {
        assert_eq!(restore[0], 0x18, "CAN ends an interrupted sequence");
        let stream = [pushed, &cut[enter.len()..], restore].concat();
        assert_eq!(
            modes(&stream),
            Modes {
                set: vec![7, 25],
                keyboard: 0
            }
        );
        let size = std::num::NonZeroU16::new(20).unwrap();
        let mut parser = vt100::Parser::new(size, size, 0);
        parser.process(&stream);
        let screen = parser.screen();
        assert!(!screen.bracketed_paste());
        assert!(!screen.hide_cursor());
        assert_eq!(screen.fgcolor(), vt100::Color::Default);
    }
    // The enter sequence clears what a killed run left.
    let killed = [&cut[..], ENTER].concat();
    assert_eq!(modes(&killed).set, [7, 25, 1004, 2004]);
}

#[cfg(unix)]
#[test]
fn raw_mode_turns_off_echo_line_editing_and_key_signals_but_not_output() {
    // SAFETY: termios is plain data.
    let mut cooked: libc::termios = unsafe { std::mem::zeroed() };
    cooked.c_iflag = libc::ICRNL | libc::IXON | libc::BRKINT;
    cooked.c_oflag = libc::OPOST | libc::ONLCR;
    cooked.c_lflag = libc::ECHO | libc::ICANON | libc::ISIG | libc::IEXTEN;
    let raw = sys::raw(cooked);
    assert_eq!(raw.c_iflag, 0);
    assert_eq!(raw.c_lflag, 0);
    assert_eq!(raw.c_oflag, cooked.c_oflag);
    assert_eq!(raw.c_cflag & libc::CSIZE, libc::CS8);
    assert_eq!(raw.c_cc[libc::VMIN], 1);
}

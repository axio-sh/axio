use super::*;
use crate::project::fixture;
use std::time::{Duration, Instant};

fn until(t: &mut Terminal, expected: &str) {
    let start = Instant::now();
    loop {
        t.pump();
        let screen = t.parser.screen().contents();
        if screen.contains(expected) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "missing {expected:?} on {screen:?}, shell exit {:?}",
            t.exit
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[cfg(unix)]
fn real_shell_owns_a_tty_in_project_and_handles_resize_interrupt_and_exit() {
    let dir = fixture();
    let mut t = Terminal::launch(&dir, &dir, 16, 86).unwrap();
    until(&mut t, "❯");
    t.send(b"test -t 0 && test -t 1 && cat README.md; stty size\r")
        .unwrap();
    until(&mut t, "read me");
    until(&mut t, "16 86");
    t.resize(19, 76);
    // The interactive shell can reclaim the terminal between two jobs.
    // Keep the resize probe and the sleep in one foreground process group
    // so Ctrl+C cannot land between them.
    t.send(b"cd src; /bin/sh -c 'stty size; exec sleep 20'\r")
        .unwrap();
    until(&mut t, "19 76");
    assert!(!t.idle(), "the foreground job must still own the terminal");
    t.send(&[3]).unwrap();
    t.send(b"cat clock.rs\r").unwrap();
    until(&mut t, "before");
    t.send(b"exit 7\r").unwrap();
    let stop = Instant::now() + Duration::from_secs(3);
    while t.running() && Instant::now() < stop {
        t.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!t.running());
    assert_eq!(t.exit, Some(7));
}

#[test]
#[cfg(unix)]
fn a_shell_started_while_the_app_ignores_interrupts_can_interrupt_its_commands() {
    let dir = fixture();
    let mut t = crate::work::ignoring_interrupts(|| Terminal::launch(&dir, &dir, 16, 86)).unwrap();
    until(&mut t, "❯");
    // Only the shell itself runs this loop, so only its own handler can end
    // it. The quotes keep the echoed command line from matching the output.
    t.send(b"echo sta\"\"rted; while :; do :; done; echo un\"\"reached\r")
        .unwrap();
    until(&mut t, "started");
    t.send(&[3]).unwrap();
    t.send(b"echo al\"\"ive\r").unwrap();
    until(&mut t, "alive");
    assert!(!t.parser.screen().contents().contains("unreached"));
}

#[test]
#[cfg(unix)]
fn setup_check_is_typed_at_an_idle_prompt_and_left_for_the_user_to_run() {
    let dir = fixture();
    let mut t = Terminal::launch(&dir, &dir, 16, 86).unwrap();
    until(&mut t, "❯");
    assert!(t.idle());
    t.send(b"sleep 1\r").unwrap();
    until_idle(&mut t, false);
    until_idle(&mut t, true);
    t.send(crate::work::DOCTOR).unwrap();
    until(&mut t, "❯ axio doctor");
    // Long enough for anything that ran to print or end the prompt.
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        t.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    let screen = t.parser.screen().contents();
    assert!(screen.trim_end().ends_with("❯ axio doctor"), "{screen}");
    assert!(t.idle());
}

// The shell only reads on while its output is read, so wait by pumping.
#[cfg(unix)]
fn until_idle(t: &mut Terminal, idle: bool) {
    let end = Instant::now() + Duration::from_secs(4);
    while t.idle() != idle {
        assert!(Instant::now() < end, "the shell never became idle={idle}");
        t.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn terminal_key_translation_respects_modes_and_does_not_swallow_app_shortcuts() {
    let mut term = vt100::Parser::default();
    let key = |k: &'static str| gpui::Keystroke::parse(k).unwrap();
    assert_eq!(key_bytes(&key("ctrl-c"), term.screen()).unwrap(), b"\x03");
    assert_eq!(key_bytes(&key("up"), term.screen()).unwrap(), b"\x1b[A");
    assert!(key_bytes(&key("cmd-s"), term.screen()).is_none());
    term.process(b"\x1b[?1h\x1b[?2004h");
    assert_eq!(key_bytes(&key("up"), term.screen()).unwrap(), b"\x1bOA");
    assert_eq!(
        paste_bytes("one\ntwo", term.screen()).unwrap(),
        b"\x1b[200~one\ntwo\x1b[201~"
    );
    assert!(paste_bytes("a\x1b[201~\r", term.screen()).is_none());
}

#[test]
#[cfg(unix)]
fn project_shells_are_independent_and_drop_reaps_the_child() {
    let one = fixture();
    let two = fixture();
    let mut left = Terminal::launch(&one, &one, 14, 76).unwrap();
    let mut right = Terminal::launch(&two, &two, 14, 76).unwrap();
    let pid = left.child.id();
    until(&mut left, "❯");
    until(&mut right, "❯");
    left.send(b"export AXIO_MARK=left; echo one > left.txt\r")
        .unwrap();
    right
        .send(b"echo two > right.txt; cat README.md\r")
        .unwrap();
    until(&mut right, "read me");
    left.send(b"echo $AXIO_MARK-side\r").unwrap();
    until(&mut left, "left-side");
    drop(left);
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
    assert_eq!(
        std::fs::read_to_string(one.join("left.txt")).unwrap(),
        "one\n"
    );
    assert!(!one.join("right.txt").exists());
    assert!(!two.join("left.txt").exists());
    assert_eq!(
        std::fs::read_to_string(two.join("right.txt")).unwrap(),
        "two\n"
    );
}

#[test]
#[cfg(unix)]
fn interrupt_takes_priority_over_pending_paste() {
    let dir = fixture();
    let mut shell = Terminal::launch(&dir, &dir, 14, 72).unwrap();
    until(&mut shell, "❯");
    shell.pending.resize(65536, b'x');
    shell.send(&[3]).unwrap();
    assert!(shell.pending.is_empty() || shell.pending == [3]);
}

#[test]
#[cfg(unix)]
fn closing_shell_hangs_up_its_managed_background_job() {
    let dir = fixture();
    let mut shell = Terminal::launch(&dir, &dir, 16, 78).unwrap();
    until(&mut shell, "❯");
    shell.send(b"sleep 3 & echo $! > job.pid\r").unwrap();
    let end = Instant::now() + Duration::from_secs(2);
    let pid = loop {
        shell.pump();
        if let Ok(s) = std::fs::read_to_string(dir.join("job.pid"))
            && let Ok(pid) = s.trim().parse::<i32>()
        {
            break pid;
        }
        assert!(Instant::now() < end, "background job did not start");
        std::thread::sleep(Duration::from_millis(10));
    };
    drop(shell);
    let end = Instant::now() + Duration::from_millis(800);
    while Instant::now() < end && unsafe { libc::kill(pid, 0) } == 0 {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "background job survived");
}

#[test]
fn output_keeps_logical_lines_across_pages_without_moving_the_shell() {
    let mut parser = vt100::Parser::new(3u16.try_into().unwrap(), 8u16.try_into().unwrap(), 2000);
    parser.process("top\r\n12345678λ界\r\n\r\nline 4\r\nline 5\r\nend".as_bytes());
    parser.screen_mut().set_scrollback(1);
    assert_eq!(
        output(parser.screen()),
        "top\n12345678λ界\n\nline 4\nline 5\nend"
    );
    assert_eq!(parser.screen().scrollback(), 1);
    for n in 0..2100 {
        parser.process(format!("\r\n{n}").as_bytes());
    }
    let copy = output(parser.screen());
    assert_eq!(copy.lines().count(), 2003);
    assert_eq!(copy.lines().next(), Some("97"));
    assert_eq!(copy.lines().last(), Some("2099"));
}

#[test]
fn local_scrolling_leaves_application_keys_and_paste_alone() {
    let mut parser = vt100::Parser::new(4u16.try_into().unwrap(), 24u16.try_into().unwrap(), 2000);
    for n in 0..24 {
        parser.process(format!("{n}\r\n").as_bytes());
    }
    for (key, consumed, offset) in [
        ("shift-pageup", true, 3),
        ("cmd-up", true, 21),
        ("shift-pagedown", true, 18),
        ("pageup", false, 18),
        ("cmd-v", false, 18),
        ("cmd-down", true, 0),
    ] {
        assert_eq!(
            scroll_key(&Keystroke::parse(key).unwrap(), parser.screen_mut()),
            consumed
        );
        assert_eq!(parser.screen().scrollback(), offset);
    }
}

#[test]
fn selection_joins_soft_wraps_and_preserves_wide_characters_in_either_direction() {
    let mut parser = vt100::Parser::new(5u16.try_into().unwrap(), 8u16.try_into().unwrap(), 8);
    parser.process("xy 12345λ界\r\nend here".as_bytes());
    let screen = parser.screen();
    for (a, b) in [((0, 3), (2, 2)), ((2, 2), (0, 3))] {
        assert_eq!(
            Selection::between(screen, a, b).text(screen),
            "12345λ界\nend"
        );
    }
    assert_eq!(
        Selection::between(screen, (1, 2), (1, 2)).text(screen),
        "界"
    );
    assert_eq!(Selection::word(screen, (2, 6)).text(screen), "here");
    assert_eq!(Selection::word(screen, (0, 5)).text(screen), "12345λ界");
    assert_eq!(Selection::word(screen, (1, 1)).text(screen), "12345λ界");
}

#[test]
fn output_never_includes_main_history_while_in_alternate_screen() {
    let mut parser = vt100::Parser::new(3u16.try_into().unwrap(), 8u16.try_into().unwrap(), 8);
    parser.process(b"main\r\nrows\r\n3\r\n4\x1b[?1049h\x1b[Halt");
    assert_eq!(output(parser.screen()), "alt");
    parser.process(b"\x1b[?1049l");
    assert!(output(parser.screen()).starts_with("main"));
}

#[cfg(windows)]
#[test]
fn console_starts_in_disposable_project_resizes_and_exits() {
    let dir = fixture();
    let mut term = Terminal::launch(&dir, &dir, 20, 80).unwrap();
    term.send(b"type README.md\r").unwrap();
    until(&mut term, "read me");
    term.resize(24, 90);
    let (rows, cols) = term.parser.screen().size();
    assert_eq!((rows.get(), cols.get()), (24, 90));
    term.send(b"type src\\clock.rs 1>&2\r").unwrap();
    until(&mut term, "before");
    term.send(b"exit 7\r").unwrap();
    let limit = Instant::now() + Duration::from_secs(4);
    while term.running() && Instant::now() < limit {
        term.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(term.exit, Some(7));
}

#[cfg(windows)]
#[test]
fn console_is_independent_of_redirected_host_streams() {
    use std::process::{Command, Stdio};

    // Reproduce a host with EOF on stdin and separate output pipes even
    // when the developer runs the test from an interactive console.
    let test = "terminal::tests::console_starts_in_disposable_project_resizes_and_exits";
    let host = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--format=pretty"])
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&host.stdout);
    assert!(stdout.contains(test), "Console test did not run");
    for stream in [&host.stdout, &host.stderr] {
        let text = String::from_utf8_lossy(stream);
        assert!(
            !text.contains("axio-window-"),
            "Shell prompt escaped to host"
        );
        assert!(
            !text.contains("read me") && !text.contains("before"),
            "File contents escaped to host"
        );
    }
    assert!(
        host.status.success(),
        "Console test failed under redirection"
    );
}

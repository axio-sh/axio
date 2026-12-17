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
            "missing {expected:?} on {screen:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn real_shell_owns_a_tty_in_project_and_handles_resize_interrupt_and_exit() {
    let dir = fixture();
    let mut t = Terminal::launch(&dir, &dir, 16, 86).unwrap();
    until(&mut t, "❯");
    t.send(b"test -t 0 && test -t 1 && cat README.md; stty size\r")
        .unwrap();
    until(&mut t, "read me");
    until(&mut t, "16 86");
    t.resize(19, 76);
    t.send(b"cd src; stty size; sleep 20\r").unwrap();
    until(&mut t, "19 76");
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
fn interrupt_takes_priority_over_pending_paste() {
    let dir = fixture();
    let mut shell = Terminal::launch(&dir, &dir, 14, 72).unwrap();
    until(&mut shell, "❯");
    shell.pending.resize(65536, b'x');
    shell.send(&[3]).unwrap();
    assert!(shell.pending.is_empty() || shell.pending == [3]);
}

#[test]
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

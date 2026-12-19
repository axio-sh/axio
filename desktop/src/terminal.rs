use gpui::Keystroke;
#[cfg(unix)]
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
};

#[cfg(any(windows, test))]
mod conpty;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Terminal;
pub const SHELL: &str = if cfg!(windows) {
    "cmd.exe"
} else if cfg!(target_os = "macos") {
    "zsh"
} else {
    "bash"
};
pub type Position = (u16, u16);

#[derive(Clone, Copy, PartialEq)]
pub struct Selection {
    first: Position,
    last: Position,
}

impl Selection {
    pub fn between(screen: &vt100::Screen, a: Position, b: Position) -> Self {
        let mut first = a.min(b);
        let mut last = a.max(b);
        if screen
            .cell(first.0, first.1)
            .is_some_and(vt100::Cell::is_wide_continuation)
        {
            first.1 = first.1.saturating_sub(1);
        }
        if screen
            .cell(last.0, last.1)
            .is_some_and(vt100::Cell::is_wide)
        {
            last.1 = (last.1 + 1).min(screen.size().1.get() - 1);
        }
        Self { first, last }
    }

    pub fn word(screen: &vt100::Screen, at: Position) -> Self {
        let (rows, cols) = screen.size();
        let width = usize::from(cols.get());
        let position = |i: usize| ((i / width) as u16, (i % width) as u16);
        let is_word = |i| {
            let (y, x) = position(i);
            screen.cell(y, x).is_some_and(|cell| {
                cell.is_wide_continuation()
                    || cell
                        .contents()
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
        };
        let connected =
            |i: usize| !i.is_multiple_of(width) || screen.row_wrapped(position(i - 1).0);
        let mut start = usize::from(at.0) * width + usize::from(at.1);
        if !is_word(start) {
            return Self::between(screen, at, at);
        }
        let mut end = start;
        while start > 0 && connected(start) && is_word(start - 1) {
            start -= 1;
        }
        while end + 1 < usize::from(rows.get()) * width && connected(end + 1) && is_word(end + 1) {
            end += 1;
        }
        Self::between(screen, position(start), position(end))
    }
    pub fn contains(self, cell: Position) -> bool {
        self.first <= cell && cell <= self.last
    }
    pub fn text(self, screen: &vt100::Screen) -> String {
        screen.contents_between(self.first.0, self.first.1, self.last.0, self.last.1 + 1)
    }
}

#[cfg(unix)]
pub struct Terminal {
    pub anchor: Option<Position>,
    pub selection: Option<Selection>,
    pub parser: vt100::Parser,
    master: File,
    child: Child,
    pub exit: Option<i32>,
    pending: Vec<u8>,
}

#[cfg(unix)]
fn dimensions(rows: u16, cols: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows.max(1),
        ws_col: cols.max(1),
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

#[cfg(unix)]
impl Terminal {
    pub fn launch(root: &Path, home: &Path, rows: u16, cols: u16) -> io::Result<Self> {
        let mut master = -1;
        let mut slave = -1;
        let size = dimensions(rows, cols);
        #[cfg(target_os = "macos")]
        let mut size = size;
        // openpty supplies two owned descriptors and installs the initial size.
        if unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                #[cfg(target_os = "macos")]
                &mut size,
                #[cfg(target_os = "linux")]
                &size,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
        for fd in [&master, &slave] {
            if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        if unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        #[cfg(target_os = "macos")]
        let mut cmd = Command::new("/bin/zsh");
        #[cfg(target_os = "macos")]
        cmd.args(["-f", "-i"]);
        #[cfg(target_os = "linux")]
        let mut cmd = Command::new("/bin/bash");
        #[cfg(target_os = "linux")]
        cmd.args(["--noprofile", "--norc", "-i"]);
        let helper = crate::work::executable()
            .ok()
            .filter(|p| p.is_file())
            .and_then(|p| p.parent().map(Path::to_owned));
        let path = std::env::join_paths(helper.into_iter().chain([
            home.join(".cargo/bin"),
            "/opt/homebrew/bin".into(),
            "/usr/local/bin".into(),
            "/usr/bin".into(),
            "/bin".into(),
            "/usr/sbin".into(),
            "/sbin".into(),
        ]))
        .map_err(io::Error::other)?;
        cmd.current_dir(root)
            .env_clear()
            .env("PATH", path)
            .env("HOME", home)
            .env(
                "LANG",
                if cfg!(target_os = "linux") {
                    "C.UTF-8"
                } else {
                    "en_US.UTF-8"
                },
            )
            .env("PS1", "\\W ❯ ")
            .env("TERM", "xterm-256color")
            .env("PROMPT", "%F{75}%1~%f ❯ ")
            .env("HISTFILE", "/dev/null")
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        // Only async-signal-safe operations between fork and exec. std has
        // already made the slave stdin, stdout and stderr at this point.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        crate::work::default_interrupt(&mut cmd);
        let child = cmd.spawn()?;
        Ok(Self {
            child,
            master,
            exit: None,
            anchor: None,
            selection: None,
            pending: Vec::new(),
            parser: vt100::Parser::new(
                size.ws_row.try_into().unwrap(),
                size.ws_col.try_into().unwrap(),
                2000,
            ),
        })
    }
    pub fn running(&self) -> bool {
        self.exit.is_none()
    }
    /// Whether the shell is waiting at its prompt rather than running a command.
    pub fn idle(&self) -> bool {
        // The shell leads its own process group, which holds the terminal
        // only while no job runs.
        self.running()
            && unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) } == self.child.id() as i32
    }
    pub fn clear_selection(&mut self) {
        self.selection = None;
        self.anchor = None;
    }
    pub fn resize(&mut self, rows: u16, cols: u16) {
        let size = dimensions(rows, cols);
        let (r, c) = self.parser.screen().size();
        if !self.running() || (r.get(), c.get()) == (size.ws_row, size.ws_col) {
            return;
        }
        if unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &size) } == 0 {
            self.clear_selection();
            self.parser.set_size(
                size.ws_row.try_into().unwrap(),
                size.ws_col.try_into().unwrap(),
            );
        }
    }
    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        if !self.running() {
            return Err(io::Error::other("Shell has exited"));
        }
        self.clear_selection();
        if bytes == [3] {
            // Ctrl+C must bypass a paste even when the foreground job is
            // blocked and the pseudoterminal is applying backpressure.
            self.pending.clear();
            self.parser.screen_mut().set_scrollback(0);
            match self.master.write(bytes) {
                Ok(1) => return Ok(()),
                Err(e) if e.kind() != io::ErrorKind::WouldBlock => return Err(e),
                _ => {}
            }
            let fg = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
            if fg > 1
                && fg != unsafe { libc::getpgrp() }
                && unsafe { libc::kill(-fg, libc::SIGINT) } == 0
            {
                return Ok(());
            }
        }
        if bytes.len() + self.pending.len() > 65536 {
            return Err(io::Error::other("Input exceeds 64 KiB"));
        }
        self.parser.screen_mut().set_scrollback(0);
        self.pending.extend_from_slice(bytes);
        self.flush_input()
    }
    fn flush_input(&mut self) -> io::Result<()> {
        if !self.pending.is_empty() {
            match self.master.write(&self.pending) {
                Ok(n) => {
                    self.pending.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => {
                    self.pending.clear();
                    return Err(e);
                }
            }
        }
        Ok(())
    }
    pub fn pump(&mut self) -> bool {
        if !self.running() {
            return false;
        }
        let _ = self.flush_input();
        let mut bytes = [0; 8192];
        let mut changed = false;
        // Give keyboard and repaint work a turn even with continuous output.
        for _ in 0..8 {
            match self.master.read(&mut bytes) {
                Ok(0) => break,
                Ok(n) => {
                    self.clear_selection();
                    self.parser.process(&bytes[..n]);
                    changed = true;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        if !changed && let Ok(Some(status)) = self.child.try_wait() {
            self.exit = Some(status.code().unwrap_or(-1));
            changed = true;
        }
        changed
    }
}
#[cfg(unix)]
impl Drop for Terminal {
    fn drop(&mut self) {
        if self.exit.is_none() {
            // End the foreground job and the shell even when they are in separate groups.
            unsafe {
                let fg = libc::tcgetpgrp(self.master.as_raw_fd());
                if fg > 1 && fg != self.child.id() as i32 && fg != libc::getpgrp() {
                    libc::kill(-fg, libc::SIGHUP);
                }
            }
            // zsh forwards hangup to its job table on a normal shutdown.
            crate::work::shutdown(
                &mut self.child,
                libc::SIGHUP,
                std::time::Duration::from_millis(450),
                || {},
            );
        }
    }
}

pub fn paste_bytes(text: &str, screen: &vt100::Screen) -> Option<Vec<u8>> {
    if text.len() > 65520
        || text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return None;
    }
    if screen.bracketed_paste() {
        Some(format!("\x1b[200~{text}\x1b[201~").into_bytes())
    } else if text.contains(['\n', '\t']) {
        None
    } else {
        Some(text.as_bytes().to_vec())
    }
}
// Read each retained row once, even when the user is partway up the grid.
// Moving the live screen's viewport would disrupt scrolling as new data arrives.
pub fn output(screen: &vt100::Screen) -> String {
    let mut copy = screen.clone();
    let (rows, cols) = copy.size();
    let mut offset = copy.scrollback_len();
    let mut result = String::new();
    loop {
        copy.set_scrollback(offset);
        let count = if offset == 0 {
            usize::from(rows.get())
        } else {
            offset.min(rows.get().into())
        };
        for (y, row) in copy.rows(0, cols.get()).take(count).enumerate() {
            result.push_str(&row);
            if !copy.row_wrapped(y as u16) {
                result.push('\n');
            }
        }
        if offset == 0 {
            break;
        }
        offset -= count;
    }
    result.truncate(result.trim_end_matches('\n').len());
    result
}

pub fn scroll_key(k: &Keystroke, screen: &mut vt100::Screen) -> bool {
    let m = k.modifiers;
    if m.alt || m.control {
        return false;
    }
    let page = usize::from(screen.size().0.get().saturating_sub(1).max(1));
    screen.set_scrollback(match (m.platform, m.shift, k.key.as_str()) {
        (true, false, "up") => screen.scrollback_len(),
        (true, false, "down") => 0,
        (false, true, "pageup") => screen.scrollback() + page,
        (false, true, "pagedown") => screen.scrollback().saturating_sub(page),
        _ => return false,
    });
    true
}

pub fn key_bytes(k: &Keystroke, screen: &vt100::Screen) -> Option<Vec<u8>> {
    let m = k.modifiers;
    if m.platform {
        return None;
    }
    let key = k.key.as_str();
    if m.control {
        return match key {
            "space" | "@" => Some(vec![0]),
            "?" => Some(vec![127]),
            _ if key.len() == 1
                && (b'@'..=b'_').contains(&key.as_bytes()[0].to_ascii_uppercase()) =>
            {
                Some(vec![key.as_bytes()[0] & 31])
            }
            _ => None,
        };
    }
    let suffix = match key {
        "up" => "A",
        "down" => "B",
        "right" => "C",
        "left" => "D",
        "home" => "H",
        "end" => "F",
        _ => "",
    };
    if !suffix.is_empty() {
        return Some(
            format!(
                "\x1b{}{suffix}",
                if screen.application_cursor() {
                    "O"
                } else {
                    "["
                }
            )
            .into_bytes(),
        );
    }
    let s = match key {
        "enter" => "\r",
        "backspace" => "\x7f",
        "escape" => "\x1b",
        "tab" if m.shift => "\x1b[Z",
        "tab" => "\t",
        "space" => " ",
        "delete" => "\x1b[3~",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        _ => k
            .key_char
            .as_deref()
            .or_else(|| (key.chars().count() == 1).then_some(key))?,
    };
    Some(s.as_bytes().to_vec())
}
#[cfg(test)]
mod tests;

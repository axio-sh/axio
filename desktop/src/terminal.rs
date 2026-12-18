use gpui::Keystroke;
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

pub struct Terminal {
    pub parser: vt100::Parser,
    master: File,
    child: Child,
    pub exit: Option<i32>,
    pending: Vec<u8>,
}

fn dimensions(rows: u16, cols: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows.max(1),
        ws_col: cols.max(1),
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

impl Terminal {
    pub fn launch(root: &Path, home: &Path, rows: u16, cols: u16) -> io::Result<Self> {
        let mut master = -1;
        let mut slave = -1;
        let mut size = dimensions(rows, cols);
        // openpty supplies two owned descriptors and installs the initial size.
        if unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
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
        let mut cmd = Command::new("/bin/zsh");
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
        cmd.args(["-f", "-i"])
            .current_dir(root)
            .env_clear()
            .env("PATH", path)
            .env("HOME", home)
            .env("LANG", "en_US.UTF-8")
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
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY.into(), 0) < 0 {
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
    pub fn resize(&mut self, rows: u16, cols: u16) {
        let size = dimensions(rows, cols);
        let (r, c) = self.parser.screen().size();
        if !self.running() || (r.get(), c.get()) == (size.ws_row, size.ws_col) {
            return;
        }
        if unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &size) } == 0 {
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

//! Local installation diagnostics. Nothing here opens a provider or MCP
//! connection; terminal queries use the controlling terminal and a 100 ms
//! deadline only when standard input and output are both terminals.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub const USAGE: &str = "Usage: axio doctor [--json] [--online]

Checks this installation and its local configuration. No network call is made
without --online. Exits non-zero when a check fails.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Ok,
    Warn,
    Fail,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "fail",
        }
    }
}

#[derive(Debug)]
struct Check {
    name: String,
    status: Status,
    message: String,
    path: Option<PathBuf>,
}

impl Check {
    fn new(name: impl Into<String>, status: Status, message: impl Into<String>) -> Check {
        Check {
            name: name.into(),
            status,
            message: message.into(),
            path: None,
        }
    }

    fn at(mut self, path: &Path) -> Check {
        self.path = Some(path.to_path_buf());
        self
    }

    fn ok(name: impl Into<String>, message: impl Into<String>) -> Check {
        Check::new(name, Status::Ok, message)
    }

    fn warn(name: impl Into<String>, message: impl Into<String>) -> Check {
        Check::new(name, Status::Warn, message)
    }

    fn fail(name: impl Into<String>, message: impl Into<String>) -> Check {
        Check::new(name, Status::Fail, message)
    }
}

pub fn main(args: &[String], home: &Path, cwd: &Path) -> Result<ExitCode, String> {
    let mut json_output = false;
    let mut online = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json_output = true,
            "--online" => online = true,
            _ => {
                return Err(sentence(&["unknown option ", arg, " (", USAGE, ")"]));
            }
        }
    }
    if online {
        return Err("--online is not yet implemented; local checks run without it".into());
    }
    let mut checks = vec![version_check()];
    settings_check(home, &mut checks);
    let root = crate::settings::project_root(cwd);
    if root != cwd || root.join(".axio/settings.json").exists() {
        project_settings_check(&root, &mut checks);
    }
    permissions_check(home, &mut checks);
    sign_ins_check(home, &mut checks);
    checks.push(terminal_check());
    mcp_checks(home, cwd, &mut checks);
    checks.push(sandbox_check());
    checks.push(session_check(home, cwd));

    print_checks(&checks, json_output);
    Ok(if checks.iter().any(|check| check.status == Status::Fail) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

#[inline(never)]
fn version_check() -> Check {
    let version = option_env!("AXIO_DEV").unwrap_or(env!("CARGO_PKG_VERSION"));
    match std::env::current_exe() {
        Ok(exe) => {
            let path = exe.display().to_string().to_lowercase();
            let install = if path.contains("cellar") || path.contains("homebrew") {
                "Homebrew"
            } else if path.contains("axio-dev") {
                "axd"
            } else if path.contains(".cargo") {
                "cargo"
            } else if cfg!(windows) && path.contains("programs\\axio") {
                "the PowerShell installer"
            } else if path.contains(".local/bin") {
                "install.sh"
            } else {
                "a local build or manual copy"
            };
            let binary = exe.display().to_string();
            Check::ok(
                "version",
                sentence(&[
                    "axio ",
                    version,
                    "; installed through ",
                    install,
                    "; binary ",
                    &binary,
                ]),
            )
        }
        Err(error) => Check::fail(
            "version",
            sentence(&[
                "axio ",
                version,
                "; cannot locate the running binary: ",
                &error.to_string(),
                "; check its path",
            ]),
        ),
    }
}

fn settings_check(home: &Path, checks: &mut Vec<Check>) {
    let path = home.join("settings.json");
    checks.push(one_settings_check("settings", &path));
}

fn project_settings_check(root: &Path, checks: &mut Vec<Check>) {
    let path = root.join(".axio/settings.json");
    if path.exists() {
        checks.push(one_settings_check("project settings", &path));
    }
}

#[inline(never)]
fn one_settings_check(name: &str, path: &Path) -> Check {
    match crate::settings::examine(path) {
        Ok(None) => Check::ok(name, "not present; defaults apply").at(path),
        Ok(Some(keys)) if keys.is_empty() => Check::ok(name, "parses; no unknown keys").at(path),
        Ok(Some(keys)) => Check::warn(
            name,
            sentence(&[
                "unknown keys: ",
                &keys.join(", "),
                "; check their spelling or remove them",
            ]),
        )
        .at(path),
        Err(message) => Check::fail(name, message).at(path),
    }
}

#[inline(never)]
fn permissions_check(home: &Path, checks: &mut Vec<Check>) {
    let path = home.join("permissions.json");
    let check = match crate::settings::read_json(&path) {
        Ok(crate::settings::JsonFile::Missing) => {
            Check::ok("permissions", "not present; no saved project rules")
        }
        Err(crate::settings::JsonFailure::Io(error)) => Check::fail(
            "permissions",
            sentence(&["cannot be read: ", &error, "; check its permissions"]),
        ),
        Err(crate::settings::JsonFailure::Syntax(error)) => Check::fail(
            "permissions",
            sentence(&[
                "does not parse: ",
                &error,
                "; fix the JSON or remove the file",
            ]),
        ),
        Ok(crate::settings::JsonFile::Value(value)) if value.is_object() => {
            Check::ok("permissions", "parses as a JSON object")
        }
        Ok(_) => Check::fail(
            "permissions",
            "must contain a JSON object; fix it or remove the file",
        ),
    };
    checks.push(check.at(&path));
}

#[inline(never)]
fn sign_ins_check(home: &Path, checks: &mut Vec<Check>) {
    let path = home.join("auth.json");
    let check = match axio_core::auth::doctor_report(&path) {
        axio_core::auth::StoreReport::Missing | axio_core::auth::StoreReport::Empty => Check::warn(
            "sign-ins",
            "no provider key or sign-in found; run `axio auth set <provider>` or /login",
        ),
        axio_core::auth::StoreReport::Listed(providers) => Check::ok("sign-ins", providers),
        axio_core::auth::StoreReport::NotObject => Check::fail(
            "sign-ins",
            "must contain a JSON object; repair the credential store",
        )
        .at(&path),
        axio_core::auth::StoreReport::Syntax(error) => Check::fail(
            "sign-ins",
            sentence(&["does not parse: ", &error, "; repair the credential store"]),
        )
        .at(&path),
        axio_core::auth::StoreReport::Io(error) => Check::fail(
            "sign-ins",
            sentence(&["cannot be read: ", &error, "; check its permissions"]),
        )
        .at(&path),
    };
    checks.push(check);
}

#[inline(never)]
fn terminal_check() -> Check {
    let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let term = std::env::var("TERM").unwrap_or_else(|_| "unset".into());
    let colorterm = std::env::var("COLORTERM").unwrap_or_else(|_| "unset".into());
    let colour = if std::env::var_os("NO_COLOR").is_some() {
        "disabled by NO_COLOR".to_string()
    } else {
        sentence(&["enabled (COLORTERM=", &colorterm, ")"])
    };
    // A reply that arrives after the probe returns would be typed at the
    // shell. SSH makes that late, so the query is skipped there.
    let ssh = std::env::var_os("SSH_TTY").is_some();
    let (kitty, synchronized) = if tty && !ssh {
        probe_terminal().unwrap_or((None, None))
    } else {
        (None, None)
    };
    let support = |supported| match supported {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown (not answered within 100 ms or not queried)",
    };
    let mut message = sentence(&[
        "TTY=",
        if tty { "true" } else { "false" },
        "; TERM=",
        &term,
        "; colour ",
        &colour,
        "; kitty keyboard=",
        support(kitty),
        "; mode 2026=",
        support(synchronized),
    ]);
    if ssh {
        message.push_str("; capability queries skipped because SSH_TTY is set");
    }
    if !tty {
        message.push_str("; run from an interactive terminal for capability queries");
        Check::warn("terminal", message)
    } else if term == "unset" || term == "dumb" {
        message.push_str("; set TERM to your terminal type");
        Check::warn("terminal", message)
    } else {
        Check::ok("terminal", message)
    }
}

#[cfg(unix)]
fn probe_terminal() -> Option<(Option<bool>, Option<bool>)> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .ok()?;
    let stty = |args: &[&str]| {
        let input = tty.try_clone().ok()?;
        let output = Command::new("stty")
            .args(args)
            .stdin(Stdio::from(input))
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let saved = stty(&["-g"])?;
    // `time` is tenths of a second: one read returns within 100 ms.
    stty(&["-icanon", "-echo", "min", "0", "time", "1"])?;
    let response = (|| {
        let mut reader = tty.try_clone().ok()?;
        let mut writer = tty.try_clone().ok()?;
        // DA1 (`CSI c`) is the sentinel. Its reply means this query is done,
        // so a later report is not left for the shell to read.
        writer.write_all(b"\x1b[?u\x1b[?2026$p\x1b[c").ok()?;
        writer.flush().ok()?;
        let deadline = Instant::now() + Duration::from_millis(100);
        let mut response = Vec::new();
        let mut buffer = [0u8; 128];
        while Instant::now() < deadline {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    response.extend_from_slice(&buffer[..count]);
                    if answered_report(&String::from_utf8_lossy(&response)).0 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        Some(response)
    })();
    let _ = stty(&[&saved]);
    let response = response?;
    let response = String::from_utf8_lossy(&response);
    Some(terminal_capabilities(&response))
}

/// The primary device-attributes reply ends the query. Bytes after it are
/// ignored, and `(true, prefix)` is that reply included.
fn answered_report(response: &str) -> (bool, &str) {
    let mut from = 0;
    while let Some(at) = response[from..].find("\u{1b}[") {
        let start = from + at;
        let body = &response[start + 2..];
        if let Some(end) = body.find(['c', '\u{1b}'])
            && body.as_bytes().get(end) == Some(&b'c')
        {
            return (true, &response[..start + 2 + end + 1]);
        }
        from = start + 2;
        if from >= response.len() {
            break;
        }
    }
    (false, response)
}

/// Kitty keyboard and synchronised-output replies in one terminal answer.
///
/// Any `CSI ? <digits> u` reply means the kitty protocol is supported,
/// including `?0u`. For `CSI ? 2026 ; <n> $ y`, 1 to 4 mean the mode is
/// supported (set or reset) and 0 means the terminal does not recognise it.
fn terminal_capabilities(response: &str) -> (Option<bool>, Option<bool>) {
    let (_, response) = answered_report(response);
    let kitty = response.split("\u{1b}[?").find_map(|part| {
        let (flags, _) = part.split_once('u')?;
        (!flags.is_empty() && flags.chars().all(|c| c.is_ascii_digit())).then_some(true)
    });
    let synchronized = response.split("\u{1b}[?2026;").find_map(|part| {
        let (mode, _) = part.split_once("$y")?;
        match mode {
            "0" => Some(false),
            "1" | "2" | "3" | "4" => Some(true),
            _ => None,
        }
    });
    (kitty, synchronized)
}

#[cfg(not(unix))]
fn probe_terminal() -> Option<(Option<bool>, Option<bool>)> {
    None
}

#[inline(never)]
fn mcp_checks(home: &Path, cwd: &Path, checks: &mut Vec<Check>) {
    let config = match crate::workspace::configured_servers(home, cwd) {
        Ok(config) => config,
        Err(error) => {
            checks.push(Check::fail(
                "mcp",
                sentence(&[&error, "; fix the MCP configuration"]),
            ));
            return;
        }
    };
    for skipped in config.skipped {
        checks.push(Check::warn(
            "mcp",
            sentence(&["skipped ", &skipped, "; fix this server entry"]),
        ));
    }
    if config.servers.is_empty() {
        checks.push(Check::ok(
            "mcp",
            "no servers configured; add them to mcp.json when needed",
        ));
        return;
    }
    for server in config.servers {
        let mut name = String::from("mcp.");
        name.push_str(&server.name);
        if server.url.is_some() {
            checks.push(Check::ok(name, "HTTP server configured; not contacted"));
        } else if command_exists(&server.command) {
            checks.push(Check::ok(
                name,
                sentence(&[
                    "command `",
                    &server.command,
                    "` exists on PATH; not started",
                ]),
            ));
        } else {
            checks.push(Check::fail(
                name,
                sentence(&[
                    "command `",
                    &server.command,
                    "` is not on PATH; install it or fix the server's command",
                ]),
            ));
        }
    }
}

fn command_exists(command: &str) -> bool {
    let path = Path::new(command);
    if path.components().count() > 1 {
        return path.is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| program_on_path(&dir, command, cfg!(windows)))
}

/// Whether `dir` holds the program `Command::new(command)` would start.
/// `windows` selects that platform's lookup so tests can cover it anywhere.
fn program_on_path(dir: &Path, command: &str, windows: bool) -> bool {
    // `Command::new` appends `.exe` when the name has no extension, and it
    // does not search PATHEXT, so `npx.cmd` is not a program it can start.
    if windows && !command.contains('.') {
        let mut exe = String::from(command);
        exe.push_str(".exe");
        return dir.join(exe).is_file();
    }
    dir.join(command).is_file()
}

fn sandbox_check() -> Check {
    if crate::sandbox::available() {
        Check::ok("sandbox", "available on this OS")
    } else if cfg!(target_os = "linux") {
        Check::warn(
            "sandbox",
            "unavailable; install bubblewrap and allow user namespaces to enable it",
        )
    } else if cfg!(target_os = "macos") {
        Check::warn("sandbox", "unavailable; /usr/bin/sandbox-exec is missing")
    } else {
        Check::warn(
            "sandbox",
            "not available on this OS; permission rules still apply",
        )
    }
}

#[inline(never)]
fn session_check(home: &Path, cwd: &Path) -> Check {
    let dir = crate::session::dir_for(home, cwd);
    let size = folder_size(home.join("sessions")).to_string();
    let mut probe_name = String::from(".doctor-");
    probe_name.push_str(&std::process::id().to_string());
    let probe = dir.join(probe_name);
    let writable = crate::private::dir(&dir)
        .and_then(|_| crate::private::write(&probe, b"ok"))
        .and_then(|_| std::fs::remove_file(&probe));
    match writable {
        Ok(()) => Check::ok(
            "session folder",
            sentence(&["writable; all sessions use ", &size, " bytes"]),
        )
        .at(&dir),
        Err(error) => {
            let detail = error.to_string();
            Check::fail(
                "session folder",
                sentence(&[
                    "not writable: ",
                    &detail,
                    "; fix its permissions; current size ",
                    &size,
                    " bytes",
                ]),
            )
            .at(&dir)
        }
    }
}

fn sentence(parts: &[&str]) -> String {
    let mut out = String::new();
    for part in parts {
        out.push_str(part);
    }
    out
}

#[inline(never)]
fn print_checks(checks: &[Check], json_output: bool) {
    if !json_output {
        for check in checks {
            let mut line = String::from(check.status.name());
            line.push(' ');
            line.push_str(&check.name);
            if let Some(path) = &check.path {
                line.push_str(" (");
                line.push_str(&path.display().to_string());
                line.push(')');
            }
            line.push_str(": ");
            line.push_str(&check.message);
            println!("{line}");
        }
        return;
    }
    let failed = checks.iter().any(|check| check.status == Status::Fail);
    let mut out = String::from("{\"ok\":");
    out.push_str(if failed { "false" } else { "true" });
    out.push_str(",\"checks\":[");
    for (index, check) in checks.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"name\":");
        push_json(&mut out, &check.name);
        out.push_str(",\"status\":");
        push_json(&mut out, check.status.name());
        out.push_str(",\"message\":");
        push_json(&mut out, &check.message);
        out.push_str(",\"path\":");
        match &check.path {
            Some(path) => push_json(&mut out, &path.display().to_string()),
            None => out.push_str("null"),
        }
        out.push('}');
    }
    out.push_str("]}");
    println!("{out}");
}

fn push_json(out: &mut String, text: &str) {
    out.push('"');
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b >= 0x20 && b != b'"' && b != b'\\' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                if c < 0x20 || c == b'"' || c == b'\\' {
                    break;
                }
                i += 1;
            }
            out.push_str(std::str::from_utf8(&bytes[start..i]).unwrap_or(""));
            continue;
        }
        i += 1;
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            _ => {
                const HEX: &[u8] = b"0123456789abcdef";
                out.push_str("\\u00");
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0xf) as usize] as char);
            }
        }
    }
    out.push('"');
}

fn folder_size(path: PathBuf) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return 0;
    };
    if metadata.is_file() {
        return metadata.len();
    }
    if !metadata.is_dir() {
        return 0;
    }
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| folder_size(entry.path()))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghostty_kitty_and_wezterm_replies_mean_both_protocols_are_supported() {
        let (kitty, synchronized) =
            terminal_capabilities("\u{1b}[?0u\u{1b}[?2026;2$y\u{1b}[?64;1;2c");
        assert_eq!(kitty, Some(true), "CSI ? 0 u means kitty is supported");
        assert_eq!(
            synchronized,
            Some(true),
            "2026;2$y means mode 2026 is supported"
        );
        assert_eq!(
            terminal_capabilities("\u{1b}[?2026;0$y"),
            (None, Some(false)),
            "2026;0$y means the mode is not recognised"
        );
    }

    #[test]
    fn bytes_after_the_da1_reply_are_ignored() {
        assert_eq!(
            terminal_capabilities("\u{1b}[?6c\u{1b}[?0u\u{1b}[?2026;2$y"),
            (None, None)
        );
    }

    #[test]
    fn windows_lookup_matches_the_exe_spawn_and_ignores_cmd_shims() {
        let dir = std::env::temp_dir().join(format!("axio-which-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("npx.CMD"), b"@echo off\n").unwrap();
        assert!(
            !program_on_path(&dir, "npx", true),
            "npx.cmd would not be started by Command::new"
        );
        std::fs::write(dir.join("npx.exe"), b"MZ").unwrap();
        assert!(program_on_path(&dir, "npx", true));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

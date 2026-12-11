//! Local installation diagnostics. Nothing here opens a provider or MCP
//! connection; terminal queries use the controlling terminal and a 100 ms
//! deadline only when standard input and output are both terminals.

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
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

    fn json(&self) -> Value {
        json!({
            "name": self.name,
            "status": self.status.name(),
            "message": self.message,
            "path": self.path.as_ref().map(|path| path.display().to_string()),
        })
    }
}

pub fn main(args: &[String], home: &Path, cwd: &Path) -> Result<ExitCode, String> {
    let mut json_output = false;
    let mut online = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json_output = true,
            "--online" => online = true,
            _ => return Err(format!("unknown option {arg} ({USAGE})")),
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

    if json_output {
        let failed = checks.iter().any(|check| check.status == Status::Fail);
        println!(
            "{}",
            serde_json::to_string(&json!({
                "ok": !failed,
                "checks": checks.iter().map(Check::json).collect::<Vec<_>>(),
            }))
            .map_err(|error| error.to_string())?
        );
    } else {
        for check in &checks {
            let path = check
                .path
                .as_ref()
                .map(|path| format!(" ({})", path.display()))
                .unwrap_or_default();
            println!(
                "{} {}{path}: {}",
                check.status.name(),
                check.name,
                check.message
            );
        }
    }
    Ok(if checks.iter().any(|check| check.status == Status::Fail) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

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
            Check::ok(
                "version",
                format!(
                    "axio {version}; installed through {install}; binary {}",
                    exe.display()
                ),
            )
        }
        Err(error) => Check::fail(
            "version",
            format!("axio {version}; cannot locate the running binary: {error}; check its path"),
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

fn one_settings_check(name: &str, path: &Path) -> Check {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Check::ok(name, "not present; defaults apply").at(path);
        }
        Err(error) => {
            return Check::fail(
                name,
                format!("cannot be read: {error}; check its permissions"),
            )
            .at(path);
        }
    };
    let document: Value = match serde_json::from_str(&text) {
        Ok(document) => document,
        Err(error) => {
            return Check::fail(
                name,
                format!("does not parse: {error}; fix the JSON or remove the file"),
            )
            .at(path);
        }
    };
    if let Err(error) = serde_json::from_value::<crate::settings::Settings>(document.clone()) {
        return Check::fail(name, format!("is invalid: {error}; fix the named field")).at(path);
    }
    let unknown = unknown_settings(&document);
    if unknown.is_empty() {
        Check::ok(name, "parses; no unknown keys").at(path)
    } else {
        Check::warn(
            name,
            format!(
                "unknown keys: {}; check their spelling or remove them",
                unknown.join(", ")
            ),
        )
        .at(path)
    }
}

fn unknown_settings(document: &Value) -> Vec<String> {
    let mut unknown = Vec::new();
    let Some(object) = document.as_object() else {
        return unknown;
    };
    for key in object.keys() {
        if ![
            "model",
            "effort",
            "profile",
            "importFromOtherHarnesses",
            "sandboxNetwork",
            "compactModel",
            "fastMode",
            "statusLine",
            "permissions",
            "subagents",
            "hooks",
        ]
        .contains(&key.as_str())
        {
            unknown.push(key.clone());
        }
    }
    for (section, known) in [
        ("statusLine", &["underPrompt", "afterTurn"][..]),
        ("permissions", &["defaultMode", "allow", "deny"][..]),
        (
            "subagents",
            &[
                "nesting",
                "parallel",
                "fastModel",
                "fast",
                "choices",
                "resultLimit",
                "roles",
            ][..],
        ),
    ] {
        unknown.extend(unknown_fields(&document[section], known, section));
    }
    if let Some(roles) = document["subagents"]["roles"].as_object() {
        for (name, role) in roles {
            unknown.extend(unknown_fields(
                role,
                &["model", "effort", "context", "maxTurns", "sandbox"],
                &format!("subagents.roles.{name}"),
            ));
        }
    }
    unknown
}

fn unknown_fields(value: &Value, known: &[&str], section: &str) -> Vec<String> {
    value
        .as_object()
        .into_iter()
        .flat_map(|object| object.keys())
        .filter(|key| !known.contains(&key.as_str()))
        .map(|key| format!("{section}.{key}"))
        .collect()
}

fn permissions_check(home: &Path, checks: &mut Vec<Check>) {
    let path = home.join("permissions.json");
    let check = match std::fs::read_to_string(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Check::ok("permissions", "not present; no saved project rules").at(&path)
        }
        Err(error) => Check::fail(
            "permissions",
            format!("cannot be read: {error}; check its permissions"),
        )
        .at(&path),
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(_)) => Check::ok("permissions", "parses as a JSON object").at(&path),
            Ok(_) => Check::fail(
                "permissions",
                "must contain a JSON object; fix it or remove the file",
            )
            .at(&path),
            Err(error) => Check::fail(
                "permissions",
                format!("does not parse: {error}; fix the JSON or remove the file"),
            )
            .at(&path),
        },
    };
    checks.push(check);
}

fn sign_ins_check(home: &Path, checks: &mut Vec<Check>) {
    let path = home.join("auth.json");
    let document = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(document)) => document,
            Ok(_) => {
                checks.push(
                    Check::fail(
                        "sign-ins",
                        "must contain a JSON object; repair the credential store",
                    )
                    .at(&path),
                );
                return;
            }
            Err(error) => {
                checks.push(
                    Check::fail(
                        "sign-ins",
                        format!("does not parse: {error}; repair the credential store"),
                    )
                    .at(&path),
                );
                return;
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(error) => {
            checks.push(
                Check::fail(
                    "sign-ins",
                    format!("cannot be read: {error}; check its permissions"),
                )
                .at(&path),
            );
            return;
        }
    };

    // Values never enter this map: only the provider and where its credential
    // was found. This keeps both human and JSON output safe to paste.
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for provider in crate::provider::KNOWN {
        let mut names = axio_core::auth::key_names(provider);
        if provider == "anthropic" {
            names.push("ANTHROPIC_AUTH_TOKEN".into());
        }
        for name in names {
            if std::env::var_os(&name).is_some_and(|value| !value.is_empty()) {
                found
                    .entry(provider.into())
                    .or_default()
                    .insert(format!("{name} environment variable"));
            }
        }
    }
    for (provider, entry) in &document {
        if provider == "mcp" {
            continue;
        }
        let saved_key = ["apiKey", "authToken"]
            .into_iter()
            .any(|field| entry[field].as_str().is_some_and(|value| !value.is_empty()));
        let signed_in = provider == "chatgpt"
            && entry["refresh"]
                .as_str()
                .is_some_and(|value| !value.is_empty());
        if saved_key || signed_in {
            found
                .entry(provider.clone())
                .or_default()
                .insert(if signed_in {
                    "sign-in in auth.json".into()
                } else {
                    "key in auth.json".into()
                });
        } else if entry["baseUrl"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
        {
            found
                .entry(provider.clone())
                .or_default()
                .insert("endpoint in auth.json".into());
        }
    }
    if found.is_empty() {
        checks.push(Check::warn(
            "sign-ins",
            "no provider key or sign-in found; run `axio auth set <provider>` or /login",
        ));
    } else {
        let providers = found
            .into_iter()
            .map(|(provider, sources)| {
                format!(
                    "{provider} ({})",
                    sources.into_iter().collect::<Vec<_>>().join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        checks.push(Check::ok("sign-ins", providers));
    }
}

fn terminal_check() -> Check {
    let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let term = std::env::var("TERM").unwrap_or_else(|_| "unset".into());
    let colour = if std::env::var_os("NO_COLOR").is_some() {
        "disabled by NO_COLOR".to_string()
    } else {
        format!(
            "enabled (COLORTERM={})",
            std::env::var("COLORTERM").unwrap_or_else(|_| "unset".into())
        )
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
    let mut message = format!(
        "TTY={tty}; TERM={term}; colour {colour}; kitty keyboard={}; mode 2026={}",
        support(kitty),
        support(synchronized)
    );
    if ssh {
        message.push_str("; capability queries skipped because SSH_TTY is set");
    }
    if !tty {
        Check::warn(
            "terminal",
            format!("{message}; run from an interactive terminal for capability queries"),
        )
    } else if term == "unset" || term == "dumb" {
        Check::warn(
            "terminal",
            format!("{message}; set TERM to your terminal type"),
        )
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

fn mcp_checks(home: &Path, cwd: &Path, checks: &mut Vec<Check>) {
    let config = match crate::workspace::configured_servers(home, cwd) {
        Ok(config) => config,
        Err(error) => {
            checks.push(Check::fail(
                "mcp",
                format!("{error}; fix the MCP configuration"),
            ));
            return;
        }
    };
    for skipped in config.skipped {
        checks.push(Check::warn(
            "mcp",
            format!("skipped {skipped}; fix this server entry"),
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
        let name = format!("mcp.{}", server.name);
        if server.url.is_some() {
            checks.push(Check::ok(name, "HTTP server configured; not contacted"));
        } else if command_exists(&server.command) {
            checks.push(Check::ok(
                name,
                format!("command `{}` exists on PATH; not started", server.command),
            ));
        } else {
            checks.push(Check::fail(
                name,
                format!(
                    "command `{}` is not on PATH; install it or fix the server's command",
                    server.command
                ),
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
        return dir.join(format!("{command}.exe")).is_file();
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

fn session_check(home: &Path, cwd: &Path) -> Check {
    let dir = crate::session::dir_for(home, cwd);
    let size = folder_size(home.join("sessions"));
    let probe = dir.join(format!(".doctor-{}", std::process::id()));
    let writable = crate::private::dir(&dir)
        .and_then(|_| crate::private::write(&probe, b"ok"))
        .and_then(|_| std::fs::remove_file(&probe));
    match writable {
        Ok(()) => Check::ok(
            "session folder",
            format!("writable; all sessions use {size} bytes"),
        )
        .at(&dir),
        Err(error) => Check::fail(
            "session folder",
            format!("not writable: {error}; fix its permissions; current size {size} bytes"),
        )
        .at(&dir),
    }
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

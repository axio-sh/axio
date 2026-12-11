//! Hand a command off to an installed piece, `axio-<piece>`.
//!
//! The piece is the file beside the running executable, then the one on
//! `PATH`. On Unix the process is replaced. On Windows it is spawned and
//! its exit code is returned. Every hand-off goes through [`run`], so a
//! later choice to put a proxy in front of the pieces changes only this file.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Runs `axio-<piece>` with `args`.
pub fn run(piece: &str, args: &[String]) -> Result<ExitCode, String> {
    let program = find(piece).ok_or_else(|| not_installed(piece))?;
    exec(&program, args)
}

/// `ax pieces add` is not built yet, so the error names it and points at the
/// README section that says how to put the piece in place by hand.
fn not_installed(piece: &str) -> String {
    format!("{piece}: not installed; run `ax pieces add {piece}` (see README.md, \"Pieces\")")
}

/// The piece that declares `command` in `~/.axio/pieces.json`.
///
/// A missing file costs one open and returns `None`, which is today's
/// behaviour. A file that cannot be read or is not the manifest does too:
/// a broken manifest must not change the unknown-command error. Call this
/// only after the built-in commands and the flag path have been ruled out.
pub fn piece_for(command: &str) -> Option<String> {
    let text = std::fs::read_to_string(pieces_path()?).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let pieces = value.get("pieces")?.as_array()?;
    for piece in pieces {
        let Some(name) = piece.get("name").and_then(|n| n.as_str()) else {
            continue;
        };
        if !piece_name_ok(name) {
            continue;
        }
        let Some(commands) = piece.get("commands").and_then(|c| c.as_array()) else {
            continue;
        };
        if commands.iter().any(|c| c.as_str() == Some(command)) {
            return Some(name.to_string());
        }
    }
    None
}

fn pieces_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".axio").join("pieces.json"))
}

/// A piece name becomes a file name, so it cannot carry a path.
fn piece_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn file_name(piece: &str) -> String {
    format!("axio-{piece}{}", std::env::consts::EXE_SUFFIX)
}

fn find(piece: &str) -> Option<PathBuf> {
    let name = file_name(piece);
    beside_exe(&name).or_else(|| on_path(&name))
}

fn beside_exe(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(name);
    if path.is_file() { Some(path) } else { None }
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn exec(program: &Path, args: &[String]) -> Result<ExitCode, String> {
    use std::os::unix::process::CommandExt;
    let err = Command::new(program).args(args).exec();
    Err(format!("could not run {}: {err}", program.display()))
}

#[cfg(windows)]
fn exec(program: &Path, args: &[String]) -> Result<ExitCode, String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("could not run {}: {e}", program.display()))?;
    let code = status.code().unwrap_or(1);
    let code = u8::try_from(code).unwrap_or(1);
    Ok(ExitCode::from(code))
}

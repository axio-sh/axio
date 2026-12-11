//! Throwaway launcher. Reads `axio.pieces` beside itself and hands the call
//! to one installed piece. Not part of axio's release build.
//!
//! `tui` is the normal axio binary (bare, `-p`, `work`, and everything else).
//! `gui` is a separate piece. `--version` and `-V` are answered here.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

struct Pieces {
    version: String,
    tui: PathBuf,
    gui: PathBuf,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("axio-proxy: {e}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let mut args = env::args_os();
    let argv0 = args.next().unwrap_or_else(|| OsString::from("axio"));
    let rest: Vec<OsString> = args.collect();
    let pieces = load(&manifest_path()?)?;
    if rest.iter().any(|a| a == "--version" || a == "-V") {
        println!("axio {}", pieces.version);
        return Ok(ExitCode::SUCCESS);
    }
    if rest.first().is_some_and(|a| a == "gui") {
        // Do not substitute argv[0]'s file name: that name is the tui piece.
        handoff(&argv0, &pieces.gui, &rest[1..], false)?;
    } else {
        handoff(&argv0, &pieces.tui, &rest, true)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn manifest_path() -> Result<PathBuf, String> {
    let exe = env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let dir = exe.parent().ok_or("the proxy has no directory")?;
    Ok(dir.join("axio.pieces"))
}

fn load(path: &Path) -> Result<Pieces, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut version = None;
    let mut tui = None;
    let mut gui = None;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("{}:{}: expected key=value", path.display(), n + 1));
        };
        let value = value.trim();
        if value.is_empty() {
            return Err(format!("{}:{}: empty {key}", path.display(), n + 1));
        }
        match key.trim() {
            "version" => version = Some(value.to_string()),
            "tui" => tui = Some(PathBuf::from(value)),
            "gui" => gui = Some(PathBuf::from(value)),
            other => return Err(format!("{}:{}: unknown key {other}", path.display(), n + 1)),
        }
    }
    Ok(Pieces {
        version: version.ok_or("manifest has no version")?,
        tui: tui.ok_or("manifest has no tui")?,
        gui: gui.ok_or("manifest has no gui")?,
    })
}

/// On Windows the piece's file name is what the child sees as argv[0], so a
/// copy named `axio-full.exe` beside the canonical piece carries the profile.
/// On Unix `arg0` does that and the canonical piece is exec'd.
fn program(argv0: &OsStr, piece: &Path, by_name: bool) -> PathBuf {
    #[cfg(windows)]
    if by_name {
        let name = Path::new(argv0).file_name().unwrap_or(argv0);
        if let Some(dir) = piece.parent() {
            let named = dir.join(name);
            if named.is_file() {
                return named;
            }
        }
    }
    let _ = (argv0, by_name);
    piece.to_path_buf()
}

fn handoff(argv0: &OsStr, piece: &Path, args: &[OsString], by_name: bool) -> Result<(), String> {
    let program = program(argv0, piece, by_name);
    let mut cmd = Command::new(&program);
    cmd.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.arg0(argv0).exec();
        return Err(format!("exec {}: {err}", program.display()));
    }
    #[cfg(windows)]
    {
        let status = cmd
            .status()
            .map_err(|e| format!("spawn {}: {e}", program.display()))?;
        let code = status.code().unwrap_or(1);
        std::process::exit(code);
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (cmd, program);
        Err("no hand-off for this platform".into())
    }
}

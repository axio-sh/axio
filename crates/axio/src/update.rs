//! `axio update`: the command-line half — the option, this binary's path,
//! the messages and the exit code. Comparing versions, checking the
//! release's SHA-256 and replacing the file are in axio-core.

use axio_core::update::{Outcome, update};
use std::process::ExitCode;

pub const USAGE: &str = "Usage: axio update [--check]

Installs the latest release over this binary; --check only says whether one
is out.";

pub fn main(args: &[String]) -> Result<ExitCode, String> {
    let mut check = false;
    for a in args {
        match a.as_str() {
            "--check" => check = true,
            _ => return Err(format!("unknown option {a} (usage: axio update [--check])")),
        }
    }
    let current = env!("CARGO_PKG_VERSION");
    let started = std::env::current_exe().map_err(|e| format!("cannot find this binary: {e}"))?;
    let exe = started
        .canonicalize()
        .map_err(|e| format!("cannot find this binary: {e}"))?;
    match update(&started, &exe, current, check)? {
        Outcome::UpToDate { latest } => {
            println!("axio {current} is up to date (latest release {latest})")
        }
        Outcome::Available { latest } => {
            println!("axio {latest} is available (this is {current}); `axio update` installs it")
        }
        Outcome::Updated { latest } => {
            println!("updated axio {current} → {latest} ({})", exe.display())
        }
    }
    Ok(ExitCode::SUCCESS)
}

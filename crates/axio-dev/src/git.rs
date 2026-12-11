//! git, only inside ax-dev's cache. Identity is set on the command so a merge
//! commit does not depend on the user's git config, and a missing credential
//! fails instead of prompting.

use std::path::Path;
use std::process::{Command, Output};

pub fn run(dir: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "ax-dev")
        .env("GIT_AUTHOR_EMAIL", "ax-dev@localhost")
        .env("GIT_COMMITTER_NAME", "ax-dev")
        .env("GIT_COMMITTER_EMAIL", "ax-dev@localhost")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| format!("git: {e}"))
}

pub fn ok(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = run(dir, args)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {}: {}", args.join(" "), err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

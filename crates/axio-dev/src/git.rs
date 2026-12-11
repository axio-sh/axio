//! git, only inside ax-dev's cache. Identity is set on the command so a merge
//! commit does not depend on the user's git config, and a missing credential
//! fails instead of prompting.
//!
//! The cached repository is not trusted. Every invocation passes
//! `-c core.hooksPath=/dev/null` (`NUL` on Windows). Command-line `-c`
//! overrides `.git/config`, so neither `.git/hooks` nor a configured
//! `core.hooksPath` runs. `protocol.file.allow` and `protocol.ext.allow`
//! are `never`, so that config cannot turn a fetch into a local path or an
//! external helper, and `core.fsmonitor` is cleared because it names a
//! command. There is no `-c filter.*`: Git has no single key that disables
//! every filter driver, and listing known names would miss one the
//! repository invented. Fetches use the trusted axio URL and do not check
//! out files. `clone`, `worktree add` and `merge` do check out, still with
//! hooks, fsmonitor and the file and ext protocols disabled. A smudge
//! filter added to a clone whose origin URL is still the trusted one is
//! the residual case.

use std::path::Path;
use std::process::{Command, Output};

pub fn run(dir: &Path, args: &[&str]) -> Result<Output, String> {
    let mut cmd = Command::new("git");
    harden(&mut cmd);
    cmd.arg("-C")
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

fn harden(cmd: &mut Command) {
    cmd.arg("-c")
        .arg(hooks_path_config())
        .arg("-c")
        .arg("protocol.file.allow=never")
        .arg("-c")
        .arg("protocol.ext.allow=never")
        .arg("-c")
        .arg("core.fsmonitor=");
}

#[cfg(windows)]
fn hooks_path_config() -> &'static str {
    "core.hooksPath=NUL"
}

#[cfg(not(windows))]
fn hooks_path_config() -> &'static str {
    "core.hooksPath=/dev/null"
}

pub fn ok(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = run(dir, args)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {}: {}", args.join(" "), err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    #[test]
    fn repository_hooks_do_not_run() {
        let root = std::env::temp_dir().join(format!(
            "ax-dev-hooks-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let init = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(init.success());
        let marker = root.join("hook-ran");
        let hook = repo.join(".git").join("hooks").join("pre-commit");
        std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(repo.join("f"), b"x\n").unwrap();
        ok(&repo, &["add", "f"]).unwrap();
        ok(&repo, &["commit", "-m", "x"]).unwrap();
        assert!(!marker.exists(), "a hook from the cached repository ran");
        let _ = std::fs::remove_dir_all(&root);
    }
}

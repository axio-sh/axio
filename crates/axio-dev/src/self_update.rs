//! ax-dev updating itself on `--update`.
//!
//! The binary knows the commit it was built from (`build.rs`). Under the
//! build lock, `--update` fetches main from the trusted URL into the cache's
//! clone and decides from that clone alone: main must contain the commit
//! ax-dev was built from, and `git diff` between the two must touch ax-dev's
//! inputs. Then it builds `-p axio-dev` at the clone's `origin/main`, as it
//! builds axio, and moves the new binary over the running one with a
//! rename, so the file at that path is always one whole binary. No API
//! answer chooses or approves what is built. On Windows the running exe
//! cannot be replaced, so it is renamed aside first, and the copy left there
//! is deleted on a later update. An ax-dev built from local changes, or from
//! a commit main does not contain, is never replaced; it gets a notice.

use crate::check::short_sha;
use crate::compile;
use crate::git;
use crate::github;
use crate::paths;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The commit this ax-dev was built from, recorded by `build.rs`. It ends in
/// `+modified` when the checkout had local changes to ax-dev.
pub fn built_from() -> Option<&'static str> {
    option_env!("AX_DEV_COMMIT")
}

/// The command that reinstalls ax-dev from main.
pub fn manual_command() -> &'static str {
    if cfg!(windows) {
        "$env:AXIO_DEV = '1'; irm https://axio.sh/install.ps1 | iex; $env:AXIO_DEV = $null"
    } else {
        "curl -fsSL https://axio.sh/install | sh -s -- --dev"
    }
}

/// What ax-dev is built from, relative to the workspace root, as `build.rs`
/// found it in the manifests (`inputs.rs`) and checked it for `+modified`.
pub fn inputs() -> Vec<String> {
    env!("AX_DEV_INPUTS")
        .split(';')
        .map(str::to_string)
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    Current,
    Rebuild,
    Skip(String),
}

/// What to do, from the clone alone: rebuild only when `main` contains
/// `built` and changed ax-dev's inputs after it.
pub fn plan_local(repo: &Path, built: &str, main: &str) -> Result<Plan, String> {
    if built == main {
        return Ok(Plan::Current);
    }
    let have = git::run(repo, &["cat-file", "-e", &format!("{built}^{{commit}}")])?;
    if !have.status.success() {
        return Ok(Plan::Skip(format!(
            "it was built from {}, which the axio clone does not have",
            short_sha(built)
        )));
    }
    let ancestor = git::run(repo, &["merge-base", "--is-ancestor", built, main])?;
    match ancestor.status.code() {
        Some(0) => {}
        Some(1) => {
            return Ok(Plan::Skip(format!(
                "it was built from {}, which is not on main",
                short_sha(built)
            )));
        }
        _ => {
            return Err(format!(
                "git merge-base: {}",
                String::from_utf8_lossy(&ancestor.stderr).trim()
            ));
        }
    }
    let inputs = inputs();
    let mut args = vec!["diff", "--name-only", built, main, "--"];
    args.extend(inputs.iter().map(String::as_str));
    if git::ok(repo, &args)?.is_empty() {
        Ok(Plan::Current)
    } else {
        Ok(Plan::Rebuild)
    }
}

pub enum Outcome {
    Current,
    Updated(String),
    Skipped(String),
}

/// Checks the clone's main and, when ax-dev's inputs changed, rebuilds and
/// replaces the running binary.
pub fn update(cache: &Path) -> Result<Outcome, String> {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|e| format!("could not find the running ax-dev: {e}"))?;
    remove_aside(&exe);
    let built = match built_from() {
        None => {
            return Ok(Outcome::Skipped(
                "it does not know the commit it was built from".into(),
            ));
        }
        Some(built) => match github::full_sha(built) {
            Some(sha) => sha,
            None => {
                return Ok(Outcome::Skipped(format!(
                    "it was built from local changes ({built})"
                )));
            }
        },
    };
    let lock = compile::lock_builds(cache)?;
    let (repo, main) = compile::fetch_main(cache, &lock)?;
    match plan_local(&repo, &built, &main)? {
        Plan::Current => Ok(Outcome::Current),
        Plan::Skip(why) => Ok(Outcome::Skipped(why)),
        Plan::Rebuild => {
            let (sha, new) = compile::build_ax_dev(cache, &repo, &lock)?;
            replace_exe(&new, &exe)?;
            Ok(Outcome::Updated(short_sha(&sha).to_string()))
        }
    }
}

/// Copies `new` beside `exe` under a temporary name, flushes it, then puts
/// it at `exe` with a rename. A failure removes the temporary file and
/// leaves `exe` as it was.
pub fn replace_exe(new: &Path, exe: &Path) -> Result<(), String> {
    let dir = exe
        .parent()
        .ok_or_else(|| format!("refusing to replace {}", exe.display()))?;
    let meta = std::fs::symlink_metadata(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    if paths::metadata_is_link(&meta) || !meta.is_file() {
        return Err(format!(
            "refusing to replace {}: it is not a regular file",
            exe.display()
        ));
    }
    let bytes = std::fs::read(new).map_err(|e| format!("{}: {e}", new.display()))?;
    let tmp = paths::unique_temp(dir, "ax-dev-new");
    let written = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        file.write_all(&bytes)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        file.sync_all()
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        drop(file);
        std::fs::set_permissions(&tmp, meta.permissions())
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        // The mode is metadata the data flush above did not cover. Windows
        // has no mode to flush, and flushing there needs a writable handle.
        #[cfg(unix)]
        std::fs::File::open(&tmp)
            .and_then(|file| file.sync_all())
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        swap(&tmp, exe)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

#[cfg(not(windows))]
fn swap(tmp: &Path, exe: &Path) -> Result<(), String> {
    // rename replaces the path in one step; the running process keeps the
    // old file open until it exits.
    std::fs::rename(tmp, exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    // Flush the directory so the rename itself survives a crash.
    let dir = exe.parent().unwrap_or(Path::new("."));
    std::fs::File::open(dir)
        .and_then(|file| file.sync_all())
        .map_err(|e| {
            format!(
                "{}: {e} (the new ax-dev is in place but may not survive a crash)",
                dir.display()
            )
        })
}

#[cfg(windows)]
fn swap(tmp: &Path, exe: &Path) -> Result<(), String> {
    swap_aside(tmp, exe)
}

/// Windows will not replace or delete a running exe but will rename it, so
/// the old binary moves aside first and comes back if the new one cannot
/// take its place.
#[cfg_attr(not(windows), allow(dead_code))]
fn swap_aside(tmp: &Path, exe: &Path) -> Result<(), String> {
    swap_aside_with(tmp, exe, |from, to| std::fs::rename(from, to))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn swap_aside_with(
    tmp: &Path,
    exe: &Path,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let dir = exe
        .parent()
        .ok_or_else(|| format!("refusing to replace {}", exe.display()))?;
    let aside = paths::unique_temp(dir, ASIDE);
    rename(exe, &aside).map_err(|e| format!("{}: {e}", exe.display()))?;
    if let Err(e) = rename(tmp, exe) {
        if let Err(back) = rename(&aside, exe) {
            return Err(format!(
                "the old ax-dev is not at {exe} any more: the new one could not be moved there ({e}) and the old one could not be moved back ({back}). It is at {aside}; restore it with: Move-Item -LiteralPath '{aside}' -Destination '{exe}'",
                exe = exe.display(),
                aside = aside.display()
            ));
        }
        return Err(format!("{}: {e}", exe.display()));
    }
    // Fails while the old copy is still running; `remove_aside` retries later.
    let _ = std::fs::remove_file(&aside);
    Ok(())
}

const ASIDE: &str = "ax-dev-old";

/// Deletes copies an earlier update moved aside, beside `exe`.
fn remove_aside(exe: &Path) {
    let Some(dir) = exe.parent() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let prefix = format!(".{ASIDE}.");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&prefix) && name.ends_with(".tmp") {
            let path: PathBuf = entry.path();
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "ax-dev-self-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        Temp(root)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_running_ax_dev_knows_the_commit_it_was_built_from() {
        let built = built_from().expect("build.rs recorded no commit");
        assert!(
            built.len() >= 40 && built[..40].bytes().all(|b| b.is_ascii_hexdigit()),
            "{built}"
        );
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "ax-dev")
            .env("GIT_AUTHOR_EMAIL", "ax-dev@localhost")
            .env("GIT_COMMITTER_NAME", "ax-dev")
            .env("GIT_COMMITTER_EMAIL", "ax-dev@localhost")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(repo: &Path, path: &str) -> String {
        let file = repo.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let old = std::fs::read_to_string(&file).unwrap_or_default();
        std::fs::write(&file, format!("{old}x\n")).unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-q", "-m", path]);
        git(repo, &["rev-parse", "HEAD"])
    }

    #[test]
    fn the_decision_comes_from_the_clones_main_not_the_api() {
        let root = temp("plan");
        let repo = root.0.join("src");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        let built = commit(&repo, "crates/axio-dev/src/main.rs");
        let ci = commit(&repo, ".github/workflows/ci.yml");
        let dev = commit(&repo, "crates/axio-dev/src/main.rs");
        let lock = commit(&repo, "Cargo.lock");
        // A fork's head: fetchable by SHA from the trusted URL, never on main.
        git(&repo, &["checkout", "-q", "-b", "fork", &built]);
        let fork = commit(&repo, "crates/axio-dev/src/evil.rs");
        git(&repo, &["checkout", "-q", "main"]);

        assert_eq!(plan_local(&repo, &built, &built).unwrap(), Plan::Current);
        assert_eq!(plan_local(&repo, &built, &ci).unwrap(), Plan::Current);
        assert_eq!(plan_local(&repo, &built, &dev).unwrap(), Plan::Rebuild);
        assert_eq!(plan_local(&repo, &dev, &lock).unwrap(), Plan::Rebuild);
        // Built from a commit main does not contain: left alone.
        assert!(matches!(
            plan_local(&repo, &fork, &lock).unwrap(),
            Plan::Skip(_)
        ));
        // Built from a commit the clone does not have: left alone.
        let missing = "f".repeat(40);
        assert!(matches!(
            plan_local(&repo, &missing, &lock).unwrap(),
            Plan::Skip(_)
        ));
    }

    #[test]
    fn a_change_to_any_input_of_the_binary_rebuilds_ax_dev() {
        let root = temp("inputs");
        let repo = root.0.join("src");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        let mut last = commit(&repo, "crates/axio-dev/src/main.rs");
        for input in [
            "crates/axio-core/src/auth.rs",
            "crates/axio-dev/build.rs",
            "Cargo.toml",
            "rust-toolchain.toml",
            ".cargo/config.toml",
        ] {
            let next = commit(&repo, input);
            assert_eq!(
                plan_local(&repo, &last, &next).unwrap(),
                Plan::Rebuild,
                "{input}"
            );
            last = next;
        }
        for other in ["crates/axio-tui/src/run.rs", "bench/run.py", "README.md"] {
            let next = commit(&repo, other);
            assert_eq!(
                plan_local(&repo, &last, &next).unwrap(),
                Plan::Current,
                "{other}"
            );
            last = next;
        }
    }

    #[test]
    fn replacing_the_binary_never_leaves_a_half_written_file() {
        let root = temp("replace");
        let exe = root.0.join("ax-dev");
        let built = root.0.join("built");
        std::fs::write(&exe, b"old").unwrap();
        std::fs::write(&built, b"new").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        replace_exe(&built, &exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(
            names(&root.0),
            ["ax-dev", "built"],
            "a temporary file was left"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&exe).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        // A build that is missing changes nothing.
        let err = replace_exe(&root.0.join("missing"), &exe).unwrap_err();
        assert!(err.contains("missing"), "{err}");
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(names(&root.0), ["ax-dev", "built"]);
    }

    #[test]
    fn a_failed_rollback_says_where_the_old_binary_is_and_how_to_restore_it() {
        let root = temp("rollback");
        let exe = root.0.join("ax-dev.exe");
        let tmp = root.0.join("next");
        std::fs::write(&exe, b"old").unwrap();
        std::fs::write(&tmp, b"new").unwrap();
        // Moving the old binary aside works; moving anything onto exe fails.
        let err = swap_aside_with(&tmp, &exe, |from, to| {
            if to == exe {
                Err(std::io::Error::other("denied"))
            } else {
                std::fs::rename(from, to)
            }
        })
        .unwrap_err();
        let aside: Vec<String> = names(&root.0)
            .into_iter()
            .filter(|n| n.starts_with(".ax-dev-old."))
            .collect();
        assert_eq!(aside.len(), 1, "{:?}", names(&root.0));
        let aside = root.0.join(&aside[0]);
        assert_eq!(std::fs::read(&aside).unwrap(), b"old");
        assert!(!exe.exists());
        assert!(err.contains("is not at"), "{err}");
        assert!(err.contains(&aside.display().to_string()), "{err}");
        assert!(err.contains("Move-Item"), "{err}");
    }

    #[test]
    fn the_windows_swap_moves_the_running_binary_aside_first() {
        let root = temp("aside");
        let exe = root.0.join("ax-dev.exe");
        let tmp = root.0.join("next");
        std::fs::write(&exe, b"old").unwrap();
        std::fs::write(&tmp, b"new").unwrap();
        swap_aside(&tmp, &exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        // Windows cannot delete the running copy; here it can, so it is gone.
        assert_eq!(names(&root.0), ["ax-dev.exe"]);
        // When the new file cannot be moved in, the old binary goes back.
        let err = swap_aside(&root.0.join("gone"), &exe).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(names(&root.0), ["ax-dev.exe"]);
    }
}

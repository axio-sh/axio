//! ax-dev updating itself on `--update`.
//!
//! The binary knows the commit it was built from (`build.rs`). `--update`
//! asks GitHub to compare that commit with main's head. When main changed
//! ax-dev's own files since, ax-dev builds `-p axio-dev` at that head from
//! the trusted clone, under the build lock, exactly as it builds axio, and
//! moves the new binary over the running one with a rename, so the file at
//! that path is always one whole binary. On Windows the running exe cannot
//! be replaced, so it is renamed aside first, and the copy left there is
//! deleted on a later update. An ax-dev built from local changes, or from a
//! commit main does not contain, is never replaced; it gets a notice.

use crate::check::short_sha;
use crate::compile;
use crate::github::{self, Compare};
use crate::paths;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// A path in ax-dev's own source, or in what the whole workspace builds with.
/// ax-dev also uses `axio-core`, but only for `auth.json`; following every
/// core change would rebuild ax-dev on nearly every commit.
fn own_file(path: &str) -> bool {
    path.starts_with("crates/axio-dev/")
        || path.starts_with(".cargo/")
        || matches!(
            path,
            "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml" | "rust-toolchain"
        )
}

/// GitHub lists at most this many files in a comparison.
const LISTED: usize = 300;

#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    Current,
    Rebuild,
    Skip(String),
}

/// What to do from `built...main`: rebuild only when main contains the
/// commit ax-dev was built from and changed ax-dev's files after it.
pub fn plan(compare: &Compare) -> Plan {
    match compare.status.as_str() {
        "identical" => Plan::Current,
        "ahead" => {
            if compare.files.len() >= LISTED || compare.files.iter().any(|f| own_file(f)) {
                Plan::Rebuild
            } else {
                Plan::Current
            }
        }
        _ => Plan::Skip("it was built from a commit that is not on main".into()),
    }
}

pub enum Outcome {
    Current,
    Updated(String),
    Skipped(String),
}

/// Checks main and, when ax-dev's own files changed, rebuilds and replaces
/// the running binary.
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
    let base = github::api_base();
    let timeout = Duration::from_secs(15);
    let main = github::commit_sha(&base, "main", timeout)
        .ok()
        .and_then(|sha| github::full_sha(&sha))
        .ok_or("could not read main's head")?;
    if main == built {
        return Ok(Outcome::Current);
    }
    match plan(&github::compare(&base, &built, &main, timeout)?) {
        Plan::Current => Ok(Outcome::Current),
        Plan::Skip(why) => Ok(Outcome::Skipped(why)),
        Plan::Rebuild => {
            let lock = compile::lock_builds(cache)?;
            let new = compile::build_ax_dev(cache, &main, &lock)?;
            replace_exe(&new, &exe)?;
            Ok(Outcome::Updated(short_sha(&main).to_string()))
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
    std::fs::rename(tmp, exe).map_err(|e| format!("{}: {e}", exe.display()))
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
    let dir = exe
        .parent()
        .ok_or_else(|| format!("refusing to replace {}", exe.display()))?;
    let aside = paths::unique_temp(dir, ASIDE);
    std::fs::rename(exe, &aside).map_err(|e| format!("{}: {e}", exe.display()))?;
    if let Err(e) = std::fs::rename(tmp, exe) {
        let _ = std::fs::rename(&aside, exe);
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

    fn ahead(files: &[&str]) -> Compare {
        Compare {
            status: "ahead".into(),
            ahead_by: 1,
            behind_by: 0,
            files: files.iter().map(|f| f.to_string()).collect(),
        }
    }

    #[test]
    fn the_running_ax_dev_knows_the_commit_it_was_built_from() {
        let built = built_from().expect("build.rs recorded no commit");
        assert!(
            built.len() >= 40 && built[..40].bytes().all(|b| b.is_ascii_hexdigit()),
            "{built}"
        );
    }

    #[test]
    fn only_a_change_to_ax_devs_own_files_on_main_rebuilds_it() {
        assert_eq!(
            plan(&ahead(&[
                ".github/workflows/ci.yml",
                "crates/axio/src/main.rs"
            ])),
            Plan::Current
        );
        assert_eq!(plan(&ahead(&["README.md"])), Plan::Current);
        for changed in [
            "crates/axio-dev/src/main.rs",
            "crates/axio-dev/Cargo.toml",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
        ] {
            assert_eq!(plan(&ahead(&[changed])), Plan::Rebuild, "{changed}");
        }
        // GitHub stops listing at 300 files; the rest may include ax-dev's.
        let many: Vec<String> = (0..300).map(|i| format!("docs/{i}.md")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(plan(&ahead(&many)), Plan::Rebuild);
        let same = Compare {
            status: "identical".into(),
            ahead_by: 0,
            behind_by: 0,
            files: vec![],
        };
        assert_eq!(plan(&same), Plan::Current);
        // Built from a commit main does not contain: never replaced by main's.
        for status in ["behind", "diverged"] {
            let off = Compare {
                status: status.into(),
                ahead_by: 1,
                behind_by: 1,
                files: vec!["crates/axio-dev/src/main.rs".into()],
            };
            assert!(matches!(plan(&off), Plan::Skip(_)), "{status}");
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

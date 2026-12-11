//! Merge pull-request commits onto the current HEAD. A conflict names the
//! pull and the files, aborts the merge, and leaves the tree clean.

use crate::git;
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub struct Conflict {
    pub number: u64,
    pub files: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MergeError {
    Conflict(Conflict),
    Other(String),
}

impl MergeError {
    pub fn message(&self) -> String {
        match self {
            MergeError::Conflict(c) => format!(
                "#{} conflicts with {}; nothing was built",
                c.number,
                c.files.join(", ")
            ),
            MergeError::Other(text) => text.clone(),
        }
    }
}

/// Merges each `(number, revision)` in order. On conflict, aborts that merge
/// and returns it; earlier merges in this call stay, and the caller discards
/// the worktree without building.
pub fn merge_each(repo: &Path, pulls: &[(u64, &str)]) -> Result<(), MergeError> {
    for (number, rev) in pulls {
        let merged =
            git::run(repo, &["merge", "--no-edit", "--no-ff", rev]).map_err(MergeError::Other)?;
        if merged.status.success() {
            continue;
        }
        let files = unmerged(repo).unwrap_or_default();
        let _ = git::run(repo, &["merge", "--abort"]);
        if files.is_empty() {
            let err = String::from_utf8_lossy(&merged.stderr);
            return Err(MergeError::Other(
                format!("merging #{number} failed: {}", err.trim())
                    .trim()
                    .to_string(),
            ));
        }
        return Err(MergeError::Conflict(Conflict {
            number: *number,
            files,
        }));
    }
    Ok(())
}

fn unmerged(repo: &Path) -> Result<Vec<String>, String> {
    let text = git::ok(repo, &["diff", "--name-only", "--diff-filter=U"])?;
    Ok(text
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp {
        path: std::path::PathBuf,
    }

    impl Tmp {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "ax-dev-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn commit(dir: &Path, message: &str) {
        git::ok(dir, &["add", "-A"]).unwrap();
        git::ok(dir, &["commit", "-m", message]).unwrap();
    }

    fn init(dir: &Path) {
        git::ok(dir, &["init", "-b", "main"]).unwrap();
        // Windows runners set core.autocrlf, which would rewrite the
        // checked-out files these tests compare byte for byte.
        git::ok(dir, &["config", "core.autocrlf", "false"]).unwrap();
    }

    #[test]
    fn a_conflicting_pull_is_named_and_the_merge_is_aborted() {
        let tmp = Tmp::new("conflict");
        let dir = &tmp.path;
        init(dir);
        std::fs::write(dir.join("f.txt"), "base\n").unwrap();
        commit(dir, "base");
        git::ok(dir, &["branch", "pr1"]).unwrap();
        git::ok(dir, &["checkout", "pr1"]).unwrap();
        std::fs::write(dir.join("f.txt"), "one\n").unwrap();
        commit(dir, "pr1");
        git::ok(dir, &["checkout", "main"]).unwrap();
        git::ok(dir, &["checkout", "-b", "pr2"]).unwrap();
        std::fs::write(dir.join("f.txt"), "two\n").unwrap();
        commit(dir, "pr2");
        git::ok(dir, &["checkout", "main"]).unwrap();

        let err = merge_each(dir, &[(1, "pr1"), (2, "pr2")]).unwrap_err();
        match err {
            MergeError::Conflict(c) => {
                assert_eq!(c.number, 2);
                assert_eq!(c.files, vec!["f.txt".to_string()]);
                assert_eq!(
                    MergeError::Conflict(c).message(),
                    "#2 conflicts with f.txt; nothing was built"
                );
            }
            MergeError::Other(text) => panic!("{text}"),
        }
        assert_eq!(
            git::ok(dir, &["status", "--porcelain"]).unwrap(),
            "",
            "the conflicting merge was aborted"
        );
    }

    #[test]
    fn pulls_that_touch_different_files_combine() {
        let tmp = Tmp::new("combine");
        let dir = &tmp.path;
        init(dir);
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        commit(dir, "base");
        git::ok(dir, &["checkout", "-b", "pr1"]).unwrap();
        std::fs::write(dir.join("a.txt"), "a2\n").unwrap();
        commit(dir, "pr1");
        git::ok(dir, &["checkout", "main"]).unwrap();
        git::ok(dir, &["checkout", "-b", "pr2"]).unwrap();
        std::fs::write(dir.join("b.txt"), "b2\n").unwrap();
        commit(dir, "pr2");
        git::ok(dir, &["checkout", "main"]).unwrap();

        merge_each(dir, &[(1, "pr1"), (2, "pr2")]).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a2\n");
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "b2\n");
        assert_eq!(git::ok(dir, &["status", "--porcelain"]).unwrap(), "");
    }
}

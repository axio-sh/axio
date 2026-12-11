//! Records the commit ax-dev is built from as `AX_DEV_COMMIT`, so
//! `ax-dev --update` can tell whether main changed ax-dev since. A value set
//! by the builder wins; otherwise git is asked. A checkout with uncommitted
//! changes to ax-dev or the workspace's Cargo files gets `+modified`, which
//! `--update` does not replace. Outside a git checkout nothing is recorded.

use std::path::Path;
use std::process::Command;

const ROOT_FILES: [&str; 3] = [
    "../../Cargo.toml",
    "../../Cargo.lock",
    "../../rust-toolchain.toml",
];

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(["-c", "core.fsmonitor="])
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn watch(path: &str) {
    if Path::new(path).exists() {
        println!("cargo:rerun-if-changed={path}");
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=AX_DEV_COMMIT");
    for path in ["build.rs", "Cargo.toml", "src"]
        .into_iter()
        .chain(ROOT_FILES)
    {
        watch(path);
    }
    if let Some(commit) = std::env::var("AX_DEV_COMMIT")
        .ok()
        .filter(|c| !c.is_empty())
    {
        println!("cargo:rustc-env=AX_DEV_COMMIT={commit}");
        return;
    }
    let Some(head) = git(&["rev-parse", "HEAD"]) else {
        return;
    };
    // A new commit moves HEAD or the branch it names, not a file here.
    let mut refs = vec!["HEAD".to_string(), "packed-refs".to_string()];
    refs.extend(git(&["symbolic-ref", "-q", "HEAD"]));
    for name in refs {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", &name]) {
            watch(&path);
        }
    }
    let mut status = vec!["status", "--porcelain", "--", "."];
    status.extend(ROOT_FILES);
    let modified = git(&status).is_some_and(|out| !out.is_empty());
    let suffix = if modified { "+modified" } else { "" };
    println!("cargo:rustc-env=AX_DEV_COMMIT={head}{suffix}");
}

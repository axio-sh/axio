//! Records what `ax-dev --update` needs to know about this build:
//! `AX_DEV_INPUTS`, the paths ax-dev is built from (`src/inputs.rs` reads
//! them from the manifests), and `AX_DEV_COMMIT`, the commit it is built
//! from. A value set by the builder wins; otherwise git is asked. A checkout
//! with uncommitted changes to any input gets `+modified`, which `--update`
//! does not replace. Outside a git checkout no commit is recorded.

#[path = "src/inputs.rs"]
mod inputs;

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor="])
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn watch(path: &Path) {
    if path.exists() {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// The nearest folder above the package whose `Cargo.toml` is a workspace.
fn workspace_root(package: &Path) -> PathBuf {
    package
        .ancestors()
        .find(|dir| {
            std::fs::read_to_string(dir.join("Cargo.toml"))
                .is_ok_and(|text| text.lines().any(|line| line.trim() == "[workspace]"))
        })
        .unwrap_or(package)
        .to_path_buf()
}

fn main() {
    let package = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let root = workspace_root(&package);
    let krate = package
        .strip_prefix(&root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let inputs = inputs::inputs(&root, &krate);
    println!("cargo:rustc-env=AX_DEV_INPUTS={}", inputs.join(";"));
    println!("cargo:rerun-if-env-changed=AX_DEV_COMMIT");
    for input in &inputs {
        watch(&root.join(input));
    }
    if let Some(commit) = std::env::var("AX_DEV_COMMIT")
        .ok()
        .filter(|c| !c.is_empty())
    {
        println!("cargo:rustc-env=AX_DEV_COMMIT={commit}");
        return;
    }
    let Some(head) = git(&root, &["rev-parse", "HEAD"]) else {
        return;
    };
    // A new commit moves HEAD or the branch it names, not an input.
    let mut refs = vec!["HEAD".to_string(), "packed-refs".to_string()];
    refs.extend(git(&root, &["symbolic-ref", "-q", "HEAD"]));
    for name in refs {
        if let Some(path) = git(
            &root,
            &["rev-parse", "--path-format=absolute", "--git-path", &name],
        ) {
            watch(Path::new(&path));
        }
    }
    let mut status = vec!["status", "--porcelain", "--"];
    status.extend(inputs.iter().map(String::as_str));
    let modified = git(&root, &status).is_some_and(|out| !out.is_empty());
    let suffix = if modified { "+modified" } else { "" };
    println!("cargo:rustc-env=AX_DEV_COMMIT={head}{suffix}");
}

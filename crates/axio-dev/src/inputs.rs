//! What ax-dev is built from, relative to the workspace root: its own crate,
//! every crate it reaches through `path` dependencies (read from the
//! manifests, never listed by hand), and the workspace's build files.
//! `build.rs` includes this file, checks these paths for `+modified` and
//! embeds them; `--update` compares the same embedded list.

use std::path::Path;

/// Files outside any crate that change every build.
pub const BUILD_FILES: [&str; 5] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "rust-toolchain",
    ".cargo",
];

/// `krate` is ax-dev's folder relative to `root`, such as `crates/axio-dev`.
/// Crates come sorted, then [`BUILD_FILES`].
pub fn inputs(root: &Path, krate: &str) -> Vec<String> {
    let workspace = std::fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    let mut crates = vec![normalize(krate)];
    let mut next = 0;
    while next < crates.len() {
        let dir = crates[next].clone();
        let manifest =
            std::fs::read_to_string(root.join(&dir).join("Cargo.toml")).unwrap_or_default();
        for dep in path_deps(&manifest, &dir, &workspace) {
            if !crates.contains(&dep) {
                crates.push(dep);
            }
        }
        next += 1;
    }
    crates.sort();
    crates.extend(BUILD_FILES.iter().map(|s| s.to_string()));
    crates
}

/// The `path` dependencies of the manifest in `dir`, relative to the
/// workspace root: in `[dependencies]`, `[build-dependencies]`, their
/// `[target.*]` forms and `[dependencies.<name>]` tables, and a
/// `{ workspace = true }` entry through `[workspace.dependencies]`.
/// Dev-dependencies are not in the binary.
pub fn path_deps(manifest: &str, dir: &str, workspace: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut section = String::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            continue;
        }
        let table = section.rsplit('.').next().unwrap_or("");
        let named = section.contains("dependencies.") && !section.contains("dev-dependencies");
        if !(named || table == "dependencies" || table == "build-dependencies") {
            continue;
        }
        if let Some(path) = value_of(line, "path") {
            found.push(normalize(&format!("{dir}/{path}")));
        } else if value_of(line, "workspace").is_some()
            && let Some((name, _)) = line.split_once('=')
            && let Some(path) = workspace_path(workspace, name.trim())
        {
            found.push(normalize(&path));
        }
    }
    found
}

/// The `path` of `name` in `[workspace.dependencies]`, relative to the root.
fn workspace_path(workspace: &str, name: &str) -> Option<String> {
    let mut inside = false;
    for line in workspace.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[workspace.dependencies]";
            continue;
        }
        if inside
            && let Some((key, _)) = line.split_once('=')
            && key.trim() == name
        {
            return value_of(line, "path");
        }
    }
    None
}

/// The value of `key = "..."` (or `key = true`) in a line, whether it is a
/// whole line or a field of an inline table.
fn value_of(line: &str, key: &str) -> Option<String> {
    let mut rest = line;
    while let Some(at) = rest.find(key) {
        let before = rest[..at].chars().last();
        let after = rest[at + key.len()..].trim_start();
        rest = &rest[at + key.len()..];
        if before.is_some_and(|c| !matches!(c, '{' | ',' | ' ' | '\t')) {
            continue;
        }
        let Some(value) = after.strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        if let Some(quoted) = value.strip_prefix('"') {
            return quoted.split('"').next().map(str::to_string);
        }
        if value.starts_with("true") {
            return Some("true".into());
        }
    }
    None
}

/// `a/b/../c` as `a/c`, with `/` separators.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_dependencies_are_read_from_every_form_of_dependency_table() {
        let manifest = r#"
[package]
name = "x"

[[bin]]
name = "x"
path = "src/main.rs"

[dependencies]
serde = "1"
core = { path = "../core" }
spaced={path="../spaced",version="1"}
shared = { workspace = true }
# old = { path = "../old" }

[dependencies.tabled]
path = "../tabled"

[target.'cfg(windows)'.dependencies]
win = { version = "1", path = "../win" }

[build-dependencies]
gen = { path = "../gen" }

[dev-dependencies]
fixtures = { path = "../fixtures" }
"#;
        let workspace = "[workspace]\n\n[workspace.dependencies]\nshared = { path = \"crates/shared\" }\nfar = { path = \"crates/far\" }\n";
        assert_eq!(
            path_deps(manifest, "crates/x", workspace),
            [
                "crates/core",
                "crates/spaced",
                "crates/shared",
                "crates/tabled",
                "crates/win",
                "crates/gen"
            ]
        );
    }

    #[test]
    fn ax_dev_reaches_core_and_the_build_files_and_build_rs_agrees() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let found = inputs(&root, "crates/axio-dev");
        assert_eq!(
            found,
            [
                "crates/axio-core",
                "crates/axio-dev",
                "Cargo.toml",
                "Cargo.lock",
                "rust-toolchain.toml",
                "rust-toolchain",
                ".cargo"
            ]
        );
        // build.rs checked these paths for `+modified` and embedded them;
        // `--update` compares the same list.
        assert_eq!(crate::self_update::inputs(), found);
    }
}

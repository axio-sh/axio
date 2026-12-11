//! Exercise manual memory in an isolated home, with no usable model.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use axio_core::crypto;
use serde_json::{Value, json};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "axio-memory-{}",
            crypto::base64url(&crypto::random(12).unwrap())
        ));
        fs::create_dir(&root).unwrap();
        let fixture = Self(root.canonicalize().unwrap());
        fs::create_dir(fixture.0.join("home")).unwrap();
        fs::create_dir(fixture.0.join("project")).unwrap();
        fixture
    }

    fn command(&self, override_home: bool) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_axio"));
        command
            .env_clear()
            .env("HOME", self.0.join("home"))
            .env("USERPROFILE", self.0.join("home"))
            .env("AXIO_MODEL", "offline/no-endpoint-configured")
            .current_dir(self.0.join("project"))
            .stdin(Stdio::null());
        if override_home {
            command.env("AXIO_HOME", self.0.join("custom"));
        }
        #[cfg(windows)]
        if let Some(value) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", value);
        }
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(true)
            .arg("memory")
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        stdout(&self.run(args))
    }

    fn error(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        String::from_utf8(output.stderr).unwrap()
    }

    fn memory(&self) -> PathBuf {
        self.0.join("custom/memory")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn stdout(output: &Output) -> String {
    assert!(
        output.status.success(),
        "exit {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).unwrap()
}

#[test]
fn default_home_override_and_canonical_project_scopes() {
    let f = Fixture::new();
    assert!(f.ok(&["list"]).contains("No memory entries"));
    assert!(
        !f.memory().exists(),
        "listing a missing store does not create it"
    );
    stdout(
        &f.command(false)
            .args(["memory", "add", "Global preference"])
            .output()
            .unwrap(),
    );
    assert!(f.0.join("home/.axio/agent/memory/global.json").is_file());
    f.ok(&["add", "Override lives here"]);
    f.ok(&["add", "Project convention", "--project"]);
    assert!(f.ok(&["list", "--global"]).contains("Override lives here"));
    assert!(!f.ok(&["list"]).contains("Project convention"));
    assert!(
        f.ok(&["list", "--project", "../project"])
            .contains("Project convention")
    );

    let project = f.0.join("project");
    let hash: String = crypto::sha256(project.to_str().unwrap().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let path = f.memory().join("projects").join(format!("{hash}.json"));
    let project_store: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(project_store["project_root"], json!(project));
    assert!(
        f.error(&["list", "--project", "--global"])
            .contains("scope")
    );
}

#[test]
fn bare_project_scope_uses_axios_project_root() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("project/.git")).unwrap();
    let nested = f.0.join("project/src");
    fs::create_dir(&nested).unwrap();
    f.ok(&["add", "Project preference", "--project"]);
    let output = f
        .command(true)
        .current_dir(nested)
        .args(["memory", "list", "--project"])
        .output()
        .unwrap();
    assert!(stdout(&output).contains("Project preference"));
}

#[test]
fn edits_keep_identity_and_deletes_require_the_selected_scope() {
    let f = Fixture::new();
    let id = f.ok(&["add", "Prefer plain text"]).trim().to_owned();
    let first: Value = serde_json::from_str(&f.ok(&["export"])).unwrap();
    assert_eq!(first["version"], 1);
    assert_eq!(first["revision"], 1);
    assert_eq!(first["entries"][0]["id"], id);
    assert_eq!(first["entries"][0]["provenance"]["kind"], "person");

    f.ok(&["edit", &id, "--set", "Prefer text files"]);
    let updated: Value = serde_json::from_str(&f.ok(&["export", "--global"])).unwrap();
    assert_eq!(updated["revision"], 2);
    assert_eq!(updated["entries"][0]["id"], id);
    assert_eq!(updated["entries"][0]["text"], "Prefer text files");
    assert_eq!(
        updated["entries"][0]["created_ms"],
        first["entries"][0]["created_ms"]
    );
    assert!(
        updated["entries"][0]["updated_ms"].as_u64().unwrap()
            >= first["entries"][0]["updated_ms"].as_u64().unwrap()
    );

    assert!(f.error(&["rm", &id, "--project"]).contains("not found"));
    f.ok(&["rm", &id]);
    assert!(f.ok(&["list"]).contains("No memory entries"));
    let tombstones = fs::read_to_string(f.memory().join("tombstones.json")).unwrap();
    assert!(tombstones.contains(&id));
    assert!(!tombstones.contains("Prefer"));
}

#[cfg(unix)]
#[test]
fn editor_cannot_overwrite_a_scope_changed_by_another_process() {
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new();
    let id = f.ok(&["add", "Original preference"]).trim().to_owned();
    let editor = f.0.join("editor.sh");
    fs::write(
        &editor,
        "#!/bin/sh\nset -e\n\"$AXIO_FIXTURE_BIN\" memory add 'Concurrent preference' >/dev/null\nprintf 'Stale edit' > \"$1\"\n",
    )
    .unwrap();
    fs::set_permissions(&editor, fs::Permissions::from_mode(0o700)).unwrap();
    let output = f
        .command(true)
        .args(["memory", "edit", &id])
        .env("EDITOR", &editor)
        .env("AXIO_FIXTURE_BIN", env!("CARGO_BIN_EXE_axio"))
        .env("TMPDIR", &f.0)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("revision changed"), "{error}");
    let listed = f.ok(&["list"]);
    assert!(listed.contains("Original preference"));
    assert!(listed.contains("Concurrent preference"));
    assert!(!listed.contains("Stale edit"));
    assert!(fs::read_dir(&f.0).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("axio-memory-editor-")
    }));
}

#[test]
fn delete_all_requires_yes_with_no_terminal_and_respects_scope() {
    let f = Fixture::new();
    f.ok(&["add", "Keep this", "--project"]);
    f.ok(&["add", "Remove this"]);
    assert!(f.error(&["delete-all"]).contains("--yes"));
    assert!(f.ok(&["list"]).contains("Remove this"));
    f.ok(&["delete-all", "--yes", "--global"]);
    assert!(f.ok(&["list"]).contains("No memory entries"));
    assert!(f.ok(&["list", "--project"]).contains("Keep this"));
    let tombstones = fs::read_to_string(f.memory().join("tombstones.json")).unwrap();
    assert!(!tombstones.contains("Remove this"));
}

#[test]
fn refused_writes_do_not_disclose_secret_text_or_change_disk() {
    let f = Fixture::new();
    let id = f.ok(&["add", "Use normal values"]).trim().to_owned();
    let file = f.memory().join("global.json");
    let before = fs::read(&file).unwrap();
    for (fixture, rule) in [
        (
            "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic-material",
            "private key",
        ),
        ("sk-ant-api03-FIXTURE00000000000000000", "API key"),
        ("sk-proj-FIXTURE00000000000000000000", "API key"),
        ("sk-or-v1-FIXTURE0000000000000000000", "API key"),
        ("sk-FIXTURE222222222222222222222", "API key"),
        (
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "API key",
        ),
        (
            "eyJhbGciOiJub25lIn0.eyJzdWIiOiJmaXh0dXJlIn0.c2lnbmF0dXJl",
            "JWT",
        ),
        ("p4OeX8PrWn6U_z2Km7Jbc5H0QsA9FtYl", "high-entropy"),
        ("Password = fake-passphrase", "credential assignment"),
        ("\"api_key\": \"fake-value\"", "credential assignment"),
        ("OLLAMA_CLOUD_API_KEY=foo", "credential assignment"),
        ("Authorization: Bearer fake-auth", "credential assignment"),
        (
            "https://synthetic-user:synthetic-pass@example.invalid/route",
            "URL credentials",
        ),
    ] {
        for args in [vec!["add", "--", fixture], vec!["edit", &id, "--", fixture]] {
            let error = f.error(&args);
            assert!(error.contains(rule), "missing rule {rule}: {error}");
            assert!(!error.contains(fixture), "refusal echoed a fixture");
            assert_eq!(fs::read(&file).unwrap(), before);
        }
    }
    assert!(f.ok(&["--help"]).contains("not foolproof"));
}

#[test]
fn malformed_wrong_shape_and_oversize_files_are_preserved() {
    let f = Fixture::new();
    f.ok(&["add", "initial entry"]);
    let file = f.memory().join("global.json");
    let oversized = vec![b'x'; 256 * 1024];
    for (fixture, message) in [
        (b"{\n".as_slice(), "invalid memory"),
        (
            br#"{"version":1,"revision":1,"entries":{}}"#,
            "invalid memory",
        ),
        (
            br#"{"version":2,"revision":1,"entries":[]}"#,
            "invalid memory",
        ),
        (
            br#"{"version":1,"revision":1,"entries":[],"unknown":true}"#,
            "invalid memory",
        ),
        (
            br#"{"version":1,"revision":1,"entries":[],"project_root":"/other"}"#,
            "invalid memory",
        ),
        (&oversized, "too large"),
    ] {
        fs::write(&file, fixture).unwrap();
        assert!(f.error(&["add", "do not overwrite"]).contains(message));
        assert!(f.error(&["export"]).contains(message));
        assert_eq!(fs::read(&file).unwrap(), fixture);
    }
}

#[cfg(unix)]
#[test]
fn unix_permissions_and_atomic_file_replacement() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let f = Fixture::new();
    let id = f.ok(&["add", "Original contents"]).trim().to_owned();
    f.ok(&["add", "Project fact", "--project"]);
    let file = f.memory().join("global.json");
    let old = fs::File::open(&file).unwrap();
    f.ok(&["edit", &id, "Edited contents"]);
    let new = fs::metadata(&file).unwrap();
    assert_ne!(old.metadata().unwrap().ino(), new.ino());
    let old: Value = serde_json::from_reader(old).unwrap();
    assert_eq!(old["entries"][0]["text"], "Original contents");
    let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(f.memory()), 0o700);
    assert_eq!(mode(f.memory().join("projects")), 0o700);
    for path in [file.clone(), f.memory().join(".lock")] {
        assert_eq!(mode(path), 0o600);
    }
    for file in fs::read_dir(f.memory().join("projects")).unwrap() {
        assert_eq!(mode(file.unwrap().path()), 0o600);
    }
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(f.error(&["list"]).contains("0600"));
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    f.ok(&["rm", &id]);
    assert_eq!(mode(f.memory().join("tombstones.json")), 0o600);
}

#[cfg(unix)]
#[test]
fn symlinks_to_files_directories_and_lock_are_refused() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let f = Fixture::new();
    let target = f.0.join("untouched");
    fs::create_dir(&target).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(f.0.join("custom")).unwrap();
    symlink(&target, f.memory()).unwrap();
    assert!(!f.error(&["add", "do not write"]).is_empty());
    assert!(!f.error(&["list"]).is_empty());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    fs::remove_file(f.memory()).unwrap();

    let id = f.ok(&["add", "create the store"]).trim().to_owned();
    let file = f.memory().join("global.json");
    let original = fs::read(&file).unwrap();
    let outside = target.join("outside.json");
    fs::rename(&file, &outside).unwrap();
    symlink(&outside, &file).unwrap();
    assert!(!f.error(&["add", "do not write"]).is_empty());
    assert!(!f.error(&["list"]).is_empty());
    assert_eq!(fs::read(&outside).unwrap(), original);
    fs::remove_file(&file).unwrap();
    symlink(target.join("missing"), &file).unwrap();
    assert!(!f.error(&["add", "do not write"]).is_empty());
    assert!(!target.join("missing").exists());
    fs::remove_file(&file).unwrap();
    fs::rename(&outside, &file).unwrap();

    symlink(&target, f.memory().join("projects")).unwrap();
    assert!(!f.error(&["add", "do not write", "--project"]).is_empty());
    symlink(&file, f.memory().join("tombstones.json")).unwrap();
    assert!(!f.error(&["rm", &id]).is_empty());
    assert_eq!(fs::read(&file).unwrap(), original);

    fs::remove_file(f.memory().join(".lock")).unwrap();
    fs::write(&outside, b"untouched").unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&outside, f.memory().join(".lock")).unwrap();
    assert!(!f.error(&["add", "do not write"]).is_empty());
    assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    assert_eq!(fs::read(&file).unwrap(), original);
    assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
}

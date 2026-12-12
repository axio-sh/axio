#![cfg(windows)]

use axio_core::{auth, settings};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("axio-private-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let home = Self(dir);
        let result = Command::new("icacls")
            .arg(&home.0)
            .args(["/grant", "*S-1-1-0:(OI)(CI)RX"])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "could not give the synthetic parent an inheritable read grant: {:?}",
            result.stderr
        );
        home
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn assert_private(path: &Path) {
    let dacl_file = path.with_extension("acl");
    let result = Command::new("icacls")
        .arg(path)
        .arg("/save")
        .arg(&dacl_file)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "could not read the fixture DACL: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    // icacls writes the file name followed by its DACL in UTF-16LE SDDL.
    let raw = std::fs::read(&dacl_file).unwrap();
    std::fs::remove_file(&dacl_file).unwrap();
    let (pairs, remainder) = raw.as_chunks::<2>();
    assert!(remainder.is_empty(), "incomplete UTF-16 code unit");
    let wide: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    let text = String::from_utf16(&wide).unwrap();
    let dacl = text
        .lines()
        .find(|line| line.starts_with("D:"))
        .expect("DACL in icacls output");
    let user = Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .unwrap();
    assert!(user.status.success());
    let user = String::from_utf8_lossy(&user.stdout);
    let sid = user
        .split('"')
        .find(|part| part.starts_with("S-1-"))
        .expect("current user SID");
    let (flags, ace) = dacl.split_once('(').expect("DACL has an ACE");
    assert!(
        flags.starts_with("D:P")
            && (ace == format!("A;;FA;;;{sid})") || ace == format!("A;;0x1f01ff;;;{sid})")),
        "{} must have a protected DACL with one full-access grant to the current user",
        path.file_name().unwrap().to_string_lossy()
    );
}

#[test]
fn auth_writes_a_private_dacl_under_a_permissive_parent() {
    let home = Fixture::new("auth");
    let path = home.0.join("auth.json");
    auth::save(&path, "fixture", "apiKey", "fixture-value").unwrap();
    assert_private(&path);
    auth::save(&path, "fixture", "baseUrl", "http://127.0.0.1:9").unwrap();
    assert_private(&path);
    assert_eq!(auth::read(&path)["fixture"]["apiKey"], "fixture-value");
}

#[test]
fn settings_replace_a_permissive_dacl() {
    let home = Fixture::new("settings");
    let path = home.0.join("settings.json");
    std::fs::write(&path, r#"{"model":"stub/model"}"#).unwrap();
    settings::set(&home.0, "effort", serde_json::json!("low")).unwrap();
    assert_private(&path);
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(doc["model"], "stub/model");
    assert_eq!(doc["effort"], "low");
}

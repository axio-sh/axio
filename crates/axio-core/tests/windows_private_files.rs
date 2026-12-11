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
    let result = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"
            $ErrorActionPreference = 'Stop'
            $acl = Get-Acl -LiteralPath $env:AXIO_TEST_ACL_PATH
            $sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
            $rules = $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])
            if (!$acl.AreAccessRulesProtected -or $rules.Count -ne 1 -or
                $rules[0].IdentityReference -ne $sid -or $rules[0].AccessControlType -ne 'Allow') {
                Write-Error 'Expected a protected DACL with one grant to the current user'
            }
            "#,
        ])
        .env("AXIO_TEST_ACL_PATH", path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}: {}",
        path.file_name().unwrap().to_string_lossy(),
        String::from_utf8_lossy(&result.stderr)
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

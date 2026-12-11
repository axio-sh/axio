//! One line per ChatGPT sign-in failure, at `<axio home>/agent/logs/
//! auth.log`. The owner was signed out once without knowing why; the next
//! failure explains itself. Records hold known error codes and token field
//! names. Writing it must never change the error the user sees.

use crate::oauth::known_error_code;
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const FILE_CAP: u64 = 64 * 1024;
const RECORD_CAP: usize = 1024;

/// How this axio process was started; the binary sets it once at startup.
static LAUNCH: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Names how axio was launched: cli, tui, acp or subagent. Unset (tests,
/// the smaller helper commands) reads as "unknown".
pub fn set_launch(kind: &'static str) {
    let _ = LAUNCH.set(kind);
}

fn launch() -> &'static str {
    LAUNCH.get().copied().unwrap_or("unknown")
}

/// A refresh that failed: the HTTP status when the token endpoint
/// answered, and the reply it gave, whose field *names* are recorded,
/// never their values.
pub(crate) fn refresh(status: Option<u16>, reply: Option<&Value>) {
    append(line_refresh(status, reply));
}

/// A 401 that a retry with a fresh token did not fix.
pub(crate) fn refused(kind: &'static str, code: Option<&'static str>) {
    append(line_refused(kind, code));
}

fn append(line: String) {
    if let Ok(dir) = crate::private::logs() {
        write(&dir, &line);
    }
}

/// Rotates before a record would cross the cap. The credential store's
/// file lock is released by the OS even if the process exits unexpectedly.
fn write(dir: &Path, line: &str) {
    if line.len() >= RECORD_CAP {
        return;
    }
    let path = dir.join("auth.log");
    let _ = (|| -> io::Result<()> {
        let _held = crate::auth::hold(&path).map_err(io::Error::other)?;
        let mut file = open_regular(&path, true)?;
        if file.metadata()?.len().saturating_add(line.len() as u64 + 1) > FILE_CAP {
            drop(file);
            fs::rename(&path, dir.join("auth.log.1"))?;
            file = open_regular(&path, true)?;
        }
        writeln!(file, "{line}")
    })();
}

fn open_regular(path: &Path, append: bool) -> io::Result<File> {
    let not_regular =
        || io::Error::new(io::ErrorKind::InvalidData, "auth log is not a regular file");
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => return Err(not_regular()),
        Ok(_) => {}
        Err(e) if append && e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut options = crate::private::options();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW and O_NONBLOCK. The latter keeps a substituted FIFO
        // from blocking before the file type can be checked.
        #[cfg(target_os = "macos")]
        const FLAGS: i32 = 0x100 | 0x4;
        #[cfg(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64")))]
        const FLAGS: i32 = 0x8000 | 0x800;
        #[cfg(all(
            target_os = "linux",
            not(any(target_arch = "arm", target_arch = "aarch64"))
        ))]
        const FLAGS: i32 = 0x20000 | 0x800;
        options.custom_flags(FLAGS);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options
        .read(!append)
        .append(append)
        .create(append)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular());
    }
    Ok(file)
}

/// One entry for a failed refresh.
fn line_refresh(status: Option<u16>, reply: Option<&Value>) -> String {
    const FIELDS: [&str; 8] = [
        "access_token",
        "error",
        "error_description",
        "expires_in",
        "id_token",
        "refresh_token",
        "scope",
        "token_type",
    ];
    let error = reply.and_then(|v| v.get("error")).map(safe_error);
    let mut record = line("refresh", status, error);
    if let Some(object) = reply.and_then(Value::as_object) {
        let fields: Vec<_> = FIELDS
            .into_iter()
            .filter(|&key| object.contains_key(key))
            .collect();
        record["other_fields"] = json!(object.len() - fields.len());
        record["fields"] = json!(fields);
        if let Some(scope) = object.get("scope").and_then(Value::as_str) {
            record["direct"] = json!(
                scope
                    .split_whitespace()
                    .any(|s| s == crate::chatgpt::DIRECT)
            );
        }
    }
    record.to_string()
}

fn safe_error(error: &Value) -> &'static str {
    error.as_str().and_then(known_error_code).unwrap_or("other")
}

fn line_refused(kind: &str, code: Option<&str>) -> String {
    line(kind, Some(401), code).to_string()
}

fn line(what: &str, status: Option<u16>, error: Option<&str>) -> Value {
    let mut record = json!({
        "time": time(),
        "version": env!("CARGO_PKG_VERSION"),
        "launch": launch(),
        "what": what,
    });
    if let Some(status) = status {
        record["status"] = json!(status);
    }
    if let Some(error) = error {
        record["error"] = json!(error);
    }
    record
}

/// The latest entry, for /status. The rotated file is a fallback for a
/// write that never finished.
pub fn latest() -> Option<String> {
    let dir = crate::private::logs().ok()?;
    ["auth.log", "auth.log.1"].into_iter().find_map(|name| {
        let mut file = open_regular(&dir.join(name), false).ok()?;
        let mut text = String::new();
        file.read_to_string(&mut text).ok()?;
        text.lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map(String::from)
    })
}

/// The latest entry in one short line for /status, or `None` if `entry`
/// is not one of ours.
pub fn brief(entry: &str) -> Option<String> {
    let v: Value = serde_json::from_str(entry).ok()?;
    let mut s = format!(
        "last ChatGPT sign-in problem: {} {}",
        v["time"].as_str()?,
        v["what"].as_str()?
    );
    if let Some(status) = v["status"].as_u64() {
        s.push_str(&format!(" {status}"));
    }
    if let Some(error) = v.get("error") {
        s.push(' ');
        s.push_str(safe_error(error));
    }
    Some(s)
}

fn time() -> String {
    time_at(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

/// UTC RFC 3339, to the second.
fn time_at(secs: u64) -> String {
    let (days, rest) = (secs / 86400, secs % 86400);
    let (h, mi, s) = (rest / 3600, rest % 3600 / 60, rest % 60);
    // The civil calendar without a library: days from 0000-03-01 fall into
    // eras of exactly 146097 days (400 years), and within one the day of
    // the year whose March the count starts from is 365*y plus its leap
    // days. The flat estimate is then never off by more than a year.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let at = |yoe: i64| 365 * yoe + yoe / 4 - yoe / 100 + yoe / 400;
    let mut yoe = doe / 365;
    while at(yoe) > doe {
        yoe -= 1;
    }
    while at(yoe + 1) <= doe {
        yoe += 1;
    }
    // March is the first month: `mp` counts from it, so leap days land at
    // the end of a year and never split a month.
    let doy = doe - at(yoe);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_utc_rfc_3339() {
        assert_eq!(time_at(0), "1970-01-01T00:00:00Z");
        assert_eq!(time_at(86_399), "1970-01-01T23:59:59Z");
        // A leap day, to check the calendar arithmetic.
        assert_eq!(time_at(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn a_reply_shows_only_its_field_names() {
        let reply = json!({"access_token": "SECRET-ACCESS", "refresh_token": "SECRET-REFRESH",
                            "id_token": "SECRET-ID", "expires_in": 3600,
                            "scope": format!("openid {}", crate::chatgpt::DIRECT)});
        let l = line_refresh(Some(400), Some(&reply));
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["what"], "refresh");
        assert_eq!(v["status"], 400);
        assert_eq!(v["launch"], "unknown");
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(
            v["fields"],
            json!([
                "access_token",
                "expires_in",
                "id_token",
                "refresh_token",
                "scope"
            ])
        );
        assert_eq!(v["direct"], true);
        for secret in ["SECRET-ACCESS", "SECRET-REFRESH", "SECRET-ID"] {
            assert!(!l.contains(secret), "the line held {secret}");
        }
    }

    #[test]
    fn a_reply_without_scope_has_no_direct_and_an_unparsed_one_no_fields() {
        let reply = json!({"access_token": "a"});
        let v: Value = serde_json::from_str(&line_refresh(Some(200), Some(&reply))).unwrap();
        assert!(v.get("direct").is_none());
        assert_eq!(v["fields"], json!(["access_token"]));
        let v: Value = serde_json::from_str(&line_refresh(Some(502), None)).unwrap();
        assert!(v.get("fields").is_none(), "nothing was parsed");
        assert!(v.get("error").is_none(), "the raw text is never logged");
    }

    #[test]
    fn unrecognised_error_strings_are_replaced() {
        let long = "x".repeat(400);
        let reply = json!({"error": long, "error_description": long});
        let v: Value = serde_json::from_str(&line_refresh(Some(400), Some(&reply))).unwrap();
        assert_eq!(v["error"], "other");
        assert!(v.get("error_description").is_none());
    }

    #[test]
    fn a_401_line_shows_only_its_status_and_code() {
        let l = line_refused("api-401", Some("invalid_request_error"));
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["what"], "api-401");
        assert_eq!(v["status"], 401);
        assert_eq!(v["error"], "invalid_request_error");
        assert!(v.get("fields").is_none() && v.get("direct").is_none());
    }

    #[test]
    fn the_written_log_never_holds_token_values() {
        let dir = std::env::temp_dir().join(format!("axio-authlog-values-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::private::dir(&dir).unwrap();
        let reply = json!({"access_token": "SECRET-ACCESS", "refresh_token": "SECRET-REFRESH",
                            "id_token": "SECRET-ID", "expires_in": 3600, "scope": "openid"});
        write(&dir, &line_refresh(Some(400), Some(&reply)));
        let text = std::fs::read_to_string(dir.join("auth.log")).unwrap();
        for secret in ["SECRET-ACCESS", "SECRET-REFRESH", "SECRET-ID"] {
            assert!(!text.contains(secret), "the log held {secret}");
        }
        assert!(text.contains("\"fields\""), "the field names are the point");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_past_64_kib_rotates_before_appending() {
        let dir = std::env::temp_dir().join(format!("axio-authlog-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let filler = format!("{{\"filler\":\"{}\"}}\n", "x".repeat(70 * 1024));
        std::fs::write(dir.join("auth.log"), &filler).unwrap();
        std::fs::write(dir.join("auth.log.1"), "stale").unwrap();
        write(&dir, "{\"new\":1}");
        // The old file moves aside, replacing any older one, and the new
        // line starts a fresh one.
        assert_eq!(
            std::fs::read_to_string(dir.join("auth.log.1")).unwrap(),
            filler
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("auth.log")).unwrap(),
            "{\"new\":1}\n"
        );
        let exact_cap = "x".repeat(64 * 1024);
        std::fs::write(dir.join("auth.log"), &exact_cap).unwrap();
        write(&dir, "{\"new\":2}");
        assert_eq!(
            std::fs::read_to_string(dir.join("auth.log.1")).unwrap(),
            exact_cap
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("auth.log")).unwrap(),
            "{\"new\":2}\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn diagnostics_server_text_and_unknown_keys_never_reach_the_written_log() {
        const TOKENS: &str =
            "fixture-access fixture-refresh fixture-id Authorization: Bearer fixture-bearer";
        let dir = std::env::temp_dir().join(format!("axio-authlog-filter-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let reply = json!({
            "error": TOKENS,
            "error_description": TOKENS,
            "access_token": "hidden",
            (TOKENS): true,
            ("arbitrary".repeat(300)): 0
        });
        write(&dir, &line_refresh(Some(400), Some(&reply)));
        let written = std::fs::read_to_string(dir.join("auth.log")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!written.contains("fixture-"));
        assert!(!written.contains("Authorization: Bearer"));
        assert!(written.len() <= 1024);
        let record: Value = serde_json::from_str(&written).unwrap();
        assert_eq!(record["error"], "other");
        assert_eq!(
            record["fields"],
            json!(["access_token", "error", "error_description"])
        );
        assert_eq!(record["other_fields"], 2);
        assert!(record.get("error_description").is_none());
    }

    #[test]
    fn diagnostics_records_over_one_kib_are_dropped() {
        let dir = std::env::temp_dir().join(format!("axio-authlog-record-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let record = format!(r#"{{"test":"{}"}}"#, "x".repeat(1024));
        write(&dir, &record);
        let wrote = dir.join("auth.log").exists();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!wrote);
    }

    #[test]
    fn diagnostics_rotation_accounts_for_the_record_and_newline() {
        let dir =
            std::env::temp_dir().join(format!("axio-authlog-projected-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let log = dir.join("auth.log");
        let filler = "x".repeat(64 * 1024 - 3);
        std::fs::write(&log, &filler).unwrap();
        write(&dir, "{}");
        let exact_size = std::fs::metadata(&log).unwrap().len();
        write(&dir, "{}");
        let active = std::fs::read_to_string(&log).unwrap();
        let rotated = std::fs::read_to_string(dir.join("auth.log.1"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(exact_size, 64 * 1024);
        assert_eq!(active.len(), 3);
        assert_eq!(rotated.unwrap(), format!("{filler}{{}}\n"));
    }

    #[test]
    fn diagnostics_writers_share_the_lock() {
        let dir = std::env::temp_dir().join(format!("axio-authlog-lock-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let held = crate::auth::hold(&dir.join("auth.log")).unwrap();
        let (started, ready) = std::sync::mpsc::channel();
        let (done, finished) = std::sync::mpsc::channel();
        let writer_dir = dir.clone();
        let writer = std::thread::spawn(move || {
            started.send(()).unwrap();
            write(&writer_dir, "{}");
            done.send(()).unwrap();
        });
        ready.recv().unwrap();
        let waited = finished
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_err();
        drop(held);
        writer.join().unwrap();
        let log = std::fs::read_to_string(dir.join("auth.log")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(waited);
        assert_eq!(log, "{}\n");
    }

    #[cfg(unix)]
    #[test]
    fn diagnostics_do_not_append_through_a_symlink() {
        let dir = std::env::temp_dir().join(format!("axio-authlog-symlink-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("unrelated");
        std::fs::write(&target, "untouched").unwrap();
        std::os::unix::fs::symlink(&target, dir.join("auth.log")).unwrap();
        write(&dir, "{}");
        let content = std::fs::read_to_string(&target).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(content, "untouched");
    }

    #[test]
    fn the_status_brief_is_one_short_line() {
        let entry = r#"{"time":"2026-12-11T06:24:09Z","version":"0.13.1","launch":"tui","what":"refresh","status":400,"error":"invalid_grant","fields":["error"]}"#;
        assert_eq!(
            brief(entry).as_deref(),
            Some("last ChatGPT sign-in problem: 2026-12-11T06:24:09Z refresh 400 invalid_grant")
        );
        // Status and error are left out when the failure had neither.
        let bare = r#"{"time":"2026-12-11T06:24:09Z","what":"refresh","direct":false}"#;
        assert_eq!(
            brief(bare).as_deref(),
            Some("last ChatGPT sign-in problem: 2026-12-11T06:24:09Z refresh")
        );
        assert_eq!(brief("not json"), None);
    }
}

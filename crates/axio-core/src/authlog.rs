//! One line per ChatGPT sign-in failure, at `<axio home>/agent/logs/
//! auth.log`. The owner was signed out once without knowing why; the next
//! failure explains itself. A line is JSON and never holds token values:
//! only the *names* of the fields a token reply had, OpenAI's own error
//! strings, and whether the grant still allows direct use. Writing it must
//! never change the error the user sees, so every write error is ignored.

use serde_json::{Map, Value, json};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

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

/// A 401 that a retry with a fresh token did not fix, from a provider
/// error string `"{status} from {url}: {body}"`. `kind` tells which API
/// call refused: "api-401" or "models-401".
pub(crate) fn refused(kind: &'static str, err: &str) {
    append(line_refused(kind, err));
}

fn append(line: String) {
    if let Ok(dir) = crate::private::logs() {
        write(&dir, &line);
    }
}

/// Appends `line`, keeping the file bounded: past 64 KiB the old file
/// becomes `auth.log.1`, replacing any older one. Never fails.
pub(crate) fn write(dir: &Path, line: &str) {
    const CAP: u64 = 64 * 1024;
    let path = dir.join("auth.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > CAP) {
        let _ = std::fs::remove_file(dir.join("auth.log.1"));
        let _ = std::fs::rename(&path, dir.join("auth.log.1"));
    }
    if let Ok(mut file) = crate::private::append(&path) {
        let _ = writeln!(file, "{line}");
    }
}

/// One entry for a failed refresh.
fn line_refresh(status: Option<u16>, reply: Option<&Value>) -> String {
    let object = reply.filter(|v| v.is_object());
    let field = |k: &str| object.and_then(|v| v[k].as_str()).map(truncate);
    let fields = object.map(|v| {
        v.as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    });
    let direct = object
        .and_then(|v| v["scope"].as_str())
        .map(|s| s.split_whitespace().any(|x| x == crate::chatgpt::DIRECT));
    line(
        "refresh",
        status,
        field("error"),
        field("error_description"),
        fields,
        direct,
    )
}

/// One entry for a 401 that survived its retry.
fn line_refused(kind: &str, err: &str) -> String {
    // Provider errors read "{status} from {url}: {body}"; the body is
    // OpenAI's own error text, never a token.
    let (status, rest) = err.split_once(' ').unwrap_or(("", err));
    let body = rest.split_once(": ").map_or(err, |(_, b)| b);
    line(
        kind,
        status.parse().ok(),
        Some(truncate(body)),
        None,
        None,
        None,
    )
}

/// The entry as one JSON line, its fields alphabetical as serde_json
/// writes them.
fn line(
    what: &str,
    status: Option<u16>,
    error: Option<String>,
    error_description: Option<String>,
    fields: Option<Vec<String>>,
    direct: Option<bool>,
) -> String {
    let mut m = Map::new();
    m.insert("time".into(), json!(time()));
    m.insert("version".into(), json!(env!("CARGO_PKG_VERSION")));
    m.insert("launch".into(), json!(launch()));
    m.insert("what".into(), json!(what));
    if let Some(s) = status {
        m.insert("status".into(), json!(s));
    }
    if let Some(e) = error {
        m.insert("error".into(), json!(e));
    }
    if let Some(e) = error_description {
        m.insert("error_description".into(), json!(e));
    }
    if let Some(f) = fields {
        m.insert("fields".into(), json!(f));
    }
    if let Some(d) = direct {
        m.insert("direct".into(), json!(d));
    }
    Value::Object(m).to_string()
}

/// The latest entry, for /status; `None` without a log. `auth.log` always
/// holds the newest line, so the rotated file is only a fallback for a
/// write that never finished.
pub fn latest() -> Option<String> {
    let dir = crate::private::logs().ok()?;
    let text = ["auth.log", "auth.log.1"]
        .iter()
        .filter_map(|f| std::fs::read_to_string(dir.join(f)).ok())
        .find(|t| !t.trim().is_empty())?;
    text.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(String::from)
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
    if let Some(e) = v["error"].as_str() {
        s.push_str(&format!(" {e}"));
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

/// At most 300 characters, never splitting a character.
fn truncate(s: &str) -> String {
    s.chars().take(300).collect()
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
    fn openai_error_strings_are_kept_but_truncated() {
        let long = "x".repeat(400);
        let reply = json!({"error": long, "error_description": long});
        let v: Value = serde_json::from_str(&line_refresh(Some(400), Some(&reply))).unwrap();
        assert_eq!(v["error"].as_str().unwrap().len(), 300);
        assert_eq!(v["error_description"].as_str().unwrap().len(), 300);
    }

    #[test]
    fn a_401_line_comes_from_the_provider_error_string() {
        let l = line_refused(
            "api-401",
            "401 from https://api.openai.com/v1/responses: invalid_request_error: bad token",
        );
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["what"], "api-401");
        assert_eq!(v["status"], 401);
        assert_eq!(v["error"], "invalid_request_error: bad token");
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
        // At the cap exactly, nothing moves.
        std::fs::write(dir.join("auth.log"), "x".repeat(64 * 1024)).unwrap();
        write(&dir, "{\"new\":2}");
        assert_eq!(
            std::fs::read_to_string(dir.join("auth.log.1")).unwrap(),
            filler,
            "not rotated at the cap exactly"
        );
        let _ = std::fs::remove_dir_all(&dir);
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

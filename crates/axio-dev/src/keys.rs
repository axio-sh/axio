//! Copy API keys from the release home. OAuth sign-ins stay behind: their
//! refresh tokens are single-use, and copying one would sign the release out.

use serde_json::{Map, Value};
use std::path::Path;

const SKIP: &[&str] = &["chatgpt", "mcp"];

/// Provider objects that hold an `apiKey`. Only `apiKey` and, when present,
/// `baseUrl` are copied. A refresh token, access token, OAuth entry, or the
/// `chatgpt` and `mcp` sections are never copied, even beside an `apiKey`.
pub fn api_keys(doc: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, value) in doc {
        if SKIP.contains(&key.as_str()) {
            continue;
        }
        let Some(kept) = allow_entry(value) else {
            continue;
        };
        out.insert(key.clone(), kept);
    }
    out
}

fn allow_entry(value: &Value) -> Option<Value> {
    let obj = value.as_object()?;
    let api_key = obj.get("apiKey").and_then(Value::as_str)?;
    if api_key.is_empty() {
        return None;
    }
    let mut kept = Map::new();
    kept.insert("apiKey".into(), Value::String(api_key.to_string()));
    if let Some(base) = obj.get("baseUrl").and_then(Value::as_str)
        && !base.is_empty()
    {
        kept.insert("baseUrl".into(), Value::String(base.to_string()));
    }
    Some(Value::Object(kept))
}

pub fn merge_keys(dev: &mut Map<String, Value>, release: &Map<String, Value>) {
    for (key, value) in api_keys(release) {
        dev.entry(key).or_insert(value);
    }
}

/// Said when the release home has a ChatGPT or MCP sign-in, which was not copied.
pub fn signin_note(doc: &Map<String, Value>) -> Option<String> {
    let mut which = Vec::new();
    if doc.contains_key("chatgpt") {
        which.push("ChatGPT");
    }
    if doc.contains_key("mcp") {
        which.push("MCP");
    }
    if which.is_empty() {
        return None;
    }
    let list = which.join(" and ");
    Some(format!(
        "ax-dev: {list} sign-ins were not copied; their refresh tokens are single-use. Sign in once inside the dev build."
    ))
}

pub fn read_auth(path: &Path) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .and_then(|v: Value| v.as_object().cloned())
        .unwrap_or_default()
}

/// Merges the allowlisted keys into the dev `auth.json` under the same lock
/// the release build uses for that file.
pub fn merge_into(path: &Path, release: &Map<String, Value>) -> Result<(), String> {
    let copied = api_keys(release);
    axio_core::auth::update(path, move |dev| {
        for (key, value) in copied {
            dev.entry(key).or_insert(value);
        }
    })
}

pub fn copied_line(dir: &Path) -> String {
    format!("ax-dev: copied API keys into {}", dir.display())
}

pub fn write_auth(path: &Path, doc: &Map<String, Value>) -> Result<(), String> {
    let doc = doc.clone();
    axio_core::auth::update(path, move |all| {
        *all = doc;
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn copies_api_keys_and_leaves_sign_ins() {
        let release = json!({
            "anthropic": {
                "apiKey": "sk-test",
                "baseUrl": "https://api.anthropic.com",
                "refresh_token": "spent-once",
                "access_token": "also-secret"
            },
            "local": {"baseUrl": "http://localhost:11434/v1"},
            "empty": {"apiKey": ""},
            "chatgpt": {"apiKey": "should-not-copy", "refresh_token": "spent-once"},
            "mcp": {"https://example/mcp": {"refresh_token": "spent-once"}}
        });
        let doc = release.as_object().unwrap();
        let copied = api_keys(doc);
        assert_eq!(copied["anthropic"]["apiKey"], "sk-test");
        assert_eq!(copied["anthropic"]["baseUrl"], "https://api.anthropic.com");
        assert!(copied["anthropic"].get("refresh_token").is_none());
        assert!(copied["anthropic"].get("access_token").is_none());
        let copied_text = serde_json::to_string(&copied).unwrap();
        assert!(!copied_text.contains("spent-once"));
        assert!(!copied_text.contains("also-secret"));
        assert!(copied.get("local").is_none(), "no apiKey");
        assert!(copied.get("empty").is_none(), "blank apiKey");
        assert!(copied.get("chatgpt").is_none());
        assert!(copied.get("mcp").is_none());

        let mut dev = Map::new();
        dev.insert("openai".into(), json!({"apiKey": "keep"}));
        merge_keys(&mut dev, doc);
        assert_eq!(dev["openai"]["apiKey"], "keep");
        assert_eq!(dev["anthropic"]["apiKey"], "sk-test");

        let note = signin_note(doc).unwrap();
        assert!(note.contains("ChatGPT and MCP"));
        assert!(note.contains("single-use"));
        assert!(note.contains("Sign in once"));
        let keys_only = json!({"anthropic": {"apiKey": "sk-test"}});
        assert!(signin_note(keys_only.as_object().unwrap()).is_none());

        let dir = std::env::temp_dir().join(format!("ax-dev-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("home").join("auth.json");
        write_auth(&path, &copied).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("sk-test"));
        assert!(!text.contains("chatgpt"));
        assert!(!text.contains("spent-once"));
        assert!(!text.contains("also-secret"));
        assert!(!text.contains("should-not-copy"));
        assert!(!copied_line(path.parent().unwrap()).contains("sk-test"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_permission_error_is_returned() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ax-dev-keys-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let err = write_auth(&dir.join("auth.json"), &Map::new());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(err.is_err(), "a read-only directory must not be ignored");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

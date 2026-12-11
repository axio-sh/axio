//! Copy API keys from the release home. OAuth sign-ins stay behind: their
//! refresh tokens are single-use, and copying one would sign the release out.

use serde_json::{Map, Value};
use std::path::Path;

const SKIP: &[&str] = &["chatgpt", "mcp"];

/// Provider objects that hold an `apiKey`. The `chatgpt` and `mcp` sections
/// are never copied, even if they contain a key.
pub fn api_keys(doc: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, value) in doc {
        if SKIP.contains(&key.as_str()) {
            continue;
        }
        let Some(api_key) = value.get("apiKey").and_then(Value::as_str) else {
            continue;
        };
        if api_key.is_empty() {
            continue;
        }
        out.insert(key.clone(), value.clone());
    }
    out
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

pub fn write_auth(path: &Path, doc: &Map<String, Value>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let text =
        serde_json::to_string_pretty(&Value::Object(doc.clone())).map_err(|e| e.to_string())?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, text + "\n").map_err(|e| format!("{}: {e}", temp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temp, path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn copies_api_keys_and_leaves_sign_ins() {
        let release = json!({
            "anthropic": {"apiKey": "sk-test", "baseUrl": "https://api.anthropic.com"},
            "local": {"baseUrl": "http://localhost:11434/v1"},
            "empty": {"apiKey": ""},
            "chatgpt": {"refresh_token": "spent-once"},
            "mcp": {"https://example/mcp": {"refresh_token": "spent-once"}}
        });
        let doc = release.as_object().unwrap();
        let copied = api_keys(doc);
        assert_eq!(copied["anthropic"]["apiKey"], "sk-test");
        assert_eq!(copied["anthropic"]["baseUrl"], "https://api.anthropic.com");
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
        let _ = std::fs::remove_dir_all(&dir);
    }
}

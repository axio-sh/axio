//! `~/.axio/agent/auth.json`: provider keys and MCP sign-in tokens, readable
//! only by the user. Environment variables still win over the file.
//!
//! ```json
//! {"anthropic": {"apiKey": "sk-ant-…"},
//!  "openrouter": {"apiKey": "…"},
//!  "local": {"baseUrl": "http://localhost:11434/v1"},
//!  "mcp": {"https://server/mcp": {"access_token": "…"}}}
//! ```

use serde_json::{Map, Value};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static PATH: OnceLock<PathBuf> = OnceLock::new();

/// Uses `home/auth.json`, folding in an older `mcp-auth.json` once.
pub fn set_home(home: &Path) {
    migrate(home);
    let _ = PATH.set(home.join("auth.json"));
}

fn migrate(home: &Path) {
    let path = home.join("auth.json");
    let old = home.join("mcp-auth.json");
    if let Ok(text) = std::fs::read_to_string(&old)
        && let Ok(Value::Object(tokens)) = serde_json::from_str(&text)
    {
        // Under the lock, onto what the file holds then: a copy read before
        // could put back a refresh token another session has since spent.
        let folded = update_section(&path, "mcp", |mcp| {
            for (k, v) in tokens {
                mcp.entry(k).or_insert(v);
            }
        });
        if folded.is_ok() {
            let _ = std::fs::remove_file(&old);
        }
    }
}

pub fn path() -> Option<&'static PathBuf> {
    PATH.get()
}

/// The file as a change starts from it: missing is empty, but a file that
/// cannot be read or parsed is an error, since writing over it would lose
/// every key it holds.
fn read_whole(path: &Path) -> Result<Map<String, Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    match serde_json::from_str(&text) {
        Ok(Value::Object(all)) => Ok(all),
        _ => Err(format!(
            "{} is not a JSON object; repair or remove it, then try again",
            path.display()
        )),
    }
}

pub fn read(path: &Path) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn make_dir(path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent()
        && !dir.exists()
    {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

/// The store's lock. Every axio process changes the file only while it
/// holds it, on what the file holds then: refresh tokens are single-use,
/// so a change written over another's can put back a spent one, and the
/// provider then ends the sign-in.
pub struct Held {
    _lock: std::fs::File,
}

pub fn hold(path: &Path) -> Result<Held, String> {
    make_dir(path)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(|e| format!("could not lock the credential store: {e}"))?;
    lock.lock()
        .map_err(|e| format!("could not lock the credential store: {e}"))?;
    Ok(Held { _lock: lock })
}

/// Changes the file under its lock, starting from what it holds now.
pub fn update<T>(
    path: &Path,
    change: impl FnOnce(&mut Map<String, Value>) -> T,
) -> Result<T, String> {
    let held = hold(path)?;
    change_held(&held, path, change)
}

/// [`update`] for one section, created empty when missing.
pub fn update_section<T>(
    path: &Path,
    key: &str,
    change: impl FnOnce(&mut Map<String, Value>) -> T,
) -> Result<T, String> {
    let held = hold(path)?;
    change_section(&held, path, key, change)
}

/// [`update_section`] for a caller already holding the lock.
pub fn change_section<T>(
    held: &Held,
    path: &Path,
    key: &str,
    change: impl FnOnce(&mut Map<String, Value>) -> T,
) -> Result<T, String> {
    change_held(held, path, |all| {
        let section = all
            .entry(key.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !section.is_object() {
            *section = Value::Object(Map::new());
        }
        change(section.as_object_mut().expect("made an object above"))
    })
}

fn change_held<T>(
    _held: &Held,
    path: &Path,
    change: impl FnOnce(&mut Map<String, Value>) -> T,
) -> Result<T, String> {
    let mut all = read_whole(path)?;
    let out = change(&mut all);
    write(path, &all)?;
    Ok(out)
}

/// Writes the whole file with 0600 permissions, in a 0700 folder when new.
/// It goes to a file beside it that then takes its name, so a reader sees
/// the old file or the new one, never one half written. Callers hold the
/// lock ([`update`]).
pub fn write(path: &Path, all: &Map<String, Value>) -> Result<(), String> {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    make_dir(path)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("auth.json");
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = (|| {
        let mut f = options
            .open(&temp)
            .map_err(|e| format!("{}: {e}", temp.display()))?;
        writeln!(f, "{:#}", Value::Object(all.clone())).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&temp, path).map_err(|e| format!("{}: {e}", path.display()))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

pub fn section(path: &Path, key: &str) -> Map<String, Value> {
    read(path)
        .get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Replaces one section whole, keeping the others as the file holds them.
/// The code changes sections through [`update_section`]; tests use this to
/// stand for another session saving one.
#[cfg(test)]
pub fn set_section(path: &Path, key: &str, value: Map<String, Value>) -> Result<(), String> {
    update(path, |all| {
        all.insert(key.to_string(), Value::Object(value));
    })
}

/// The environment variable if set, else `provider.field` from the file.
pub fn get(env: &str, provider: &str, field: &str) -> Option<String> {
    get_from(path().map(PathBuf::as_path), env, provider, field)
}

fn get_from(path: Option<&Path>, env: &str, provider: &str, field: &str) -> Option<String> {
    std::env::var(env)
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| {
            let all = read(path?);
            all.get(provider)?[field]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(String::from)
        })
}

/// Saves `provider.field`, keeping the provider's other fields.
pub fn save(path: &Path, provider: &str, field: &str, value: &str) -> Result<(), String> {
    update_section(path, provider, |entry| {
        entry.insert(field.to_string(), Value::String(value.to_string()));
    })
}

/// Removes a provider's saved entry; `false` when there was none.
pub fn forget(path: &Path, provider: &str) -> Result<bool, String> {
    update(path, |all| all.remove(provider).is_some())
}

/// Providers with something saved, leaving out MCP sign-ins.
pub fn saved(path: &Path) -> Vec<String> {
    read(path)
        .into_iter()
        .map(|(k, _)| k)
        .filter(|k| k != "mcp")
        .collect()
}

/// Whether `provider` lacks the key it needs. Providers axio has no
/// built-in endpoint for treat their key as optional.
pub fn missing_key(provider: &str) -> bool {
    match provider {
        "anthropic" => {
            get("ANTHROPIC_API_KEY", provider, "apiKey").is_none()
                && get("ANTHROPIC_AUTH_TOKEN", provider, "authToken").is_none()
        }
        "chatgpt" => !crate::chatgpt::signed_in(),
        "openai" | "openrouter" => {
            let env = format!("{}_API_KEY", provider.to_uppercase());
            get(&env, provider, "apiKey").is_none()
        }
        _ => false,
    }
}

fn mask(v: &str) -> String {
    let tail: String = v
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("…{tail}")
}

const USAGE: &str = "Usage: axio auth list
       axio auth set <provider> [apiKey|authToken|baseUrl]   (reads the value from stdin)
       axio auth remove <provider>";

/// `axio auth list | set | remove`. Values are read from stdin (hidden on a
/// terminal) and never printed in full.
pub fn main(args: &[String], home: &Path) -> Result<(), String> {
    let path = home.join("auth.json");
    let all = read(&path);
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["list"] | [] => {
            if all.is_empty() {
                println!("{} has no entries", path.display());
            }
            for (provider, v) in &all {
                if provider == "mcp" {
                    let n = v.as_object().map_or(0, Map::len);
                    println!("mcp  {n} signed-in server(s)");
                    continue;
                }
                let fields: Vec<String> = v
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, val)| {
                        let s = val.as_str().unwrap_or("");
                        if k == "baseUrl" {
                            format!("{k} {s}")
                        } else {
                            format!("{k} {}", mask(s))
                        }
                    })
                    .collect();
                println!("{provider}  {}", fields.join(", "));
            }
            Ok(())
        }
        ["set", provider, rest @ ..] => {
            if *provider == "mcp" {
                return Err("use `axio mcp login <name>` for MCP servers".into());
            }
            let field = match rest {
                [] => "apiKey",
                ["apiKey" | "authToken" | "baseUrl"] => rest[0],
                _ => return Err(USAGE.into()),
            };
            let value = read_secret(&format!("{field} for {provider}: "), field != "baseUrl")?;
            if value.is_empty() {
                return Err("nothing entered; nothing changed".into());
            }
            save(&path, provider, field, &value)?;
            println!("saved {provider} {field} to {}", path.display());
            Ok(())
        }
        ["remove", provider] => {
            if !forget(&path, provider)? {
                return Err(format!("{provider} is not in {}", path.display()));
            }
            println!("removed {provider}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// One line from stdin; on a terminal, typed without echo.
fn read_secret(prompt: &str, hidden: bool) -> Result<String, String> {
    let tty = std::io::stdin().is_terminal();
    let stty = |arg: &str| {
        let _ = std::process::Command::new("stty")
            .arg(arg)
            .stdin(std::process::Stdio::inherit())
            .status();
    };
    if tty {
        // Echo goes off before the prompt shows, so nothing typed or pasted
        // right away is displayed.
        if hidden {
            stty("-echo");
        }
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
    }
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    if tty && hidden {
        stty("echo");
        eprintln!();
    }
    read.map_err(|e| e.to_string())?;
    Ok(line.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_saving_at_once_keep_each_others_sections() {
        let dir = std::env::temp_dir().join(format!("axio-auth-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("auth.json");
        let writers: Vec<_> = ["a", "b", "c"]
            .into_iter()
            .map(|key| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for n in 0..200 {
                        let Value::Object(v) = serde_json::json!({"n": n}) else {
                            unreachable!()
                        };
                        set_section(&path, key, v).unwrap();
                        // A reader never sees a half-written file.
                        assert!(
                            read(&path).contains_key(key),
                            "{key} lost after its own save"
                        );
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        let all = read(&path);
        for key in ["a", "b", "c"] {
            assert_eq!(all[key]["n"], 199, "{key} kept its last save");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folding_in_the_old_file_never_puts_back_an_older_token() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let home = std::env::temp_dir().join(format!("axio-auth-fold-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let path = home.join("auth.json");
        let done = std::sync::Arc::new(AtomicBool::new(false));
        // Another session refreshing its MCP sign-in meanwhile.
        let refresher = {
            let (path, done) = (path.clone(), done.clone());
            std::thread::spawn(move || {
                let (mut n, mut put_back) = (0, 0);
                while !done.load(Ordering::SeqCst) {
                    n += 1;
                    update_section(&path, "mcp", |mcp| {
                        // Only this thread saves this sign-in: finding anything
                        // but its own last save means an older one was put back.
                        let found = mcp.get("https://s/mcp").map(|v| v["n"].clone());
                        if n > 1 && found != Some(serde_json::json!(n - 1)) {
                            put_back += 1;
                        }
                        mcp.insert("https://s/mcp".into(), serde_json::json!({"n": n}));
                    })
                    .unwrap();
                }
                put_back
            })
        };
        for _ in 0..300 {
            std::fs::write(home.join("mcp-auth.json"), r#"{"https://t/mcp": {"n": 0}}"#).unwrap();
            migrate(&home);
        }
        done.store(true, Ordering::SeqCst);
        assert_eq!(refresher.join().unwrap(), 0, "no older token was put back");
        assert_eq!(
            read(&path)["mcp"]["https://t/mcp"]["n"],
            0,
            "the old file was folded in"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_damaged_store_is_left_as_it_is_not_written_over() {
        let dir = std::env::temp_dir().join(format!("axio-auth-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("auth.json");
        std::fs::write(&path, "{\"anthropic\": {\"apiKey\": \"k\"").unwrap();
        let err = save(&path, "openai", "apiKey", "o").unwrap_err();
        assert!(err.contains("auth.json"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{\"anthropic\": {\"apiKey\": \"k\"",
            "the other keys are still there to repair"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_forget_and_list_providers() {
        let dir = std::env::temp_dir().join(format!("axio-auth-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("auth.json");
        save(&path, "local", "baseUrl", "http://127.0.0.1:1234/v1").unwrap();
        save(&path, "local", "apiKey", "k1").unwrap();
        set_section(&path, "mcp", Map::new()).unwrap();
        assert_eq!(
            get_from(Some(&path), "AXIO_TEST_UNSET", "local", "baseUrl").as_deref(),
            Some("http://127.0.0.1:1234/v1")
        );
        assert_eq!(saved(&path), vec!["local".to_string()]);
        assert!(forget(&path, "local").unwrap());
        assert!(!forget(&path, "local").unwrap());
        assert!(saved(&path).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folds_in_the_old_token_file() {
        let home = std::env::temp_dir().join(format!("axio-auth-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("mcp-auth.json"),
            r#"{"https://s/mcp": {"access_token": "old"}}"#,
        )
        .unwrap();
        write(
            &home.join("auth.json"),
            &serde_json::from_str(r#"{"anthropic": {"apiKey": "k"}}"#).unwrap(),
        )
        .unwrap();
        migrate(&home);
        assert!(!home.join("mcp-auth.json").exists());
        let all = read(&home.join("auth.json"));
        assert_eq!(all["mcp"]["https://s/mcp"]["access_token"], "old");
        assert_eq!(all["anthropic"]["apiKey"], "k");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn writes_privately_and_keeps_sections_apart() {
        let dir = std::env::temp_dir().join(format!("axio-auth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("auth.json");
        let mut all = Map::new();
        all.insert(
            "openai".into(),
            serde_json::json!({"apiKey": "sk-1234567890"}),
        );
        write(&path, &all).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        let mut mcp = Map::new();
        mcp.insert(
            "https://x/mcp".into(),
            serde_json::json!({"access_token": "t"}),
        );
        set_section(&path, "mcp", mcp).unwrap();
        let back = read(&path);
        assert_eq!(
            back["openai"]["apiKey"], "sk-1234567890",
            "other sections survive"
        );
        assert_eq!(section(&path, "mcp")["https://x/mcp"]["access_token"], "t");
        assert_eq!(mask("sk-1234567890"), "…7890");
        let from_file = get_from(Some(&path), "AXIO_TEST_UNSET_KEY", "openai", "apiKey");
        assert_eq!(from_file.as_deref(), Some("sk-1234567890"));
        // SAFETY: test-only variable that no other test reads.
        unsafe { std::env::set_var("AXIO_TEST_SET_KEY", "from-env") };
        let from_env = get_from(Some(&path), "AXIO_TEST_SET_KEY", "openai", "apiKey");
        assert_eq!(
            from_env.as_deref(),
            Some("from-env"),
            "the environment wins"
        );
        assert_eq!(
            get_from(Some(&path), "AXIO_TEST_UNSET_KEY", "anthropic", "apiKey"),
            None
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

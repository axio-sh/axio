//! First run: whether anything is signed in at all, which costs one file
//! stat, the questions `axio setup` asks, and which of them are answered on
//! disk already. Asking them is the terminal front end's.

use crate::settings::Settings;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The first-run questions, in the order they are asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    SignIn,
    Model,
    Import,
    Profile,
    Theme,
    Pieces,
}

impl Step {
    pub const ALL: [Step; 6] = [
        Step::SignIn,
        Step::Model,
        Step::Import,
        Step::Profile,
        Step::Theme,
        Step::Pieces,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Step::SignIn => "sign-in",
            Step::Model => "model",
            Step::Import => "import",
            Step::Profile => "profile",
            Step::Theme => "theme",
            Step::Pieces => "pieces",
        }
    }

    pub fn parse(name: &str) -> Result<Step, String> {
        if matches!(name, "login" | "signin") {
            return Ok(Step::SignIn);
        }
        Step::ALL
            .into_iter()
            .find(|s| s.name() == name)
            .ok_or_else(|| {
                let names: Vec<&str> = Step::ALL.iter().map(|s| s.name()).collect();
                format!("no setup step {name}; the steps are {}", names.join(", "))
            })
    }
}

/// Whether any provider could be signed in: a saved `auth.json` (one stat),
/// a known provider's key in the environment, or another provider's base URL
/// there. The exact check for the model in use comes later, when a key is
/// needed.
pub fn anything_signed_in(auth: &Path, vars: impl IntoIterator<Item = (String, String)>) -> bool {
    if auth.is_file() {
        return true;
    }
    let keys: Vec<String> = crate::provider::KNOWN
        .iter()
        .flat_map(|p| crate::auth::key_names(p))
        .chain(["ANTHROPIC_AUTH_TOKEN".to_string()])
        .collect();
    vars.into_iter().any(|(name, value)| {
        if value.is_empty() {
            return false;
        }
        if keys.contains(&name) {
            return true;
        }
        // `<NAME>_BASE_URL` sets up a provider of its own; a known one's
        // only moves where its key goes.
        name.strip_suffix("_BASE_URL").is_some_and(|p| {
            let p = p.to_lowercase().replace('_', "-");
            !crate::provider::KNOWN.contains(&p.as_str())
        })
    })
}

/// One line naming what to run when `provider` has no key, for the runs
/// that cannot ask: `-p`, pipes, `axio work` and `CI`.
pub fn hint(provider: &str) -> Option<String> {
    if !crate::auth::missing_key(provider) {
        return None;
    }
    Some(match provider {
        crate::chatgpt::PROVIDER => "not signed in to ChatGPT; run ax setup".to_string(),
        p => format!(
            "not signed in; run ax setup or set {}",
            crate::auth::key_names(p)[0]
        ),
    })
}

/// The hint before a model is chosen: the default provider's key.
pub fn default_hint() -> String {
    format!(
        "not signed in; run ax setup or set {}",
        crate::auth::key_names("anthropic")[0]
    )
}

/// `pieces.json`, where the installer writes its choices (`preset`, the
/// pieces). It sits beside the agent folder in `~/.axio`, or in
/// `AXIO_HOME` when that is set.
pub fn pieces_file() -> PathBuf {
    if let Some(dir) = std::env::var_os("AXIO_HOME") {
        return PathBuf::from(dir).join("pieces.json");
    }
    match crate::context::home().parent() {
        Some(axio) => axio.join("pieces.json"),
        None => PathBuf::from("pieces.json"),
    }
}

/// `pieces.json` as an object; missing or unreadable is empty.
pub fn pieces(file: &Path) -> Value {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}))
}

/// Sets `key` in `pieces.json`, keeping the rest. A file that is there but
/// is not a JSON object is left alone.
pub fn save_piece(file: &Path, key: &str, value: Value) -> Result<(), String> {
    let mut doc = match std::fs::read_to_string(file) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(doc)) => doc,
            _ => {
                return Err(format!(
                    "{} is not a JSON object; fix it and try again",
                    file.display()
                ));
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    doc.insert(key.into(), value);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(file, format!("{:#}\n", Value::Object(doc)))
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// The questions a first run asks: all but those answered in settings or
/// by the installer in `pieces`. Signing in is always asked, since a first
/// run means nothing is signed in.
pub fn unanswered(settings: &Settings, pieces: &Value) -> Vec<Step> {
    Step::ALL
        .into_iter()
        .filter(|s| match s {
            Step::SignIn => true,
            Step::Model => settings.model.is_none(),
            Step::Import => settings.import_from_other_harnesses.is_none(),
            Step::Profile => settings.profile.is_none() && pieces.get("preset").is_none(),
            Step::Theme => settings.theme.is_none(),
            Step::Pieces => pieces.get("pieces").is_none(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn signed_in_anywhere_is_a_stat_and_the_environment() {
        let dir = std::env::temp_dir().join(format!("axio-first-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let auth = dir.join("auth.json");
        assert!(!anything_signed_in(&auth, vars(&[("PATH", "/bin")])));
        // A known provider's address alone is no sign-in.
        assert!(!anything_signed_in(
            &auth,
            vars(&[("ANTHROPIC_BASE_URL", "http://127.0.0.1:1")])
        ));
        assert!(!anything_signed_in(&auth, vars(&[("OPENAI_API_KEY", "")])));
        assert!(anything_signed_in(&auth, vars(&[("OPENAI_API_KEY", "k")])));
        assert!(anything_signed_in(
            &auth,
            vars(&[("ANTHROPIC_AUTH_TOKEN", "t")])
        ));
        assert!(anything_signed_in(
            &auth,
            vars(&[("OPENCODE_API_KEY", "k")])
        ));
        assert!(anything_signed_in(
            &auth,
            vars(&[("STUB_BASE_URL", "http://127.0.0.1:1")])
        ));
        std::fs::write(&auth, "{}").unwrap();
        assert!(anything_signed_in(&auth, vars(&[])));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn answers_on_disk_are_not_asked_again() {
        let none = Settings::default();
        assert_eq!(unanswered(&none, &serde_json::json!({})), Step::ALL);
        let set: Settings =
            serde_json::from_str(r#"{"model": "openai/x", "theme": "light"}"#).unwrap();
        let installer = serde_json::json!({"preset": "full", "pieces": ["gui"]});
        assert_eq!(unanswered(&set, &installer), [Step::SignIn, Step::Import]);
        let profile: Settings = serde_json::from_str(r#"{"profile": "minimal"}"#).unwrap();
        assert!(!unanswered(&profile, &serde_json::json!({})).contains(&Step::Profile));
    }

    #[test]
    fn steps_by_name() {
        assert_eq!(Step::parse("theme"), Ok(Step::Theme));
        assert_eq!(Step::parse("login"), Ok(Step::SignIn));
        let e = Step::parse("colours").unwrap_err();
        assert!(
            e.contains("no setup step colours") && e.contains("theme"),
            "{e}"
        );
    }

    #[test]
    fn pieces_keep_what_the_installer_wrote() {
        let dir = std::env::temp_dir().join(format!("axio-pieces-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("pieces.json");
        assert_eq!(pieces(&file), serde_json::json!({}));
        save_piece(&file, "pieces", serde_json::json!([])).unwrap();
        std::fs::write(&file, r#"{"preset": "standard"}"#).unwrap();
        save_piece(&file, "pieces", serde_json::json!(["gui"])).unwrap();
        assert_eq!(
            pieces(&file),
            serde_json::json!({"preset": "standard", "pieces": ["gui"]})
        );
        std::fs::write(&file, "[").unwrap();
        assert!(save_piece(&file, "pieces", serde_json::json!([])).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

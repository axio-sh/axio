use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::{Error, Store, scope};

const OPENAI_KEY: &str = "sk-synthetic-openai-0001";
const ANTHROPIC_KEY: &str = "sk-ant-synthetic-0002";

/// A folder removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "axio-credentials-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Scratch(fs::canonicalize(path).unwrap())
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
    }

    fn file(&self) -> PathBuf {
        self.data().join("credentials").join("keys.json")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn shown(error: &Error) -> String {
    format!("{error} {error:?}")
}

#[test]
fn a_saved_key_is_read_back_and_removed() {
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    assert_eq!(store.get("openai").unwrap(), None);
    assert!(!store.contains("openai").unwrap());
    store.set("openai", OPENAI_KEY).unwrap();
    assert!(store.contains("openai").unwrap());
    assert_eq!(store.get("openai").unwrap().as_deref(), Some(OPENAI_KEY));
    assert_eq!(store.get("anthropic").unwrap(), None);
    store.set("openai", "sk-synthetic-openai-0003").unwrap();
    assert_eq!(
        Store::fixture(&scratch.data())
            .get("openai")
            .unwrap()
            .as_deref(),
        Some("sk-synthetic-openai-0003")
    );
    assert!(store.remove("openai").unwrap());
    assert!(!store.contains("openai").unwrap());
    assert!(!store.remove("openai").unwrap());
    assert_eq!(store.get("openai").unwrap(), None);
}

#[test]
fn removing_from_an_empty_store_creates_nothing() {
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    assert!(!store.remove("anthropic").unwrap());
    assert_eq!(store.get("anthropic").unwrap(), None);
    assert!(!scratch.file().exists());
}

#[test]
fn only_the_built_in_providers_are_accepted_and_the_name_is_not_echoed() {
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    for provider in ["sk-pasted-as-provider", "OpenAI", "", "openai/x"] {
        for error in [
            store.get(provider).unwrap_err(),
            store.contains(provider).unwrap_err(),
            store.set(provider, OPENAI_KEY).unwrap_err(),
            store.remove(provider).unwrap_err(),
        ] {
            assert!(matches!(error, Error::UnknownProvider), "{error:?}");
            assert!(provider.is_empty() || !shown(&error).contains(provider));
        }
    }
    assert!(!scratch.data().exists());
}

#[test]
fn an_unusable_key_is_refused_without_echoing_it() {
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    let long = "k".repeat(4097);
    for key in [
        "",
        "sk-synthetic with-space",
        "sk-synthetic\nnewline",
        "sk-synthetic-é",
        &long,
    ] {
        let error = store.set("openai", key).unwrap_err();
        assert!(matches!(error, Error::InvalidKey), "{error:?}");
        assert!(key.is_empty() || !shown(&error).contains(key));
    }
    assert_eq!(store.get("openai").unwrap(), None);
}

#[cfg(unix)]
#[test]
fn the_file_is_private_and_replaced_without_leftovers() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    store.set("openai", OPENAI_KEY).unwrap();
    store.set("anthropic", ANTHROPIC_KEY).unwrap();
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&scratch.file()), 0o600);
    assert_eq!(mode(scratch.file().parent().unwrap()), 0o700);
    let mut names: Vec<_> = fs::read_dir(scratch.file().parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["keys.json", "keys.lock"]);
}

#[cfg(unix)]
#[test]
fn an_exposed_folder_is_made_private_before_writing() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let folder = scratch.file().parent().unwrap().to_path_buf();
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    Store::fixture(&scratch.data())
        .set("openai", OPENAI_KEY)
        .unwrap();
    let mode = fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

#[cfg(unix)]
#[test]
fn a_file_others_can_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    store.set("openai", OPENAI_KEY).unwrap();
    fs::set_permissions(scratch.file(), fs::Permissions::from_mode(0o644)).unwrap();
    let error = store.get("openai").unwrap_err();
    assert!(matches!(error, Error::File(_)), "{error:?}");
    assert!(!shown(&error).contains(OPENAI_KEY));
    assert!(store.set("anthropic", ANTHROPIC_KEY).is_err());
}

#[cfg(unix)]
#[test]
fn a_linked_file_is_refused() {
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    store.set("openai", OPENAI_KEY).unwrap();
    let elsewhere = scratch.0.join("elsewhere.json");
    fs::rename(scratch.file(), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, scratch.file()).unwrap();
    assert!(store.get("openai").is_err());
    assert!(store.set("anthropic", ANTHROPIC_KEY).is_err());
}

#[test]
fn a_damaged_file_is_reported_without_its_contents_and_left_alone() {
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    store.set("openai", OPENAI_KEY).unwrap();
    for text in [
        "sk-synthetic-damaged-0004",
        r#"{"openai": ["sk-synthetic-damaged-0004"]}"#,
        r#"["sk-synthetic-damaged-0004"]"#,
    ] {
        fs::write(scratch.file(), text).unwrap();
        for error in [
            store.get("openai").unwrap_err(),
            store.set("anthropic", ANTHROPIC_KEY).unwrap_err(),
            store.remove("openai").unwrap_err(),
        ] {
            assert!(matches!(error, Error::Damaged), "{error:?}");
            assert!(!shown(&error).contains("sk-synthetic-damaged-0004"));
        }
        assert_eq!(fs::read_to_string(scratch.file()).unwrap(), text);
    }
}

#[test]
fn stores_in_different_data_folders_are_separate() {
    let scratch = Scratch::new();
    let first = Store::fixture(&scratch.0.join("one"));
    let second = Store::fixture(&scratch.0.join("two"));
    first.set("openai", OPENAI_KEY).unwrap();
    assert_eq!(second.get("openai").unwrap(), None);
}

#[test]
fn concurrent_writers_for_different_providers_both_persist() {
    let scratch = Scratch::new();
    for round in 0..20 {
        let writers: Vec<_> = [("openai", OPENAI_KEY), ("anthropic", ANTHROPIC_KEY)]
            .into_iter()
            .map(|(provider, key)| {
                let data = scratch.data();
                thread::spawn(move || Store::fixture(&data).set(provider, key).unwrap())
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        let store = Store::fixture(&scratch.data());
        assert_eq!(
            store.get("openai").unwrap().as_deref(),
            Some(OPENAI_KEY),
            "{round}"
        );
        assert_eq!(
            store.get("anthropic").unwrap().as_deref(),
            Some(ANTHROPIC_KEY),
            "{round}"
        );
        store.remove("openai").unwrap();
        store.remove("anthropic").unwrap();
    }
}

#[test]
fn the_native_scope_depends_only_on_the_data_folder_and_hides_it() {
    let scratch = Scratch::new();
    let one = scope(&scratch.0.join("one"));
    assert_eq!(one, scope(&scratch.0.join("one")));
    assert_ne!(one, scope(&scratch.0.join("two")));
    assert_eq!(one.len(), 16);
    assert!(one.bytes().all(|b| b.is_ascii_hexdigit()));
}

#[test]
fn a_fixture_never_uses_the_system_store_and_new_does_not_touch_it() {
    let scratch = Scratch::new();
    assert_eq!(Store::fixture(&scratch.data()).kind(), "file");
    let native = Store::new(&scratch.data());
    let expected = if cfg!(target_os = "macos") {
        "macos-keychain"
    } else if cfg!(windows) {
        "windows-credential-manager"
    } else {
        "file"
    };
    assert_eq!(native.kind(), expected);
    assert!(!scratch.data().exists());
}

#[test]
fn native_failures_are_described_without_secrets() {
    let error = Error::Native {
        store: "macOS keychain",
        code: -25308,
    };
    assert_eq!(
        error.to_string(),
        "the macOS keychain failed with status -25308, and Axio does not fall back to a file"
    );
}

#[test]
fn go_has_a_separate_credential() {
    let scratch = Scratch::new();
    let store = Store::fixture(&scratch.data());
    store.set("opencode-go", "synthetic-go").unwrap();
    assert!(store.get("openai").unwrap().is_none());
    assert_eq!(
        store.get("opencode-go").unwrap().as_deref(),
        Some("synthetic-go")
    );
    assert!(store.remove("opencode-go").unwrap());
}

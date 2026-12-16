//! Saved provider API keys.
//!
//! [`Store::new`] keeps keys in the macOS keychain or the Windows
//! Credential Manager, and elsewhere in a private file in the data
//! folder: mode 0600 in a 0700 folder, replaced through a temporary file
//! and a rename while writers hold a lock. When the system store fails,
//! the error is returned and nothing is written to a file instead.
//!
//! Entries in a system store are named after a hash of the data folder,
//! so each data folder, such as one chosen with `AXIO_DIR`, sees only its
//! own keys. Only the built-in providers, `openai`, `anthropic` and `opencode-go`, have
//! saved keys. Errors never include a key or the provider name given.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

mod file;
#[cfg(target_os = "macos")]
mod keychain;
#[cfg(windows)]
mod windows;

#[cfg(test)]
mod tests;

/// The providers that can have a saved key.
pub const PROVIDERS: [&str; 3] = ["openai", "anthropic", "opencode-go"];

/// The longest key accepted, in bytes.
const KEY_LIMIT: usize = 4096;

/// Where keys are saved for one data folder.
#[derive(Clone, Debug)]
pub struct Store {
    backend: Backend,
}

#[derive(Clone, Debug)]
enum Backend {
    File(PathBuf),
    #[cfg(target_os = "macos")]
    Keychain(String),
    #[cfg(windows)]
    Windows(String),
}

/// Why a key could not be read, saved or removed. Neither form shows a
/// key or the provider name the caller passed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The provider is not one of [`PROVIDERS`].
    UnknownProvider,
    /// The key is empty, too long or has characters other than visible
    /// ASCII.
    InvalidKey,
    /// The key file is not a JSON object of strings; it was left unchanged.
    Damaged,
    /// The key file or its folder could not be used.
    File(io::Error),
    /// The system store failed with this status code.
    Native { store: &'static str, code: i64 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnknownProvider => {
                write!(f, "keys can be saved only for {}", PROVIDERS.join(" and "))
            }
            Error::InvalidKey => write!(
                f,
                "an API key is 1 to {KEY_LIMIT} visible ASCII characters with no spaces"
            ),
            Error::Damaged => f.write_str(
                "the saved key file is not a JSON object of keys, so it was left unchanged",
            ),
            Error::File(error) => write!(f, "the saved key file could not be used: {error}"),
            Error::Native { store, code } => write!(
                f,
                "the {store} failed with status {code}, and Axio does not fall back to a file"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::File(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        Error::File(error)
    }
}

impl Store {
    /// The store for `data_dir`: the system's credential store where Axio
    /// supports one, otherwise the private file. Nothing is read or
    /// written until a method is called.
    pub fn new(data_dir: &Path) -> Store {
        #[cfg(target_os = "macos")]
        let backend = Backend::Keychain(scope(data_dir));
        #[cfg(windows)]
        let backend = Backend::Windows(scope(data_dir));
        #[cfg(not(any(target_os = "macos", windows)))]
        let backend = Backend::File(file::folder(data_dir));
        Store { backend }
    }

    /// A store that keeps keys in the private file in `data_dir` on every
    /// platform, for tests that must never reach the system's store.
    #[doc(hidden)]
    pub fn fixture(data_dir: &Path) -> Store {
        Store {
            backend: Backend::File(file::folder(data_dir)),
        }
    }

    /// The saved key for `provider`, if there is one.
    pub fn get(&self, provider: &str) -> Result<Option<String>, Error> {
        self.read_value(known(provider)?)
    }

    /// Whether a key is saved. This does not establish that it can be
    /// used. On macOS only the matching item's attributes are requested.
    pub fn contains(&self, provider: &str) -> Result<bool, Error> {
        let provider = known(provider)?;
        #[cfg(target_os = "macos")]
        if let Backend::Keychain(scope) = &self.backend {
            return keychain::contains(scope, provider);
        }
        Ok(self
            .read_value(provider)?
            .is_some_and(|key| !key.is_empty()))
    }

    fn read_value(&self, provider: &str) -> Result<Option<String>, Error> {
        match &self.backend {
            Backend::File(folder) => file::get(folder, provider),
            #[cfg(target_os = "macos")]
            Backend::Keychain(scope) => keychain::get(scope, provider),
            #[cfg(windows)]
            Backend::Windows(scope) => windows::get(scope, provider),
        }
    }

    /// Saves `key` for `provider`, replacing any saved key.
    pub fn set(&self, provider: &str, key: &str) -> Result<(), Error> {
        self.write_value(known(provider)?, key)
    }

    // Rotating token sets can exceed the native credential size limit.
    // Only the random key that protects the whole record lives here.
    pub(crate) fn plan_key(&self) -> Result<Option<String>, Error> {
        self.read_value("chatgpt-storage")
    }

    pub(crate) fn save_plan_key(&self, key: &str) -> Result<(), Error> {
        self.write_value("chatgpt-storage", key)
    }

    fn write_value(&self, provider: &str, key: &str) -> Result<(), Error> {
        if key.is_empty() || key.len() > KEY_LIMIT || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::InvalidKey);
        }
        match &self.backend {
            Backend::File(folder) => file::set(folder, provider, key),
            #[cfg(target_os = "macos")]
            Backend::Keychain(scope) => keychain::set(scope, provider, key),
            #[cfg(windows)]
            Backend::Windows(scope) => windows::set(scope, provider, key),
        }
    }

    /// Removes the saved key for `provider`, returning whether there was
    /// one.
    pub fn remove(&self, provider: &str) -> Result<bool, Error> {
        let provider = known(provider)?;
        match &self.backend {
            Backend::File(folder) => file::remove(folder, provider),
            #[cfg(target_os = "macos")]
            Backend::Keychain(scope) => keychain::remove(scope, provider),
            #[cfg(windows)]
            Backend::Windows(scope) => windows::remove(scope, provider),
        }
    }

    #[cfg(test)]
    fn kind(&self) -> &'static str {
        match self.backend {
            Backend::File(_) => "file",
            #[cfg(target_os = "macos")]
            Backend::Keychain(_) => "macos-keychain",
            #[cfg(windows)]
            Backend::Windows(_) => "windows-credential-manager",
        }
    }
}

fn known(provider: &str) -> Result<&'static str, Error> {
    PROVIDERS
        .into_iter()
        .find(|known| *known == provider)
        .ok_or(Error::UnknownProvider)
}

/// The name of `data_dir` in a system store: 16 hex digits of a hash of
/// its absolute path, so the path itself is not stored there.
#[cfg_attr(not(any(test, target_os = "macos", windows)), allow(dead_code))]
fn scope(data_dir: &Path) -> String {
    let path = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

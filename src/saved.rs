//! Provider credentials are scoped to this installation's data directory.
//! Tests use disposable storage and never touch the user's keychain.

use axio_runtime::credentials;
use axio_runtime::places::Places;
use std::path::Path;

pub(crate) struct Store(credentials::Store);

impl Store {
    pub(crate) fn new(data: &Path) -> Self {
        #[cfg(debug_assertions)]
        if std::env::var_os("AXIO_DEV_AUTH_FIXTURE").as_deref() == Some("1".as_ref())
            && data.is_absolute()
            && std::env::var_os("AXIO_DIR").as_deref() == Some(data.as_os_str())
        {
            return Self(credentials::Store::fixture(data));
        }
        Self(credentials::Store::new(data))
    }
}

impl std::ops::Deref for Store {
    type Target = credentials::Store;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub(crate) fn get(provider: &str) -> Result<Option<String>, String> {
    let Some(data) = Places::from_env().map_err(|e| e.to_string())?.data else {
        return Ok(None);
    };
    Store::new(&data).get(provider).map_err(|e| e.to_string())
}

pub(crate) fn contains(provider: &str) -> bool {
    Places::from_env()
        .ok()
        .and_then(|places| places.data)
        .is_some_and(|data| Store::new(&data).contains(provider).unwrap_or(false))
}

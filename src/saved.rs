//! Provider credentials are scoped to this installation's data directory.
//! Tests use disposable storage and never touch the user's keychain.

use axio_runtime::credentials;
use axio_runtime::places::Places;
use axio_runtime::provider::chatgpt::Store as PlanStore;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

pub(crate) fn chatgpt() -> Result<PlanStore, String> {
    // The picker, provider and worker are created separately in one CLI
    // process. Share their unlock only within the same data directory.
    static PLAN: OnceLock<(PathBuf, PlanStore)> = OnceLock::new();
    let data = Places::from_env()
        .map_err(|e| e.to_string())?
        .data
        .ok_or_else(|| "Could not find the ChatGPT data folder.".to_owned())?;
    let open = || PlanStore::new(&data, Store::new(&data).0);
    let (folder, store) = PLAN.get_or_init(|| (data.clone(), open()));
    Ok(if folder == &data {
        store.clone()
    } else {
        open()
    })
}

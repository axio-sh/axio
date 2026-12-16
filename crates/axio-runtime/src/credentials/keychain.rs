//! Keys as generic passwords in the macOS keychain.

use security_framework::item::{ItemClass, ItemSearchOptions};
use security_framework::passwords;

use super::Error;

const SERVICE: &str = "Axio API key";
const NOT_FOUND: i32 = -25300;
const STORE: &str = "macOS keychain";

fn account(scope: &str, provider: &str) -> String {
    format!("{provider} {scope}")
}

fn failed(error: security_framework::base::Error) -> Error {
    Error::Native {
        store: STORE,
        code: error.code().into(),
    }
}

/// Browsing models needs only the presence of a matching item. Asking
/// for its password here can prompt even for providers the user skips.
pub(super) fn contains(scope: &str, provider: &str) -> Result<bool, Error> {
    match ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(SERVICE)
        .account(&account(scope, provider))
        .load_attributes(true)
        .search()
    {
        Ok(items) => Ok(!items.is_empty()),
        Err(error) if error.code() == NOT_FOUND => Ok(false),
        Err(error) => Err(failed(error)),
    }
}

pub(super) fn get(scope: &str, provider: &str) -> Result<Option<String>, Error> {
    match passwords::generic_password(passwords::PasswordOptions::new_generic_password(
        SERVICE,
        &account(scope, provider),
    )) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| Error::Damaged),
        Err(error) if error.code() == NOT_FOUND => Ok(None),
        Err(error) => Err(failed(error)),
    }
}

pub(super) fn set(scope: &str, provider: &str, key: &str) -> Result<(), Error> {
    passwords::set_generic_password(SERVICE, &account(scope, provider), key.as_bytes())
        .map_err(failed)
}

pub(super) fn remove(scope: &str, provider: &str) -> Result<bool, Error> {
    match passwords::delete_generic_password(SERVICE, &account(scope, provider)) {
        Ok(()) => Ok(true),
        Err(error) if error.code() == NOT_FOUND => Ok(false),
        Err(error) => Err(failed(error)),
    }
}

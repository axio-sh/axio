//! Key entry inside a session, for the provider picker.
//!
//! The picker passes key presses and pastes to an [`Entry`], which never
//! echoes them. Editing follows `axio auth set`. Nothing is written until
//! Enter saves a valid key, and no message holds the key.
//! [`Entry`] has no `Debug`, so the key cannot be formatted by accident.

#![cfg_attr(
    not(test),
    expect(dead_code, reason = "the provider picker uses the entry next")
)]

use std::time::Instant;

use axio_runtime::credentials;
use axio_runtime::places::Places;
use axio_term::Event;

use super::{Edited, NO_DATA, NOT_SAVED, Provider, TIMED_OUT, UNKNOWN, edit, find, timeout};
use crate::saved::Store;

#[cfg(test)]
use super::{MAX_KEY, PROVIDERS};

const DEVELOPMENT: &str =
    "A development endpoint is set for this provider, so it does not use a saved key.";
const FROM_ENVIRONMENT: &str = "This provider's key already comes from its environment variable.";
const EXISTING: &str =
    "This provider already has a saved key. Remove it with axio auth remove first.";
const UNREADABLE: &str = "Could not read the saved keys.";

/// Where an [`Entry`] stands after an event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Progress {
    Pending,
    Cancelled,
    Saved,
    Failed(&'static str),
}

/// A key being entered for one built-in provider.
pub(crate) struct Entry {
    provider: &'static Provider,
    store: credentials::Store,
    deadline: Instant,
    key: String,
    /// Set once the entry has ended; later input changes nothing.
    ended: Option<Progress>,
}

impl Entry {
    /// An entry for the built-in provider `provider`. It is refused for
    /// another name, which is not repeated, for a provider whose key comes
    /// from a development endpoint or an environment variable, without a
    /// data folder, and when a key is already saved. Nothing is written.
    pub(crate) fn new(provider: &str) -> Result<Entry, &'static str> {
        let provider = find(provider).ok_or(UNKNOWN)?;
        usable(
            provider,
            crate::provider::key_variable(provider.id),
            crate::provider::is_set(provider.variable),
        )?;
        let data = Places::from_env()
            .ok()
            .and_then(|places| places.data)
            .ok_or(NO_DATA)?;
        let store = Store::new(&data);
        Entry::open(
            provider,
            credentials::Store::clone(&store),
            Instant::now() + timeout(),
        )
    }

    fn open(
        provider: &'static Provider,
        store: credentials::Store,
        deadline: Instant,
    ) -> Result<Entry, &'static str> {
        match store.get(provider.id) {
            Ok(None) => Ok(Entry {
                provider,
                store,
                deadline,
                key: String::new(),
                ended: None,
            }),
            Ok(Some(_)) => Err(EXISTING),
            Err(_) => Err(UNREADABLE),
        }
    }

    /// Applies a key press or paste. Enter saves a valid key; Esc and
    /// Ctrl+C cancel. Once the entry ends, the key is dropped and every
    /// later event returns the same outcome without effect.
    pub(crate) fn input(&mut self, event: Event) -> Progress {
        if let Some(ended) = self.ended {
            return ended;
        }
        let progress = if self.expired() {
            Progress::Failed(TIMED_OUT)
        } else {
            match edit(&mut self.key, event) {
                Edited::Pending => return Progress::Pending,
                Edited::Cancelled => Progress::Cancelled,
                Edited::Entered(Err((_, message))) => Progress::Failed(message),
                Edited::Entered(Ok(key)) => match self.store.set(self.provider.id, &key) {
                    Ok(()) => Progress::Saved,
                    Err(_) => Progress::Failed(NOT_SAVED),
                },
            }
        };
        self.key = String::new();
        self.ended = Some(progress);
        progress
    }

    /// Whether the time `axio auth set` allows for typing a key has passed.
    pub(crate) fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }
}

/// Refuses a provider whose saved key would go unused: one with a
/// development endpoint, whose key `variable` is then the development
/// key, or one whose own variable supplies the key.
fn usable(
    provider: &Provider,
    variable: Option<&str>,
    from_environment: bool,
) -> Result<(), &'static str> {
    if variable != Some(provider.variable) {
        return Err(DEVELOPMENT);
    }
    if from_environment {
        return Err(FROM_ENVIRONMENT);
    }
    Ok(())
}

#[cfg(test)]
mod tests;

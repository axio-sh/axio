//! ChatGPT plan access. Only a deliberate browser login grants access.
//! No API key, provider override, or project URL is consulted here.
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::USER_AGENT;
use crate::{Cancel, Request, Runtime, credentials};

mod oauth;
mod storage;
#[cfg(any(target_os = "macos", test))]
pub use storage::Storage;

const ISSUER: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const JWKS: &str = "https://auth.openai.com/.well-known/jwks.json";
const LOGIN: &str = "Sign in with axio auth login chatgpt before using a chatgpt: model.";
const GRANT: &str =
    "ChatGPT plan access was not granted. Check your account and workspace permissions.";
const CANCELLED: &str = "ChatGPT sign-in cancelled.";
const INVALID: &str = "ChatGPT returned an invalid sign-in response.";
const NETWORK: &str = "Could not contact ChatGPT. Try again later.";
const CHANGED: &str = "The ChatGPT account changed. Select the model again before sending.";
const MISSING: &str = "That ChatGPT account is unavailable. Check axio auth list.";
const MODELS: &str = "Could not load eligible ChatGPT models. Check plan access and sign in again.";
const PLAN: &str = "chatgpt.tokens.use.direct";
type Result<T> = std::result::Result<T, &'static str>;

fn now() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| "Check the system clock.")
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "System randomness unavailable.")?;
    Ok(bytes)
}

fn host_id() -> Result<String> {
    let mut bytes = random::<16>()?;
    bytes[6] = bytes[6] & 15 | 64;
    bytes[8] = bytes[8] & 63 | 128;
    let s = format!("{:032x}", u128::from_be_bytes(bytes));
    Ok(format!(
        "urn:uuid:{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    ))
}

fn visible(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_graphic())
}

#[derive(Serialize, Deserialize)]
struct Accounts {
    // Login and logout invalidate outstanding browser attempts. Automatic
    // rotation of an unchanged registration does not.
    revision: u64,
    host: String,
    active: Option<usize>,
    profiles: Vec<Profile>,
}
#[derive(Serialize, Deserialize)]
struct Profile {
    client: String,
    subject: String,
    grant: Option<Tokens>,
    models: Vec<(String, String)>,
}
#[derive(Serialize, Deserialize)]
struct Tokens {
    access: String,
    refresh: String,
    scope: String,
    expires: u64,
}

impl Accounts {
    fn active(&self) -> Result<(usize, &Profile)> {
        let index = self.active.ok_or(LOGIN)?;
        let p = self
            .profiles
            .get(index)
            .filter(|p| p.grant.is_some())
            .ok_or(LOGIN)?;
        Ok((index, p))
    }
}

/// Local account numbers reveal neither email nor provider identifiers.
pub struct Account {
    pub number: usize,
    pub active: bool,
    pub signed_in: bool,
}

#[derive(Clone)]
pub struct Store {
    folder: PathBuf,
    keys: credentials::Store,
    unlocked: Option<Arc<OnceLock<ring::aead::LessSafeKey>>>,
    #[cfg(test)]
    fixture: Option<String>,
}

/// A running session is pinned to the selected registration. Switching
/// accounts in another terminal cannot send its next request as someone else.
pub struct Session {
    store: Store,
    client: String,
    model: String,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChatGPT session")
    }
}

impl Store {
    pub fn new(data: &Path, keys: credentials::Store) -> Self {
        Self {
            folder: data.join("credentials"),
            keys,
            // A macOS Keychain read can ask for the user's password.
            unlocked: cfg!(target_os = "macos").then(Default::default),
            #[cfg(test)]
            fixture: None,
        }
    }

    #[cfg(test)]
    pub(super) fn fixture(data: &Path, base: &str) -> Self {
        let mut store = Self::new(data, credentials::Store::fixture(data));
        store.unlocked = Some(Default::default());
        store.fixture = Some(base.to_owned());
        store
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        let Some(data) = self.read()? else {
            return Ok(Vec::new());
        };
        Ok(data
            .profiles
            .iter()
            .enumerate()
            .map(|(index, p)| Account {
                number: index + 1,
                active: data.active == Some(index),
                signed_in: p.grant.is_some(),
            })
            .collect())
    }

    /// Local snapshot for the model picker. Only login fetches the catalogue.
    pub fn models(&self) -> Result<Vec<(String, String)>> {
        let Some(data) = self.read()? else {
            return Ok(Vec::new());
        };
        Ok(data
            .active()
            .map(|(_, p)| p.models.clone())
            .unwrap_or_default())
    }

    pub fn session(&self, model: &str) -> Result<Session> {
        let data = self.read()?.ok_or(LOGIN)?;
        let (_, p) = data.active()?;
        if !p.models.iter().any(|(slug, _)| slug == model) {
            return Err(
                "Choose a model from axio models --provider chatgpt or sign in again to refresh the list.",
            );
        }
        Ok(Session {
            store: self.clone(),
            client: p.client.clone(),
            model: model.to_owned(),
        })
    }

    /// Only fixed service URLs are used in production. Test substitution
    /// exists only inside unit tests, with loopback and fixture credentials.
    fn send(
        &self,
        runtime: &Runtime,
        cancel: &Cancel,
        url: &str,
        body: Option<String>,
        bearer: Option<&str>,
    ) -> Result<(u16, Vec<u8>)> {
        #[cfg(test)]
        let test_url = self.fixture.as_ref().map(|base| {
            format!(
                "{base}{}",
                url.strip_prefix(ISSUER)
                    .or_else(|| url.strip_prefix(RESOURCE))
                    .unwrap()
            )
        });
        #[cfg(test)]
        let url = test_url.as_deref().unwrap_or(url);
        let mut request = Request::new(if body.is_some() { "POST" } else { "GET" }, url)
            .and_then(|r| r.header("user-agent", USER_AGENT))
            .and_then(|r| r.header("accept", "application/json"))
            .map_err(|_| INVALID)?;
        #[cfg(test)]
        if self.fixture.is_some() {
            request = request.loopback();
        }
        if let Some(body) = body {
            request = request
                .header("content-type", "application/x-www-form-urlencoded")
                .map_err(|_| INVALID)?
                .body(body);
        }
        if let Some(token) = bearer {
            request = request
                .header("authorization", &format!("Bearer {token}"))
                .map_err(|_| INVALID)?;
        }
        let mut response = runtime.fetch(request, cancel).map_err(|_| NETWORK)?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().map_err(|_| NETWORK)? {
            if bytes.len() + chunk.len() > 1024 * 1024 {
                return Err(INVALID);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((response.status(), bytes))
    }

    fn get(
        &self,
        runtime: &Runtime,
        cancel: &Cancel,
        url: &str,
        bearer: Option<&str>,
    ) -> Result<Value> {
        let (status, body) = self.send(runtime, cancel, url, None, bearer)?;
        if status != 200 {
            return Err(NETWORK);
        }
        serde_json::from_slice(&body).map_err(|_| INVALID)
    }

    /// With no number reauthorize the active or sole registration. Number
    /// zero means register a new account, other numbers match auth list.
    pub fn login(
        &self,
        runtime: &Runtime,
        cancel: &Cancel,
        number: Option<usize>,
        open: impl FnOnce(&str) -> Result<()>,
    ) -> Result<usize> {
        let (host, revision, previous) = {
            let locked = self.begin_login(cancel, number)?;
            let data = &locked.data;
            let selected = match number {
                Some(0) => None,
                Some(n) => Some(n - 1),
                None if data.profiles.len() == 1 => Some(0),
                None if data.active.is_none() && !data.profiles.is_empty() => return Err(MISSING),
                None => data.active,
            };
            let previous = selected
                .map(|i| {
                    data.profiles
                        .get(i)
                        .map(|p| p.client.clone())
                        .ok_or(MISSING)
                })
                .transpose()?;
            (data.host.clone(), data.revision, previous)
        };
        let nonce = B64.encode(random::<32>()?);
        #[cfg(test)]
        let nonce = if self.fixture.is_some() {
            "fixture-nonce".to_owned()
        } else {
            nonce
        };
        let grant = oauth::authorize(&host, previous.as_deref(), cancel, nonce, open)?;
        // Never hold the account lock while the user is in the browser.
        let mut locked = self.lock(cancel)?;
        if locked.data.host != host || locked.data.revision != revision {
            return Err(CHANGED);
        }
        let body = oauth::form(&[
            ("grant_type", "authorization_code"),
            ("client_id", &grant.client),
            ("code", &grant.code),
            ("code_verifier", &grant.verifier),
            ("redirect_uri", &grant.redirect),
            ("resource", RESOURCE),
        ]);
        let (status, bytes) = self.send(runtime, cancel, TOKEN, Some(body), None)?;
        if status != 200 {
            return Err("ChatGPT did not complete sign-in. Start sign-in again.");
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        let tokens = tokens(&value, None)?;
        let jwks = self.get(runtime, cancel, JWKS, None)?;
        let subject = oauth::verify(
            value["id_token"].as_str().ok_or(INVALID)?,
            &jwks,
            &grant.client,
            Some(&grant.nonce),
        )?;
        let profiles = &mut locked.data.profiles;
        let existing = profiles.iter().position(|p| p.client == grant.client);
        if existing.is_some() != previous.is_some()
            || existing.is_some_and(|i| profiles[i].subject != subject)
        {
            return Err(CHANGED);
        }
        let value = self
            .get(
                runtime,
                cancel,
                "https://api.openai.com/v1/models",
                Some(&tokens.access),
            )
            .map_err(|_| MODELS)?;
        let mut models = Vec::new();
        for row in value["models"].as_array().ok_or(MODELS)? {
            if row["visibility"] != "list" {
                continue;
            }
            let slug = row["slug"]
                .as_str()
                .filter(|s| visible(s, 247))
                .ok_or(MODELS)?;
            let label = row["display_name"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                .unwrap_or(slug);
            models.push((slug.to_owned(), label.to_owned()));
        }
        if models.is_empty() {
            return Err(MODELS);
        }
        if cancel.is_cancelled() {
            return Err(CANCELLED);
        }
        let profile = Profile {
            client: grant.client,
            subject,
            grant: Some(tokens),
            models,
        };
        let index = match existing {
            Some(i) => {
                profiles[i] = profile;
                i
            }
            None => {
                profiles.push(profile);
                profiles.len() - 1
            }
        };
        locked.data.active = Some(index);
        locked.data.revision += 1;
        locked.save()?;
        Ok(index + 1)
    }

    pub fn logout(
        &self,
        runtime: &Runtime,
        cancel: &Cancel,
        number: Option<usize>,
    ) -> Result<bool> {
        if self.read()?.is_none() {
            return Err(LOGIN);
        }
        let mut locked = self.lock(cancel)?;
        let index = match number {
            Some(n) => n.checked_sub(1).ok_or(MISSING)?,
            None => locked.data.active.ok_or(LOGIN)?,
        };
        let p = locked.data.profiles.get_mut(index).ok_or(MISSING)?;
        let tokens = p.grant.take().ok_or(LOGIN)?;
        let confirmed = self
            .revoke(runtime, cancel, &p.client, &tokens.refresh)
            .unwrap_or(false);
        locked.clear(index)?;
        Ok(confirmed)
    }

    fn revoke(
        &self,
        runtime: &Runtime,
        cancel: &Cancel,
        client: &str,
        refresh: &str,
    ) -> Result<bool> {
        let discovery = self.get(
            runtime,
            cancel,
            "https://auth.openai.com/.well-known/openid-configuration",
            None,
        )?;
        let url = discovery["revocation_endpoint"].as_str().ok_or(INVALID)?;
        if discovery["issuer"] != ISSUER || !url.starts_with("https://auth.openai.com/") {
            return Err(INVALID);
        }
        let body = oauth::form(&[
            ("token", refresh),
            ("token_type_hint", "refresh_token"),
            ("client_id", client),
        ]);
        for attempt in 0..2 {
            if cancel.is_cancelled() {
                return Ok(false);
            }
            match self.send(runtime, cancel, url, Some(body.clone()), None) {
                Ok((200, _)) => return Ok(true),
                Ok((s, _)) if s < 500 => return Ok(false),
                _ if attempt == 0 => std::thread::sleep(Duration::from_millis(250)),
                _ => (),
            }
        }
        Ok(false)
    }
}

fn tokens(value: &Value, old: Option<&Tokens>) -> Result<Tokens> {
    let scope = match value.get("scope") {
        None => old.map(|t| t.scope.as_str()),
        Some(scope) => scope.as_str(),
    }
    .ok_or(GRANT)?;
    if !scope.split_ascii_whitespace().any(|s| s == PLAN) {
        return Err(GRANT);
    }
    if !value["token_type"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("bearer"))
    {
        return Err(INVALID);
    }
    let access = value["access_token"]
        .as_str()
        .filter(|s| visible(s, 16384))
        .ok_or(INVALID)?;
    let refresh = value["refresh_token"]
        .as_str()
        .or_else(|| old.map(|t| t.refresh.as_str()))
        .filter(|s| visible(s, 16384))
        .ok_or(INVALID)?;
    let seconds = value["expires_in"]
        .as_u64()
        .filter(|t| *t > 0)
        .ok_or(INVALID)?;
    Ok(Tokens {
        access: access.into(),
        refresh: refresh.into(),
        scope: scope.into(),
        expires: now()?.checked_add(seconds).ok_or(INVALID)?,
    })
}

impl Session {
    pub(super) fn access(
        &self,
        runtime: &Runtime,
        cancel: &Cancel,
        rejected: Option<&str>,
    ) -> Result<String> {
        let mut locked = self.store.lock(cancel)?;
        let (index, profile) = locked.data.active()?;
        if profile.client != self.client
            || !profile.models.iter().any(|(slug, _)| slug == &self.model)
        {
            return Err(CHANGED);
        }
        let current = profile.grant.as_ref().ok_or(LOGIN)?;
        if current.expires > now()? + 60 && rejected != Some(&current.access) {
            return Ok(current.access.clone());
        }
        let body = oauth::form(&[
            ("grant_type", "refresh_token"),
            ("client_id", &profile.client),
            ("refresh_token", &current.refresh),
            ("resource", RESOURCE),
        ]);
        let (status, body) = self.store.send(runtime, cancel, TOKEN, Some(body), None)?;
        let value: Value = serde_json::from_slice(&body).map_err(|_| NETWORK)?;
        if status != 200 {
            let code = value["error"]
                .as_str()
                .or_else(|| value["error"]["code"].as_str());
            if matches!(
                code,
                Some(
                    "invalid_grant"
                        | "invalid_refresh_token"
                        | "token_expired"
                        | "refresh_token_expired"
                        | "refresh_token_invalidated"
                        | "refresh_token_reused"
                )
            ) {
                locked.clear(index)?;
                return Err(LOGIN);
            }
            return Err(NETWORK);
        }
        if let Some(id) = value["id_token"].as_str() {
            let jwks = self.store.get(runtime, cancel, JWKS, None)?;
            if oauth::verify(id, &jwks, &profile.client, None)? != profile.subject {
                return Err(CHANGED);
            }
        }
        let next = match tokens(&value, Some(current)) {
            Err(GRANT) => {
                locked.clear(index)?;
                return Err(GRANT);
            }
            result => result?,
        };
        let access = next.access.clone();
        locked.data.profiles[index].grant = Some(next);
        locked.save()?;
        Ok(access)
    }

    pub(super) fn model(&self) -> &str {
        &self.model
    }

    #[cfg(test)]
    pub(super) fn fixture_url(&self) -> Option<String> {
        self.store
            .fixture
            .as_ref()
            .map(|base| format!("{base}/responses"))
    }
}

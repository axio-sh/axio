//! Loopback authorization code flow. Browser input can only supply a
//! one-time code and the issued client ID, never a network destination.
use super::*;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Instant;

const CALLBACK: &str = "The ChatGPT callback was invalid. Start sign-in again.";
const LISTEN: &str = "Could not listen on 127.0.0.1 for ChatGPT sign-in.";
const IDENTITY: &str = "Could not verify the ChatGPT identity. No account was changed.";
const REGISTER: &str = "dynamic_agent_client";
const PATH: &str = "/auth/callback";

fn escaped(value: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub(super) fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{k}={}", escaped(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn decode(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let a = (bytes.next()? as char).to_digit(16)?;
                let b = (bytes.next()? as char).to_digit(16)?;
                (a * 16 + b) as u8
            }
            b'+' => b' ',
            _ => b,
        });
    }
    String::from_utf8(out).ok()
}

fn callback(
    target: &str,
    state: &str,
    returning: Option<&str>,
) -> Option<Result<(String, String)>> {
    let (path, query) = target.split_once('?')?;
    if path != PATH {
        return None;
    }
    let mut fields = std::collections::HashMap::new();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=')?;
        if fields.insert(decode(key)?, decode(value)?).is_some() {
            return None;
        }
    }
    if fields.get("state")? != state {
        return None;
    }
    if fields.contains_key("error") {
        return Some(Err(
            "ChatGPT sign-in was declined or could not be completed.",
        ));
    }
    let id = match (returning, fields.remove("client_id")) {
        (Some(saved), Some(given)) if given != saved => return Some(Err(CALLBACK)),
        (Some(saved), _) => saved.to_owned(),
        (None, Some(given)) if given != REGISTER && visible(&given, 512) => given,
        _ => return Some(Err(CALLBACK)),
    };
    Some(
        fields
            .remove("code")
            .filter(|s| visible(s, 8192))
            .map(|code| (id, code))
            .ok_or(CALLBACK),
    )
}

fn target(tcp: &mut TcpStream, host: &str, cancel: &Cancel) -> Option<String> {
    tcp.set_nonblocking(false).ok()?;
    tcp.set_read_timeout(Some(Duration::from_millis(200)))
        .ok()?;
    tcp.set_write_timeout(Some(Duration::from_millis(200)))
        .ok()?;
    let mut buf = [0; 16384];
    let mut used = 0;
    let deadline = Instant::now() + Duration::from_secs(2);
    while !buf[..used].windows(4).any(|s| s == b"\r\n\r\n") {
        if cancel.is_cancelled() || Instant::now() >= deadline {
            return None;
        }
        let count = tcp.read(&mut buf[used..]).ok()?;
        if count == 0 {
            return None;
        }
        used += count;
    }
    let mut lines = std::str::from_utf8(&buf[..used]).ok()?.split("\r\n");
    let path = lines
        .next()?
        .strip_prefix("GET ")?
        .strip_suffix(" HTTP/1.1")?;
    let mut hosts = lines.take_while(|s| !s.is_empty()).filter_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host").then_some(value.trim())
    });
    (hosts.next() == Some(host) && hosts.next().is_none()).then(|| path.to_owned())
}

pub(super) struct Grant {
    pub client: String,
    pub code: String,
    pub redirect: String,
    pub verifier: String,
    pub nonce: String,
}

/// Clear the one-time query from the current history entry. The browser
/// has only delivered the callback. The terminal verifies the account.
fn return_page(tcp: &mut TcpStream, accepted: Option<bool>) {
    const CLEAR: &str = "history.replaceState(null, '', location.pathname)";
    let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(CLEAR));
    let (status, message) = match accepted {
        Some(true) => (
            "200 OK",
            "Check your terminal for the sign-in result. You can close this tab.",
        ),
        Some(false) => (
            "200 OK",
            "Sign-in did not finish. Check your terminal before trying again.",
        ),
        None => (
            "400 Bad Request",
            "This link does not match the pending sign-in. Use the original sign-in tab.",
        ),
    };
    let _ = write!(
        tcp,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'sha256-{hash}'; \
         style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\n\
         Connection: close\r\n\r\n\
         <!doctype html><html lang=en><meta charset=utf-8><title>Axio sign-in</title>\
         <script>{CLEAR}</script><meta name=viewport content=\"width=device-width, initial-scale=1\">\
         <style>html{{color-scheme:light dark}}body{{margin:0;min-height:100vh;display:grid;\
         place-items:center;font:1.1rem/1.5 system-ui,sans-serif}}main{{padding:2rem;max-width:24rem}}\
         h1{{font-size:1.8rem;letter-spacing:-.03em}}h1::before{{content:'› ';color:#0a9382}}</style>\
         <main><h1>Return to Axio</h1><p>{message}</p></main></html>"
    );
}

pub(super) fn authorize(
    host_id: &str,
    returning: Option<&str>,
    cancel: &Cancel,
    nonce: String,
    open: impl FnOnce(&str) -> Result<()>,
) -> Result<Grant> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| LISTEN)?;
    listener.set_nonblocking(true).map_err(|_| LISTEN)?;
    let host = listener.local_addr().map_err(|_| LISTEN)?.to_string();
    let redirect = format!("http://{host}{PATH}");
    let state = B64.encode(random::<32>()?);
    let verifier = B64.encode(random::<32>()?);
    let challenge = B64.encode(Sha256::digest(verifier.as_bytes()));
    let mut fields = vec![
        ("client_id", returning.unwrap_or(REGISTER)),
        ("ext_agent_host_id", host_id),
        ("response_type", "code"),
        ("redirect_uri", &redirect),
        (
            "scope",
            "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct",
        ),
        ("resource", RESOURCE),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ];
    if returning.is_none() {
        fields.push(("agent_name_hint", "Axio"));
    }
    if cancel.is_cancelled() {
        return Err(CANCELLED);
    }
    open(&format!(
        "{ISSUER}/api/accounts/authorize?{}",
        form(&fields)
    ))?;
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline {
        if cancel.is_cancelled() {
            return Err(CANCELLED);
        }
        let mut tcp = match listener.accept() {
            Ok((tcp, _)) => tcp,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(_) => return Err(LISTEN),
        };
        let result =
            target(&mut tcp, &host, cancel).and_then(|target| callback(&target, &state, returning));
        return_page(&mut tcp, result.as_ref().map(|result| result.is_ok()));
        if let Some(result) = result {
            let (client, code) = result?;
            return Ok(Grant {
                client,
                code,
                redirect,
                verifier,
                nonce,
            });
        }
    }
    Err("ChatGPT sign-in timed out. Start sign-in again.")
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: String,
    crit: Option<Value>,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: Value,
    azp: Option<String>,
    exp: u64,
    nbf: Option<u64>,
    nonce: Option<String>,
}

pub(super) fn verify(
    token: &str,
    jwks: &Value,
    client: &str,
    nonce: Option<&str>,
) -> Result<String> {
    let (signed, sig) = token.rsplit_once('.').ok_or(IDENTITY)?;
    let (header, payload) = signed.split_once('.').ok_or(IDENTITY)?;
    let decode = |v: &str| B64.decode(v).map_err(|_| IDENTITY);
    let h: Header = serde_json::from_slice(&decode(header)?).map_err(|_| IDENTITY)?;
    if h.alg != "RS256" || h.kid.is_empty() || h.crit.is_some() {
        return Err(IDENTITY);
    }
    let keys = jwks["keys"].as_array().ok_or(IDENTITY)?;
    let mut matches = keys.iter().filter(|key| key["kid"] == h.kid);
    let key = matches.next().ok_or(IDENTITY)?;
    if matches.next().is_some()
        || key["kty"] != "RSA"
        || key.get("alg").is_some_and(|v| v != "RS256")
        || key.get("use").is_some_and(|v| v != "sig")
    {
        return Err(IDENTITY);
    }
    RsaPublicKeyComponents {
        n: decode(key["n"].as_str().ok_or(IDENTITY)?)?,
        e: decode(key["e"].as_str().ok_or(IDENTITY)?)?,
    }
    .verify(
        &RSA_PKCS1_2048_8192_SHA256,
        signed.as_bytes(),
        &decode(sig)?,
    )
    .map_err(|_| IDENTITY)?;
    let claims: Claims = serde_json::from_slice(&decode(payload)?).map_err(|_| IDENTITY)?;
    let now = now()?;
    let audience = claims.aud == client
        || claims.aud.as_array().is_some_and(|a| {
            a.iter().any(|v| v == client) && (a.len() == 1 || claims.azp.as_deref() == Some(client))
        });
    if !audience
        || claims.azp.as_deref().is_some_and(|id| id != client)
        || claims.iss != ISSUER
        || claims.exp <= now
        || claims.nbf.is_some_and(|t| t > now)
        || nonce.is_some_and(|n| claims.nonce.as_deref() != Some(n))
        || !visible(&claims.sub, 512)
    {
        return Err(IDENTITY);
    }
    Ok(claims.sub)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_is_bound_to_the_attempt_and_registration() {
        let parse = |query: &str| {
            callback(
                &format!("/auth/callback?{query}"),
                "expected",
                Some("saved"),
            )
        };
        assert!(parse("state=wrong&code=unused").is_none());
        assert!(parse("state=expected&state=wrong&code=a").is_none());
        assert!(
            parse("state=expected&error=access_denied&code=a")
                .unwrap()
                .is_err()
        );
        assert!(
            parse("state=expected&client_id=other&code=a")
                .unwrap()
                .is_err()
        );
        assert!(parse("state=expected&code=a").unwrap().is_ok());
        assert!(
            callback(
                "/auth/callback?state=s&code=a&client_id=dynamic_agent_client",
                "s",
                None
            )
            .unwrap()
            .is_err()
        );
    }
}

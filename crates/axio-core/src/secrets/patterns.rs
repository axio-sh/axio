use std::ops::Range;

use super::{Kind, View};

const PROVIDERS: &[(&[u8], usize)] = &[
    (b"sk-ant-", 16),
    (b"sk-proj-", 16),
    (b"sk-", 16),
    (b"ghp_", 20),
    (b"gho_", 20),
    (b"ghu_", 20),
    (b"ghs_", 20),
    (b"ghr_", 20),
    (b"github_pat_", 20),
    (b"glpat-", 20),
    (b"xoxa-", 10),
    (b"xoxb-", 10),
    (b"xoxc-", 10),
    (b"xoxp-", 10),
    (b"xoxr-", 10),
    (b"xoxs-", 10),
    (b"AIza", 20),
    (b"hf_", 20),
    (b"sk_live_", 16),
    (b"rk_live_", 16),
    (b"npm_", 20),
];

pub(super) fn credential_at(view: &View<'_>, at: usize) -> Option<(Range<usize>, Kind)> {
    let bytes = view.text.as_bytes();
    let rest = &bytes[at..];
    if !word_byte(rest[0]) || at > 0 && word_byte(bytes[at - 1]) {
        return None;
    }
    if let Some(found) = assignment(view, at) {
        return Some(found);
    }
    if let Some(range) = url_userinfo(rest) {
        return Some((at + range.start..at + range.end, Kind::UrlCredentials));
    }
    if let Some(end) = provider(rest) {
        return Some((at..at + end, Kind::ApiKey));
    }
    if at >= 2 && bytes[at - 1] == b'.' && word_byte(bytes[at - 2]) {
        return None;
    }
    if let Some(end) = jwt(rest) {
        return Some((at..at + end, Kind::Jwt));
    }
    let end = 65;
    if let Some(key) = rest.get(..end)
        && key[32] == b'.'
        && key[..32].iter().all(u8::is_ascii_hexdigit)
        && key[33..].iter().all(u8::is_ascii_hexdigit)
        && !rest.get(end).is_some_and(|&b| word_byte(b))
    {
        return Some((at..at + end, Kind::ApiKey));
    }
    None
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn run(bytes: &[u8], allowed: fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|&&b| allowed(b)).count()
}

fn horizontal(bytes: &[u8]) -> usize {
    run(bytes, |b| matches!(b, b' ' | b'\t'))
}

fn after_break(bytes: &[u8]) -> Option<usize> {
    let before = horizontal(bytes);
    let width = match &bytes[before..] {
        [b'\r', b'\n', ..] => 2,
        [b'\n' | b'\r', ..] => 1,
        _ => return None,
    };
    let at = before + width;
    Some(at + horizontal(&bytes[at..]))
}

fn wrapped_prefix(bytes: &[u8], prefix: &[u8]) -> Option<usize> {
    let mut at = 0;
    for &expected in prefix {
        if at != 0 && bytes.get(at) != Some(&expected) {
            at += after_break(&bytes[at..])?;
        }
        if bytes.get(at) != Some(&expected) {
            return None;
        }
        at += 1;
    }
    Some(at)
}

/// Join a single line break at a time only when the following word looks like
/// another fragment. A complete key followed by a prose line stays separate.
fn wrapped_run(bytes: &[u8], allowed: fn(u8) -> bool) -> (usize, usize) {
    let mut end = run(bytes, allowed);
    let mut count = end;
    while let Some(gap) = after_break(&bytes[end..]) {
        let start = end + gap;
        let width = run(&bytes[start..], allowed);
        if width == 0 {
            break;
        }
        let fragment = &bytes[start..start + width];
        let indented = matches!(bytes[start - 1], b' ' | b'\t');
        let token_like = fragment
            .iter()
            .any(|&b| b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'+' | b'/'))
            || fragment.iter().all(|&b| b == fragment[0])
            || fragment.iter().all(u8::is_ascii_uppercase);
        if !(indented || width >= 6 && token_like)
            || matches!(bytes.get(start + width), Some(b'=' | b':'))
            || PROVIDERS
                .iter()
                .any(|&(prefix, min)| width >= prefix.len() + min && fragment.starts_with(prefix))
        {
            break;
        }
        end = start + width;
        count += width;
    }
    (end, count)
}

fn provider(bytes: &[u8]) -> Option<usize> {
    for &(prefix, min) in PROVIDERS {
        if bytes.first() != prefix.first() {
            continue;
        }
        if let Some(mut start) = wrapped_prefix(bytes, prefix) {
            if let Some(gap) = after_break(&bytes[start..]) {
                start += gap;
            }
            let (end, count) = wrapped_run(&bytes[start..], word_byte);
            return (count >= min).then_some(start + end);
        }
    }
    for prefix in [b"AKIA", b"ASIA"] {
        if bytes.first() != prefix.first() {
            continue;
        }
        if let Some(mut start) = wrapped_prefix(bytes, prefix) {
            if let Some(gap) = after_break(&bytes[start..]) {
                start += gap;
            }
            if let Some(end) = aws_id_end(&bytes[start..]) {
                return Some(start + end);
            }
        }
    }
    None
}

fn aws_id_end(bytes: &[u8]) -> Option<usize> {
    let (mut at, mut remaining) = (0, 16);
    while remaining > 0 {
        let end = bytes.len().min(at + remaining);
        let width = run(&bytes[at..end], |b| {
            b.is_ascii_digit() || b.is_ascii_uppercase()
        });
        if width == 0 {
            return None;
        }
        at += width;
        remaining -= width;
        if remaining > 0 {
            at += after_break(&bytes[at..])?;
            if bytes[at..].starts_with(b"AKIA") || bytes[at..].starts_with(b"ASIA") {
                return None;
            }
        }
    }
    (!bytes.get(at).is_some_and(|&b| word_byte(b))).then_some(at)
}

fn dot(bytes: &[u8], end: usize) -> Option<usize> {
    let mut at = end;
    if bytes.get(at) != Some(&b'.') {
        at += after_break(&bytes[at..])?;
    }
    if bytes.get(at) != Some(&b'.') {
        return None;
    }
    at += 1;
    Some(at)
}

fn jwt(bytes: &[u8]) -> Option<usize> {
    // Decode the bounded header before looking through a potentially large payload.
    let header_end = run(&bytes[..bytes.len().min(1025)], word_byte);
    if !(8..=1024).contains(&header_end) {
        return None;
    }
    let body = dot(bytes, header_end)?;
    let body_start = body + after_break(&bytes[body..]).unwrap_or_default();
    let header: serde_json::Value =
        serde_json::from_slice(&decode64(&bytes[..header_end], true)?).ok()?;
    let alg = header.get("alg")?.as_str()?;
    if alg.is_empty() {
        return None;
    }
    let (body_len, body_count) = wrapped_run(&bytes[body_start..], word_byte);
    if body_count < 2 || body_count % 4 == 1 {
        return None;
    }
    let signature = dot(bytes, body_start + body_len)?;
    let signature_start = if alg == "none" {
        signature
    } else {
        signature + after_break(&bytes[signature..]).unwrap_or_default()
    };
    let (signature_len, signature_count) = wrapped_run(&bytes[signature_start..], word_byte);
    if signature_count % 4 == 1 || signature_count == 0 && alg != "none" {
        return None;
    }
    let end = signature_start + signature_len;
    if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(|&b| word_byte(b)) {
        return None;
    }
    Some(end)
}

fn decode64(bytes: &[u8], url: bool) -> Option<Vec<u8>> {
    let mut data = bytes;
    if !url {
        let padding = bytes.iter().rev().take_while(|&&b| b == b'=').count();
        if padding > 2 || padding > 0 && !bytes.len().is_multiple_of(4) {
            return None;
        }
        data = &bytes[..bytes.len() - padding];
    }
    if data.len() % 4 == 1 {
        return None;
    }

    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let (mut bits, mut buffer) = (0, 0u32);
    for &b in data {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' if url => 62,
            b'_' if url => 63,
            b'+' if !url => 62,
            b'/' if !url => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    (buffer & ((1 << bits) - 1) == 0).then_some(out)
}

fn assignment(view: &View<'_>, start: usize) -> Option<(Range<usize>, Kind)> {
    let bytes = view.text.as_bytes();
    let width = run(&bytes[start..bytes.len().min(start + 129)], word_byte);
    if !(3..=128).contains(&width) {
        return None;
    }
    let mut at = start + width;
    let key = &bytes[start..at];
    if start > 0
        && matches!(bytes[start - 1], b'"' | b'\'')
        && bytes.get(at) == Some(&bytes[start - 1])
    {
        at += 1;
    }
    at += horizontal(&bytes[at..]);
    let colon = match bytes.get(at) {
        Some(b':') => true,
        Some(b'=') => false,
        _ => return None,
    };
    at += 1;
    at += horizontal(&bytes[at..]);
    if key.eq_ignore_ascii_case(b"authorization") {
        return authorization(&bytes[at..])
            .map(|(range, kind)| (at + range.start..at + range.end, kind));
    }
    if !assignment_key(key) {
        return None;
    }
    let name_start = if start > 0 && matches!(bytes[start - 1], b'"' | b'\'') {
        start - 1
    } else {
        start
    };
    let yaml = colon && yaml_field(&bytes[..name_start]);
    let (mut range, quoted) = match bytes.get(at)? {
        &quote @ (b'\'' | b'"' | b'`') => (quoted_value(view, at, quote), true),
        _ => {
            let end = unquoted_value(&view.text[at..], yaml);
            (at..at + end, false)
        }
    };
    let candidate = &bytes[range.start..];
    if let Some(end) = provider(candidate).or_else(|| jwt(candidate)) {
        range.end = range.end.max(range.start + end);
    }
    let value = &bytes[range.clone()];
    if value.is_empty()
        || value.iter().all(u8::is_ascii_whitespace)
        || !quoted
            && [b"null".as_slice(), b"none", b"true", b"false"]
                .iter()
                .any(|placeholder| value.eq_ignore_ascii_case(placeholder))
    {
        return None;
    }
    if !quoted && colon && !yaml && value.iter().all(u8::is_ascii_alphabetic) {
        let tail = &bytes[range.end..];
        let gap = horizontal(tail);
        if gap > 0 && tail.get(gap).is_some_and(u8::is_ascii_alphabetic) {
            return None;
        }
    }
    Some((range, Kind::Assignment))
}

fn assignment_key(key: &[u8]) -> bool {
    const NAMES: &[&[u8]] = &[
        b"password",
        b"passwd",
        b"pwd",
        b"secret",
        b"token",
        b"api_key",
        b"api-key",
        b"apikey",
        b"access_key",
        b"private_key",
        b"access_key_id",
        b"client_secret",
    ];
    const SUFFIXES: &[&[u8]] = &[
        b"_password",
        b"_passwd",
        b"_secret",
        b"_token",
        b"_api_key",
        b"_apikey",
        b"_access_key",
        b"_access_key_id",
        b"_private_key",
    ];
    const CAMEL: &[&[u8]] = &[
        b"Password",
        b"Secret",
        b"Token",
        b"ApiKey",
        b"PrivateKey",
        b"AccessKey",
    ];
    NAMES.iter().any(|name| key.eq_ignore_ascii_case(name))
        || SUFFIXES.iter().any(|suffix| {
            key.len() > suffix.len() && key[key.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        })
        || CAMEL.iter().any(|suffix| key.ends_with(suffix))
}

fn quoted_value(view: &View<'_>, open: usize, quote: u8) -> Range<usize> {
    let bytes = view.text.as_bytes();
    let count = if quote != b'`' && bytes[open..].starts_with(&[quote; 3]) {
        3
    } else {
        1
    };
    let start = open + count;
    let escaped_open = view.escaped(open);
    let mut at = start;
    while at < bytes.len() {
        if count == 1 && matches!(bytes[at], b'\r' | b'\n') && !view.escaped(at) {
            break;
        }
        if bytes[at..].starts_with(&[quote; 3][..count])
            && (quote != b'"' || view.escaped(at) == escaped_open)
        {
            break;
        }
        if bytes[at] == b'\\'
            && bytes.get(at + 1) == Some(&quote)
            && (quote != b'"' || escaped_open)
        {
            at += 1;
        }
        at += 1;
    }
    start..at
}

fn yaml_field(mut before: &[u8]) -> bool {
    while let [rest @ .., b' ' | b'\t'] = before {
        before = rest;
    }
    if let [rest @ .., b'-'] = before {
        before = rest;
        while let [rest @ .., b' ' | b'\t'] = before {
            before = rest;
        }
    }
    before.is_empty() || matches!(before.last(), Some(b'\n' | b'\r'))
}

fn unquoted_value(text: &str, yaml: bool) -> usize {
    if text.starts_with(['=', '&', '|', '$', '<', '>', '{', '[', '(', '\\', '#']) {
        return 0;
    }
    let mut previous = ' ';
    let end = text
        .char_indices()
        .find_map(|(at, ch)| {
            let stop = matches!(
                ch,
                ',' | ';' | ']' | '}' | ')' | '"' | '\'' | '`' | '\r' | '\n'
            ) || if yaml {
                ch == '#' && previous.is_whitespace()
            } else {
                ch.is_whitespace()
            };
            previous = ch;
            stop.then_some(at)
        })
        .unwrap_or(text.len());
    text[..end].trim_end().len()
}

fn authorization(bytes: &[u8]) -> Option<(Range<usize>, Kind)> {
    let open = usize::from(matches!(bytes.first(), Some(b'"' | b'\'' | b'`')));
    let split = open + run(&bytes[open..], |b| b.is_ascii_alphabetic());
    let scheme = &bytes[open..split];
    let gap = horizontal(&bytes[split..]);
    if gap == 0 {
        return None;
    }
    let start = split + gap;
    let rest = &bytes[start..];
    if scheme.eq_ignore_ascii_case(b"Bearer") || scheme.eq_ignore_ascii_case(b"Token") {
        if let Some(end) = jwt(rest) {
            return Some((start..start + end, Kind::Jwt));
        }
        if let Some(end) = provider(rest) {
            return Some((start..start + end, Kind::ApiKey));
        }
        let end = run(rest, |b| {
            word_byte(b) || matches!(b, b'.' | b'~' | b'+' | b'/' | b'=')
        });
        let token = &rest[..end];
        if token.len() >= 16
            && token.iter().any(|&b| !b.is_ascii_lowercase())
            && entropy(token) >= 3.5
        {
            return Some((start..start + end, Kind::Authorization));
        }
    } else if scheme.eq_ignore_ascii_case(b"Basic") {
        let end = run(rest, |b| {
            b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
        });
        let token = &rest[..end];
        if token.len() >= 8
            && entropy(token) >= 2.5
            && let Some(clear) = decode64(token, false)
            && let Some(colon) = clear.iter().position(|&b| b == b':')
            && colon + 1 < clear.len()
            && !clear.iter().any(u8::is_ascii_control)
        {
            return Some((start..start + end, Kind::Authorization));
        }
    }
    None
}

fn entropy(bytes: &[u8]) -> f64 {
    let mut counts = [0usize; 128];
    for &b in bytes {
        counts[b as usize] += 1;
    }
    counts
        .into_iter()
        .filter(|&count| count != 0)
        .map(|count| {
            let p = count as f64 / bytes.len() as f64;
            -p * p.log2()
        })
        .sum()
}

fn url_userinfo(bytes: &[u8]) -> Option<Range<usize>> {
    if !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let scheme = run(&bytes[..bytes.len().min(33)], |b| {
        b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')
    });
    let start = scheme + 3;
    let authority = bytes.get(scheme..)?.strip_prefix(b"://")?;
    let width = run(authority, |b| {
        !b.is_ascii_whitespace()
            && !matches!(
                b,
                b'/' | b'?' | b'#' | b'"' | b'\'' | b'`' | b'<' | b'>' | b'\\'
            )
    });
    let at = authority[..width].iter().rposition(|&b| b == b'@')?;
    (at > 0
        && authority
            .get(at + 1)
            .is_some_and(|&b| b.is_ascii_alphanumeric() || b == b'['))
    .then_some(start..start + at)
}

pub(super) fn pem_marker<'a>(bytes: &'a [u8], prefix: &[u8]) -> Option<(&'a [u8], usize)> {
    if !bytes.get(..prefix.len())?.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let tail = &bytes[prefix.len()..];
    let width = run(&tail[..tail.len().min(49)], |b| {
        b.is_ascii_alphanumeric() || b == b' '
    });
    if width == 0 || width > 48 || !tail[width..].starts_with(b"-----") {
        return None;
    }
    Some((&tail[..width], prefix.len() + width + 5))
}

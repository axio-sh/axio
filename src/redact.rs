//! Credential redaction for text Axio writes out of a session, such as an
//! export. Known credentials are removed by value, and a matcher removes
//! private-key blocks and common key and token shapes.

#[cfg(test)]
mod tests;

const MARK: &str = "[redacted]";
const KEY_MARK: &str = "[redacted private key]";
/// Shorter values are too likely to occur by chance to remove by value.
const SHORTEST_KNOWN: usize = 8;
/// Prefixes of common keys and tokens. A word that starts with one is
/// taken for a credential when it is long enough and mixes letters and
/// digits, which a key nearly always does and an ordinary word rarely.
const PREFIXES: [&str; 15] = [
    "sk-",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxa-",
    "xoxb-",
    "xoxp-",
    "xoxr-",
    "xoxs-",
    "AIza",
    "npm_",
];
const SHORTEST_TOKEN: usize = 20;

pub(crate) struct Redactor {
    /// Longest first, so a value that contains another goes whole.
    known: Vec<String>,
}

impl Redactor {
    pub(crate) fn new(known: impl IntoIterator<Item = String>) -> Redactor {
        let mut known: Vec<String> = known
            .into_iter()
            .filter(|value| value.trim().len() >= SHORTEST_KNOWN)
            .collect();
        known.sort_by_key(|value| std::cmp::Reverse(value.len()));
        known.dedup();
        Redactor { known }
    }

    /// Knows the value of every environment variable whose name marks a
    /// credential, such as `OPENAI_API_KEY` or `GITHUB_TOKEN`.
    pub(crate) fn from_environment(extra: Vec<String>) -> Redactor {
        let credential = |name: &str| {
            let name = name.to_ascii_uppercase();
            ["KEY", "TOKEN", "SECRET", "PASSWORD"]
                .iter()
                .any(|end| name == *end || name.ends_with(&format!("_{end}")))
        };
        Redactor::new(
            std::env::vars_os()
                .filter(|(name, _)| name.to_str().is_some_and(credential))
                .filter_map(|(_, value)| value.into_string().ok())
                .chain(extra),
        )
    }

    pub(crate) fn redact(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for value in &self.known {
            if text.contains(value.as_str()) {
                text = text.replace(value.as_str(), MARK);
            }
        }
        tokens(&private_keys(&text))
    }
}

/// Replaces each private-key block, from its `BEGIN` line to its `END`
/// line or, without one, the end of the text.
fn private_keys(text: &str) -> String {
    const BEGIN: &str = "-----BEGIN ";
    const END: &str = "-----END ";
    const DASHES: &str = "-----";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(BEGIN) {
        let after = &rest[start + BEGIN.len()..];
        let label = after
            .find(DASHES)
            .filter(|&end| after[..end].ends_with("PRIVATE KEY") && !after[..end].contains('\n'));
        let Some(label) = label else {
            out.push_str(&rest[..start + BEGIN.len()]);
            rest = after;
            continue;
        };
        out.push_str(&rest[..start]);
        out.push_str(KEY_MARK);
        let body = &after[label + DASHES.len()..];
        rest = body
            .find(END)
            .map(|end| &body[end + END.len()..])
            .and_then(|tail| tail.find(DASHES).map(|close| &tail[close + DASHES.len()..]))
            .unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// Replaces each word, a run of letters, digits, `-` and `_`, that has
/// the shape of a key or token.
fn tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if secret(word) {
            out.push_str(MARK);
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

fn secret(word: &str) -> bool {
    let aws = word.len() == 20
        && (word.starts_with("AKIA") || word.starts_with("ASIA"))
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    aws || PREFIXES.iter().any(|prefix| {
        word.len() >= SHORTEST_TOKEN
            && word.strip_prefix(prefix).is_some_and(|rest| {
                rest.bytes().any(|b| b.is_ascii_digit())
                    && rest.bytes().any(|b| b.is_ascii_alphabetic())
            })
    })
}

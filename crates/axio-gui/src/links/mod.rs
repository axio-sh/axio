//! `axio://` links as a reviewable intent.
//!
//! Parsing never sends a prompt and never reads the disk. A new-work link
//! is a draft the person sends later. The `t3code` scheme is refused
//! without being interpreted, so its own handler keeps it.
//!
//! ```text
//! axio://thread/<id>
//! axio://open?path=<absolute path>
//! axio://new?prompt=<text>[&project=<absolute path>][&model=<name>]
//! ```
//!
//! On `new`, `path` is accepted as another name for `project`. Setting
//! both is a duplicate. Scheme and host are ASCII case-insensitive.
//! Hosts are not percent-decoded. Components are decoded once.

mod percent;

use percent::{PercentError, percent_decode};
use std::collections::BTreeMap;
use std::path::Path;

/// The longest URL this parser will read, in bytes.
pub const MAX_URL_BYTES: usize = 8 * 1024;

/// The longest prompt a link may carry, in bytes, after decoding.
pub const MAX_PROMPT_BYTES: usize = 4 * 1024;

/// What a link asks the person to review. No variant sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    /// Open an existing thread. The id is one path segment.
    OpenThread { id: String },
    /// Open a project at an absolute path.
    OpenProject { path: String },
    /// Fill a draft. `sends` on this value is false.
    NewDraft {
        prompt: String,
        project: Option<String>,
        model: Option<String>,
    },
}

impl Intent {
    /// Whether applying this intent would send a prompt. It never does:
    /// a new-work link only fills a draft.
    #[must_use]
    pub fn sends(&self) -> bool {
        match self {
            Intent::OpenThread { .. } | Intent::OpenProject { .. } | Intent::NewDraft { .. } => {
                false
            }
        }
    }
}

/// A link the UI can refuse, with a sentence to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkError {
    pub kind: LinkErrorKind,
    pub message: String,
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LinkError {}

/// Why a link was refused. `message` on [`LinkError`] is the sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkErrorKind {
    /// The URL is over 8 KiB, or the prompt is over 4 KiB.
    Oversized,
    /// `t3code://`. The rest of the URL was not read.
    ForeignScheme,
    UnknownScheme,
    UnknownHost,
    UnknownParameter,
    DuplicateParameter,
    MissingParameter,
    /// The path is not absolute on this operating system.
    NotAbsolute,
    /// A `..` segment after percent-decoding.
    ParentSegment,
    /// NUL, another control character, or DEL.
    ForbiddenCharacter,
    InvalidEncoding,
    InvalidUtf8,
    Empty,
    /// A fragment, a user name, a bad pair, or a thread id that is not
    /// one segment.
    Malformed,
}

/// Parse one URL into an intent. This does not send, open, or resolve
/// the path on disk.
pub fn parse(url: &str) -> Result<Intent, LinkError> {
    if url.len() > MAX_URL_BYTES {
        return Err(error(
            LinkErrorKind::Oversized,
            "This link is longer than 8 KiB.",
        ));
    }
    reject_text(url)?;
    if url.contains('#') {
        return Err(error(LinkErrorKind::Malformed, "This link has a fragment."));
    }
    let Some((scheme, rest)) = split_scheme(url) else {
        return Err(error(
            LinkErrorKind::UnknownScheme,
            "This is not an axio link.",
        ));
    };
    if scheme.eq_ignore_ascii_case("t3code") {
        return Err(error(
            LinkErrorKind::ForeignScheme,
            "This link uses the t3code scheme. Open it with that handler.",
        ));
    }
    if !scheme.eq_ignore_ascii_case("axio") {
        return Err(error(
            LinkErrorKind::UnknownScheme,
            "This is not an axio link.",
        ));
    }
    let (hier, query) = match rest.split_once('?') {
        Some((hier, query)) => (hier, Some(query)),
        None => (rest, None),
    };
    let (host, path) = match hier.split_once('/') {
        Some((host, path)) => (host, path),
        None => (hier, ""),
    };
    if host.contains('@') {
        return Err(error(
            LinkErrorKind::Malformed,
            "This link has a user name.",
        ));
    }
    if host.is_empty() {
        return Err(error(
            LinkErrorKind::UnknownHost,
            "This link does not name an action.",
        ));
    }
    let host = host.to_ascii_lowercase();
    match host.as_str() {
        "thread" => parse_thread(path, query),
        "open" => parse_open(path, query),
        "new" => parse_new(path, query),
        _ => Err(error(
            LinkErrorKind::UnknownHost,
            format!("Axio does not open \"{host}\" links."),
        )),
    }
}

fn parse_thread(path: &str, query: Option<&str>) -> Result<Intent, LinkError> {
    if path.is_empty() {
        return Err(thread_id());
    }
    // Decode the whole segment so `%2F` and `%2e%2e` are visible as path
    // characters before the id is accepted.
    let id = decode_component(path)?;
    if has_parent(&id) {
        return Err(parent());
    }
    if id.is_empty() || id == "." {
        return Err(thread_id());
    }
    if id.contains('/') || id.contains('\\') {
        return Err(error(
            LinkErrorKind::Malformed,
            "A thread link takes a single id.",
        ));
    }
    if let Some(query) = query {
        let _ = query_map(query, &[])?;
        return Err(error(
            LinkErrorKind::UnknownParameter,
            "A thread link does not take parameters.",
        ));
    }
    Ok(Intent::OpenThread { id })
}

fn parse_open(path: &str, query: Option<&str>) -> Result<Intent, LinkError> {
    if !path.is_empty() {
        return Err(error(
            LinkErrorKind::Malformed,
            "An open link takes its path as a parameter.",
        ));
    }
    let map = query_map(query.unwrap_or(""), &["path"])?;
    let Some(path) = map.get("path") else {
        return Err(missing("path"));
    };
    check_path(path)?;
    Ok(Intent::OpenProject { path: path.clone() })
}

fn parse_new(path: &str, query: Option<&str>) -> Result<Intent, LinkError> {
    if !path.is_empty() {
        return Err(error(
            LinkErrorKind::Malformed,
            "A new-work link takes its fields as parameters.",
        ));
    }
    let mut map = query_map(query.unwrap_or(""), &["prompt", "project", "path", "model"])?;
    if map.contains_key("project") && map.contains_key("path") {
        return Err(error(
            LinkErrorKind::DuplicateParameter,
            "The parameters \"path\" and \"project\" both set a project.",
        ));
    }
    let Some(prompt) = map.remove("prompt") else {
        return Err(missing("prompt"));
    };
    if prompt.trim().is_empty() {
        return Err(error(LinkErrorKind::Empty, "The prompt is empty."));
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(error(
            LinkErrorKind::Oversized,
            "This prompt is longer than 4 KiB.",
        ));
    }
    let project = map.remove("project").or_else(|| map.remove("path"));
    if let Some(project) = &project {
        check_path(project)?;
    }
    let model = map.remove("model");
    if model
        .as_deref()
        .is_some_and(|model| model.trim().is_empty())
    {
        return Err(error(LinkErrorKind::Empty, "The model is empty."));
    }
    Ok(Intent::NewDraft {
        prompt,
        project,
        model,
    })
}

fn query_map(query: &str, allowed: &[&str]) -> Result<BTreeMap<String, String>, LinkError> {
    let mut map = BTreeMap::new();
    if query.is_empty() {
        return Ok(map);
    }
    for pair in query.split('&') {
        if pair.is_empty() {
            return Err(error(
                LinkErrorKind::Malformed,
                "This link has an empty parameter.",
            ));
        }
        let Some((key, value)) = pair.split_once('=') else {
            return Err(error(
                LinkErrorKind::Malformed,
                "A parameter needs a value.",
            ));
        };
        let key = decode_component(key)?;
        let value = decode_component(value)?;
        if !allowed.contains(&key.as_str()) {
            return Err(error(
                LinkErrorKind::UnknownParameter,
                format!("The parameter \"{key}\" is not part of this link."),
            ));
        }
        match map.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(value);
            }
            std::collections::btree_map::Entry::Occupied(entry) => {
                return Err(error(
                    LinkErrorKind::DuplicateParameter,
                    format!("The parameter \"{}\" is repeated.", entry.key()),
                ));
            }
        }
    }
    Ok(map)
}

fn decode_component(text: &str) -> Result<String, LinkError> {
    let decoded = percent_decode(text).map_err(|err| match err {
        PercentError::Truncated | PercentError::BadHex => error(
            LinkErrorKind::InvalidEncoding,
            "This link has invalid percent-encoding.",
        ),
        PercentError::InvalidUtf8 => {
            error(LinkErrorKind::InvalidUtf8, "This link is not valid text.")
        }
    })?;
    reject_text(&decoded)?;
    Ok(decoded)
}

fn check_path(path: &str) -> Result<(), LinkError> {
    if has_parent(path) {
        return Err(parent());
    }
    if path.is_empty() || !Path::new(path).is_absolute() {
        return Err(error(
            LinkErrorKind::NotAbsolute,
            "The path must be absolute.",
        ));
    }
    Ok(())
}

fn reject_text(text: &str) -> Result<(), LinkError> {
    if text.chars().any(|c| c.is_control()) {
        return Err(forbidden());
    }
    Ok(())
}

fn has_parent(path: &str) -> bool {
    path.split(['/', '\\']).any(|segment| segment == "..")
}

fn split_scheme(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once(':')?;
    let rest = rest.strip_prefix("//")?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.')
    {
        return None;
    }
    Some((scheme, rest))
}

fn forbidden() -> LinkError {
    error(
        LinkErrorKind::ForbiddenCharacter,
        "This link contains a control character.",
    )
}

fn parent() -> LinkError {
    error(
        LinkErrorKind::ParentSegment,
        "The path contains a \"..\" segment.",
    )
}

fn missing(name: &str) -> LinkError {
    error(
        LinkErrorKind::MissingParameter,
        format!("This link is missing \"{name}\"."),
    )
}

fn thread_id() -> LinkError {
    error(LinkErrorKind::Malformed, "A thread link needs an id.")
}

fn error(kind: LinkErrorKind, message: impl Into<String>) -> LinkError {
    LinkError {
        kind,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Case {
        url: &'static str,
        kind: LinkErrorKind,
        message: &'static str,
    }

    fn cases() -> &'static [Case] {
        &[
            Case {
                url: "",
                kind: LinkErrorKind::UnknownScheme,
                message: "This is not an axio link.",
            },
            Case {
                url: "http://example.com/a",
                kind: LinkErrorKind::UnknownScheme,
                message: "This is not an axio link.",
            },
            Case {
                url: "axio:",
                kind: LinkErrorKind::UnknownScheme,
                message: "This is not an axio link.",
            },
            Case {
                url: "ftp://files/a",
                kind: LinkErrorKind::UnknownScheme,
                message: "This is not an axio link.",
            },
            Case {
                url: "axio://",
                kind: LinkErrorKind::UnknownHost,
                message: "This link does not name an action.",
            },
            Case {
                url: "t3code://new?prompt=hi&send=1",
                kind: LinkErrorKind::ForeignScheme,
                message: "This link uses the t3code scheme. Open it with that handler.",
            },
            Case {
                url: "T3CODE://thread/../../etc",
                kind: LinkErrorKind::ForeignScheme,
                message: "This link uses the t3code scheme. Open it with that handler.",
            },
            Case {
                url: "axio://run?command=rm",
                kind: LinkErrorKind::UnknownHost,
                message: "Axio does not open \"run\" links.",
            },
            Case {
                url: "axio://thread",
                kind: LinkErrorKind::Malformed,
                message: "A thread link needs an id.",
            },
            Case {
                url: "axio://thread/",
                kind: LinkErrorKind::Malformed,
                message: "A thread link needs an id.",
            },
            Case {
                url: "axio://thread/.",
                kind: LinkErrorKind::Malformed,
                message: "A thread link needs an id.",
            },
            Case {
                url: "axio://thread/..",
                kind: LinkErrorKind::ParentSegment,
                message: "The path contains a \"..\" segment.",
            },
            Case {
                url: "axio://thread/%2e%2e",
                kind: LinkErrorKind::ParentSegment,
                message: "The path contains a \"..\" segment.",
            },
            Case {
                url: "axio://thread/%2E%2E",
                kind: LinkErrorKind::ParentSegment,
                message: "The path contains a \"..\" segment.",
            },
            Case {
                url: "axio://thread/%2e%2e%2fetc",
                kind: LinkErrorKind::ParentSegment,
                message: "The path contains a \"..\" segment.",
            },
            Case {
                url: "axio://thread/abc/extra",
                kind: LinkErrorKind::Malformed,
                message: "A thread link takes a single id.",
            },
            Case {
                url: "axio://thread/abc%00def",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://thread/abc%0a",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://thread/abc%1f",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://thread/abc%7f",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://thread/abc\n",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://thread/%FF",
                kind: LinkErrorKind::InvalidUtf8,
                message: "This link is not valid text.",
            },
            Case {
                url: "axio://thread/abc#frag",
                kind: LinkErrorKind::Malformed,
                message: "This link has a fragment.",
            },
            Case {
                url: "axio://user@thread/abc",
                kind: LinkErrorKind::Malformed,
                message: "This link has a user name.",
            },
            Case {
                url: "axio://thread/abc?send=1",
                kind: LinkErrorKind::UnknownParameter,
                message: "The parameter \"send\" is not part of this link.",
            },
            Case {
                url: "axio://open",
                kind: LinkErrorKind::MissingParameter,
                message: "This link is missing \"path\".",
            },
            Case {
                url: "axio://open?path",
                kind: LinkErrorKind::Malformed,
                message: "A parameter needs a value.",
            },
            Case {
                url: "axio://open?path=",
                kind: LinkErrorKind::NotAbsolute,
                message: "The path must be absolute.",
            },
            Case {
                url: "axio://open?path=relative/path",
                kind: LinkErrorKind::NotAbsolute,
                message: "The path must be absolute.",
            },
            Case {
                url: "axio://open?path=C:relative",
                kind: LinkErrorKind::NotAbsolute,
                message: "The path must be absolute.",
            },
            Case {
                url: "axio://open?path=work/../../etc",
                kind: LinkErrorKind::ParentSegment,
                message: "The path contains a \"..\" segment.",
            },
            Case {
                url: "axio://open?path=/work/../secret",
                kind: LinkErrorKind::ParentSegment,
                message: "The path contains a \"..\" segment.",
            },
            Case {
                url: "axio://open?path=%2Fwork%2F..%2Fsecret",
                kind: LinkErrorKind::ParentSegment,
                message: "The path contains a \"..\" segment.",
            },
            Case {
                url: "axio://open?path=/work/%00hidden",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://open?path=/work/demo&path=/other",
                kind: LinkErrorKind::DuplicateParameter,
                message: "The parameter \"path\" is repeated.",
            },
            Case {
                url: "axio://open?path=/work/demo&path=/work/demo",
                kind: LinkErrorKind::DuplicateParameter,
                message: "The parameter \"path\" is repeated.",
            },
            Case {
                url: "axio://open?path=%2",
                kind: LinkErrorKind::InvalidEncoding,
                message: "This link has invalid percent-encoding.",
            },
            Case {
                url: "axio://open?path=%ZZ",
                kind: LinkErrorKind::InvalidEncoding,
                message: "This link has invalid percent-encoding.",
            },
            Case {
                url: "axio://open?path=/work/demo&send=1",
                kind: LinkErrorKind::UnknownParameter,
                message: "The parameter \"send\" is not part of this link.",
            },
            Case {
                url: "axio://new",
                kind: LinkErrorKind::MissingParameter,
                message: "This link is missing \"prompt\".",
            },
            Case {
                url: "axio://new?prompt=",
                kind: LinkErrorKind::Empty,
                message: "The prompt is empty.",
            },
            Case {
                url: "axio://new?prompt=%20%20",
                kind: LinkErrorKind::Empty,
                message: "The prompt is empty.",
            },
            Case {
                url: "axio://new?prompt=hi%00there",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://new?prompt=hello%0d%0a",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://new?prompt=%E0%80%80",
                kind: LinkErrorKind::InvalidUtf8,
                message: "This link is not valid text.",
            },
            Case {
                url: "axio://new?prompt=hi&prompt=there",
                kind: LinkErrorKind::DuplicateParameter,
                message: "The parameter \"prompt\" is repeated.",
            },
            Case {
                url: "axio://new?prompt=a&pr%6fmpt=b",
                kind: LinkErrorKind::DuplicateParameter,
                message: "The parameter \"prompt\" is repeated.",
            },
            Case {
                url: "axio://new?prompt=hi&model=a&model=b",
                kind: LinkErrorKind::DuplicateParameter,
                message: "The parameter \"model\" is repeated.",
            },
            Case {
                url: "axio://new?prompt=hi&send=1",
                kind: LinkErrorKind::UnknownParameter,
                message: "The parameter \"send\" is not part of this link.",
            },
            Case {
                url: "axio://new?project=/work/demo",
                kind: LinkErrorKind::MissingParameter,
                message: "This link is missing \"prompt\".",
            },
            Case {
                url: "axio://new?prompt=hi&project=rel",
                kind: LinkErrorKind::NotAbsolute,
                message: "The path must be absolute.",
            },
            Case {
                url: "axio://new?prompt=hi&project=/work/../x",
                kind: LinkErrorKind::ParentSegment,
                message: "The path contains a \"..\" segment.",
            },
            Case {
                url: "axio://new?prompt=hi&path=/work/demo&project=/work/other",
                kind: LinkErrorKind::DuplicateParameter,
                message: "The parameters \"path\" and \"project\" both set a project.",
            },
            Case {
                url: "axio://new?prompt=hi&model=",
                kind: LinkErrorKind::Empty,
                message: "The model is empty.",
            },
            Case {
                url: "axio://new?prompt=hi&model=%00",
                kind: LinkErrorKind::ForbiddenCharacter,
                message: "This link contains a control character.",
            },
            Case {
                url: "axio://new?prompt=hi&&model=x",
                kind: LinkErrorKind::Malformed,
                message: "This link has an empty parameter.",
            },
            Case {
                url: "axio://open/extra?path=/work/demo",
                kind: LinkErrorKind::Malformed,
                message: "An open link takes its path as a parameter.",
            },
        ]
    }

    #[test]
    fn malformed_links_are_refused_with_a_sentence() {
        let table = cases();
        assert!(
            table.len() >= 25,
            "the malformed-link table has {} cases",
            table.len()
        );
        for case in table {
            let err = match parse(case.url) {
                Ok(intent) => panic!("{} produced an intent: {intent:?}", case.url),
                Err(err) => err,
            };
            assert_eq!(err.kind, case.kind, "{}", case.url);
            assert_eq!(err.message, case.message, "{}", case.url);
            assert_eq!(err.to_string(), case.message);
        }
    }

    fn absolute(parts: &[&str]) -> String {
        if cfg!(windows) {
            let mut path = String::from(r"C:");
            for part in parts {
                path.push('\\');
                path.push_str(part);
            }
            path
        } else {
            let mut path = String::new();
            for part in parts {
                path.push('/');
                path.push_str(part);
            }
            path
        }
    }

    #[test]
    fn a_new_link_is_a_draft_and_does_not_send() {
        let project = absolute(&["work", "demo"]);
        let url = format!("axio://new?prompt=Ship%20it&project={project}&model=demo");
        let intent = parse(&url).unwrap();
        assert!(!intent.sends());
        match intent {
            Intent::NewDraft {
                prompt,
                project: got,
                model,
            } => {
                assert_eq!(prompt, "Ship it");
                assert_eq!(got.as_deref(), Some(project.as_str()));
                assert_eq!(model.as_deref(), Some("demo"));
            }
            other => panic!("expected a draft, got {other:?}"),
        }
    }

    #[test]
    fn opening_a_thread_or_project_does_not_send() {
        let thread = parse("AXIO://ThReAd/Ab-1").unwrap();
        assert!(!thread.sends());
        assert_eq!(thread, Intent::OpenThread { id: "Ab-1".into() });
        let project = absolute(&["work", "demo"]);
        let opened = parse(&format!("axio://open?path={project}")).unwrap();
        assert!(!opened.sends());
        assert_eq!(opened, Intent::OpenProject { path: project });
    }

    #[test]
    fn path_is_another_name_for_the_draft_project() {
        let project = absolute(&["work", "demo"]);
        let intent = parse(&format!("axio://new?prompt=Hi&path={project}")).unwrap();
        assert_eq!(
            intent,
            Intent::NewDraft {
                prompt: "Hi".into(),
                project: Some(project),
                model: None,
            }
        );
    }

    #[test]
    fn prompt_text_can_contain_an_at_sign() {
        assert_eq!(
            parse("axio://new?prompt=Ask%20@someone").unwrap(),
            Intent::NewDraft {
                prompt: "Ask @someone".into(),
                project: None,
                model: None,
            }
        );
    }

    #[test]
    fn controls_in_a_hostname_or_parameter_are_refused() {
        for url in [
            "axio://ne\u{85}w?prompt=hi",
            "axio://new?prompt=hi&%00=value",
            "axio://new?prompt=hi&unknown=%C2%85",
        ] {
            assert_eq!(
                parse(url).unwrap_err().kind,
                LinkErrorKind::ForbiddenCharacter,
                "{url:?}"
            );
        }
    }

    #[test]
    fn prompt_only_draft_and_percent_decoding() {
        let intent = parse("axio://new?prompt=a+b%20caf%C3%A9").unwrap();
        assert_eq!(
            intent,
            Intent::NewDraft {
                prompt: "a+b café".into(),
                project: None,
                model: None,
            }
        );
        assert!(!intent.sends());
    }

    #[test]
    fn thread_id_is_decoded_once() {
        let intent = parse("axio://thread/caf%C3%A9").unwrap();
        assert_eq!(intent, Intent::OpenThread { id: "café".into() });
        // `%252e%252e` is the characters `%2e%2e`, not a parent segment.
        let literal = parse("axio://thread/%252e%252e").unwrap();
        assert_eq!(
            literal,
            Intent::OpenThread {
                id: "%2e%2e".into()
            }
        );
    }

    #[test]
    fn prompt_and_url_length_caps() {
        let ok = "a".repeat(MAX_PROMPT_BYTES);
        let intent = parse(&format!("axio://new?prompt={ok}")).unwrap();
        assert_eq!(
            intent,
            Intent::NewDraft {
                prompt: ok,
                project: None,
                model: None,
            }
        );
        let over = "a".repeat(MAX_PROMPT_BYTES + 1);
        let err = parse(&format!("axio://new?prompt={over}")).unwrap_err();
        assert_eq!(err.kind, LinkErrorKind::Oversized);
        assert_eq!(err.message, "This prompt is longer than 4 KiB.");

        let prefix = "axio://thread/";
        let id = "a".repeat(MAX_URL_BYTES - prefix.len());
        let url = format!("{prefix}{id}");
        assert_eq!(url.len(), MAX_URL_BYTES);
        assert_eq!(parse(&url).unwrap(), Intent::OpenThread { id });
        let err = parse(&format!("{url}b")).unwrap_err();
        assert_eq!(err.kind, LinkErrorKind::Oversized);
        assert_eq!(err.message, "This link is longer than 8 KiB.");
    }

    #[cfg(unix)]
    #[test]
    fn a_windows_drive_path_is_not_absolute_here() {
        let err = parse(r"axio://open?path=C:\work\demo").unwrap_err();
        assert_eq!(err.kind, LinkErrorKind::NotAbsolute);
    }

    #[cfg(windows)]
    #[test]
    fn a_posix_path_is_not_absolute_here() {
        let err = parse("axio://open?path=/work/demo").unwrap_err();
        assert_eq!(err.kind, LinkErrorKind::NotAbsolute);
    }
}

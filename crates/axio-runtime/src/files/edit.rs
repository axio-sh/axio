//! Plan every replacement against the same snapshot before building the result.
use super::{Arguments, Class, Ending, FILE_LIMIT, Failure, Value, fail, ledger, not_found, text};

pub(super) struct Edit<'a> {
    old: &'a str,
    new: &'a str,
    all: bool,
}

fn placeholder(line: &str) -> bool {
    let body = line.trim_matches(|c: char| c.is_whitespace() || "./*#…<>!-[]()".contains(c));
    [
        "rest of code",
        "rest of the code",
        "remaining code",
        "rest of file",
        "rest of the file",
        "existing code",
        "unchanged code",
        "rest unchanged",
        "rest of code unchanged",
        "rest of the code unchanged",
    ]
    .iter()
    .any(|phrase| body.eq_ignore_ascii_case(phrase))
}

fn parse_one(value: &serde_json::Map<String, Value>) -> Result<Edit<'_>, Failure> {
    let string = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| fail(Class::Invalid, format!("{key} must be a string")))
    };
    let old = string("old_text")?;
    let new = string("new_text")?;
    let all = match value.get("replace_all") {
        Some(Value::Bool(all)) => *all,
        None => false,
        _ => return Err(fail(Class::Invalid, "replace_all must be a boolean")),
    };
    if old.is_empty() {
        return Err(fail(Class::Invalid, "old_text is empty"));
    }
    if old == new {
        return Err(fail(Class::Invalid, "old_text and new_text are the same"));
    }
    if new.lines().any(placeholder) {
        return Err(fail(
            Class::Invalid,
            "replace the omission placeholder with complete text",
        ));
    }
    Ok(Edit { old, new, all })
}

fn numbered(i: usize, mut error: Failure) -> Failure {
    error.message = format!("edit {}: {}", i + 1, error.message);
    error
}

pub(super) fn parse(args: &Arguments) -> Result<Vec<Edit<'_>>, Failure> {
    let Some(edits) = args.0.get("edits") else {
        return Ok(vec![parse_one(&args.0)?]);
    };
    if ["old_text", "new_text", "replace_all"]
        .iter()
        .any(|key| args.0.contains_key(*key))
    {
        return Err(fail(
            Class::Invalid,
            "put each replacement inside edits or omit edits",
        ));
    }
    let Some(array) = edits.as_array().filter(|a| (1..=100).contains(&a.len())) else {
        return Err(fail(
            Class::Invalid,
            "edits must be an array of 1 to 100 replacements",
        ));
    };
    array
        .iter()
        .enumerate()
        .map(|(i, item)| {
            item.as_object()
                .ok_or_else(|| fail(Class::Invalid, "expected a replacement object"))
                .and_then(parse_one)
                .map_err(|e| numbered(i, e))
        })
        .collect()
}

pub(super) fn apply(shown: &str, body: &str, edits: &[Edit<'_>]) -> Result<String, Failure> {
    let default = Ending::of(body);
    let mut spans = Vec::new();
    let mut replacements = Vec::new();
    for (i, edit) in edits.iter().enumerate() {
        let mut old = edit.old;
        let converted;
        if old.contains('\n') && !body.contains(old) {
            converted = default.apply(old);
            old = &converted;
        }
        let mut found = text::find_all(body, old).peekable();
        let Some(first) = found.next() else {
            return Err(numbered(i, not_found(shown, body, old)));
        };
        if !edit.all && found.peek().is_some() {
            let mut lines = vec![text::line_at(body, first).to_string()];
            let mut count = 1;
            for at in found {
                count += 1;
                if count <= 10 {
                    lines.push(text::line_at(body, at).to_string());
                }
            }
            return Err(numbered(
                i,
                fail(
                    Class::SeveralMatches,
                    format!(
                        "old_text occurs {count} times in {shown} (lines {}); include more surrounding text or set replace_all",
                        lines.join(", ")
                    ),
                ),
            ));
        }
        let ending = if old.contains("\r\n") {
            Ending::Crlf
        } else if old.contains('\n') {
            Ending::Lf
        } else {
            default
        };
        replacements.push(ending.apply(edit.new));
        for start in std::iter::once(first).chain(found) {
            if spans.len() >= 100_000 {
                return Err(numbered(
                    i,
                    fail(Class::Invalid, "more than 100000 matches in one edit call"),
                ));
            }
            spans.push((start, start + old.len(), i));
        }
    }
    spans.sort_unstable();
    let mut cursor = 0;
    let mut after = String::new();
    let mut previous = 0;
    for (start, end, i) in spans {
        if start < cursor {
            return Err(fail(
                Class::Invalid,
                format!("edit {} and edit {} overlap", previous + 1, i + 1),
            ));
        }
        let size = after.len() + (start - cursor) + replacements[i].len();
        if size > FILE_LIMIT {
            return Err(ledger::too_large(shown, size as u64));
        }
        after.push_str(&body[cursor..start]);
        after.push_str(&replacements[i]);
        cursor = end;
        previous = i;
    }
    after.push_str(&body[cursor..]);
    if after == body {
        return Err(fail(
            Class::Invalid,
            "the replacements leave the file unchanged",
        ));
    }
    Ok(after)
}

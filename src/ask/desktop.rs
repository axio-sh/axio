//! Private duplex protocol for a single Desktop turn. Model text, tool
//! output and the prompt are data, never input to the decision reader.
use super::*;
use std::io::{BufRead, Read};
use std::path::Component;

fn frame(token: &StopToken, limit: usize) -> Option<Value> {
    let mut bytes = Vec::new();
    stdio::input(token)
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut bytes)
        .ok()?;
    if bytes.len() > limit || !bytes.ends_with(b"\n") {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn prompt(token: &StopToken) -> Result<String, (u8, &'static str)> {
    match frame(token, crate::MAX_PROMPT * 6 + 3) {
        Some(Value::String(prompt)) => check_prompt(prompt),
        _ => Err((2, "Expected a Desktop prompt.")),
    }
}

fn deny(reason: &str) -> Verdict {
    Verdict {
        decision: Decision::Deny,
        reason: reason.into(),
    }
}

#[path = "review_text.rs"]
mod review_text;
use review_text::visible;

fn local(files: &Files, raw: &str) -> bool {
    let path = Path::new(raw);
    visible(raw,false) && raw.len() <= 512 &&
    path.components().all(|part| matches!(part, Component::Normal(name) if !name.to_string_lossy().starts_with('.')))
        && files.locate(raw).is_ok_and(|resolved| files.root().join(path) == resolved)
}

// The hunk normalizes line breaks for display. Retain changes a reader
// otherwise could not distinguish, including the last trailing newline.
fn hunk(diff: files::ReviewDiff) -> String {
    use files::LineEnding::*;
    let mut rows = diff.text.split_inclusive('\n');
    let mut shown: String = rows.by_ref().take(3).collect();
    for (row, ending) in rows.zip(diff.endings) {
        shown.push_str(row);
        match ending {
            Lf => {}
            Crlf => shown.push_str("\\ CRLF\n"),
            Cr => shown.push_str("\\ CR\n"),
            Missing => shown.push_str("\\ No newline at end of file\n"),
        }
    }
    shown
}

pub(super) fn review(
    host: &mut Host<'_>,
    files: &Files,
    name: &str,
    arguments: &str,
    call_id: &str,
    verdict: Verdict,
) -> Result<Verdict, Stop> {
    let Some(last) = host.review else {
        return Ok(verdict);
    };
    if verdict.decision == Decision::Deny
        || !matches!(
            name,
            shell::NAME | files::WRITE | files::EDIT | background::NAME
        )
    {
        return Ok(verdict);
    }
    let args: Value = serde_json::from_str(arguments).unwrap_or_default();
    let path = args["path"].as_str().unwrap_or_default();
    let (target, text, before) = match name {
        background::NAME => return Ok(deny("Desktop does not control background processes")),
        shell::NAME => {
            let line = args["command"].as_str().unwrap_or_default();
            if !visible(line, false)
                || line.len() > 4096
                || !(args["background"].is_null() || args["background"] == false)
            {
                return Ok(deny(
                    "Desktop requires a visible, single-line foreground command",
                ));
            }
            ("", line.to_owned(), None)
        }
        files::WRITE | files::EDIT => {
            if !local(files, path) {
                return Ok(deny(
                    "Desktop requires a visible project-relative file path",
                ));
            }
            let Some(Ok((preview, diff))) = files.review_preview(name, arguments) else {
                return Ok(deny(
                    "Cannot preview this file change. Read the current file before editing it",
                ));
            };
            let text = diff.map_or_else(
                || {
                    if preview.before.is_none() {
                        "Create empty file".into()
                    } else {
                        "No content change".into()
                    }
                },
                hunk,
            );
            if text.len() > 32768 || !visible(&text, true) {
                return Ok(deny("This diff cannot be reviewed in full in Desktop"));
            }
            (path, text, Some(preview))
        }
        _ => return Ok(verdict),
    };
    let request = last + 1;
    host.review = Some(request);
    host.replied().map_err(|_| Stop::Output)?;
    host.out
        .line(
            &json!({"type":"desktop.review", "request":request, "call_id":call_id,
        "tool":name,"path":target,"preview":text}),
        )
        .map_err(|_| Stop::Output)?;
    let reply = frame(host.out.token, 128).ok_or(Stop::Input)?;
    if reply == json!({"request":request,"allow":false}) {
        return Ok(deny("Declined in Desktop"));
    }
    if reply != json!({"request":request,"allow":true}) {
        return Err(Stop::Input);
    }
    if let Some(expected) = before
        && (!local(files, path)
            || !matches!(files.preview(name, arguments), Some(Ok(current)) if current == expected))
    {
        return Ok(deny(
            "The file changed during review. Read it again before editing",
        ));
    }
    Ok(Verdict {
        decision: Decision::Allow,
        reason: "Approved once in Desktop".into(),
    })
}

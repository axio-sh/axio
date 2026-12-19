// Bound the wire format and the desktop's rendering work independently of
// the total log size. Redact complete messages before taking any slices.
use super::{Part, Store, chain, export_parts, json, output_redactor, report, write_stdout};
use axio_runtime::files::digest;

const MAX_PARTS: usize = 200;
const MAX_TEXT: usize = 128 * 1024;
const CHANGED: &str = "The saved chat changed. Reopen it to read the current history.";

struct Piece<'a> {
    kind: &'static str,
    text: &'a str,
    continued: bool,
    continues: bool,
}

impl Piece<'_> {
    fn json(&self) -> serde_json::Value {
        let mut part = json!({"kind":self.kind});
        if self.kind != "interrupted" {
            part["text"] = self.text.into();
        }
        if self.continued || self.continues {
            part["continued"] = self.continued.into();
            part["continues"] = self.continues.into();
        }
        part
    }
}

fn pieces(parts: &[Part]) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    for part in parts {
        let (kind, mut text) = match part {
            Part::Reply(text) => ("reply", text.trim_matches('\n')),
            Part::Question(text) => ("question", text.as_str()),
            Part::Interrupted => ("interrupted", ""),
        };
        let mut continued = false;
        while text.len() > MAX_TEXT {
            let cut = text.floor_char_boundary(MAX_TEXT);
            let split = text[..cut]
                .rfind('\n')
                .map(|n| n + 1)
                .filter(|&n| n >= MAX_TEXT * 3 / 4)
                .unwrap_or(cut);
            pieces.push(Piece {
                kind,
                text: &text[..split],
                continued,
                continues: true,
            });
            text = &text[split..];
            continued = true;
        }
        pieces.push(Piece {
            kind,
            text,
            continued,
            continues: false,
        });
    }
    pieces
}

// Pack from the end so the first screen gets the most recent full page.
fn ranges(parts: &[Piece<'_>]) -> Vec<std::ops::Range<usize>> {
    let mut pages = Vec::new();
    let mut end = parts.len();
    let mut bytes = 0;
    for (i, part) in parts.iter().enumerate().rev() {
        if end - i > MAX_PARTS || bytes + part.text.len() > MAX_TEXT {
            pages.push(i + 1..end);
            bytes = 0;
            end = i + 1;
        }
        bytes += part.text.len();
    }
    pages.push(0..end);
    pages.reverse();
    pages
}

fn snapshot(id: &str, created: u64, through: usize, pieces: &[Piece<'_>]) -> String {
    // Fixed-width content digests keep the token independent of any
    // reasoning, provider details or credentials removed by the exporter.
    let mut content = Vec::new();
    content.extend(digest(id.as_bytes()).0);
    content.extend(created.to_le_bytes());
    for piece in pieces {
        content.extend([piece.kind.as_bytes()[0], u8::from(piece.continued)]);
        content.extend(digest(piece.text.as_bytes()).0);
    }
    format!("{through}-{}", digest(&content))
}

fn recall(parts: &[Part]) -> Vec<&str> {
    let mut remaining = 64 * 1024;
    let mut recent = Vec::new();
    for part in parts.iter().rev() {
        let Part::Question(text) = part else { continue };
        if text.trim().is_empty() || recent.last() == Some(&text.as_str()) {
            continue;
        }
        if recent.len() == 64 || text.len() > remaining {
            break;
        }
        remaining -= text.len();
        recent.push(text.as_str());
    }
    recent.reverse();
    recent
}

pub(super) fn export(
    store: &Store,
    workspace: &str,
    id: &str,
    at: &str,
    expected: Option<&str>,
    query: Option<&str>,
    with_recall: bool,
) -> u8 {
    let Ok(listing) = store.session_page_matching(workspace, 0, 1, |s| s == id) else {
        return report(1, "Could not list saved chats.");
    };
    let Some(row) = listing.sessions.first() else {
        return report(2, "Use the exact session ID for this folder.");
    };
    if row.locked || row.damaged || row.format != axio_runtime::session::FORMAT {
        return report(1, "That saved chat is unavailable.");
    }
    let Ok(mut log) = store.read(id) else {
        return report(1, CHANGED);
    };
    if log.damage.is_some()
        || log.header.workspace != workspace
        || log.header.id != id
        || log.torn != 0
    {
        return report(1, CHANGED);
    }
    if let Some(token) = expected {
        let Some(through) = token
            .split_once('-')
            .and_then(|(n, _)| n.parse::<usize>().ok())
        else {
            return report(2, "Use the snapshot token from a previous page.");
        };
        // A resumed turn may append to the log. Keep the original endpoint
        // only while it still lies on the same active branch.
        if through != log.records.len()
            && (through == 0 || !chain(&log).iter().any(|r| r.seq == through as u64))
        {
            return report(1, CHANGED);
        }
        log.records.truncate(through);
    }
    let redactor = match output_redactor() {
        Ok(r) => r,
        Err(e) => return report(1, &e),
    };
    if redactor.redact(id) != id {
        return report(
            1,
            "A session ID requiring redaction cannot be used for paged export.",
        );
    }
    let parts = export_parts(&log, false, &redactor);
    let pieces = pieces(&parts);
    let revision = snapshot(id, log.header.created, log.records.len(), &pieces);
    if expected.is_some_and(|s| s != revision) {
        return report(1, CHANGED);
    }
    let pages = ranges(&pieces);
    let frame = |page: usize| {
        let entries: Vec<_> = pieces[pages[page].clone()]
            .iter()
            .map(Piece::json)
            .collect();
        json!({"version":1,"id":id,"damaged":false,"parts":entries,"snapshot":revision,
               "page":page+1,"pages":pages.len()})
    };
    if at == "all" {
        // One validated snapshot, one bounded frame at a time. A reader
        // must see every page in order and a successful exit before use.
        for index in 0..pages.len() {
            if write_stdout(&format!("{}\n", frame(index))) != 0 {
                return 1;
            }
        }
        return 0;
    }
    let page = if at == "latest" {
        query
            .and_then(|q| {
                let lower = q.to_lowercase();
                pages.iter().position(|range| {
                    pieces[range.clone()]
                        .iter()
                        .any(|p| p.kind == "question" && p.text.to_lowercase().contains(&lower))
                })
            })
            .unwrap_or(pages.len() - 1)
    } else {
        let Some(index) = at
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .filter(|&n| n < pages.len())
        else {
            return report(
                2,
                "Choose an existing page number starting at 1, or latest.",
            );
        };
        index
    };
    let mut data = frame(page);
    if with_recall {
        data["recall"] = json!(recall(&parts));
    }
    write_stdout(&format!("{data}\n"))
}

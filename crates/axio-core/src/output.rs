//! Tool output that is too long to hand over whole.

use std::path::PathBuf;

/// The most lines a tool result keeps.
pub const MAX_LINES: usize = 2000;
/// The most bytes a tool result keeps.
pub const MAX_BYTES: usize = 50 * 1024;

/// Long output keeps its first quarter and last three quarters of the budget,
/// where commands usually say what they ran and how they ended. The full text
/// goes to a log file the model can read.
pub fn shorten(text: &str) -> String {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= MAX_LINES && text.len() <= MAX_BYTES {
        return text.to_string();
    }
    let take = |iter: &mut dyn Iterator<Item = &&str>, max_lines: usize, max_bytes: usize| {
        let mut kept = 0;
        let mut bytes = 0;
        for line in iter {
            if kept == max_lines || bytes + line.len() + 1 > max_bytes {
                break;
            }
            bytes += line.len() + 1;
            kept += 1;
        }
        kept
    };
    let head = take(&mut lines.iter(), MAX_LINES / 4, MAX_BYTES / 4);
    let tail = take(
        &mut lines[head..].iter().rev(),
        MAX_LINES * 3 / 4,
        MAX_BYTES * 3 / 4,
    );
    let omitted = lines.len() - head - tail;
    let saved = save_output(text).map_or_else(
        |e| format!("the full output could not be saved: {e}"),
        |p| format!("full output: {}", p.display()),
    );
    format!(
        "{}\n[… {omitted} lines omitted; {saved} …]\n{}",
        lines[..head].join("\n"),
        lines[lines.len() - tail..].join("\n")
    )
}

/// Writes the full output to a log file and returns its path.
pub(crate) fn save_output(text: &str) -> std::io::Result<PathBuf> {
    let dir = crate::private::logs()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = dir.join(format!("output-{}-{stamp}.log", std::process::id()));
    crate::private::write(&path, text.as_bytes())?;
    Ok(path)
}

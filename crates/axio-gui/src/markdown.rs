#[derive(Debug, PartialEq, Eq)]
pub enum Block<'a> {
    Paragraph(&'a str),
    Heading(usize, &'a str),
    Quote(&'a str),
    List(&'a str, &'a str),
    Code(&'a str),
}

pub fn blocks(mut text: &str) -> Vec<Block<'_>> {
    let mut out = Vec::new();
    while !text.is_empty() {
        let (line, rest) = line_and_rest(text);
        if let Some((mark, width)) = fence(line) {
            let mut remaining = rest;
            while !remaining.is_empty() {
                let (line, rest) = line_and_rest(remaining);
                let trimmed = line.trim();
                if trimmed.len() >= width && trimmed.bytes().all(|byte| byte == mark) {
                    break;
                }
                remaining = rest;
            }
            out.push(Block::Code(&rest[..rest.len() - remaining.len()]));
            text = line_and_rest(remaining).1;
        } else if let Some(block) = special(line) {
            out.push(block);
            text = rest;
        } else if line.trim().is_empty() {
            text = rest;
        } else {
            let mut remaining = rest;
            while !remaining.is_empty() {
                let (line, rest) = line_and_rest(remaining);
                if line.trim().is_empty() || fence(line).is_some() || special(line).is_some() {
                    break;
                }
                remaining = rest;
            }
            out.push(Block::Paragraph(
                text[..text.len() - remaining.len()].trim_end_matches('\n'),
            ));
            text = remaining;
        }
    }
    out
}

fn line_and_rest(text: &str) -> (&str, &str) {
    let (line, rest) = text.split_once('\n').unwrap_or((text, ""));
    (line.trim_end_matches('\r'), rest)
}

fn fence(line: &str) -> Option<(u8, usize)> {
    let line = line.trim_start();
    let mark = *line.as_bytes().first()?;
    if !matches!(mark, b'`' | b'~') {
        return None;
    }
    let width = line.bytes().take_while(|byte| *byte == mark).count();
    (width >= 3).then_some((mark, width))
}

fn special(line: &str) -> Option<Block<'_>> {
    let line = line.trim_start();
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if (1..=6).contains(&hashes)
        && let Some(heading) = line[hashes..].strip_prefix(' ')
    {
        return Some(Block::Heading(hashes, heading));
    }
    if let Some(quote) = line.strip_prefix('>') {
        return Some(Block::Quote(quote.strip_prefix(' ').unwrap_or(quote)));
    }
    let (marker, item) = line.split_once(' ')?;
    if matches!(marker, "-" | "*" | "+") {
        return Some(Block::List("•", item));
    }
    let number = marker
        .strip_suffix('.')
        .or_else(|| marker.strip_suffix(')'))?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
        .then_some(Block::List(marker, item))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Strong,
    Emphasis,
    Code,
    Link,
}

/// Incomplete spans are shown as text until their closing delimiter arrives.
pub fn spans(text: &str) -> Vec<(&str, Style)> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut at = 0;
    while let Some(next) = text[at..].find(['`', '*', '_', '[', '\\']) {
        let start = at + next;
        let tail = &text[start..];
        if let Some(escaped) = tail.strip_prefix('\\') {
            at = start + 1 + escaped.chars().next().map_or(0, char::len_utf8);
            continue;
        }
        let matched = if let Some(link) = tail.strip_prefix('[') {
            link.split_once("](").and_then(|(label, rest)| {
                rest.split_once(')')
                    .map(|(url, _)| (label, Style::Link, label.len() + url.len() + 4))
            })
        } else {
            let marker = tail.as_bytes()[0];
            let width = tail.bytes().take_while(|b| *b == marker).count();
            let delimiter = &tail[..width];
            tail[width..].find(delimiter).and_then(|end| {
                let body = &tail[width..width + end];
                let style = match (marker, width) {
                    (b'`', _) => Style::Code,
                    (_, 2) => Style::Strong,
                    _ => Style::Emphasis,
                };
                (!body.is_empty() && !body.starts_with(char::is_whitespace)).then_some((
                    body,
                    style,
                    end + 2 * width,
                ))
            })
        };
        match matched {
            Some((body, style, used)) => {
                if from < start {
                    out.push((&text[from..start], Style::Plain));
                }
                out.push((body, style));
                if style == Style::Link {
                    // Render the destination as text. Parsing a reply has no side effects.
                    out.push((&tail[body.len() + 2..used], Style::Plain));
                }
                at = start + used;
                from = at;
            }
            None => {
                let marker = tail.as_bytes()[0];
                at = start + tail.bytes().take_while(|b| *b == marker).count();
            }
        }
    }
    if from < text.len() {
        out.push((&text[from..], Style::Plain));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_blocks_keep_code_literal_and_render_incomplete_fences() {
        assert_eq!(
            blocks("# Heading\n\n> Quoted\n- Item\n2. Next\n\n```rust\n*x*\n"),
            [
                Block::Heading(1, "Heading"),
                Block::Quote("Quoted"),
                Block::List("•", "Item"),
                Block::List("2.", "Next"),
                Block::Code("*x*\n"),
            ]
        );
    }

    #[test]
    fn inline_spans_handle_unicode_and_stream_boundaries() {
        assert_eq!(
            spans("A **café** with *tea*, `x_y`, and **more"),
            [
                ("A ", Style::Plain),
                ("café", Style::Strong),
                (" with ", Style::Plain),
                ("tea", Style::Emphasis),
                (", ", Style::Plain),
                ("x_y", Style::Code),
                (", and **more", Style::Plain),
            ]
        );
    }
}

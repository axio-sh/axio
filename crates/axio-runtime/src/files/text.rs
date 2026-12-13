//! Text handling shared by the tools: decoding, lines, line endings,
//! matching and the closest text to a miss.

const BOM: &str = "\u{feff}";

/// Splits a leading UTF-8 byte-order mark from UTF-8 text without NUL
/// bytes, or says why the bytes are not such text.
pub fn decode(bytes: &[u8]) -> Result<(bool, &str), &'static str> {
    if bytes.contains(&0) {
        return Err("contains NUL bytes");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "is not valid UTF-8")?;
    Ok(match text.strip_prefix(BOM) {
        Some(body) => (true, body),
        None => (false, text),
    })
}

pub fn with_bom(bom: bool, body: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(body.len() + 3);
    if bom {
        bytes.extend_from_slice(BOM.as_bytes());
    }
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

/// Lines without their endings. A final line without an ending counts.
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('\n').map(strip_ending)
}

pub fn strip_ending(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ending {
    Lf,
    Crlf,
}

impl Ending {
    /// The ending most lines of `text` use; LF on a tie or with none.
    pub fn of(text: &str) -> Ending {
        let all = text.matches('\n').count();
        let crlf = text.matches("\r\n").count();
        if crlf * 2 > all {
            Ending::Crlf
        } else {
            Ending::Lf
        }
    }

    /// `text` with every line ending made this one.
    pub fn apply(self, text: &str) -> String {
        let lf = text.replace("\r\n", "\n");
        match self {
            Ending::Lf => lf,
            Ending::Crlf => lf.replace('\n', "\r\n"),
        }
    }
}

/// The start of every occurrence of `needle`, overlapping ones included.
pub fn find_all(haystack: &str, needle: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = haystack[from..].find(needle) {
        let start = from + at;
        found.push(start);
        let step = haystack[start..].chars().next().map_or(1, char::len_utf8);
        from = start + step;
    }
    found
}

/// The 1-based line that holds byte `at`.
pub fn line_at(text: &str, at: usize) -> usize {
    text.as_bytes()[..at]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

/// Bounds the work of a closest-text search, in line bytes compared.
const CLOSEST_WORK: usize = 16 << 20;
const CLOSEST_LINES: usize = 40;

/// The run of lines most like `needle`, as its first and last line
/// numbers and its text, or `None` when nothing is close enough or the
/// file is too large to search.
pub fn closest(text: &str, needle: &str) -> Option<(usize, usize, String)> {
    let have: Vec<&str> = lines(text).collect();
    let want: Vec<Vec<u16>> = lines(needle).map(pairs).collect();
    let span = want.len();
    let counted = want.iter().filter(|pairs| !pairs.is_empty()).count();
    if have.is_empty() || counted == 0 || text.len().saturating_mul(span) > CLOSEST_WORK {
        return None;
    }
    let mut best = (0.0, 0);
    let mut scores = vec![0.0; have.len()];
    for (offset, wanted) in want.iter().enumerate() {
        if wanted.is_empty() {
            continue;
        }
        // Each line is scored against each line of the needle once.
        for (index, line) in have.iter().enumerate().skip(offset) {
            scores[index - offset] += dice(&pairs(line), wanted);
        }
    }
    for (start, &score) in scores
        .iter()
        .enumerate()
        .take(have.len().saturating_sub(span) + 1)
    {
        if score > best.0 {
            best = (score, start);
        }
    }
    // Below a third of a match per line, the text is not worth showing.
    if best.0 * 3.0 < counted as f64 {
        return None;
    }
    let start = best.1;
    let end = (start + span).min(have.len()).min(start + CLOSEST_LINES);
    Some((start + 1, end, have[start..end].join("\n")))
}

/// Sorted byte pairs of a line without its indentation and trailing space.
fn pairs(line: &str) -> Vec<u16> {
    let bytes = line.trim().as_bytes();
    let mut pairs: Vec<u16> = bytes
        .windows(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    if pairs.is_empty() && !bytes.is_empty() {
        pairs.push(u16::from(bytes[0]));
    }
    pairs.sort_unstable();
    pairs
}

/// The Sørensen–Dice coefficient of two sorted pair lists.
fn dice(a: &[u16], b: &[u16]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (mut i, mut j, mut shared) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    (2 * shared) as f64 / (a.len() + b.len()) as f64
}

/// Cuts `text` to at most `limit` bytes on a character boundary.
pub fn cut(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

//! Only an explicit local command may request a terminal clipboard write.
use std::io::{self, Write};

const LIMIT: usize = 48 * 1024;

#[derive(Default)]
pub(super) struct Answer {
    text: String,
    overflow: bool,
}

impl Answer {
    pub(super) fn preview(&self) -> &str {
        if self.overflow {
            "Reply too large for preview. Use scrollback."
        } else {
            &self.text
        }
    }
    pub(super) fn append(&mut self, delta: &str) {
        if self.overflow {
            return;
        }
        if delta.len() > LIMIT - self.text.len() {
            self.overflow = true;
            self.text.clear();
        } else {
            self.text.push_str(delta);
        }
    }

    fn clean(&self) -> Result<String, &'static str> {
        if self.overflow {
            return Err("Reply too large for terminal copy. Select it in scrollback.");
        }
        let clean = axio_term::sanitize(&self.text);
        if clean.is_empty() {
            return Err("No completed reply to copy.");
        }
        Ok(clean)
    }

    pub(super) fn blocks(&self) -> Result<Vec<(usize, String)>, &'static str> {
        let clean = self.clean()?;
        let blocks: Vec<_> = axio_term::code_blocks(&clean)
            .enumerate()
            .filter(|(_, block)| !block.is_empty())
            .map(|(i, block)| {
                let preview = block
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or("(whitespace)")
                    .replace('\t', "    ");
                (i + 1, preview)
            })
            .collect();
        if blocks.is_empty() {
            return Err("No complete code blocks to copy.");
        }
        Ok(blocks)
    }

    pub(super) fn copy(&self, arg: &str, out: &mut impl Write) -> Result<(), &'static str> {
        let clean = self.clean()?;
        let selected = if arg.is_empty() {
            clean.as_str()
        } else {
            let n = arg
                .parse::<usize>()
                .map_err(|_| "Use /copy, /copy code or /copy N.")?;
            axio_term::code_block(&clean, n)
                .filter(|s| !s.is_empty())
                .ok_or("No such code block in this reply.")?
        };
        request(selected.as_bytes(), out).map_err(|_| "Could not send the clipboard request.")
    }
}

fn request(bytes: &[u8], out: &mut impl Write) -> io::Result<()> {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut seq = Vec::with_capacity(10 + bytes.len().div_ceil(3) * 4);
    seq.extend_from_slice(b"\x1b]52;c;");
    for chunk in bytes.chunks(3) {
        let mut triple = [0; 4];
        triple[1..=chunk.len()].copy_from_slice(chunk);
        let value = u32::from_be_bytes(triple);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            seq.push(if i > chunk.len() {
                b'='
            } else {
                DIGITS[((value >> shift) & 63) as usize]
            });
        }
    }
    seq.extend_from_slice(b"\x1b\\");
    out.write_all(&seq)?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_only_complete_blocks_and_strip_terminal_controls() {
        let mut answer = Answer::default();
        answer.append("~~~rs\nA\x1b]52;c;");
        answer.append("AA==\x07\n~~~\n~~~\nunfinished");
        let mut out = Vec::new();
        assert!(answer.copy("2", &mut out).is_err());
        assert!(out.is_empty());
        answer.copy("1", &mut out).unwrap();
        assert_eq!(out, b"\x1b]52;c;QQo=\x1b\\");
        answer.append(&"x".repeat(LIMIT));
        assert!(answer.copy("", &mut out).is_err());
        assert_eq!(out, b"\x1b]52;c;QQo=\x1b\\");
    }

    #[test]
    fn padding_is_exact() {
        for (raw, encoded) in [
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("界", "55WM"),
        ] {
            let mut out = Vec::new();
            request(raw.as_bytes(), &mut out).unwrap();
            assert_eq!(out, format!("\x1b]52;c;{encoded}\x1b\\").as_bytes());
        }
    }
}

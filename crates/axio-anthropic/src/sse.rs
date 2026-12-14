use super::Error;

const FRAME_LIMIT: usize = 256 * 1024;

#[derive(Default)]
pub(super) struct Frame {
    size: usize,
    started: bool,
    after_cr: bool,
    line: Vec<u8>,
    event: String,
    data: String,
}

impl Frame {
    pub(super) fn push(&mut self, byte: u8) -> Result<Option<(&str, &str)>, Error> {
        let paired_lf = self.after_cr && byte == b'\n';
        self.after_cr = byte == b'\r';
        if self.size == 0 {
            // A blank CR dispatches immediately. Its optional LF counts only
            // toward the body limit, never against the next frame.
            if paired_lf {
                return Ok(None);
            }
            self.event.clear();
            self.data.clear();
        }

        // Each saved field fits in its wire line, including the joined LF.
        if self.size == FRAME_LIMIT {
            return Err(Error::Limit);
        }
        self.size += 1;
        if paired_lf {
            return Ok(None);
        }
        if !matches!(byte, b'\r' | b'\n') {
            self.line.push(byte);
            return Ok(None);
        }

        let mut line = std::str::from_utf8(&self.line).map_err(|_| Error::Protocol)?;
        if !self.started {
            self.started = true;
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        if line.is_empty() {
            self.line.clear();
            self.size = 0;
            return Ok(self
                .data
                .strip_suffix('\n')
                .map(|data| (self.event.as_str(), data)));
        }

        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => {
                self.event.clear();
                self.event.push_str(value);
            }
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            _ => {}
        }
        self.line.clear();
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_only_at_blank_lines_and_resets_fields() {
        let mut frame = Frame::default();
        let input = "\u{feff}event: delta\r\n: ping\rdata:  雪 \ndata\r\ndata:\tx:y\r\n";
        for byte in input.bytes() {
            assert!(frame.push(byte).unwrap().is_none());
        }
        assert_eq!(frame.push(b'\r').unwrap(), Some(("delta", " 雪 \n\n\tx:y")));
        for &byte in b"\ndata:\r" {
            assert!(frame.push(byte).unwrap().is_none());
        }
        assert_eq!(frame.push(b'\r').unwrap(), Some(("", "")));
    }

    #[test]
    fn ignores_comments_and_unknown_fields_but_only_strips_one_initial_bom() {
        let mut frame = Frame::default();
        for byte in ": keepalive\n\n\u{feff}data: ignored\n\nid: 1\ndata: ok\n".bytes() {
            assert!(frame.push(byte).unwrap().is_none());
        }
        assert_eq!(frame.push(b'\n').unwrap(), Some(("", "ok")));
    }

    #[test]
    fn validates_utf8_even_in_ignored_lines() {
        for line in [b": \xff\n".as_slice(), b"data: \xe2\x82\n"] {
            let mut frame = Frame::default();
            let result = line.iter().try_for_each(|&b| frame.push(b).map(|_| ()));
            assert!(matches!(result, Err(Error::Protocol)));
        }
    }

    #[test]
    fn optional_lf_after_dispatch_is_outside_both_frames() {
        let mut frame = Frame::default();
        for _ in 0..2 {
            let fields = b"\rdata: x\r";
            assert!(frame.push(b':').unwrap().is_none());
            for _ in 0..FRAME_LIMIT - fields.len() - 2 {
                assert!(frame.push(b' ').unwrap().is_none());
            }
            for &byte in fields {
                assert!(frame.push(byte).unwrap().is_none());
            }
            assert_eq!(frame.push(b'\r').unwrap(), Some(("", "x")));
            assert!(frame.push(b'\n').unwrap().is_none());
        }
    }

    #[test]
    fn counts_ignored_bytes_and_delimiters_against_the_frame_limit() {
        const LIMIT: usize = 256 * 1024;
        let mut frame = Frame::default();
        for size in [LIMIT, LIMIT + 1] {
            let fields = b"\r\ndata: x\n";
            assert!(frame.push(b':').unwrap().is_none());
            for _ in 0..size - fields.len() - 2 {
                assert!(frame.push(b' ').unwrap().is_none());
            }
            for &byte in fields {
                assert!(frame.push(byte).unwrap().is_none());
            }
            let result = frame.push(b'\n');
            if size == LIMIT {
                assert_eq!(result.unwrap(), Some(("", "x")));
            } else {
                assert!(matches!(result, Err(Error::Limit)));
            }
        }
    }
}

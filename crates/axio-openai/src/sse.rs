use super::Error;

#[derive(Default)]
pub(super) struct Frame {}

impl Frame {
    pub(super) fn push(&mut self, _byte: u8) -> Result<Option<(&str, &str)>, Error> {
        todo!()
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

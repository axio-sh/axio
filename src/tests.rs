use super::{MAX_PROMPT, read_prompt, write_fragment};
use std::io::{self, BufReader, Write};

#[test]
fn prompt_is_one_bounded_line_of_utf8() {
    for ending in ["", "\n", "\r\n"] {
        let line = "é".repeat(MAX_PROMPT / 2);
        let input = format!("{line}{ending}");
        let chunked = BufReader::with_capacity(7, input.as_bytes());
        assert_eq!(read_prompt(chunked).unwrap(), line);
    }
    assert_eq!(read_prompt(&b"  one  \ntwo"[..]).unwrap(), "  one  ");
    for input in [b"".as_slice(), b" \t\r\n", b"\xff", b"\xe2\x82"] {
        assert_eq!(read_prompt(input).unwrap_err().0, 2);
    }
}

#[test]
fn oversize_input_is_rejected_without_reading_to_eof() {
    let input = vec![b'x'; MAX_PROMPT * 2];
    let mut remaining = input.as_slice();
    assert_eq!(read_prompt(&mut remaining).unwrap_err().0, 2);
    assert_eq!(remaining.len(), MAX_PROMPT - 1);

    let mut line = vec![b'x'; MAX_PROMPT];
    line.extend_from_slice(b"\r");
    assert_eq!(read_prompt(line.as_slice()).unwrap_err().0, 2);
    line.extend_from_slice(b"x\n");
    assert_eq!(read_prompt(line.as_slice()).unwrap_err().0, 2);
}

struct ShortWriter {
    bytes: Vec<u8>,
    fail_write: bool,
}

impl Write for ShortWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.fail_write && !self.bytes.is_empty() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.bytes.push(bytes[0]);
        Ok(1)
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("flush failed"))
    }
}

#[test]
fn partial_writes_and_flush_failures_reach_the_turn() {
    for fail_write in [true, false] {
        let mut writer = ShortWriter {
            bytes: Vec::new(),
            fail_write,
        };
        let (turn, _) = axio_core::turn();
        let result = turn.run(
            "sample",
            |_, stream| {
                stream.text("abc")?;
                panic!("continued after output failure");
            },
            |text| write_fragment(&mut writer, text),
        );
        assert_eq!(result, Err(axio_core::Stop::Output));
        assert_eq!(writer.bytes, if fail_write { &b"a"[..] } else { b"abc" });
    }
}

#[test]
fn provider_failure_preserves_only_the_flushed_prefix() {
    let (turn, cancel) = axio_core::turn();
    let mut bytes = Vec::new();
    let result = turn.run(
        "sample",
        |_, stream| {
            stream.text("prefix")?;
            Err(axio_core::Stop::Provider)
        },
        |text| write_fragment(&mut bytes, text),
    );
    cancel.request();
    assert_eq!(result, Err(axio_core::Stop::Provider));
    assert_eq!(bytes, b"prefix");
}

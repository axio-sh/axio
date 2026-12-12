use std::io::{self, Read};

fn read_prefix(output: &mut impl Read) -> io::Result<()> {
    let mut prefix = [0; 7];
    if output.read(&mut prefix)? != prefix.len() || &prefix != b"bytes=7" {
        return Err(io::Error::other("invalid demo prefix"));
    }
    Ok(())
}

fn valid_demo(code: Option<i32>, suffix: &[u8], stderr: &[u8]) -> bool {
    code.is_some() && suffix == b" words=2\n" && stderr.is_empty()
}

#[test]
fn prefix_can_span_pipe_reads_without_consuming_the_suffix() {
    let mut output = (&b"byt"[..]).chain(&b"es=7 words=2\n"[..]);
    read_prefix(&mut output).unwrap();
    assert_eq!(io::read_to_string(output).unwrap(), " words=2\n");
    for mut bytes in [b"bytes=".as_slice(), b"bytes=8"] {
        assert!(read_prefix(&mut bytes).is_err());
    }
}

#[test]
fn only_complete_successful_demos_count() {
    let suffix = b" words=2\n";
    assert!(valid_demo(Some(0), suffix, b""));
    for code in [None, Some(1), Some(2), Some(130)] {
        assert!(!valid_demo(code, suffix, b""));
    }
    assert!(!valid_demo(Some(0), b" words=2", b""));
    assert!(!valid_demo(Some(0), suffix, b"unexpected"));
}

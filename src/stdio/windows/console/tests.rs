use super::{Destination, write_with};
use std::io::ErrorKind;
use std::time::Instant;

#[test]
fn cancellation_between_units_prevents_another_console_call() {
    let (turn, cancel) = axio_core::turn();
    let token = turn.stop_token();
    let mut delivered = Vec::new();
    let result = turn.run(
        "input",
        |_, stream| stream.text("🚀X"),
        |text| {
            write_with(text.as_bytes(), |units| {
                let n = Destination::Output(&token).admit(|| {
                    delivered.push(units[0]);
                    Ok(1)
                })?;
                cancel.request();
                Ok(n)
            })?;
            Ok(())
        },
    );
    assert_eq!(result, Err(axio_core::Stop::Cancelled));
    assert_eq!(delivered, [0xd83d]);
}

#[test]
fn expired_diagnostic_does_not_admit_a_console_call() {
    let output = Destination::Diagnostic(Instant::now());
    let error = output.write(b"").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
}

#[test]
fn invalid_utf8_is_rejected_before_output() {
    let error = write_with(&[0xf0, 0x9f], |_| panic!("invalid write")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn single_unit_writes_preserve_mixed_text() {
    let text = "é🚀界🦀!";
    let expected: Vec<_> = text.encode_utf16().collect();
    let mut delivered = 0;
    let mut remaining = text.as_bytes();
    while !remaining.is_empty() {
        let n = write_with(remaining, |units| {
            assert_eq!(units, &expected[delivered..]);
            delivered += 1;
            Ok(1)
        })
        .unwrap();
        assert!(n > 0);
        remaining = &remaining[n..];
    }
    assert_eq!(delivered, expected.len());
}

#[test]
fn interrupted_low_surrogate_retries_only_the_suffix() {
    let mut calls = 0;
    let n = write_with("🚀".as_bytes(), |units| {
        calls += 1;
        match calls {
            1 => assert_eq!(units, &[0xd83d, 0xde80]),
            2 | 3 => assert_eq!(units, &[0xde80]),
            _ => panic!("retried a completed write"),
        }
        if calls == 2 {
            return Err(ErrorKind::Interrupted.into());
        }
        Ok(1)
    })
    .unwrap();
    assert_eq!(calls, 3);
    assert_eq!(n, "🚀".len());
}

#[test]
fn zero_progress_is_write_zero() {
    let mut called = false;
    let error = write_with(b"x", |_| {
        assert!(!called, "retried a zero-length write");
        called = true;
        Ok(0)
    })
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WriteZero);
}

#[test]
fn excessive_unit_count_is_invalid_data() {
    let error = write_with(b"x", |units| Ok(units.len() + 1)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
}

#[test]
fn broken_pipe_after_high_surrogate_is_terminal() {
    let mut calls = 0;
    let error = write_with("🚀".as_bytes(), |units| {
        calls += 1;
        match calls {
            1 => Ok(1),
            2 => {
                assert_eq!(units, &[0xde80]);
                Err(ErrorKind::BrokenPipe.into())
            }
            _ => panic!("retried a broken pipe"),
        }
    })
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::BrokenPipe);
    assert_eq!(calls, 2);
}

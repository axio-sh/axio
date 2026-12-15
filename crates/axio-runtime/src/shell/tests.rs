//! The latest lines a running command shows.

use super::latest;

#[test]
fn the_latest_lines_are_whole_and_at_most_the_count() {
    let output = b"1\n2\n3\n4\n5\n6\n7\n";
    assert_eq!(latest(output, true, 5), "3\n4\n5\n6\n7");
    // The line still being written counts as the last.
    assert_eq!(latest(b"1\n2\n3", true, 2), "2\n3");
    assert_eq!(latest(b"", true, 5), "");
    assert_eq!(latest(b"\n\n", true, 5), "\n");
}

#[test]
fn a_line_cut_at_the_start_is_left_out() {
    // The bytes before `ne 1` were no longer kept.
    assert_eq!(
        latest(b"ne 1\nline 2\nline 3\n", false, 5),
        "line 2\nline 3"
    );
    // One long line is still shown in part.
    assert_eq!(latest(b"rt of a long line", false, 5), "rt of a long line");
}

#[test]
fn a_carriage_return_starts_its_line_again() {
    let output = b"Building\r\nprogress 10%\rprogress 50%\rprogress 90%\n";
    assert_eq!(latest(output, true, 5), "Building\nprogress 90%");
    assert_eq!(latest(b"step\rstep 2\r", true, 5), "step 2");
}

#[test]
fn bytes_that_are_not_utf8_are_replaced() {
    assert_eq!(latest(b"caf\xc3\xa9 \xff\n", true, 5), "café \u{fffd}");
    // A character cut at the start of what was kept is not shown.
    assert_eq!(latest(b"\xa9\nnext\n", false, 5), "next");
}

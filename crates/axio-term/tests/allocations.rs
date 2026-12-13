//! Allocation counts for rendering a fixed transcript. CI compares them
//! with the base revision; see the allocation counters in
//! docs/performance.md.

#[path = "../../axio-core/tests/support/counter.rs"]
mod counter;

use std::io;

use axio_term::{Capabilities, Drawn, Inline, Outcome, Size, Transcript};

const SIZE: Size = Size { cols: 80, rows: 24 };

/// Streams an answer of `lines` lines in 30-byte deltas between two
/// tool results, drawing after each delta into a writer that discards.
fn stream(lines: usize) -> impl FnMut() {
    let text: String = (0..lines)
        .map(|n| format!("Line {n}: the build compiles crate {n} after its dependencies.\n"))
        .collect();
    move || {
        let mut transcript = Transcript::new();
        let mut inline = Inline::new(SIZE, Capabilities::default());
        let mut out = io::sink();
        transcript.prompt("Explain the build");
        let read = transcript.activity("Reading 6 files");
        inline.draw(&mut transcript, &mut out).unwrap();
        transcript.set_title(read, "Read 6 files · 1,240 lines");
        transcript.finish(read, Outcome::Done);
        let answer = transcript.text();
        for piece in text.as_bytes().chunks(30) {
            transcript.append(answer, std::str::from_utf8(piece).unwrap());
            inline.draw(&mut transcript, &mut out).unwrap();
        }
        transcript.finish(answer, Outcome::Done);
        let test = transcript.output("Running cargo test");
        for n in 0..20 {
            transcript.append(test, &format!("test case_{n} ... ok\n"));
            inline.draw(&mut transcript, &mut out).unwrap();
        }
        transcript.finish(test, Outcome::Done);
        while inline.draw(&mut transcript, &mut out).unwrap() != Drawn::Unchanged {}
        assert!(transcript.is_empty());
    }
}

#[test]
fn inline_render() {
    let short = counter::measure("inline-render-60", stream(60));
    let long = counter::measure("inline-render-1000", stream(1_000));
    assert!(short.allocations > 0 && long.allocations >= short.allocations);
}

#[test]
fn redrawing_an_unchanged_live_region_allocates_the_same_each_frame() {
    let mut transcript = Transcript::new();
    let answer = transcript.text();
    transcript.append(answer, "A partial line that is still streaming in");
    transcript.activity("Running cargo test");
    let mut inline = Inline::new(SIZE, Capabilities::default());
    let mut out = io::sink();
    inline.draw(&mut transcript, &mut out).unwrap();
    let frame = || {
        assert_eq!(
            inline.draw(&mut transcript, &mut out).unwrap(),
            Drawn::Unchanged
        );
    };
    let mut frame = frame;
    // The renderer alternates two row buffers, so the second one takes
    // its capacity in the first frame after the warm-up draw.
    frame();
    let first = counter::count(&mut frame);
    for _ in 0..10 {
        assert_eq!(counter::count(&mut frame), first);
    }
}

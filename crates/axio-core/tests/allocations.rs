//! Allocation counts for Core turns. CI compares them with the base
//! revision; see the allocation counters in docs/performance.md.

#[path = "support/counter.rs"]
mod counter;

use std::hint::black_box;
use std::sync::{Arc, Barrier};

use axio_core::script::{self, Step};
use counter::{Counts, count, measure};

/// A turn whose scripted provider streams `deltas` text deltas into one
/// message, and whose sink discards the output.
fn turn(deltas: usize) -> impl FnMut() {
    let steps: Vec<_> = (0..deltas)
        .map(|n| Step::Text(format!("word{n} ")))
        .collect();
    move || {
        let (turn, _cancel) = axio_core::turn();
        let result = turn.run(
            "prompt",
            |_, stream| script::play(&steps, stream),
            |text| {
                black_box(text);
                Ok(())
            },
        );
        assert_eq!(result, Ok(()));
    }
}

#[test]
fn core_turn() {
    let short = measure("core-turn-60", turn(60));
    let long = measure("core-turn-1000", turn(1_000));
    assert!(short.allocations > 0 && long.allocations >= short.allocations);
}

#[test]
fn counts_only_the_measuring_thread() {
    let counts = count(|| {
        let mut bytes = black_box(Vec::<u8>::with_capacity(10));
        bytes.reserve_exact(30);
    });
    assert_eq!(
        counts,
        Counts {
            allocations: 2,
            bytes: 40
        }
    );

    // Some platforms allocate a lock on first use, so meet once before counting.
    let (start, done) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let helper = {
        let (start, done) = (start.clone(), done.clone());
        std::thread::spawn(move || {
            for allocate in [false, true] {
                start.wait();
                if allocate {
                    black_box(vec![0_u8; 100]);
                }
                done.wait();
            }
        })
    };
    start.wait();
    done.wait();
    let counts = count(|| {
        start.wait();
        done.wait();
    });
    helper.join().unwrap();
    assert_eq!(counts, Counts::default());
}

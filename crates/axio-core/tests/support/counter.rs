//! A counting global allocator for allocation workloads. Each workload
//! test binary includes this file, so the allocator never wraps other tests.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Allocation and reallocation requests, and the bytes they asked for.
/// A reallocation counts its whole new size.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub allocations: u64,
    pub bytes: u64,
}

struct Counter;

#[global_allocator]
static COUNTER: Counter = Counter;

thread_local! {
    // Only the measuring thread counts, so the test harness's own threads
    // cannot change a result. A const Cell has no destructor and never
    // allocates on access.
    static ACTIVE: Cell<Option<Counts>> = const { Cell::new(None) };
}

fn record(size: usize) {
    ACTIVE.with(|active| {
        if let Some(counts) = active.get() {
            active.set(Some(Counts {
                allocations: counts.allocations + 1,
                bytes: counts.bytes + size as u64,
            }));
        }
    });
}

unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// Counts what `work` allocates on this thread.
pub fn count(work: impl FnOnce()) -> Counts {
    ACTIVE.with(|active| assert!(active.replace(Some(Counts::default())).is_none()));
    work();
    ACTIVE.with(|active| active.take()).unwrap()
}

/// Runs a workload once to settle one-time costs, then counts three more
/// runs. They must match, or the workload is not deterministic. Prints a
/// line that `.github/ci/allocations.py` reads.
pub fn measure(name: &str, mut work: impl FnMut()) -> Counts {
    work();
    let first = count(&mut work);
    for _ in 0..2 {
        assert_eq!(count(&mut work), first, "{name} allocated differently");
    }
    println!("allocations {name} {} {}", first.allocations, first.bytes);
    first
}

//! Release microbenchmark of the NVENC ready queue drain, excluding driver and payload work.
//! Run with cargo test --release -p butterpollo-media-policy --test encoder_output_reuse -- --nocapture.

use butterpollo_media_policy::encoded::{Encoded, Unit};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::VecDeque;
use std::hint::black_box;
use std::time::Instant;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

struct Count;

// SAFETY: The system allocator handles both operations with the original pointer and layout.
// The thread-local integer has no destructor or heap allocation.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get() + 1);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Count = Count;

fn measure<const REUSE: bool>() -> (usize, f64) {
    let mut ready = VecDeque::from([Encoded {
        bytes: Vec::new(),
        framing: None,
        unit: Unit::Whole,
        idr: false,
        after_invalidation: false,
        ltr_marked: false,
        frame_cap_bytes: None,
        reencoded: false,
        frame_cap_target: None,
        latency: None,
        ready_at: None,
        presentation: None,
    }]);
    let mut output = Vec::with_capacity(1);
    let polls = if cfg!(debug_assertions) {
        10000
    } else {
        1000000
    };
    let start = Instant::now();
    ALLOCATIONS.set(0);
    for _ in 0..polls {
        if REUSE {
            output.extend(ready.drain(..));
        } else {
            output = ready.drain(..).collect();
        }
        ready.push_back(black_box(&mut output).pop().unwrap());
    }
    let allocations = ALLOCATIONS.get();
    let ns = start.elapsed().as_nanos() as f64 / polls as f64;
    (allocations, ns)
}

#[test]
fn warmed_output_has_no_per_picture_allocations() {
    let before = measure::<false>();
    let after = measure::<true>();
    eprintln!("fresh {before:?}, reused {after:?} (total allocations, ns/poll)");
    assert!(before.0 > 0);
    assert_eq!(after.0, 0);
}

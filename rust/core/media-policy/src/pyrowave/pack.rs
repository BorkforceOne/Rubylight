//! Reusable scratch buffers, flat intrusive-list first-fit packing, and
//! linear-time band counting sort for PyroWave record framing.
use super::{Record, Sink};
use anyhow::{Context, Result};
use std::cell::RefCell;

/// Number of contiguous bucket heads in a cached minimum.
const GROUP: usize = 32;

/// Per-thread storage reused for first-fit packing and row sorting.
#[derive(Default)]
struct FrameScratch {
    /// Next index in the same size bucket, or `u32::MAX` at its end. Links always
    /// point forward, so zero marks a record already taken out of order.
    next: Vec<u32>,
    /// First remaining record in each size bucket (indexed in words).
    head: Vec<u32>,
    /// Earliest index across each group of buckets. A zero asks for a refresh.
    minima: Vec<u32>,
    /// Oversized records deferred behind the ordinary records ranked before them.
    bigs: Vec<(usize, Record)>,
    /// Step histogram / write offsets for counting sort.
    counts: Vec<usize>,
    /// Bucket boundaries `(start, end)` per step when input was not in index order.
    bounds: Vec<(usize, usize)>,
    /// Temporary buffer for counting-sorted fine records when oversized records are present.
    sorted: Vec<Record>,
}

thread_local! {
    static SCRATCH: RefCell<FrameScratch> = RefCell::new(FrameScratch::default());
}

impl FrameScratch {
    fn build_fits_from(&mut self, records: &[Record], start: usize, payload: usize) {
        debug_assert!(records.len() < u32::MAX as usize);
        // A record has a 12-bit word count and ordinary records must fit
        // inside one packet. Size the table without scanning the frame.
        let max_words = (payload / 4).min(0xfff);
        self.head.clear();
        self.head.resize(max_words + 1, u32::MAX);
        self.minima.clear();
        self.minima.resize(self.head.len().div_ceil(GROUP), 0);
        if self.next.len() < records.len() {
            self.next.resize(records.len(), u32::MAX);
        }
        // Prepend in reverse order so each bucket is FIFO without a tail table.
        for i in (start..records.len()).rev() {
            let head = &mut self.head[records[i].size >> 2];
            self.next[i] = std::mem::replace(head, i as u32);
        }
    }

    /// The earliest record that fits is always at the head of its size
    /// bucket. Skip sizes that leave just four bytes, too little for padding.
    #[inline]
    fn fitting(&mut self, room: usize) -> u32 {
        let words = room >> 2;
        let end = if room.is_multiple_of(4) {
            words.saturating_sub(1)
        } else {
            words
        };
        let exact = self.head.get(words).copied().unwrap_or(u32::MAX);
        // A jumbo packet can span thousands of sizes. Only scan the partial
        // group and the full groups that changed since the previous lookup.
        let (groups, tail) = self.head[..end.min(self.head.len())].as_chunks::<GROUP>();
        let mut first = tail.iter().copied().fold(exact, u32::min);
        for (group, cached) in groups.iter().zip(&mut self.minima) {
            if *cached == 0 {
                *cached = group.iter().copied().min().unwrap();
            }
            first = first.min(*cached);
        }
        first
    }

    fn first_fit_inner(
        &mut self,
        out: &mut impl Sink,
        bitstream: &[u8],
        ordinary: &[Record],
        use_bigs: bool,
        payload: usize,
        header_bytes: usize,
    ) {
        let has_bigs = use_bigs && !self.bigs.is_empty();
        let n = ordinary.len();
        if n == 0 {
            if has_bigs {
                for i in 0..self.bigs.len() {
                    let r = self.bigs[i].1;
                    big(out, bitstream, &r, payload, header_bytes);
                }
            }
            return;
        }
        let mut indexed = false;
        let mut smallest = 0;
        let mut room = payload - (out.written() + header_bytes) % payload;
        let (mut front, mut next_big) = (0usize, 0usize);
        for _ in 0..n {
            if has_bigs {
                while next_big < self.bigs.len() && self.bigs[next_big].0 <= front {
                    let r = self.bigs[next_big].1;
                    big(out, bitstream, &r, payload, header_bytes);
                    room = payload - (out.written() + header_bytes) % payload;
                    next_big += 1;
                }
            }
            let mut idx = front;
            let r = ordinary[front];
            if r.size > room || room - r.size == 4 {
                // No index is needed if even the smallest record cannot fit.
                if smallest == 0 {
                    // Even an empty record needs both header words.
                    smallest = usize::MAX;
                    for r in &ordinary[front..] {
                        smallest = smallest.min(r.size);
                        if smallest == 8 {
                            break;
                        }
                    }
                }
                let chosen = if room < smallest {
                    u32::MAX
                } else {
                    if !indexed {
                        self.build_fits_from(ordinary, front, payload);
                        indexed = true;
                    }
                    self.fitting(room)
                };
                if chosen == u32::MAX {
                    // Every ordinary record fits in an empty packet.
                    out.pad(room);
                    room = payload;
                } else {
                    idx = chosen as usize;
                }
            }
            let r = ordinary[idx];
            if indexed {
                let bucket = r.size >> 2;
                let head = &mut self.head[bucket];
                debug_assert_eq!(*head as usize, idx);
                *head = self.next[idx];
                self.minima[bucket / GROUP] = 0;
            }
            if idx == front {
                front += 1;
                while indexed && front < n && self.next[front] == 0 {
                    front += 1;
                }
            } else {
                self.next[idx] = 0;
            }
            out.copy(bitstream, r.offset, r.size);
            room -= r.size;
            if room == 0 {
                room = payload;
            }
        }
        if has_bigs {
            for i in next_big..self.bigs.len() {
                let r = self.bigs[i].1;
                big(out, bitstream, &r, payload, header_bytes);
            }
        }
    }
}

pub(super) fn big(
    out: &mut impl Sink,
    bitstream: &[u8],
    r: &Record,
    payload: usize,
    header_bytes: usize,
) {
    let room = payload - (out.written() + header_bytes) % payload;
    if r.size % payload == room - 4 {
        out.pad(8);
    }
    out.copy(bitstream, r.offset, r.size);
}

/// Packs `ordinary` first-fit using the thread's reusable scratch buffers.
pub(super) fn first_fit(
    out: &mut impl Sink,
    bitstream: &[u8],
    ordinary: &[Record],
    payload: usize,
    header_bytes: usize,
) {
    SCRATCH.with(|cell| {
        cell.borrow_mut()
            .first_fit_inner(out, bitstream, ordinary, false, payload, header_bytes);
    });
}

/// Sorts the fine records (`r.index >= coarse`) by `(steps[r.index], r.index)`
/// in O(N + bands) via counting sort (preserving exact stable order even for
/// unsorted inputs) and packs them with first-fit.
#[allow(clippy::too_many_arguments)]
pub(super) fn pack_row_order(
    out: &mut impl Sink,
    bitstream: &[u8],
    all: &[Record],
    coarse: u32,
    steps: &[u16],
    ordinary: &mut Vec<Record>,
    payload: usize,
    header_bytes: usize,
) -> Result<()> {
    SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        let FrameScratch {
            counts,
            bounds,
            sorted,
            bigs,
            ..
        } = &mut *scratch;
        counts.clear();
        let mut max_step = 0usize;
        let mut fine_count = 0usize;
        let mut prev_index = 0u32;
        let mut by_index = true;
        let mut any_big = false;
        let max_ordinary = payload.saturating_sub(8);
        for r in all.iter().filter(|r| r.index >= coarse) {
            let step = *steps
                .get(r.index as usize)
                .context("PyroWave block index exceeds the picture")?
                as usize;
            if fine_count > 0 && r.index < prev_index {
                by_index = false;
            }
            prev_index = r.index;
            fine_count += 1;
            if r.size > max_ordinary {
                any_big = true;
            }
            if step >= counts.len() {
                counts.resize(step + 1, 0);
            }
            counts[step] += 1;
            max_step = max_step.max(step);
        }
        if fine_count == 0 {
            return Ok(());
        }
        let bands = max_step + 1;
        bounds.clear();
        if !by_index {
            bounds.reserve(bands);
        }
        let mut running = 0usize;
        for count in counts.iter_mut().take(bands) {
            let c = *count;
            *count = running;
            if !by_index {
                bounds.push((running, running + c));
            }
            running += c;
        }
        let empty = Record {
            offset: 0,
            size: 0,
            index: 0,
        };
        bigs.clear();
        if !any_big {
            // Common path: scatter directly into `ordinary`, skipping the `sorted` copy pass.
            ordinary.clear();
            ordinary.resize(fine_count, empty);
            for &r in all.iter().filter(|r| r.index >= coarse) {
                let step = steps[r.index as usize] as usize;
                let dst = counts[step];
                counts[step] = dst + 1;
                ordinary[dst] = r;
            }
            if !by_index {
                for &(start, end) in bounds.iter() {
                    if end - start > 1 && !ordinary[start..end].is_sorted_by_key(|r| r.index) {
                        ordinary[start..end].sort_by_key(|r| r.index);
                    }
                }
            }
        } else {
            sorted.clear();
            sorted.resize(fine_count, empty);
            for &r in all.iter().filter(|r| r.index >= coarse) {
                let step = steps[r.index as usize] as usize;
                let dst = counts[step];
                counts[step] = dst + 1;
                sorted[dst] = r;
            }
            if !by_index {
                for &(start, end) in bounds.iter() {
                    if end - start > 1 && !sorted[start..end].is_sorted_by_key(|r| r.index) {
                        sorted[start..end].sort_by_key(|r| r.index);
                    }
                }
            }
            ordinary.clear();
            for &r in sorted.iter() {
                if r.size > max_ordinary {
                    bigs.push((ordinary.len(), r));
                } else {
                    ordinary.push(r);
                }
            }
        }
        scratch.first_fit_inner(out, bitstream, ordinary, any_big, payload, header_bytes);
        Ok(())
    })
}

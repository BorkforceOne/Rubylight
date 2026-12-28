//! A swap-chain worker's D3D12 queue: the one queue that reads the swap chain's surfaces,
//! which IddCx 1.11 must be told about on every acquire (`IDARG_IN_RELEASEANDACQUIREBUFFER2::
//! pD3D12CommandQueue`) so it orders the OS's writes before these reads. The OS holds back whatever
//! follows on that queue, so only this worker's copies and direct conversions go to it. The
//! driver's retained RGB picture seeds a new ring or is tried again in a full one.
//!
//! A compute queue, as for the host's colour conversion, rather than a direct/3D queue:
//! it accepts both `CopyResource` and direct conversion, and a game that fills the card's 3D
//! queue is not in its way. IddCx asks for a queue of no particular type. 7.7.0 to 8.1.3 used a copy
//! queue (`D3D12_COMMAND_LIST_TYPE_COPY`), the card's copy engine, which AMD and NVIDIA advise
//! against for copies within the card's own memory and which was far slower on RDNA 4 (issues #256
//! and #370). `RLVD_COPY_QUEUE=copy` brings it back for a comparison ([`queue`]).
//!
//! Every texture starts and ends a command list in `COMMON`, which a copy promotes by itself. Back
//! to it goes on its own whatever a copy queue touched, what was only read (the swap chain's
//! surfaces), and a texture for simultaneous access (the ring textures of a host before 8.1.4). The
//! rest, which is the driver's own retained picture and the ring textures the host shares without
//! simultaneous access, gets a barrier on a compute queue ([`needs_barrier`]). That one is on the
//! list of the copy, so before the fence that hands the ring texture to the host.
//!
//! Copies are sampled by the card's own clock ([`Clock`]), so the host can tell a card that
//! copies slowly from one that is only busy (`rubylight_vdisplay_proto::ring::CopyRun`).
//!
//! Command lists come from a small ring of allocators. One still on the GPU is never waited
//! for on the hot path: the copy is refused and the frame dropped, because the worker runs
//! inside the swap chain's window, which DWM waits on.

pub(crate) mod direct;
mod runs;
mod warmup;

#[cfg(test)]
use std::mem::ManuallyDrop;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rubylight_vdisplay_proto::control::DirectRgb;
use rubylight_vdisplay_proto::ring::{CopyQueue, CopyRun};
use windows::Win32::Foundation::{E_FAIL, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE, D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY,
    D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_FLAG_NONE,
    D3D12_COMMAND_QUEUE_PRIORITY_GLOBAL_REALTIME, D3D12_COMMAND_QUEUE_PRIORITY_HIGH,
    D3D12_FEATURE_D3D12_OPTIONS3, D3D12_FEATURE_DATA_D3D12_OPTIONS3, D3D12_FENCE_FLAG_NONE,
    D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_READBACK, D3D12_QUERY_HEAP_DESC,
    D3D12_QUERY_HEAP_TYPE_COPY_QUEUE_TIMESTAMP, D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
    D3D12_QUERY_TYPE_TIMESTAMP, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS, D3D12_RESOURCE_FLAGS,
    D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12QueryHeap, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::System::Threading::{ResetEvent, WaitForSingleObject};
use windows::core::{Error, HRESULT, Interface};

use crate::direct_3d_device::{Direct3DDevice, VENDOR_AMD};
use crate::worker::OwnedHandle;

/// `DXGI_ERROR_DEVICE_REMOVED` (`0x887A0005`).
const DXGI_ERROR_DEVICE_REMOVED: HRESULT = HRESULT(0x887A_0005_u32 as i32);

/// Copies in flight before one is refused: at 240 Hz this is 33 ms of GPU time.
const LISTS: usize = 8;

/// Bounded GPU drain budget before releasing shared ring handles on ring close/teardown.
const GPU_DRAIN_MS: u32 = 1500;

/// Threshold of in-flight deferred copiers at or above which [`Copier::new`] refuses new
/// copy worker allocations while tracked ownership retains all outstanding copiers.
const DEFERRED_COPIER_CAP: usize = 8;

/// Poll interval for the background deferred-copier reaper thread.
const REAPER_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Bounded final wait in [`shutdown_deferred_reaper`] for in-flight deferred copiers to
/// finish or confirm hardware removal before stopping the reaper on power exit / unload.
const SHUTDOWN_REAP_BUDGET: Duration = Duration::from_millis(500);

/// Poll step during [`shutdown_deferred_reaper`]'s final bounded wait.
const SHUTDOWN_REAP_POLL: Duration = Duration::from_millis(25);

/// `RLVD_COPY_QUEUE`: `copy` for the card's copy engine, everything else for a compute queue.
fn queue_from_knob(raw: Option<&str>) -> CopyQueue {
    match raw.map(str::trim) {
        Some(name) if name.eq_ignore_ascii_case("copy") => CopyQueue::Copy,
        _ => CopyQueue::Compute,
    }
}

/// The queue this driver process copies D3D12 swap chains on. `RLVD_COPY_QUEUE` changes it, for
/// comparisons, from the next restart of the device.
pub fn queue() -> CopyQueue {
    static QUEUE: std::sync::OnceLock<CopyQueue> = std::sync::OnceLock::new();
    *QUEUE.get_or_init(|| queue_from_knob(crate::log::knob("RLVD_COPY_QUEUE").as_deref()))
}

/// Whether to ask for the global realtime priority on a device whose copies go first (`raised`).
/// Not for a compute queue on AMD: the host's colour conversion stays at high there too, because
/// realtime compute work got in the way of the card's other work on RDNA 4 (issue #256).
pub fn realtime(queue: CopyQueue, vendor_id: u32, raised: bool) -> bool {
    raised && !(queue == CopyQueue::Compute && vendor_id == VENDOR_AMD)
}

fn list_type(queue: CopyQueue) -> D3D12_COMMAND_LIST_TYPE {
    match queue {
        CopyQueue::Copy => D3D12_COMMAND_LIST_TYPE_COPY,
        CopyQueue::Compute => D3D12_COMMAND_LIST_TYPE_COMPUTE,
    }
}

/// The queue's name in the log.
fn name(queue: CopyQueue) -> &'static str {
    match queue {
        CopyQueue::Copy => "copy queue",
        CopyQueue::Compute => "compute queue",
    }
}

/// Whether a texture with these flags stays in `COPY_DEST` after a copy into it, so that only a
/// barrier brings it back to `COMMON` (module docs).
fn needs_barrier(queue: CopyQueue, flags: D3D12_RESOURCE_FLAGS) -> bool {
    queue != CopyQueue::Copy && !flags.contains(D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS)
}

/// Record `texture`'s way back from `COPY_DEST` to `COMMON`.
///
/// # Safety
/// `list` is open for recording, and `texture` is in `COPY_DEST` on it and lives until it ended.
unsafe fn back_to_common(list: &ID3D12GraphicsCommandList, texture: &ID3D12Resource) {
    // SAFETY: the caller guarantees the recording list and COPY_DEST texture.
    unsafe {
        direct::transition(
            list,
            texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COMMON,
        );
    }
}

/// The card's own times at the start and the end of a sampled command list.
struct Clock {
    heap: ID3D12QueryHeap,
    /// Two `u64` ticks a list, mapped for as long as this lives.
    ticks: ID3D12Resource,
    mapped: *const u64,
    frequency: u64,
    next_sample: Instant,
}

/// The host reads the latest result every 250 ms. Leave most lists free of GPU queries and
/// readback, but time every copy while the queue is backed up or the last sample approached
/// the host's 8 ms slow-copy threshold. This also times the first batch before any result.
fn sample_due(now: Instant, next: Instant, last_us: u32, pending: bool) -> bool {
    pending || last_us >= 4_000 || now >= next
}

// SAFETY: D3D12 objects are free-threaded, and the mapping belongs to `ticks`, which moves along.
unsafe impl Send for Clock {}

impl Clock {
    /// `None` where the queue has no clock; copies are then not timed.
    fn new(device: &ID3D12Device, queue: &ID3D12CommandQueue, kind: CopyQueue) -> Option<Self> {
        match Self::create(device, queue, kind) {
            Ok(clock) => clock,
            Err(e) => {
                dbglog!("[rlvd] {}: copies are not timed ({e:?})", name(kind));
                None
            }
        }
    }

    fn create(
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        kind: CopyQueue,
    ) -> Result<Option<Self>, Error> {
        if kind == CopyQueue::Copy {
            let mut can = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
            // SAFETY: `can` is a live local of the size passed with it.
            unsafe {
                device.CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS3,
                    (&raw mut can).cast(),
                    size_of_val(&can) as u32,
                )?;
            }
            if !can.CopyQueueTimestampQueriesSupported.as_bool() {
                return Ok(None);
            }
        }
        let missing = || Error::new(E_FAIL, "no timestamp objects");
        let (mut heap, mut ticks) = (None::<ID3D12QueryHeap>, None::<ID3D12Resource>);
        let mut mapped = core::ptr::null_mut();
        // SAFETY: plain object creation on the live device; every pointer is to a live local. A
        // readback buffer may stay mapped, and the pointer is only used while `ticks` lives.
        unsafe {
            device.CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC {
                    Type: match kind {
                        CopyQueue::Copy => D3D12_QUERY_HEAP_TYPE_COPY_QUEUE_TIMESTAMP,
                        CopyQueue::Compute => D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                    },
                    Count: 2 * LISTS as u32,
                    NodeMask: 0,
                },
                &mut heap,
            )?;
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_READBACK,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: 16 * LISTS as u64,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut ticks,
            )?;
            let ticks = ticks.ok_or_else(missing)?;
            ticks.Map(0, None, Some(&mut mapped))?;
            Ok(Some(Self {
                heap: heap.ok_or_else(missing)?,
                ticks,
                mapped: mapped.cast(),
                frequency: queue.GetTimestampFrequency()?.max(1),
                next_sample: Instant::now(),
            }))
        }
    }

    /// The microseconds list `index` ran, once its fence says that it ended.
    fn micros(&self, index: usize) -> Option<u32> {
        // SAFETY: the mapping holds two ticks for each of the `LISTS` lists, and the card is done
        // with these two.
        let (start, end) = unsafe {
            let at = self.mapped.add(2 * index);
            (at.read_volatile(), at.add(1).read_volatile())
        };
        ticks_to_micros(start, end, self.frequency)
    }
}

/// `None` for a clock that ran backwards, as after a reset of the card.
fn ticks_to_micros(start: u64, end: u64, frequency: u64) -> Option<u32> {
    let ticks = u128::from(end.checked_sub(start)?);
    let micros = ticks * 1_000_000 / u128::from(frequency.max(1));
    Some(u32::try_from(micros).unwrap_or(u32::MAX))
}

struct List {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    /// Pre-cast command list for `ExecuteCommandLists`, avoiding per-frame COM `QueryInterface`
    /// and reference-count churn on every frame copy.
    exec: [Option<ID3D12CommandList>; 1],
    /// The queue's own fence value this list's last submission signals.
    done: u64,
    /// Source and destination resources kept alive until `done` completes on the GPU.
    retained: Vec<ID3D12Resource>,
    /// External ring fence signaled after this list, kept alive until `done` completes.
    retained_fence: Option<ID3D12Fence>,
    /// Keep the recorded descriptors and pipeline pinned even if a ring teardown is deferred.
    direct: Option<Arc<direct::Direct>>,
    /// The copy or conversion whose timestamps have not been read yet.
    timed: Option<runs::Sample>,
}

pub struct Copier {
    kind: CopyQueue,
    warmup: warmup::Warmup<direct::Pipeline>,
    queue: ID3D12CommandQueue,
    clock: Option<Clock>,
    /// Unlike the private fence this counts copies and conversions apart, the untimed ones too.
    runs: runs::Runs,
    fence: ID3D12Fence,
    drain_event: OwnedHandle,
    value: u64,
    /// `true` whenever `ExecuteCommandLists` succeeded but our own `queue.Signal(&self.fence, ..)`
    /// subsequently failed, leaving GPU work in flight that is NOT covered by `self.value`.
    unsignaled_work: bool,
    lists: Vec<List>,
    next: usize,
}

/// Why [`Copier::copy`] submitted nothing.
#[derive(Debug)]
pub enum CopyError {
    /// The next command list is still on the GPU.
    Busy,
    /// Recording or submitting failed; the device may be lost.
    Failed(Error),
}

impl From<Error> for CopyError {
    fn from(e: Error) -> Self {
        Self::Failed(e)
    }
}

impl Copier {
    /// A queue of `kind` on `device` at global realtime priority when `realtime` (falling back to
    /// high priority where the process may not raise it), so a GPU-saturating game does not
    /// starve the copy every frame depends on.
    pub fn new(device: &ID3D12Device, kind: CopyQueue, realtime: bool) -> Result<Self, Error> {
        let pending = reap_deferred_copiers();
        if pending >= DEFERRED_COPIER_CAP {
            dbglog!(
                "[rlvd] D3D12 deferred copier queue full ({pending}/{DEFERRED_COPIER_CAP}); refusing new copy worker allocation until in-flight GPU work completes"
            );
            return Err(Error::new(
                E_FAIL,
                "D3D12 deferred copier queue full; waiting for in-flight GPU work",
            ));
        }
        let queue = |priority| {
            let desc = D3D12_COMMAND_QUEUE_DESC {
                Type: list_type(kind),
                Priority: priority,
                Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
                NodeMask: 0,
            };
            // SAFETY: `desc` is a valid queue description on the live device.
            unsafe { device.CreateCommandQueue::<ID3D12CommandQueue>(&desc) }
        };
        let high = D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0;
        let queue = if realtime {
            match queue(D3D12_COMMAND_QUEUE_PRIORITY_GLOBAL_REALTIME.0) {
                Ok(q) => {
                    dbglog!("[rlvd] {}: global realtime priority", name(kind));
                    q
                }
                Err(e) => {
                    dbglog!(
                        "[rlvd] {}: global realtime priority refused ({e:?}); high priority instead",
                        name(kind)
                    );
                    queue(high)?
                }
            }
        } else {
            dbglog!("[rlvd] {}: high priority", name(kind));
            queue(high)?
        };
        // SAFETY: a plain fence creation on the live device.
        let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE)? };
        let drain_event = OwnedHandle::event(false)
            .ok_or_else(|| Error::new(E_FAIL, "D3D12 drain event creation failed"))?;
        let mut lists = Vec::with_capacity(LISTS);
        for _ in 0..LISTS {
            // SAFETY: plain object creation on the live device; the list is created on its
            // allocator and closed at once, so the first `copy` can reset both.
            let list = unsafe {
                let allocator: ID3D12CommandAllocator =
                    device.CreateCommandAllocator(list_type(kind))?;
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, list_type(kind), &allocator, None)?;
                list.Close()?;
                let cmd_list: ID3D12CommandList = list.cast()?;
                List {
                    allocator,
                    list,
                    exec: [Some(cmd_list)],
                    done: 0,
                    retained: Vec::with_capacity(2),
                    retained_fence: None,
                    direct: None,
                    timed: None,
                }
            };
            lists.push(list);
        }
        Ok(Self {
            kind,
            warmup: warmup::Warmup::default(),
            clock: Clock::new(device, &queue, kind),
            runs: runs::Runs::default(),
            queue,
            fence,
            drain_event,
            value: 0,
            unsignaled_work: false,
            lists,
            next: 0,
        })
    }

    pub fn queue(&self) -> &ID3D12CommandQueue {
        &self.queue
    }

    pub(crate) fn compiling(&self) -> bool {
        self.warmup.busy()
    }

    pub(crate) fn warm_direct(
        &mut self,
        device: &ID3D12Device,
        sequence: u64,
        ten_bit: bool,
    ) -> Option<bool> {
        if self.kind != CopyQueue::Compute {
            return Some(false);
        }
        let device = device.clone();
        self.warmup.prepare(sequence, ten_bit, move || {
            let shader: &[u8] = if ten_bit {
                include_bytes!(concat!(env!("OUT_DIR"), "/yuv420_pq_scrgb.dxbc"))
            } else {
                include_bytes!(concat!(env!("OUT_DIR"), "/yuv420_sdr_bgra8.dxbc"))
            };
            direct::Pipeline::new(&device, ten_bit, shader)
                .inspect_err(|error| dbglog!("[rlvd] D3D12 color pipeline unavailable: {error:?}"))
                .ok()
        })
    }

    pub(crate) fn prepare_direct(
        &self,
        device: &ID3D12Device,
        conversion: DirectRgb,
    ) -> Result<Arc<direct::Direct>, Error> {
        if self.kind != CopyQueue::Compute {
            return Err(Error::new(
                E_FAIL,
                "direct conversion needs a compute queue",
            ));
        }
        // A new swap chain cannot inherit a different device's warmup.
        let prepared = self
            .warmup
            .ready
            .as_ref()
            .map(|(_, pipeline)| pipeline)
            .ok_or_else(|| Error::new(E_FAIL, "display conversion pipeline not ready"))?;
        direct::Direct::new(device, conversion, prepared, LISTS).map(Arc::new)
    }

    /// The newest timed copy that ended, or with `converts` conversion, by the card's own clock.
    pub fn run(&self, converts: bool) -> Option<CopyRun> {
        let (count, micros) = self.runs.newest(converts)?;
        Some(CopyRun {
            queue: self.kind,
            count,
            micros,
        })
    }

    /// Read the times of the lists that ended by `completed`.
    fn read_clock(&mut self, completed: u64) {
        let Some(clock) = &self.clock else {
            return;
        };
        // In the order they were submitted, so the newest one stays.
        for step in 0..LISTS {
            let index = (self.next + step) % LISTS;
            let list = &mut self.lists[index];
            if completed >= list.done
                && let Some(sample) = list.timed.take()
                && let Some(micros) = clock.micros(index)
            {
                self.runs.finished(sample, micros);
            }
        }
    }

    /// Only this worker submits. While full, leave the latest surface with IddCx
    /// so that even a final static update can still be acquired.
    pub fn full(&self) -> bool {
        let done = self.lists[self.next].done;
        // SAFETY: a read of our queue's own fence. Removal reports u64::MAX.
        done != 0 && unsafe { self.fence.GetCompletedValue() } < done
    }

    /// Copy each `(destination, source)` pair (same size and format) on the queue, then
    /// signal `signal` on it. Nothing is submitted on [`CopyError::Busy`] or command-list
    /// recording failure; if fence signaling fails after submission, the list and its
    /// retained resources stay pinned until completion or teardown.
    pub fn copy(
        &mut self,
        pairs: &[(&ID3D12Resource, &ID3D12Resource)],
        signal: Option<(&ID3D12Fence, u64)>,
    ) -> Result<(), CopyError> {
        self.submit(pairs, signal, None)
    }

    /// With a direct ring the first pair is the validated YUV target and RGB input.
    /// Any remaining pair is the usual, sparse RGB snapshot for a static desktop.
    pub(crate) fn submit(
        &mut self,
        pairs: &[(&ID3D12Resource, &ID3D12Resource)],
        signal: Option<(&ID3D12Fence, u64)>,
        direct: Option<&Arc<direct::Direct>>,
    ) -> Result<(), CopyError> {
        // SAFETY: a plain read of this queue's own fence.
        let completed = unsafe { self.fence.GetCompletedValue() };
        if completed == u64::MAX {
            return Err(CopyError::Failed(Error::new(
                DXGI_ERROR_DEVICE_REMOVED,
                "D3D12 copy fence reported device removed",
            )));
        }
        self.read_clock(completed);
        self.release_completed_at(completed);
        let first = 2 * self.next as u32;
        let entry = &mut self.lists[self.next];
        if completed < entry.done {
            return Err(CopyError::Busy);
        }
        let now = Instant::now();
        let converts = direct.is_some();
        let last_us = self.runs.newest(converts).map_or(0, |(_, micros)| micros);
        let clock = self
            .clock
            .as_mut()
            .filter(|clock| sample_due(now, clock.next_sample, last_us, completed < self.value));
        // SAFETY: the allocator's last submission finished (checked above), and only this
        // worker records on it. Every resource is live for the call and in the common state, where
        // each destination is again at the end (module docs). The queries and the buffer they go
        // to have two places for every list. The direct descriptor table follows this
        // same list index, and OpenRing12 checked both textures against its conversion.
        unsafe {
            entry.allocator.Reset()?;
            entry.list.Reset(&entry.allocator, None)?;
            if let Some(clock) = &clock {
                entry
                    .list
                    .EndQuery(&clock.heap, D3D12_QUERY_TYPE_TIMESTAMP, first);
            }
            let copies = if let Some(pipeline) = direct {
                let (target, source) = pairs[0];
                pipeline.record(&entry.list, self.next, source, target);
                // The snapshot some conversions carry is none of their time.
                if let Some(clock) = &clock {
                    entry
                        .list
                        .EndQuery(&clock.heap, D3D12_QUERY_TYPE_TIMESTAMP, first + 1);
                }
                &pairs[1..]
            } else {
                pairs
            };
            for &(destination, source) in copies {
                entry.list.CopyResource(destination, source);
            }
            for &(destination, _) in copies {
                if self.kind != CopyQueue::Copy
                    && needs_barrier(self.kind, destination.GetDesc().Flags)
                {
                    back_to_common(&entry.list, destination);
                }
            }
            if let Some(clock) = &clock {
                let kind = D3D12_QUERY_TYPE_TIMESTAMP;
                if !converts {
                    entry.list.EndQuery(&clock.heap, kind, first + 1);
                }
                let at = u64::from(first) * 8;
                entry
                    .list
                    .ResolveQueryData(&clock.heap, kind, first, 2, &clock.ticks, at);
            }
            entry.list.Close()?;
            self.queue.ExecuteCommandLists(&entry.exec);
        }
        // Keep every source, destination resource, and signaled external fence alive until this
        // list's fence completes.
        for &(destination, source) in pairs {
            entry.retained.push(ID3D12Resource::clone(destination));
            entry.retained.push(ID3D12Resource::clone(source));
        }
        let sample = self.runs.submitted(converts);
        entry.timed = clock.is_some().then_some(sample);
        if let Some(clock) = clock {
            clock.next_sample = now + Duration::from_millis(100);
        }
        entry.retained_fence = signal.map(|(fence, _)| ID3D12Fence::clone(fence));
        entry.direct = direct.cloned();
        // Always signal our own fence even if the external ring fence fails, so `entry.done`
        // and `drain_gpu()` never stall waiting on an unsignaled fence value.
        let target = self.value + 1;
        // SAFETY: plain signals on this queue, of a fence the caller opened on the same device
        // and of its own fence.
        let external = unsafe {
            match signal {
                Some((fence, value)) => self.queue.Signal(fence, value),
                None => Ok(()),
            }
        };
        // SAFETY: plain signal of this queue's own fence.
        let internal = unsafe { self.queue.Signal(&self.fence, target) };
        if internal.is_ok() {
            self.value = target;
            entry.done = target;
            if self.unsignaled_work {
                // a queue's signals are strictly FIFO-ordered after all preceding
                // `ExecuteCommandLists` on the same queue: once `target` completes, any earlier
                // submission whose signal failed has also completed.
                for slot in &mut self.lists {
                    if slot.done == u64::MAX {
                        slot.done = target;
                    }
                }
                self.unsignaled_work = false;
            }
        } else {
            // Our own fence was not signaled after `ExecuteCommandLists`: record unsignaled
            // GPU work and pin this list so its allocator and retained resources are never
            // reset in flight; teardown will attempt a fresh `queue.Signal` before dropping.
            entry.done = u64::MAX;
            self.unsignaled_work = true;
        }
        self.next = (self.next + 1) % LISTS;
        external?;
        internal?;
        Ok(())
    }

    fn clear_retained(&mut self) {
        self.release_completed_at(u64::MAX);
    }

    fn release_completed_at(&mut self, completed: u64) {
        for entry in &mut self.lists {
            if completed >= entry.done {
                entry.retained.clear();
                entry.retained_fence = None;
                entry.direct = None;
            }
        }
    }

    pub(crate) fn release_completed(&mut self) {
        // SAFETY: a plain read of this queue's own fence.
        let completed = unsafe { self.fence.GetCompletedValue() };
        if completed == u64::MAX {
            self.clear_retained();
            return;
        }
        self.read_clock(completed);
        self.release_completed_at(completed);
    }

    /// Non-blocking check whether every submitted copy on this queue has completed or the
    /// hardware device is confirmed removed (`GetDeviceRemovedReason() != S_OK`). If an earlier
    /// submission failed to signal our internal fence (`unsignaled_work`), attempts a fresh
    /// `queue.Signal` to bracket that work before checking completion.
    pub fn try_complete_or_removed(&mut self, device: &ID3D12Device) -> bool {
        // SAFETY: plain status query on the live D3D12 device.
        if unsafe { device.GetDeviceRemovedReason() }.is_err() {
            self.clear_retained();
            self.unsignaled_work = false;
            return true;
        }
        if self.unsignaled_work {
            let target = self.value + 1;
            // SAFETY: plain fence signal on this queue to bracket earlier unsignaled work.
            match unsafe { self.queue.Signal(&self.fence, target) } {
                Ok(()) => {
                    self.value = target;
                    for slot in &mut self.lists {
                        if slot.done == u64::MAX {
                            slot.done = target;
                        }
                    }
                    self.unsignaled_work = false;
                }
                Err(e) => {
                    dbglog!("[rlvd] D3D12 fresh queue.Signal over unsignaled work failed: {e:?}");
                    // SAFETY: plain status query on the live D3D12 device.
                    if unsafe { device.GetDeviceRemovedReason() }.is_err() {
                        self.clear_retained();
                        self.unsignaled_work = false;
                        return true;
                    }
                    self.release_completed();
                    return false;
                }
            }
        }
        if self.value == 0 {
            self.release_completed();
            return true;
        }
        // SAFETY: a plain read of this queue's own fence.
        let completed = unsafe { self.fence.GetCompletedValue() };
        if completed == u64::MAX {
            // `GetCompletedValue` returns `UINT64_MAX` on device removal; confirm on the device.
            // SAFETY: plain status query on the live D3D12 device.
            if unsafe { device.GetDeviceRemovedReason() }.is_err() {
                self.clear_retained();
                return true;
            }
            return false;
        }
        self.release_completed_at(completed);
        completed >= self.value
    }

    /// Wait (bounded by `GPU_DRAIN_MS`) until every submitted copy on this queue has completed,
    /// releasing retained resource references so shared ring textures, retained snapshots,
    /// and fences can be safely dropped on ring close, resize, or teardown. Returns `true`
    /// only when all GPU work finished or hardware device removal is confirmed
    /// (`GetDeviceRemovedReason() != S_OK`), and `false` on drain timeout or signaling error.
    pub fn drain_gpu(&mut self, device: &ID3D12Device) -> bool {
        if self.try_complete_or_removed(device) {
            return true;
        }
        if self.unsignaled_work {
            return false;
        }
        // Clear any stale signal left by an earlier timed-out wait before arming this target.
        // SAFETY: `self.drain_event` is our owned auto-reset event.
        let _ = unsafe { ResetEvent(self.drain_event.as_raw()) };
        // SAFETY: `self.drain_event` is our owned auto-reset event alive for the duration of the wait.
        if let Err(e) = unsafe {
            self.fence
                .SetEventOnCompletion(self.value, self.drain_event.as_raw())
        } {
            dbglog!("[rlvd] D3D12 drain SetEventOnCompletion failed: {e:?}");
            return self.try_complete_or_removed(device);
        }
        let deadline = Instant::now() + Duration::from_millis(u64::from(GPU_DRAIN_MS));
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let wait_ms = u32::try_from(remaining.as_millis()).unwrap_or(u32::MAX);
            // SAFETY: `self.drain_event` is live and waited synchronously.
            let waited = unsafe { WaitForSingleObject(self.drain_event.as_raw(), wait_ms) };
            if self.try_complete_or_removed(device) {
                return true;
            }
            if waited != WAIT_OBJECT_0 || Instant::now() >= deadline {
                dbglog!(
                    "[rlvd] D3D12 {} drain timed out ({:#x}, target={})",
                    name(self.kind),
                    waited.0,
                    self.value
                );
                return false;
            }
        }
    }
}

struct DeferredCopier {
    copier: Copier,
    device: Arc<Direct3DDevice>,
    d3d12: ID3D12Device,
}

impl DeferredCopier {
    fn try_reap(&mut self) -> bool {
        if !self.copier.compiling() && self.copier.try_complete_or_removed(&self.d3d12) {
            // SAFETY: plain status query on the live D3D12 device.
            if unsafe { self.d3d12.GetDeviceRemovedReason() }.is_err() {
                self.device.mark_removed();
            }
            return true;
        }
        false
    }
}

struct DeferredReaperState {
    entries: Vec<DeferredCopier>,
    reaper_active: bool,
    stopping: bool,
    thread: Option<JoinHandle<()>>,
}

impl DeferredReaperState {
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
            reaper_active: false,
            stopping: false,
            thread: None,
        }
    }
}

static DEFERRED_REAPER: Mutex<DeferredReaperState> = Mutex::new(DeferredReaperState::new());
static DEFERRED_REAPER_WAKE: Condvar = Condvar::new();

fn poll_deferred_locked(state: &mut DeferredReaperState) -> Vec<DeferredCopier> {
    let mut done = Vec::new();
    let mut index = 0;
    while index < state.entries.len() {
        if state.entries[index].try_reap() {
            done.push(state.entries.remove(index));
        } else {
            index += 1;
        }
    }
    done
}

fn reaper_loop() {
    loop {
        let (done, exit) = {
            let mut state = crate::registry::lock(&DEFERRED_REAPER);
            let done = poll_deferred_locked(&mut state);
            let exit = state.entries.is_empty() || state.stopping;
            if exit {
                state.reaper_active = false;
            }
            (done, exit)
        };
        drop(done);
        if exit {
            return;
        }
        let mut state = crate::registry::lock(&DEFERRED_REAPER);
        if state.entries.is_empty() || state.stopping {
            state.reaper_active = false;
            return;
        }
        let (mut state, _) = DEFERRED_REAPER_WAKE
            .wait_timeout(state, REAPER_POLL_INTERVAL)
            .unwrap_or_else(PoisonError::into_inner);
        if state.entries.is_empty() || state.stopping {
            state.reaper_active = false;
            return;
        }
    }
}

fn ensure_reaper_running_locked(state: &mut DeferredReaperState) -> Option<JoinHandle<()>> {
    if state.reaper_active || state.stopping || state.entries.is_empty() {
        return None;
    }
    let old_thread = state.thread.take();
    match thread::Builder::new()
        .name("rlvd-d3d12-reaper".into())
        .spawn(reaper_loop)
    {
        Ok(handle) => {
            state.reaper_active = true;
            state.thread = Some(handle);
        }
        Err(e) => dbglog!(
            "[rlvd] D3D12 deferred copier reaper spawn failed ({e}); will reap on next init/shutdown"
        ),
    }
    old_thread
}

/// Non-blocking poll of deferred D3D12 copiers, dropping those whose GPU work has now
/// completed or whose hardware device was confirmed removed. Returns the number of
/// still-pending deferred copiers remaining in the queue.
pub fn reap_deferred_copiers() -> usize {
    let mut old_thread = None;
    let (done, pending) = {
        let mut state = crate::registry::lock(&DEFERRED_REAPER);
        let done = poll_deferred_locked(&mut state);
        let pending = state.entries.len();
        if pending > 0 {
            old_thread = ensure_reaper_running_locked(&mut state);
        }
        (done, pending)
    };
    drop(done);
    if let Some(handle) = old_thread {
        let _ = handle.join();
    }
    pending
}

/// Defer dropping `copier` until its GPU commands finish or the hardware device is
/// confirmed removed (`GetDeviceRemovedReason() != S_OK`). Always retains tracked ownership
/// of live D3D12 textures, command allocators, and fences rather than dropping or leaking
/// them while commands may still be in flight.
pub fn defer_drop(mut copier: Copier, device: Arc<Direct3DDevice>, d3d12: ID3D12Device) {
    if !copier.compiling() && copier.try_complete_or_removed(&d3d12) {
        // SAFETY: plain status query on the live D3D12 device.
        if unsafe { d3d12.GetDeviceRemovedReason() }.is_err() {
            device.mark_removed();
        }
        return;
    }
    let done;
    let old_thread;
    {
        let mut state = crate::registry::lock(&DEFERRED_REAPER);
        done = poll_deferred_locked(&mut state);
        state.entries.push(DeferredCopier {
            copier,
            device,
            d3d12,
        });
        let pending = state.entries.len();
        if pending >= DEFERRED_COPIER_CAP {
            dbglog!(
                "[rlvd] D3D12 copier drain incomplete on live device; deferred cleanup retained (queued={pending}/{DEFERRED_COPIER_CAP}; new copy workers blocked until drained)"
            );
        } else {
            dbglog!(
                "[rlvd] D3D12 copier drain incomplete on live device; deferred cleanup (queued={pending})"
            );
        }
        old_thread = ensure_reaper_running_locked(&mut state);
        DEFERRED_REAPER_WAKE.notify_one();
    }
    drop(done);
    if let Some(handle) = old_thread {
        let _ = handle.join();
    }
}

/// Stop and join the background deferred-copier reaper thread on power exit / device cleanup,
/// then perform a final bounded poll to drop entries whose GPU work finishes or whose device
/// is confirmed removed. Any still-live copiers remain safely owned in the static deferred
/// queue rather than being dropped in flight or forgotten.
pub fn shutdown_deferred_reaper() {
    let (handle, done, compilers) = {
        let mut state = crate::registry::lock(&DEFERRED_REAPER);
        state.stopping = true;
        DEFERRED_REAPER_WAKE.notify_all();
        let done = poll_deferred_locked(&mut state);
        // Stop executing code in this DLL before UMDF can unload it. Join
        // outside the registry lock and independently of GPU completion.
        let compilers: Vec<_> = state
            .entries
            .iter_mut()
            .filter_map(|entry| entry.copier.warmup.task.take())
            .collect();
        (state.thread.take(), done, compilers)
    };
    drop(done);
    if let Some(handle) = handle {
        let _ = handle.join();
    }
    for task in compilers {
        let _ = task.join();
    }
    let deadline = Instant::now() + SHUTDOWN_REAP_BUDGET;
    loop {
        let (done_poll, empty) = {
            let mut state = crate::registry::lock(&DEFERRED_REAPER);
            let done_poll = poll_deferred_locked(&mut state);
            (done_poll, state.entries.is_empty())
        };
        drop(done_poll);
        if empty {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        thread::sleep(remaining.min(SHUTDOWN_REAP_POLL));
    }
    let (done_after, remaining) = {
        let mut state = crate::registry::lock(&DEFERRED_REAPER);
        state.stopping = false;
        let done_after = poll_deferred_locked(&mut state);
        (done_after, state.entries.len())
    };
    drop(done_after);
    if remaining > 0 {
        dbglog!(
            "[rlvd] D3D12 deferred copier reaper stopped with {remaining} still-live copier(s) retained safely"
        );
    }
}

#[cfg(test)]
mod tests;

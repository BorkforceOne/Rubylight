//! Capture copies and colour conversion on D3D12 compute queues.
//!
//! D3D11 work waits behind whatever a game has queued on the GPU's graphics
//! engine: beside a game using the whole GPU, the D3D11 colour conversion
//! took 7 ms instead of 0.9 ms and a plain copy 8 ms instead of 0.7 ms. A
//! compute queue runs next to the graphics engine and finished the same
//! work in 0.2-0.3 ms under that load (`examples/d3d12_probe.rs`,
//! `examples/gpu_load.rs`). Captured frames are copied into shared textures
//! on one compute queue ([`Handoff`]) and converted to the encoder's YUV
//! format on another ([`Converter`]); the encoder waits for the conversion's
//! fence on the GPU.

use anyhow::{Context, Result, bail};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, GENERIC_ALL, HANDLE, LUID},
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_11_0,
            Direct3D11::{ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence, ID3D11Texture2D},
            Direct3D12::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{Interface, PCWSTR},
};

use butterpollo_win_abi::shaders::shader_bytecode;

/// Bytes per row for yuv444LinearPixel. Width is bounded by the D3D12 texture limit.
pub(crate) const fn linear_pitch(width: u32) -> u32 {
    width.next_multiple_of(128) * 2
}

fn linear_elements(width: u32, height: u32) -> u32 {
    linear_pitch(width) / 2 * height * 3
}

#[derive(Debug)]
pub(crate) struct LinearRefused;
impl std::fmt::Display for LinearRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("shared linear 4:4:4 input unavailable")
    }
}

impl LinearRefused {
    /// Mark only allocation and sharing failures, never queue waits or dispatch errors.
    pub(crate) fn target<T>(linear: bool, result: Result<T>) -> Result<T> {
        if linear { result.context(Self) } else { result }
    }
}

mod handoff;
mod retained;
pub(crate) use handoff::wait_fence;
pub(crate) use handoff::wait_fence_until;
pub use handoff::*;
#[cfg(test)]
use retained::RETAINED;
pub(crate) use retained::RetainedWork;
pub use retained::drain_retained;
#[cfg(test)]
pub(crate) use retained::retained_count;
use retained::{allow_compute_generation, beside_unfinished_for};
mod convert;
mod device;
pub(crate) mod direct_yuv;
mod fixed;
mod focus;
mod pipeline;

use device::*;
pub use device::{Compute, shareable};
pub(crate) use focus::focus_buffer;
use focus::*;
pub use focus::{FocusSettings, MapView};
pub use pipeline::Converted;
use pipeline::*;
pub(crate) use pipeline::{OutputLayout, format};

impl Compute {
    /// SDR and HDR use the same shader and signature. Keep just these two
    /// immutable objects on this queue, never a converter, target or encoder.
    pub(crate) fn warm_yuv(&self, stop: &dyn Fn() -> bool) -> Result<()> {
        // Quick Sync already warms its D3D11 conversion during device creation.
        if !butterpollo_media_policy::encoder_gpu::is_amd_or_nvidia(self.vendor_id) {
            return Ok(());
        }
        self.ensure_active()?;
        if self.yuv.get().is_none() && !stop() {
            let initial = InitialPipeline::Yuv;
            let (first, count) = initial.uav_range();
            let root = root_signature(&self.device, first, count)?;
            if !stop() {
                let pso = pipeline(&self.device, &root, initial.shader_entry())?;
                let _ = self.yuv.set((root, pso));
            }
        }
        Ok(())
    }
}

/// RGB to NV12, P010 or 8-bit AYUV on the compute queue, with the same shader
/// as the D3D11 converter (scaling, letterboxing, HDR and the colour matrix).
pub struct Converter {
    compute: Arc<Compute>,
    /// Luma and chroma in one pass (`yuv420_cs`, `chroma_pack_cs`, or
    /// `yuv444_ayuv_cs`). `None` on a planar-only converter until `convert` or
    /// `pack_chroma` needs it.
    yuv: Option<(ID3D12RootSignature, ID3D12PipelineState)>,
    /// One stream-specific pipeline alongside the general one, retained for in-flight lists.
    fixed: fixed::Selection,
    /// PyroWave's three planes (`pyro_cs`), made at creation by
    /// [`Self::new_planar`] or when [`Self::convert_planes`] is first used.
    planar: Option<(ID3D12RootSignature, ID3D12PipelineState)>,
    heap: ID3D12DescriptorHeap,
    // The heap and committed upload buffer live at fixed addresses for
    // this converter's lifetime, including across command list resets.
    cpu_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    gpu_start: D3D12_GPU_DESCRIPTOR_HANDLE,
    config_base: u64,
    increment: u32,
    constants: ID3D12Resource,
    mapped: *mut u8,
    slots: Vec<Slot>,
    slot: usize,
    pub values: [u32; 20],
    width: u32,
    height: u32,
    layout: OutputLayout,
    targets: Vec<Target>,
    /// Active cap on pooled YUV targets (`1..=MAX_TARGETS`). Defaults to
    /// `MAX_TARGETS` for AMF (`AMF_SURFACE_LIMIT = 8`); NVENC lowers this to
    /// `d3d12_max_in_flight() + 2` to avoid pinning 8 targets + READBACK buffers.
    max_targets: usize,
    /// Bounded cache of immutable pointer textures for recurring animation shapes.
    pointers: crate::cursor::ShapeCache<ID3D12Resource>,
    /// Bumped whenever a new pointer shape is inserted (which may evict an older one).
    pointer_epoch: u64,
    /// Bounded ring of upload buffers for inline pointer copies across slots.
    pointer_uploads: UploadRing,
    /// Newly created pointer textures waiting to be copied on the next conversion.
    pending_pointers: Vec<PendingPointerUpload>,
    /// Encoder focus, once [`Converter::enable_focus`] made it.
    focus: Option<Box<Focus>>,
    /// `pack_chroma` replaced `convert`, which focus cannot follow.
    packs_chroma: bool,
    /// The couch menu's pass, while an overlay is set.
    menu: menu::Menu,
    /// HDR statistics, once [`Converter::enable_hdr_stats`] made them.
    hdr_stats: Option<Box<hdr_stats::HdrStats>>,
    /// Set by [`Converter::stop_hdr_stats`] so statistics stay disabled even
    /// after `hdr_stats` resources are reclaimed once in-flight passes finish.
    hdr_stats_stopped: bool,
}
// SAFETY: `mapped` and the focus and HDR statistics readback pointers point into buffers this
// converter owns, the D3D12 objects are free-threaded, and the command allocators and lists are
// used only through `&mut self`.
unsafe impl Send for Converter {}
const SLOTS: usize = 4;
/// Descriptors per slot: the source and pointer, up to three planar outputs,
/// then the couch menu's panel image ([`menu::VIEW`]).
const VIEWS: usize = 6;
/// Maximum pooled YUV targets; each target owns 2 permanent UAV descriptors
/// after the slot region so coprime target counts (e.g. 3 targets vs 4 slots)
/// never recreate target UAVs.
const MAX_TARGETS: usize = 8;
const TARGET_UAV_BASE: usize = SLOTS * VIEWS;

impl Converter {
    pub(crate) fn pack_chroma(&mut self) -> Result<()> {
        anyhow::ensure!(
            !matches!(
                self.layout,
                OutputLayout::Ayuv | OutputLayout::Planes444 | OutputLayout::Linear444
            ),
            "packed 4:4:4 does not use native 4:4:4 targets"
        );
        anyhow::ensure!(
            self.focus.is_none(),
            "encoder focus does not support packed 4:4:4"
        );
        let root = match &self.yuv {
            Some((root, _)) => root.clone(),
            None => root_signature(&self.compute.device, 0, 2)?,
        };
        let convert = pipeline(&self.compute.device, &root, b"chroma_pack_cs\0")?;
        self.yuv = Some((root, convert));
        self.packs_chroma = true;
        Ok(())
    }
    /// Verify that the device is active and supports the target texture and typed UAV plane formats.
    pub(super) fn check_yuv_support(&self) -> Result<()> {
        self.compute.ensure_active()?;
        require_format_support(
            &self.compute.device,
            self.layout.texture_format(),
            if self.layout == OutputLayout::Linear444 {
                D3D12_FORMAT_SUPPORT1_BUFFER
            } else {
                D3D12_FORMAT_SUPPORT1_TEXTURE2D
            },
            D3D12_FORMAT_SUPPORT2_NONE,
        )?;
        for &plane in self.layout.uav_formats() {
            require_format_support(
                &self.compute.device,
                plane,
                D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW,
                D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE,
            )?;
        }
        Ok(())
    }
    /// Probe view formats and the actual target allocation before AMF or NVENC
    /// initializes its D3D12 context, so unsupported devices fall back once.
    /// PyroWave uses separate R8/R16 planes and does not need this YUV probe.
    pub(crate) fn prepare_yuv(&mut self) -> Result<()> {
        self.check_yuv_support()?;
        let _ = self.target()?;
        if self.layout == OutputLayout::Ayuv {
            // `target()` created the R8G8B8A8_UINT UAV on DXGI_FORMAT_AYUV;
            // confirm the driver accepted it before NVENC opens its D3D12
            // session (Rubylight #150).
            if let Some(loss) = crate::device_loss::DeviceLost::d3d12(&self.compute.device) {
                self.compute.retire();
                return Err(anyhow::Error::new(loss)
                    .context("D3D12 device rejected R8G8B8A8_UINT UAV on DXGI_FORMAT_AYUV"));
            }
        }
        Ok(())
    }
    pub fn new(compute: Arc<Compute>, width: u32, height: u32, ten_bit: bool) -> Result<Self> {
        Self::new_with_pipeline(
            compute,
            width,
            height,
            OutputLayout::for_420(ten_bit),
            InitialPipeline::Yuv,
        )
    }
    /// A compute converter for packed 4:4:4 on NV12/P010: compiles only
    /// `chroma_pack_cs` upfront instead of compiling and discarding `yuv420_cs`.
    pub fn new_packed(
        compute: Arc<Compute>,
        width: u32,
        height: u32,
        ten_bit: bool,
    ) -> Result<Self> {
        Self::new_with_pipeline(
            compute,
            width,
            height,
            OutputLayout::for_420(ten_bit),
            InitialPipeline::PackedYuv,
        )
    }
    fn new_with_pipeline(
        compute: Arc<Compute>,
        width: u32,
        height: u32,
        layout: OutputLayout,
        initial: InitialPipeline,
    ) -> Result<Self> {
        compute.ensure_active()?;
        if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            bail!("compute conversion needs even, nonzero dimensions");
        }
        // SAFETY: Every call is on the live `compute.device` with descriptions that outlive it, and
        // `constants` (SLOTS * 512 bytes) stays mapped at `mapped` until Unmap in Drop.
        unsafe {
            let device = &compute.device;
            // Never wait on a worker or inherit its error. If it has not
            // finished yet, follow the normal synchronous path.
            let (root, pso) = match (initial, compute.yuv.get()) {
                (InitialPipeline::Yuv, Some(pair)) => pair.clone(),
                _ => {
                    let (first, count) = initial.uav_range();
                    let root = root_signature(device, first, count)?;
                    let pso = pipeline(device, &root, initial.shader_entry())?;
                    (root, pso)
                }
            };
            let (yuv, planar) = match initial {
                InitialPipeline::Yuv
                | InitialPipeline::PackedYuv
                | InitialPipeline::Ayuv
                | InitialPipeline::Planes444
                | InitialPipeline::Linear444 => (Some((root, pso)), None),
                InitialPipeline::Planar => (None, Some((root, pso))),
            };
            let heap: ID3D12DescriptorHeap =
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: (TARGET_UAV_BASE + MAX_TARGETS * 2) as u32,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })?;
            let increment =
                device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            let mut constants: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_UPLOAD,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                // `Config` per slot, then `cbuffer Menu` per slot.
                &buffer_desc((SLOTS * 512) as u64),
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut constants,
            )?;
            let constants = constants.context("no constant buffer")?;
            let mut mapped = std::ptr::null_mut();
            constants.Map(0, None, Some(&mut mapped))?;
            let mut slots = Vec::with_capacity(SLOTS);
            for _ in 0..SLOTS {
                let allocator: ID3D12CommandAllocator =
                    device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE)?;
                let list: ID3D12GraphicsCommandList = device.CreateCommandList(
                    0,
                    D3D12_COMMAND_LIST_TYPE_COMPUTE,
                    &allocator,
                    None,
                )?;
                list.Close()?;
                slots.push(Slot {
                    allocator,
                    list,
                    fence: 0,
                    inputs: [None, None, None],
                    capture: None,
                    outputs: Vec::new(),
                    waits: Vec::new(),
                    pointer_uploads: Vec::new(),
                    stats: 0,
                    source_srv: None,
                    pointer_srv: None,
                    planar_view: None,
                });
            }
            Ok(Self {
                compute,
                yuv,
                fixed: fixed::Selection::General,
                planar,
                cpu_start: heap.GetCPUDescriptorHandleForHeapStart(),
                gpu_start: heap.GetGPUDescriptorHandleForHeapStart(),
                config_base: constants.GetGPUVirtualAddress(),
                heap,
                increment,
                constants,
                mapped: mapped.cast(),
                slots,
                slot: 0,
                values: [0; 20],
                width,
                height,
                layout,
                targets: vec![],
                max_targets: MAX_TARGETS,
                pointers: Default::default(),
                pointer_epoch: 0,
                pointer_uploads: UploadRing::default(),
                pending_pointers: Vec::new(),
                focus: None,
                packs_chroma: initial == InitialPipeline::PackedYuv,
                menu: Default::default(),
                hdr_stats: None,
                hdr_stats_stopped: false,
            })
        }
    }
    /// Cap the converter's YUV target pool to `max_targets` (clamped to `1..=MAX_TARGETS`).
    pub(crate) fn set_max_targets(&mut self, max_targets: usize) {
        self.max_targets = max_targets.clamp(1, MAX_TARGETS);
    }
    pub fn compute(&self) -> &Arc<Compute> {
        &self.compute
    }
    /// Wait for submitted compute conversions, stats and focus passes on this
    /// converter's queue to finish on the GPU. Used during encoder teardown.
    pub(crate) fn wait_idle(&self) {
        self.compute.wait_idle();
    }
    #[cfg(test)]
    pub(crate) fn test_amf_target_states(&self) -> Vec<Option<u32>> {
        self.targets
            .iter()
            .map(|target| {
                crate::amf::gpu::resource_state(&target.texture)
                    .ok()
                    .map(|state| state.0 as u32)
            })
            .collect()
    }
    pub(crate) fn release_completed(&mut self) {
        // All slots and their HDR passes run on this one queue. Work that
        // finishes during the scan can safely wait for the next poll.
        let Some(done) = self.compute.completed_through() else {
            return;
        };
        for slot in &mut self.slots {
            // A queued statistics pass still reads the capture once submitted.
            if slot.stats != hdr_stats::QUEUED && slot.last() <= done {
                slot.capture = None;
                slot.inputs = [None, None, None];
                // Cached planar descriptors use resource addresses as their key.
                // Keep their resources alive until those descriptors are replaced,
                // so a new allocation cannot reuse an address still in the cache.
                if slot.planar_view.is_none() {
                    slot.outputs.clear();
                }
                slot.waits.clear();
                slot.pointer_uploads.clear();
            }
        }
        self.reclaim_stopped_hdr_stats(done);
    }
    pub(crate) fn log_stall(&self) {
        // SAFETY: These live devices and fences are only queried, never waited on.
        let (completed, removed) = unsafe {
            (
                self.compute.fence.GetCompletedValue(),
                self.compute.device.GetDeviceRemovedReason(),
            )
        };
        tracing::warn!(
            priority = self.compute.priority,
            conversion_submitted = self.slots.iter().map(|slot| slot.fence).max().unwrap_or(0),
            conversion_completed = completed,
            d3d12_removed = ?removed,
            "compute conversion progress at stall"
        );
        for (index, target) in self.targets.iter().enumerate() {
            // SAFETY: `target` owns this live fence; the query does not wait.
            let completed = unsafe { target.fence.GetCompletedValue() };
            tracing::warn!(
                index,
                conversion_value = target.value,
                amf_value = ?crate::amf::gpu::fence_value(&target.fence),
                completed,
                owners = Arc::strong_count(&target.texture),
                "conversion surface fence at stall"
            );
        }
    }
}
impl Drop for Converter {
    fn drop(&mut self) {
        let mut work = RetainedWork::new(&self.compute, &self.compute.queue);
        if let Some((root, pipeline)) = &self.yuv {
            work.keep(root);
            work.keep(pipeline);
        }
        if let fixed::Selection::Ready(_, pipeline) = &self.fixed {
            work.keep(pipeline);
        }
        if let Some((root, pipeline)) = &self.planar {
            work.keep(root);
            work.keep(pipeline);
        }
        work.keep(&self.heap);
        work.keep(&self.constants);
        for pointer in self.pointers.values() {
            work.keep(pointer);
        }
        for slot in &mut self.slots {
            work.keep(&slot.allocator);
            work.keep(&slot.list);
            for resource in slot
                .inputs
                .iter()
                .flatten()
                .chain(&slot.outputs)
                .chain(&slot.pointer_uploads)
            {
                work.keep(resource);
            }
            for fence in &slot.waits {
                work.keep(fence);
            }
            if let Some(capture) = slot.capture.take() {
                work.captures.push(capture);
            }
        }
        self.pointer_uploads.retain(&mut work);
        for pending in &self.pending_pointers {
            work.keep(&pending.texture);
        }
        for target in &self.targets {
            work.keep(target.texture.as_ref());
            work.waits.push((target.fence.clone(), target.last()));
        }
        if let Some(focus) = &self.focus {
            focus.retain(&mut work);
        }
        self.menu.retain(&mut work);
        if let Some(stats) = &self.hdr_stats {
            stats.retain(&mut work);
        }
        work.finish(&self.compute);
        // SAFETY: `constants` was mapped once in `new`, and nothing writes through `mapped` after
        // this. Unmap ends CPU access; retained GPU work still owns the resource.
        unsafe { self.constants.Unmap(0, None) };
        if let Some(focus) = &self.focus {
            focus.unmap();
        }
        if let Some(stats) = &self.hdr_stats {
            stats.unmap();
        }
    }
}
#[cfg(test)]
#[path = "compute_focus_tests.rs"]
mod focus_tests;
#[path = "compute_frame_warp.rs"]
pub mod frame_warp;
#[path = "compute_hdr_stats.rs"]
pub(crate) mod hdr_stats;
#[path = "compute_menu.rs"]
mod menu;
pub(crate) use menu::{KEEP_CLOSED as KEEP_MENU_CLOSED, MAKE_AFTER as MAKE_MENU_AFTER};
mod planar;
pub use hdr_stats::{HDR_STATS_BINS, HdrStatsReadout};
use planar::InitialPipeline;
pub use planar::Planes;
#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod ayuv_tests;
/// A closed gate makes a queue as slow as a test needs, whatever the card. Dropping it, also after a
/// failed assertion, lets the queue go on.
#[cfg(test)]
pub(crate) struct Gate(ID3D12Fence);
#[cfg(test)]
impl Gate {
    pub(crate) fn before(compute: &Compute) -> Result<Self> {
        // SAFETY: The new fence and the queue belong to the same live device.
        unsafe {
            let gate = Self(compute.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?);
            compute.queue.Wait(&gate.0, 1)?;
            Ok(gate)
        }
    }
}
#[cfg(test)]
impl Drop for Gate {
    fn drop(&mut self) {
        // SAFETY: Only this test signals its live fence.
        let _ = unsafe { self.0.Signal(1) };
    }
}
#[cfg(test)]
#[path = "compute/tests/direct.rs"]
mod direct_tests;
#[cfg(test)]
mod planes_tests;
#[cfg(test)]
pub(crate) mod readback;
#[cfg(test)]
mod tests;

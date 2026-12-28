//! Native-sized BGRA8 to NV12 and linear scRGB to P010 on the IddCx worker's compute queue.
//! Uses the host's color.hlsl (GPL-3.0, credits in the shader and NOTICE). This module also
//! runs in the Windows graphics tests, which supply the same shader without linking WDF.
//! Rubylight, 2026-12-28 · https://github.com/RamazanKara/Rubylight

use std::mem::ManuallyDrop;

use rubylight_vdisplay_proto::control::DirectRgb;
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R16_UNORM,
    DXGI_FORMAT_R16G16_UNORM,
};
use windows::core::{Error, Result};

/// One table per in-flight list. The source and a null pointer SRV are followed by Y and UV.
const VIEWS: usize = 4;
const HEAP: D3D12_DESCRIPTOR_HEAP_TYPE = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;

/// Cold pipeline creation is independent of the display dimensions and
/// encoder color parameters. These are bound only at a generation change.
pub(crate) struct Pipeline {
    pub(crate) ten_bit: bool,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

impl Pipeline {
    pub(crate) fn new(device: &ID3D12Device, ten_bit: bool, shader: &[u8]) -> Result<Self> {
        let root = root_signature(device)?;
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: shader.as_ptr().cast(),
                BytecodeLength: shader.len(),
            },
            ..Default::default()
        };
        // SAFETY: the shader and root signature outlive creation. Release the descriptor's
        // cloned reference once, including on failure.
        unsafe {
            let pipeline = device.CreateComputePipelineState(&desc);
            ManuallyDrop::drop(&mut desc.pRootSignature);
            Ok(Self {
                ten_bit,
                root,
                pipeline: pipeline?,
            })
        }
    }
}

pub(crate) struct Direct {
    device: ID3D12Device,
    conversion: DirectRgb,
    planes: [DXGI_FORMAT; 2],
    pub(super) root: ID3D12RootSignature,
    pub(super) pipeline: ID3D12PipelineState,
    pub(super) heap: ID3D12DescriptorHeap,
    stride: usize,
}

impl Direct {
    pub(crate) fn new(
        device: &ID3D12Device,
        conversion: DirectRgb,
        prepared: &Pipeline,
        lists: usize,
    ) -> Result<Self> {
        if prepared.ten_bit != conversion.ten_bit() {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let planes = if conversion.ten_bit() {
            [DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM]
        } else {
            [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM]
        };
        // Creating a descriptor reports no error, so check both plane writes before recording.
        require_format(
            device,
            DXGI_FORMAT(conversion.source_format() as i32),
            D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_SHADER_LOAD,
            D3D12_FORMAT_SUPPORT2_NONE,
        )?;
        require_format(
            device,
            DXGI_FORMAT(conversion.target_format() as i32),
            D3D12_FORMAT_SUPPORT1_TEXTURE2D,
            D3D12_FORMAT_SUPPORT2_NONE,
        )?;
        for format in planes {
            require_format(
                device,
                format,
                D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW,
                D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE,
            )?;
        }
        let count = u32::try_from(lists.saturating_mul(VIEWS))
            .map_err(|_| Error::from_hresult(E_INVALIDARG))?;
        // SAFETY: this heap owns one descriptor table per in-flight list.
        unsafe {
            Ok(Self {
                device: device.clone(),
                conversion,
                planes,
                root: prepared.root.clone(),
                pipeline: prepared.pipeline.clone(),
                heap: device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: HEAP,
                    NumDescriptors: count,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })?,
                stride: device.GetDescriptorHandleIncrementSize(HEAP) as usize,
            })
        }
    }

    fn single_texture(desc: &D3D12_RESOURCE_DESC) -> bool {
        desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && desc.DepthOrArraySize == 1
            && desc.MipLevels == 1
            && desc.SampleDesc.Count == 1
            && desc.SampleDesc.Quality == 0
    }

    /// Also used before warmup, while a refusal can leave the RGB ring intact.
    pub(crate) fn shader_readable(desc: &D3D12_RESOURCE_DESC) -> bool {
        Self::single_texture(desc)
            && !desc
                .Flags
                .contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
    }

    fn fits(&self, desc: &D3D12_RESOURCE_DESC, format: u32) -> bool {
        desc.Width == u64::from(self.conversion.width())
            && desc.Height == self.conversion.height()
            && desc.Format.0 as u32 == format
    }

    pub(crate) fn supports_source(&self, desc: &D3D12_RESOURCE_DESC) -> bool {
        Self::shader_readable(desc) && self.fits(desc, self.conversion.source_format())
    }

    pub(crate) fn supports_target(&self, desc: &D3D12_RESOURCE_DESC) -> bool {
        Self::single_texture(desc)
            && self.fits(desc, self.conversion.target_format())
            && desc
                .Flags
                .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
    }

    /// # Safety
    /// The open compute list and both validated, COMMON textures belong to this device.
    /// The caller owns descriptor slot `index` within the allocated list count and keeps
    /// this pipeline, that slot and both textures alive and unchanged through completion.
    pub(crate) unsafe fn record(
        &self,
        list: &ID3D12GraphicsCommandList,
        index: usize,
        source: &ID3D12Resource,
        target: &ID3D12Resource,
    ) {
        let offset = index * VIEWS * self.stride;
        let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT(self.conversion.source_format() as i32),
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV {
                    MipLevels: 1,
                    ..Default::default()
                },
            },
        };
        // SAFETY: the caller owns this list's four descriptors and the validated textures.
        // The source promotes implicitly for shader reads and any retained snapshot copy,
        // then decays to COMMON. Both output planes return to COMMON before the written fence.
        unsafe {
            let cpu = self.heap.GetCPUDescriptorHandleForHeapStart();
            let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: cpu.ptr + offset + i * self.stride,
            };
            self.device
                .CreateShaderResourceView(source, Some(&srv), at(0));
            self.device
                .CreateShaderResourceView(None, Some(&srv), at(1));
            for (plane, format) in self.planes.into_iter().enumerate() {
                let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Texture2D: D3D12_TEX2D_UAV {
                            MipSlice: 0,
                            PlaneSlice: plane as u32,
                        },
                    },
                };
                self.device
                    .CreateUnorderedAccessView(target, None, Some(&uav), at(2 + plane));
            }
            let gpu = self.heap.GetGPUDescriptorHandleForHeapStart();
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRootSignature(&self.root);
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetComputeRoot32BitConstants(0, 20, self.conversion.values().as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(
                1,
                D3D12_GPU_DESCRIPTOR_HANDLE {
                    ptr: gpu.ptr + offset as u64,
                },
            );
            transition(
                list,
                target,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            list.Dispatch(
                self.conversion.width().div_ceil(16),
                self.conversion.height().div_ceil(16),
                1,
            );
            transition(
                list,
                target,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COMMON,
            );
        }
    }
}

fn require_format(
    device: &ID3D12Device,
    format: DXGI_FORMAT,
    first: D3D12_FORMAT_SUPPORT1,
    second: D3D12_FORMAT_SUPPORT2,
) -> Result<()> {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
        Format: format,
        ..Default::default()
    };
    // SAFETY: the selector, structure and byte count agree.
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_FORMAT_SUPPORT,
            (&raw mut support).cast(),
            size_of_val(&support) as u32,
        )?;
    }
    if !support.Support1.contains(first) || !support.Support2.contains(second) {
        return Err(Error::new(
            E_FAIL,
            "unsupported direct conversion texture format",
        ));
    }
    Ok(())
}

fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature> {
    let ranges = [
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 2,
            ..Default::default()
        },
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 2,
            OffsetInDescriptorsFromTableStart: 2,
            ..Default::default()
        },
    ];
    let params = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    Num32BitValues: 20,
                    ..Default::default()
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 2,
                    pDescriptorRanges: ranges.as_ptr(),
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    // SAFETY: the parameter and range arrays live through serialization. The blob
    // owns its reported bytes until CreateRootSignature returns.
    unsafe {
        let mut blob = None;
        D3D12SerializeRootSignature(
            &D3D12_ROOT_SIGNATURE_DESC {
                NumParameters: 2,
                pParameters: params.as_ptr(),
                ..Default::default()
            },
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            None,
        )?;
        let blob = blob.ok_or_else(|| Error::from_hresult(E_FAIL))?;
        device.CreateRootSignature(
            0,
            std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()),
        )
    }
}

/// # Safety
/// The open list owns the live texture in `before` across both planes.
pub(super) unsafe fn transition(
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let mut barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(texture.clone())),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    // SAFETY: this is a transition with one cloned reference, released after recording.
    unsafe {
        list.ResourceBarrier(std::slice::from_ref(&barrier));
        let mut transition = ManuallyDrop::take(&mut barrier.Anonymous.Transition);
        ManuallyDrop::drop(&mut transition.pResource);
    }
}

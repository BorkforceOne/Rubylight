//! How a driver opened with an older API reads the session's structures.
//! NVIDIA changed the length of three of them between API versions, and the
//! fake drivers share the SDK 13.0 types with the code under test, which hides
//! that. The offsets are those a compiler gives for each SDK's own
//! `nvEncodeAPI.h` (11.0, 12.0, 12.1, 12.2 and 13.0).

use super::*;

/// Reserved bytes a driver reads past the SDK 13.0 structure must be zero.
///
/// # Safety
/// `parameters` is valid for `offset` + 8 bytes.
unsafe fn reserved<T>(parameters: *const T, offset: usize) {
    // SAFETY: Per the contract.
    let bytes = unsafe { parameters.cast::<u8>().add(offset).cast::<u64>().read() };
    assert_eq!(bytes, 0, "the reserved bytes at {offset} must be zero");
}
/// # Safety
/// `parameters` is valid for the structure's length in `api`.
pub(in crate::nvenc) unsafe fn initialize(
    parameters: *const NV_ENC_INITIALIZE_PARAMS,
    api: ApiVersion,
) -> NV_ENC_INITIALIZE_PARAMS {
    // SAFETY: Per the contract: 1808 bytes up to API 12.1, 1800 from 12.2.
    unsafe {
        if api < ApiVersion(12, 2) {
            reserved(parameters, 1800);
        }
        *parameters
    }
}
/// The structure with the flags `api` finds at its own offset.
///
/// # Safety
/// `parameters` is valid for the structure's length in `api`.
pub(in crate::nvenc) unsafe fn reconfigure(
    parameters: *const NV_ENC_RECONFIGURE_PARAMS,
    api: ApiVersion,
) -> NV_ENC_RECONFIGURE_PARAMS {
    // SAFETY: Per the contract: 1824 bytes up to API 12.1, 1816 from 12.2.
    unsafe {
        let mut read = *parameters;
        if api < ApiVersion(12, 2) {
            // The last reserved pointer of `reInitEncodeParams`, then the flags.
            reserved(parameters, 1808);
            let flags = parameters.cast::<u8>().add(1816).cast::<u32>().read();
            assert_eq!(flags >> 2, 0, "the reserved flags must be zero");
            read.set_resetEncoder(flags & 1);
            read.set_forceIDR(flags >> 1);
        }
        read
    }
}
/// # Safety
/// `parameters` is valid for the structure's length in `api`.
pub(in crate::nvenc) unsafe fn lock(parameters: *const NV_ENC_LOCK_BITSTREAM, api: ApiVersion) {
    if api == ApiVersion(12, 1) {
        // SAFETY: Per the contract: 1552 bytes in API 12.1 alone.
        unsafe { reserved(parameters, 1544) };
    }
}

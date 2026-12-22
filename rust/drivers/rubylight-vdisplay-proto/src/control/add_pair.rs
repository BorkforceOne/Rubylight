//! The create request with a second size (`IOCTL_ADD_PAIR`).
//!
//! Part of Rubylight's virtual display control plane, based on punktfunk's `pf-driver-proto`
//! by Enrico Bühler (unom), MIT OR Apache-2.0 (<https://github.com/unom/punktfunk>).

use super::{AddRequest, Reader, WireError, Writer};
use crate::modes;

/// [`super::IOCTL_ADD_PAIR`] input: an [`AddRequest`] byte for byte, then the other size as
/// two `u32`. The monitor is the one the plain request would create, with the same preferred
/// timing and EDID. The other size only joins its mode list, at the same rates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddPairRequest {
    pub add: AddRequest,
    pub other_width: u32,
    pub other_height: u32,
}

impl AddPairRequest {
    pub const SIZE: usize = AddRequest::SIZE + 8;

    #[must_use]
    pub fn encode(&self) -> [u8; Self::SIZE] {
        Writer::new()
            .bytes(&self.add.encode())
            .u32(self.other_width)
            .u32(self.other_height)
            .finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(bytes, Self::SIZE)?;
        let request = Self {
            add: AddRequest::decode(&r.take::<{ AddRequest::SIZE }>())?,
            other_width: r.u32(),
            other_height: r.u32(),
        };
        request.validate()?;
        Ok(request)
    }

    pub fn validate(&self) -> Result<(), WireError> {
        self.add.validate()?;
        if !modes::valid_mode(self.other_width, self.other_height, self.add.refresh_mhz)
            || self.other() == (self.add.width, self.add.height)
        {
            return Err(WireError::Invalid("other size"));
        }
        Ok(())
    }

    #[must_use]
    pub fn other(&self) -> (u32, u32) {
        (self.other_width, self.other_height)
    }
}

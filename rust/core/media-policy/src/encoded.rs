//! Codec output, packetizer view and format errors for host video encoders.

use anyhow::Result;

/// How `Encoded::bytes` relates to a picture. Only slice delivery
/// (`video_slice_delivery`: AMF's slice output mode, NVENC's subframe
/// readback) returns anything but `Whole`: a P-frame then comes as `Slice`
/// units in order, ending with `Last`, all of one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Whole,
    Slice { index: u32 },
    Last { index: u32 },
}

pub struct Encoded {
    pub bytes: Vec<u8>,
    /// How `bytes` go on the wire. `None` sends them as they are. PyroWave
    /// sets its record framing or older clients' container here, as pieces of
    /// `bytes`, which the packetizer copies straight into packets
    /// ([`Self::payload`]): `bytes` then holds the codec's own output.
    pub framing: Option<crate::pyrowave::Framing>,
    pub unit: Unit,
    pub idr: bool,
    pub after_invalidation: bool,
    /// AMF marked this frame into a long-term reference slot (`ltr::Plan::mark.is_some()`),
    /// eligible for `EXTRA_FLAG_LTR_FRAME` (`0x01`) when `rlLtrAck=1` is negotiated.
    pub ltr_marked: bool,
    /// Driver-read AMF frame limit, or NVENC's VBV bound, at submission. None
    /// means unavailable or unsupported; Some(0) means AMF's
    /// unrestricted/default setting.
    pub frame_cap_bytes: Option<u64>,
    /// The encoder made this keyframe again in place of an oversize scene cut.
    pub reencoded: bool,
    /// The pace-based budget the host asked the encoder to hold this frame to
    /// (the last `set_frame_cap`), against which a keyframe's size is judged.
    pub frame_cap_target: Option<u64>,
    /// Submission through completed codec output, including asynchronous work.
    pub latency: Option<std::time::Duration>,
    /// When the hardware first reported the frame complete (the NVENC
    /// fence/event, AMF's output-thread push, or PyroWave's settle), before
    /// this thread collected it. `None` for an encoder that does not say:
    /// the collect stage is then zero and the whole span stays `latency`.
    pub ready_at: Option<std::time::Instant>,
    pub presentation: Option<std::time::Instant>,
}
impl Encoded {
    /// The picture as the packetizer reads it: `bytes`, or `bytes` framed.
    pub fn payload(&self) -> Result<crate::pyrowave::Payload<'_>> {
        Ok(match &self.framing {
            None => crate::pyrowave::Payload::Bytes(&self.bytes),
            Some(framing) => framing.view(&self.bytes)?.into(),
        })
    }
    /// Bytes the picture takes on the wire, before packet headers.
    pub fn wire_len(&self) -> usize {
        self.framing
            .as_ref()
            .map_or(self.bytes.len(), crate::pyrowave::Framing::len)
    }
}
/// A large frame's buffer goes back to the encoders' pool
/// ([`crate::frame_pool`]) when the sender is done with it.
impl Drop for Encoded {
    fn drop(&mut self) {
        crate::frame_pool::give(std::mem::take(&mut self.bytes));
    }
}

/// A stream size the encoder cannot take: no driver update or sign in helps,
/// a lower resolution on the device does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeTooLarge {
    pub encoder: &'static str,
    pub width: u32,
    pub height: u32,
    /// The largest width and height, where the driver says them.
    pub max: Option<(u32, u32)>,
}
impl std::fmt::Display for SizeTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}x{} is larger than {} on this GPU can encode",
            self.width, self.height, self.encoder
        )?;
        if let Some((width, height)) = self.max {
            write!(f, " (at most {width}x{height})")?;
        }
        f.write_str("; choose a lower resolution on the device")
    }
}
impl std::error::Error for SizeTooLarge {}

/// A codec or picture format the GPU's encoder does not have, in words that
/// say what to choose instead: no driver update or sign in adds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotOnThisGpu(pub String);
impl std::fmt::Display for NotOnThisGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for NotOnThisGpu {}

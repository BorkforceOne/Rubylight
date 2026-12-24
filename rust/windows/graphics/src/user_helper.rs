//! Bounded JSON messages for the graphics helpers in the signed-in user's session.
use anyhow::{Result, ensure};
pub use butterpollo_media_policy::user_helper::*;
use serde::{Serialize, de::DeserializeOwned};

pub(crate) trait HelperPipeExt {
    fn send_json<T: Serialize>(&self, message: &T) -> Result<()>;
    fn receive_json<T: DeserializeOwned>(&self) -> Result<Option<T>>;
}
impl<P: HelperPipe + ?Sized> HelperPipeExt for P {
    fn send_json<T: Serialize>(&self, message: &T) -> Result<()> {
        let bytes = serde_json::to_vec(message)?;
        ensure!(
            bytes.len() <= MESSAGE_LIMIT,
            "helper message exceeds its bound"
        );
        self.send_bytes(&bytes)
    }
    fn receive_json<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        let Some(bytes) = self.receive_bytes()? else {
            return Ok(None);
        };
        ensure!(bytes.len() <= MESSAGE_LIMIT, "oversized helper message");
        Ok(Some(serde_json::from_slice(&bytes)?))
    }
}

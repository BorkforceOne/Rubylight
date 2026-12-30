//! The message channel between the host and a Work desktop, of which there is none on macOS.
use butterpollo_session::workstation::{presentation::bridge::Port, provider::ProviderError};

pub struct WorkstationMedia(std::convert::Infallible);
impl Port for WorkstationMedia {
    fn try_send(&mut self, _data: &[u8]) -> Result<bool, ProviderError> {
        match self.0 {}
    }
    fn try_receive(&mut self) -> Result<Option<Vec<u8>>, ProviderError> {
        match self.0 {}
    }
}

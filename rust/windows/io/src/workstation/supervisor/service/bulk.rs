//! Win32 clipboard file lists and the bounded private pipe transport.
use super::{Awake, Duration, Result, WorkstationMedia, ensure};
pub use butterpollo_session::workstation::supervisor::rpc::bulk::*;
use std::path::PathBuf;

pub fn paths(paths: &[PathBuf]) -> Result<Payload> {
    ensure!(!paths.is_empty() && paths.len() <= 128);
    Payload::files(Bytes(crate::clipboard::encode_dropfiles(paths)?))
}
pub fn into_paths(data: Payload) -> Result<Vec<PathBuf>> {
    let paths = crate::clipboard::decode_dropfiles(data.file_data()?)?;
    ensure!(!paths.is_empty() && paths.len() <= 128);
    Ok(paths)
}

pub(in crate::workstation) fn send(
    data: &Payload,
    pipe: &WorkstationMedia,
    until: Awake,
) -> Result<()> {
    data.send_parts(|part| {
        loop {
            ensure!(Awake::now() < until);
            if pipe.try_send(part)? {
                return Ok(());
            }
            super::super::wait_for_pipe(Duration::from_micros(250));
        }
    })
}
pub(in crate::workstation) fn receive(
    data: &mut Payload,
    pipe: &WorkstationMedia,
    until: Awake,
) -> Result<()> {
    data.receive_parts(|part| {
        loop {
            ensure!(Awake::now() < until);
            if pipe.try_receive_into(part)? {
                return Ok(());
            }
            super::super::wait_for_pipe(Duration::from_micros(250));
        }
    })
}

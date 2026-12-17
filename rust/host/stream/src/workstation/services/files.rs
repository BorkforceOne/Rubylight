//! Uploads stage privately and become visible only after transfer digest,
//! device continuity and the final permission check all succeed.
use super::*;
use butterpollo_session::workstation::transfer::{
    DestinationId, FileVersion, ShareId, storage::PrivateSlot,
};
use butterpollo_win_io::user_folder::UserFolder;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
};

#[derive(Default)]
pub(super) struct Uploads {
    names: Vec<String>,
    proposed: Option<String>,
    active: Option<(String, u64, service::Link, String)>,
}
impl Uploads {
    pub fn remember(&mut self, item: &clipboard::Item) {
        self.names = match item {
            clipboard::Item::Files(entries) => entries.iter().map(|e| e.name.clone()).collect(),
            _ => vec![],
        };
    }
    pub fn prepare(
        &mut self,
        h: &Shared,
        m: &Attachment,
        offer: Option<service::Offer>,
        resume: bool,
    ) -> Option<FileRequest> {
        if resume {
            let (device, generation, link, _) = self.active.as_ref()?;
            return (*device == m.device && *generation == m.generation)
                .then_some(FileRequest::Resume(*link));
        }
        let offer = offer?;
        let name = self.names.get(offer.index)?.clone();
        butterpollo_session::file_transfer::check_name(&name).ok()?;
        // Never use a peer name as the staging path. A new exclusive
        // delete-on-close file disappears on abort, revocation or crash.
        let path = h
            .directory
            .join(format!("work-{}.part", uuid::Uuid::new_v4()));
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(0x04000000)
            .open(path)
            .ok()?;
        let share = ShareId::new(1).ok()?;
        let destination = DestinationId::new(1).ok()?;
        let version = FileVersion::new(1).ok()?;
        let staging = PrivateSlot::new(f, share, destination, version).ok()?;
        self.proposed = Some(name);
        Some(FileRequest::Begin(Box::new((
            offer,
            service::Target::Upload {
                staging,
                share,
                destination,
                version,
            },
        ))))
    }
    pub fn bound(&mut self, m: &Attachment, link: service::Link) {
        if let Some(name) = self.proposed.take() {
            self.active = Some((m.device.clone(), m.generation, link, name));
        } else if let Some((_, _, prior, _)) = &mut self.active {
            *prior = link;
        }
    }
    pub fn commit(
        &mut self,
        m: &Attachment,
        mut file: File,
        allowed: &dyn Fn() -> bool,
    ) -> anyhow::Result<()> {
        let Some((device, generation, _, name)) = self.active.take() else {
            anyhow::bail!("no approved upload")
        };
        ensure!(m.device == device && generation == m.generation && allowed());
        let root = UserFolder::open(None)?;
        let folder = UserFolder::open(Some(&root.path().join("Workstation")))?;
        let mut upload = folder.create_part(&name)?;
        let mut buf = vec![0; 65536];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            ensure!(allowed());
            upload.write_all(&buf[..n])?;
        }
        ensure!(allowed());
        upload.finish()?;
        Ok(())
    }
}

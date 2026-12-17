//! Clipboard I/O belongs to the pinned child worker. A successful Work
//! attachment does not opt a device into either sharing direction.

use super::{Coordinator, ProviderError, ProviderSession};
use crate::workstation::{
    ActionKind, Attachment, AttachmentId, Role,
    child::{ChildDesktop, ChildProvider, ChildWorker},
    transfer::{
        DestinationId, FileVersion, Sha256Digest, ShareId, SourceId, TransferDirection,
        TransferSpec,
    },
};
use rand::{RngCore as _, rngs::OsRng};
use rubylight_wire::work_bind;
use rubylight_wire::work_clipboard::{Access, Channel};
pub use rubylight_wire::work_clipboard::{
    Error, FileEntry, Format, Invitation, Item, OfferId, Request, Revision,
};
use zeroize::Zeroizing;

/// Implement only inside a verified child. Reads must match the requested
/// revision and format before and after the operation. Writes must compare
/// the destination revision while the clipboard is exclusively held. File
/// references are pending offers. They may never become OS paths directly.
/// Recheck the privacy watch and call `authorized` after obtaining exclusive
/// access, immediately before reading or publishing. Refuse on loss and
/// never queue a read or a write for later execution.
/// An outer error signals lost isolation or a failed worker. An inner error
/// is an ordinary refusal such as a changed destination or unsupported format.
pub trait ClipboardWorker: ChildWorker {
    /// Sample metadata only. Never copy contents that predate a binding.
    fn revision(&mut self, session: &ProviderSession) -> Result<Revision, ProviderError>;

    fn copy(
        &mut self,
        session: &ProviderSession,
        revision: Revision,
        format: Format,
        authorized: &dyn Fn() -> bool,
    ) -> Result<Result<Item, Error>, ProviderError>;

    fn paste(
        &mut self,
        session: &ProviderSession,
        expected: Revision,
        item: Item,
        authorized: &dyn Fn() -> bool,
    ) -> Result<Result<Revision, Error>, ProviderError>;
}

/// Local handle captured when subscribing to changes. Even on the same
/// attachment, an old callback cannot operate on a replacement subscription.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Link([u8; 16]);

/// Explicitly selected by the receiver. For uploads, the host resolves its
/// own share, destination and current version from its approved storage.
pub enum Destination {
    Device(DestinationId),
    Workspace {
        share: ShareId,
        destination: DestinationId,
        version: FileVersion,
    },
}

struct Offer {
    outbound: bool,
    files: Vec<Option<FileMetadata>>,
}

struct FileMetadata {
    share: ShareId,
    source: SourceId,
    version: FileVersion,
    size: u64,
    sha256: Sha256Digest,
}

impl Offer {
    /// Retain the identifiers and digest needed for the transfer, never the
    /// clipboard contents, file names, or a requested local path.
    fn from_item(item: &Item, outbound: bool) -> Result<Option<Self>, Error> {
        let Item::Files(entries) = item else {
            return Ok(None);
        };
        item.validate()?;
        let mut files = Vec::with_capacity(entries.len());
        for entry in entries {
            files.push(Some(FileMetadata {
                share: ShareId::new(entry.share).map_err(|_| Error::Invalid)?,
                source: SourceId::new(entry.source).map_err(|_| Error::Invalid)?,
                version: FileVersion::new(entry.version).map_err(|_| Error::Invalid)?,
                size: entry.size,
                sha256: Sha256Digest::new(entry.sha256),
            }));
        }
        Ok(Some(Self { outbound, files }))
    }
}

pub(super) struct Bound {
    link: Link,
    paired: bool,
    offer: Option<Offer>,
    pub(super) owner: AttachmentId,
    channel: Channel,
    local: Revision,
}

impl<D: ChildDesktop, W: ClipboardWorker> Coordinator<ChildProvider<D, W>> {
    fn check_owner(&self, owner: &Attachment) -> Result<(), Error> {
        if owner.role != Role::Control
            || !self
                .workstation()
                .is_some_and(|p| p.validate_attachment(owner).is_ok())
        {
            return Err(Error::Denied);
        }
        Ok(())
    }

    /// The caller obtains the attachment from the authenticated stream.
    /// No public endpoint accepts a device ID, key or workstation target.
    pub fn bind_clipboard(
        &mut self,
        owner: &Attachment,
        request: Request,
    ) -> Result<(Link, Invitation), Error> {
        self.bind_clipboard_with(owner, request, false, |id, access| {
            let mut secret = Zeroizing::new([0u8; 32]);
            OsRng
                .try_fill_bytes(&mut secret[..])
                .map_err(|_| Error::Unavailable)?;
            Channel::pair(
                &mut secret,
                id,
                &owner.workspace_token(),
                owner.generation,
                request.challenge,
                access,
            )
        })
    }

    /// Called only on the controller's authenticated Work connection. The
    /// caller resolves the attachment and sends the reply on that connection.
    /// A failed write withdraws this exact route before returning.
    pub fn bind_clipboard_tls(
        &mut self,
        owner: &Attachment,
        tls: &mut work_bind::Server,
        record: &[u8],
        send: impl FnOnce(&work_bind::Response) -> bool,
    ) -> Result<Link, Error> {
        let id = tls.connection_id();
        let binding = tls.receive(&owner.workspace_token(), owner.generation, record)?;
        let (work_bind::Request::Clipboard(request)
        | work_bind::Request::InterleavedClipboard(request)) = binding.request()
        else {
            return Err(Error::Invalid);
        };
        self.pin_controller(owner, id)?;
        let (link, response) = self.bind_clipboard_with(owner, request, true, |id, access| {
            binding.clipboard(id, access).map_err(Into::into)
        })?;
        if !send(&response) {
            self.close_clipboard(owner, link)?;
            return Err(Error::Unavailable);
        }
        Ok(link)
    }

    fn bind_clipboard_with<T>(
        &mut self,
        owner: &Attachment,
        request: Request,
        paired: bool,
        issue: impl FnOnce([u8; 16], Access) -> Result<(Channel, T), Error>,
    ) -> Result<(Link, T), Error> {
        self.check_owner(owner)?;
        if self.clipboard.is_some() {
            return Err(Error::Conflict);
        }
        self.recheck_isolation().map_err(|_| Error::Unavailable)?;
        self.check_owner(owner)?;
        let p = self
            .workstation()
            .and_then(|ws| ws.permissions(&owner.device))
            .ok_or(Error::Denied)?;
        let access = Access {
            read: p.clipboard_read,
            write: p.clipboard_write,
            files_read: p.clipboard_read && p.files_read,
            files_write: p.clipboard_write && p.files_write,
        }
        .intersect(request.directions);
        if !access.read && !access.write || request.challenge == [0; 16] {
            return Err(Error::Denied);
        }
        let local =
            self.with_clipboard(owner, |worker, session, _| worker.revision(session).map(Ok))?;
        self.check_owner(owner)?;
        let mut id = [0; 16];
        OsRng
            .try_fill_bytes(&mut id)
            .map_err(|_| Error::Unavailable)?;
        let (channel, invite) = issue(id, access)?;
        let link = Link(id);
        self.clipboard = Some(Bound {
            link,
            paired,
            offer: None,
            owner: owner.id,
            channel,
            local,
        });
        Ok((link, invite))
    }

    pub(in crate::workstation) fn has_clipboard(&mut self, owner: &Attachment, link: Link) -> bool {
        self.bound(owner, link).is_ok()
    }

    pub fn close_clipboard(&mut self, owner: &Attachment, link: Link) -> Result<(), Error> {
        self.bound(owner, link)?;
        self.clipboard = None;
        Ok(())
    }

    fn bound(&mut self, owner: &Attachment, link: Link) -> Result<&mut Bound, Error> {
        self.check_owner(owner)?;
        self.clipboard
            .as_mut()
            .filter(|b| b.owner == owner.id && b.link == link)
            .ok_or(Error::Stale)
    }

    pub(in crate::workstation) fn authorize_clipboard(
        &mut self,
        owner: &Attachment,
        link: Link,
        outbound: bool,
        files: bool,
    ) -> Result<(), Error> {
        let c = &self.bound(owner, link)?.channel;
        let (allowed, clipboard, file) = if outbound {
            (
                c.can_send(files),
                ActionKind::ClipboardRead,
                ActionKind::FilesRead,
            )
        } else {
            (
                c.can_receive(files),
                ActionKind::ClipboardWrite,
                ActionKind::FilesWrite,
            )
        };
        if !allowed {
            return Err(Error::Denied);
        }
        for kind in [Some(clipboard), files.then_some(file)]
            .into_iter()
            .flatten()
        {
            let action = self.queue(owner, kind).map_err(|_| Error::Denied)?;
            if self.dispatch(action).map_err(|_| Error::Unavailable)? != kind {
                return Err(Error::Denied);
            }
        }
        self.bound(owner, link)?;
        Ok(())
    }

    fn with_clipboard<T>(
        &mut self,
        owner: &Attachment,
        call: impl FnOnce(
            &mut W,
            &ProviderSession,
            &dyn Fn() -> bool,
        ) -> Result<Result<T, Error>, ProviderError>,
    ) -> Result<T, Error> {
        let session = self.provider_session.as_ref().ok_or(Error::Unavailable)?;
        let authorized = super::io_authority(
            owner.id,
            self.start_access.as_ref(),
            self.controller.as_ref(),
            self.window_input.as_ref(),
        );
        let result = self.provider.checked(
            session.generation,
            Some(&session.identity),
            |worker, _, pinned| {
                if pinned.is_none() {
                    return Err(ProviderError::Unavailable);
                }
                if !authorized() {
                    return Ok(Err(Error::Stale));
                }
                call(worker, session, &authorized)
            },
        );
        let Ok(value) = result else {
            self.block_current().map_err(|_| Error::Unavailable)?;
            return Err(Error::Unavailable);
        };
        // A failed copy can coincide with a route change too. Never leak
        // bytes or retry a possibly applied write if the reply is uncertain.
        self.recheck_isolation().map_err(|_| Error::Unavailable)?;
        value
    }

    pub fn copy_clipboard(
        &mut self,
        owner: &Attachment,
        link: Link,
        revision: Revision,
        format: Format,
    ) -> Result<Vec<u8>, Error> {
        let files = format == Format::Files;
        self.authorize_clipboard(owner, link, true, files)?;
        if revision <= self.bound(owner, link)?.local {
            return Err(Error::Stale);
        }
        let item = self.with_clipboard(owner, |worker, session, authorized| {
            worker.copy(session, revision, format, authorized)
        })?;
        if item.format() != format {
            return Err(Error::Invalid);
        }
        self.authorize_clipboard(owner, link, true, files)?;
        let bound = self.bound(owner, link)?;
        let offer = Offer::from_item(&item, true)?;
        let record = bound.channel.seal(&item)?;
        bound.offer = offer;
        bound.local = revision;
        Ok(record)
    }

    /// The expected revision is sampled by the receiving worker. It is
    /// never read from the record sent by the other device.
    pub fn paste_clipboard(
        &mut self,
        owner: &Attachment,
        link: Link,
        expected: Revision,
        record: &[u8],
    ) -> Result<Revision, Error> {
        let bound = self.bound(owner, link)?;
        let item = bound.channel.open(record)?;
        bound.offer = None;
        if expected < bound.local {
            return Err(Error::Conflict);
        }
        self.authorize_clipboard(owner, link, false, item.format() == Format::Files)?;
        let offer = Offer::from_item(&item, false)?;
        let applied = self.with_clipboard(owner, |worker, session, authorized| {
            worker.paste(session, expected, item, authorized)
        })?;
        if applied <= expected {
            self.clipboard = None;
            return Err(Error::Conflict);
        }
        let bound = self.bound(owner, link)?;
        bound.local = applied;
        bound.offer = offer;
        Ok(applied)
    }

    /// The server resolves the authenticated, current upload offer locally.
    pub fn pending_upload(&mut self, owner: &Attachment, link: Link) -> Option<(OfferId, usize)> {
        let bound = self.bound(owner, link).ok()?;
        let offer = bound.offer.as_ref()?;
        if offer.outbound {
            return None;
        }
        Some((
            bound.channel.file_offer()?,
            offer.files.iter().position(Option::is_some)?,
        ))
    }

    /// Redeem one entry at most once while the same offer is still current.
    /// This describes a transfer only. TransferEngine still independently
    /// authorizes the active owner and checks storage, versions and integrity.
    pub fn take_clipboard_file(
        &mut self,
        owner: &Attachment,
        link: Link,
        offer: OfferId,
        index: usize,
        destination: Destination,
    ) -> Result<TransferSpec, Error> {
        self.redeem_file(owner, link, offer, index, destination, |_, paired| {
            if paired {
                Err(work_bind::Error::Denied)
            } else {
                Ok(())
            }
        })
        .map(|(spec, _)| spec)
    }

    pub(in crate::workstation) fn redeem_file<T>(
        &mut self,
        owner: &Attachment,
        link: Link,
        offer: OfferId,
        index: usize,
        destination: Destination,
        approve: impl FnOnce(rubylight_wire::work_files::File, bool) -> Result<T, work_bind::Error>,
    ) -> Result<(TransferSpec, T), Error> {
        use rubylight_wire::work_files::{Direction, File};
        let outbound = matches!(destination, Destination::Device(_));
        self.authorize_clipboard(owner, link, outbound, true)?;
        let bound = self.bound(owner, link)?;
        if bound.channel.file_offer() != Some(offer)
            || !bound.offer.as_ref().is_some_and(|o| o.outbound == outbound)
        {
            return Err(Error::Stale);
        }
        let current =
            self.with_clipboard(owner, |worker, session, _| worker.revision(session).map(Ok))?;
        self.authorize_clipboard(owner, link, outbound, true)?;
        let bound = self.bound(owner, link)?;
        if current != bound.local {
            bound.offer = None;
            return Err(Error::Conflict);
        }
        let entry = bound
            .offer
            .as_mut()
            .and_then(|o| o.files.get_mut(index))
            .ok_or(Error::Stale)?;
        let file = entry.as_ref().ok_or(Error::Stale)?;
        let (direction, share, destination, file_version) = match destination {
            Destination::Device(id) => (
                TransferDirection::ReadFromWorkspace,
                file.share,
                id,
                file.version,
            ),
            Destination::Workspace {
                share,
                destination,
                version,
            } => (
                TransferDirection::WriteToWorkspace,
                share,
                destination,
                version,
            ),
        };
        // Preserve the offering device's source identity on uploads. The
        // engine uses the independently approved local destination version.
        let reference = File {
            direction: if outbound {
                Direction::Download
            } else {
                Direction::Upload
            },
            share: file.share.get(),
            source: file.source.get(),
            version: file.version.get(),
            destination: destination.get(),
            size: file.size,
            sha256: *file.sha256.as_bytes(),
        };
        // Verify the exact selection before consuming this one-use entry.
        // No storage handle, path or clipboard content is exposed to the peer.
        let approved = approve(reference, bound.paired)?;
        let file = entry.take().ok_or(Error::Stale)?;
        Ok((
            TransferSpec {
                direction,
                share,
                source: file.source,
                destination,
                file_version,
                total_size: file.size,
                expected_sha256: file.sha256,
            },
            approved,
        ))
    }
}

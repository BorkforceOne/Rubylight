//! Single-use clipboard file offers on private, authenticated Work channels.
//! The caller resolves the approved storage locally and supplies the current
//! authenticated attachment on every callback. No pathname crosses this API.

mod outbound;

use super::storage::{PinnedSource, PrivateSlot};
use super::*;
use crate::workstation::{
    child::{ChildDesktop, ChildProvider},
    provider::clipboard::{self, ClipboardWorker, Destination},
};
use outbound::Outbound;
use rubylight_wire::work_bind;
use rubylight_wire::work_files::{Channel, Direction, File, MAX_CHUNK, Record};
pub use rubylight_wire::work_files::{Error, Invitation, Request};
use zeroize::Zeroizing;

/// A callback token valid for one binding, replaced on each successful resume.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Link {
    id: TransferId,
    stream: [u8; 16],
}

pub struct Offer {
    pub link: clipboard::Link,
    pub offer: clipboard::OfferId,
    pub index: usize,
}

/// Only pre-opened approved objects may back a transfer. For uploads the
/// receiver supplies its own destination share and current local version.
pub enum Target {
    Download {
        source: PinnedSource,
        destination: DestinationId,
    },
    Upload {
        staging: PrivateSlot,
        share: ShareId,
        destination: DestinationId,
        version: FileVersion,
    },
}

pub enum Reply {
    Acknowledged,
    Ack(Vec<u8>),
    /// The caller can publish the private uploaded handle in approved
    /// storage. Download publication occurs at the receiving client.
    Committed {
        confirmation: Vec<u8>,
        file: Option<std::fs::File>,
    },
}

enum Object {
    Download {
        source: PinnedSource,
        staging: Outbound,
    },
    Upload(PrivateSlot),
}

struct Uncertain {
    offset: u64,
    digest: Sha256Digest,
}

struct Job {
    engine: TransferEngine,
    handle: TransferHandle,
    object: Object,
    file: File,
    spec: TransferSpec,
    owner: Attachment,
    continuity: ActionContinuity,
    link: Link,
    challenge: [u8; 16],
    channel: Option<Channel>,
    paired: bool,
    // At most one chunk may be in flight. Its digest suffices to verify
    // a retransmission without keeping plaintext between requests.
    last: Option<Uncertain>,
    retry: bool,
}

#[derive(Default)]
pub(in crate::workstation) struct Routes(BTreeMap<TransferId, Job>);

impl Routes {
    pub(in crate::workstation) fn reconcile(&mut self, policy: Option<&Workstation>) {
        self.0.retain(|_, job| {
            let Some(ws) = policy else {
                return false;
            };
            let history = &ws.transfers;
            let continuity = match job.file.direction {
                Direction::Download => history.read,
                Direction::Upload => history.write,
            };
            if !matches!(ws.phase(), Phase::Active | Phase::Detached)
                || history.device.as_ref() != Some(&job.owner.device)
                || continuity != Some(job.continuity)
            {
                return false;
            }
            if ws.validate_attachment(&job.owner).is_err() {
                job.channel = None;
            }
            true
        });
    }

    fn active(&self, owner: &Attachment, link: Link) -> Result<&Job, Error> {
        self.0
            .get(&link.id)
            .filter(|j| j.link == link && j.channel.is_some() && &j.owner == owner)
            .ok_or(Error::Stale)
    }
}

fn failure(error: TransferError) -> Error {
    match error {
        TransferError::IntegrityMismatch => Error::Integrity,
        TransferError::DestinationBusy
        | TransferError::TooManyTransfers
        | TransferError::VersionMismatch
        | TransferError::SizeMismatch => Error::Conflict,
        TransferError::Coordinator(_)
        | TransferError::ContinuityLost
        | TransferError::SessionIdentityChanged
        | TransferError::DeviceMismatch => Error::Denied,
        TransferError::Storage(_)
        | TransferError::InterruptedRead
        | TransferError::InterruptedWrite => Error::Unavailable,
        _ => Error::Stale,
    }
}

struct Prepared<T> {
    stream: [u8; 16],
    request: Request,
    channel: Channel,
    reply: T,
}

fn stream_id() -> Result<[u8; 16], work_bind::Error> {
    let mut stream = [0; 16];
    OsRng
        .try_fill_bytes(&mut stream)
        .map_err(|_| work_bind::Error::Unavailable)?;
    Ok(stream)
}

fn local(
    owner: &Attachment,
    file: File,
    request: Request,
) -> Result<Prepared<Invitation>, work_bind::Error> {
    if request.file != file {
        return Err(work_bind::Error::Stale);
    }
    let stream = stream_id()?;
    let mut secret = Zeroizing::new([0; 32]);
    OsRng
        .try_fill_bytes(&mut *secret)
        .map_err(|_| work_bind::Error::Unavailable)?;
    let (channel, reply) = Channel::pair(
        &mut secret,
        stream,
        &owner.workspace_token(),
        owner.generation,
        request,
    )
    .map_err(|_| work_bind::Error::Invalid)?;
    Ok(Prepared {
        stream,
        request,
        channel,
        reply,
    })
}

fn paired(
    binding: work_bind::Verified<'_>,
    file: File,
    resume: bool,
) -> Result<Prepared<work_bind::Response>, work_bind::Error> {
    let stream = stream_id()?;
    let (request, channel, reply) = binding.file(stream, file, resume)?;
    Ok(Prepared {
        stream,
        request,
        channel,
        reply,
    })
}

impl<D: ChildDesktop, W: ClipboardWorker> Coordinator<ChildProvider<D, W>> {
    pub fn begin_file(
        &mut self,
        owner: &Attachment,
        offer: Offer,
        target: Target,
        request: Request,
    ) -> Result<(Link, Invitation), Error> {
        request.validate()?;
        if request.offset != 0 {
            return Err(Error::Invalid);
        }
        self.begin_file_with(owner, offer, target, false, |file| {
            local(owner, file, request)
        })
    }

    /// The offer and the file must originate on the same live paired connection.
    /// Both storage handles and the offer index are selected by the local caller.
    pub fn begin_file_tls(
        &mut self,
        owner: &Attachment,
        offer: Offer,
        target: Target,
        tls: &mut work_bind::Server,
        record: &[u8],
        send: impl FnOnce(&work_bind::Response) -> bool,
    ) -> Result<Link, Error> {
        let binding = self.file_binding(owner, tls, record, false)?;
        let (link, reply) = self.begin_file_with(owner, offer, target, true, |file| {
            paired(binding, file, false)
        })?;
        self.send_file_reply(link, reply, send)
    }

    fn begin_file_with<T>(
        &mut self,
        owner: &Attachment,
        offer: Offer,
        target: Target,
        via_tls: bool,
        bind: impl FnOnce(File) -> Result<Prepared<T>, work_bind::Error>,
    ) -> Result<(Link, T), Error> {
        let (direction, destination, local) = match &target {
            Target::Download { destination, .. } => (
                Direction::Download,
                *destination,
                Destination::Device(*destination),
            ),
            Target::Upload {
                share,
                destination,
                version,
                ..
            } => (
                Direction::Upload,
                *destination,
                Destination::Workspace {
                    share: *share,
                    destination: *destination,
                    version: *version,
                },
            ),
        };
        authorize_fresh(
            self,
            owner,
            match direction {
                Direction::Download => ActionKind::FilesRead,
                Direction::Upload => ActionKind::FilesWrite,
            },
        )
        .map_err(failure)?;
        if self.files.0.len() >= DEFAULT_MAX_ACTIVE_TRANSFERS
            || self.files.0.values().any(|j| {
                j.file.direction == direction
                    && j.spec.destination == destination
                    && match local {
                        Destination::Device(_) => true,
                        Destination::Workspace { share, .. } => share == j.spec.share,
                    }
            })
        {
            return Err(Error::Conflict);
        }
        let (
            spec,
            Prepared {
                stream,
                request,
                channel,
                reply,
            },
        ) = self
            .redeem_file(
                owner,
                offer.link,
                offer.offer,
                offer.index,
                local,
                |file, from_tls| {
                    if via_tls != from_tls {
                        return Err(work_bind::Error::Denied);
                    }
                    bind(file)
                },
            )
            .map_err(|err| match err {
                clipboard::Error::Denied => Error::Denied,
                clipboard::Error::Conflict => Error::Conflict,
                clipboard::Error::Unavailable => Error::Unavailable,
                clipboard::Error::Invalid => Error::Invalid,
                clipboard::Error::Stale => Error::Stale,
            })?;
        let file = request.file;
        let mut engine = TransferEngine::with_default_limits();
        let (object, handle) = match target {
            Target::Download { source, .. } => {
                if source.digest() != spec.expected_sha256 {
                    return Err(Error::Integrity);
                }
                let mut staging = Outbound::new(spec);
                let handle = engine
                    .begin_read(self, owner, spec, &source, &mut staging)
                    .map_err(failure)?;
                (Object::Download { source, staging }, handle)
            }
            Target::Upload { mut staging, .. } => {
                let handle = engine
                    .begin_write(self, owner, spec, &mut staging)
                    .map_err(failure)?;
                (Object::Upload(staging), handle)
            }
        };
        let auth = authorize_fresh(self, owner, spec.direction.action_kind()).map_err(failure)?;
        let link = Link {
            id: handle.id,
            stream,
        };
        self.files.0.insert(
            handle.id,
            Job {
                engine,
                handle,
                object,
                file,
                spec,
                owner: owner.clone(),
                continuity: auth.continuity,
                link,
                challenge: request.challenge,
                channel: Some(channel),
                paired: via_tls,
                last: None,
                retry: false,
            },
        );
        Ok((link, reply))
    }
}

impl<P: WorkstationProvider> Coordinator<P> {
    fn file_binding<'a>(
        &mut self,
        owner: &Attachment,
        tls: &'a mut work_bind::Server,
        record: &[u8],
        resume: bool,
    ) -> Result<work_bind::Verified<'a>, Error> {
        let id = tls.connection_id();
        let binding = tls.receive(&owner.workspace_token(), owner.generation, record)?;
        let work_bind::Request::File(claim) = binding.request() else {
            return Err(Error::Invalid);
        };
        if claim.resume() != resume {
            return Err(Error::Denied);
        }
        self.pin_controller(owner, id)?;
        Ok(binding)
    }

    fn send_file_reply(
        &mut self,
        link: Link,
        reply: work_bind::Response,
        send: impl FnOnce(&work_bind::Response) -> bool,
    ) -> Result<Link, Error> {
        if !send(&reply) {
            // Neither peer can safely use a partially delivered acceptance.
            // Retire the channel and private handles, including on a failed resume.
            self.files.0.remove(&link.id);
            return Err(Error::Unavailable);
        }
        Ok(link)
    }

    pub fn file_transfer_count(&self) -> usize {
        self.files.0.len()
    }

    /// Retire active or paused storage. A delayed cancel with the old link
    /// cannot close a freshly resumed transfer.
    pub fn cancel_file(&mut self, owner: &Attachment, link: Link) -> Result<(), Error> {
        let job = self.files.0.get(&link.id).ok_or(Error::Stale)?;
        if job.link != link
            || job.owner.device != owner.device
            || (job.channel.is_some() && job.owner != *owner)
        {
            return Err(Error::Stale);
        }
        self.workstation()
            .ok_or(Error::Denied)?
            .action_continuity(owner, job.spec.direction.action_kind())
            .map_err(|_| Error::Denied)?;
        self.files.0.remove(&link.id);
        Ok(())
    }

    pub fn resume_file(
        &mut self,
        owner: &Attachment,
        prior: Link,
        request: Request,
    ) -> Result<(Link, Invitation), Error> {
        request.validate()?;
        self.resume_file_with(owner, prior, false, |file| local(owner, file, request))
    }

    /// Rebind an eligible paused object to a freshly presented attachment.
    /// The prior link comes from host transfer state, never from wire input.
    pub fn resume_file_tls(
        &mut self,
        owner: &Attachment,
        prior: Link,
        tls: &mut work_bind::Server,
        record: &[u8],
        send: impl FnOnce(&work_bind::Response) -> bool,
    ) -> Result<Link, Error> {
        let binding = self.file_binding(owner, tls, record, true)?;
        let (link, reply) =
            self.resume_file_with(owner, prior, true, |file| paired(binding, file, true))?;
        self.send_file_reply(link, reply, send)
    }

    fn resume_file_with<T>(
        &mut self,
        owner: &Attachment,
        prior: Link,
        via_tls: bool,
        bind: impl FnOnce(File) -> Result<Prepared<T>, work_bind::Error>,
    ) -> Result<(Link, T), Error> {
        let job = self.files.0.get(&prior.id).ok_or(Error::Stale)?;
        if job.link != prior
            || job.channel.is_some()
            || owner.device != job.owner.device
            || owner.presentation != job.owner.presentation
            || owner.id == job.owner.id
            || job.paired != via_tls
        {
            return Err(Error::Stale);
        }
        let Prepared {
            stream,
            request,
            channel,
            reply,
        } = bind(job.file)?;
        if job.challenge == request.challenge {
            return Err(Error::Stale);
        }
        let retry = request.offset != job.handle.offset;
        if retry && job.last.as_ref().map(|chunk| chunk.offset) != Some(request.offset) {
            return Err(Error::Conflict);
        }
        if self.workstation().and_then(|ws| {
            ws.action_continuity(owner, job.spec.direction.action_kind())
                .ok()
        }) != Some(job.continuity)
        {
            return Err(Error::Denied);
        }
        let mut job = self.files.0.remove(&prior.id).ok_or(Error::Stale)?;
        let req = ResumeRequest {
            id: prior.id,
            token: job.handle.token,
            spec: job.spec,
            expected_offset: job.handle.offset,
        };
        job.handle = match &mut job.object {
            Object::Download { source, staging } => {
                job.engine.resume_read(self, owner, req, source, staging)
            }
            Object::Upload(staging) => job.engine.resume_write(self, owner, req, staging),
        }
        .map_err(failure)?;
        job.owner = owner.clone();
        job.verify(self)?;
        let link = Link {
            id: prior.id,
            stream,
        };
        job.channel = Some(channel);
        job.link = link;
        job.challenge = request.challenge;
        job.retry = retry;
        if !retry {
            job.last = None;
        }
        self.files.0.insert(prior.id, job);
        Ok((link, reply))
    }

    pub fn download_file_chunk(
        &mut self,
        owner: &Attachment,
        link: Link,
    ) -> Result<Vec<u8>, Error> {
        self.reap_connections().map_err(|_| Error::Stale)?;
        let job = self.files.active(owner, link)?;
        if job.file.direction != Direction::Download {
            return Err(Error::Denied);
        }
        if !job.retry && (job.last.is_some() || job.handle.offset >= job.file.size) {
            return Err(Error::Conflict);
        }
        // Take ownership across I/O. Any error drops channel keys and
        // private handles instead of leaving a partially advanced route.
        let mut job = self.files.0.remove(&link.id).ok_or(Error::Stale)?;
        let record = job.download(self)?;
        job.verify(self)?;
        let sealed = job.channel()?.seal(&record)?;
        self.files.0.insert(link.id, job);
        Ok(sealed)
    }

    pub fn receive_file(
        &mut self,
        owner: &Attachment,
        link: Link,
        bytes: &[u8],
    ) -> Result<Reply, Error> {
        // Observe transport loss while the job is still in the map so a
        // clean disconnect can pause it instead of discarding its staging.
        self.reap_connections().map_err(|_| Error::Stale)?;
        self.files.active(owner, link)?;
        let mut job = self.files.0.remove(&link.id).ok_or(Error::Stale)?;
        let record = job.channel()?.open(bytes)?;
        let reply = match record {
            Record::Ack { offset }
                if job.file.direction == Direction::Download
                    && !job.retry
                    && job.last.is_some()
                    && offset == job.handle.offset =>
            {
                job.verify(self)?;
                job.last = None;
                Reply::Acknowledged
            }
            Record::Data { offset, bytes } if job.file.direction == Direction::Upload => {
                job.upload(self, offset, &bytes)?;
                job.verify(self)?;
                let offset = job.handle.offset;
                Reply::Ack(job.channel()?.seal(&Record::Ack { offset })?)
            }
            Record::Finish { sha256 } => return job.finish(self, sha256),
            _ => return Err(Error::Stale),
        };
        self.files.0.insert(link.id, job);
        Ok(reply)
    }
}

impl Job {
    fn verify<P: WorkstationProvider>(&self, host: &mut Coordinator<P>) -> Result<(), Error> {
        let auth = authorize_fresh(host, &self.owner, self.spec.direction.action_kind())
            .map_err(failure)?;
        if auth.continuity != self.continuity {
            return Err(Error::Denied);
        }
        Ok(())
    }

    fn channel(&mut self) -> Result<&mut Channel, Error> {
        self.channel.as_mut().ok_or(Error::Stale)
    }

    fn next_chunk(&self) -> ChunkRequest {
        ChunkRequest {
            id: self.handle.id,
            token: self.handle.token,
            offset: self.handle.offset,
            size: (self.file.size - self.handle.offset).min(MAX_CHUNK as u64) as usize,
        }
    }

    fn advance(&mut self, receipt: ChunkReceipt, digest: Sha256Digest) {
        self.last = Some(Uncertain {
            offset: self.handle.offset,
            digest,
        });
        self.handle.offset = receipt.offset;
        self.handle.token = receipt.next_token;
    }

    fn download<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
    ) -> Result<Record, Error> {
        let request = self.next_chunk();
        if self.retry {
            self.verify(host)?;
        }
        let Object::Download { source, staging } = &mut self.object else {
            return Err(Error::Denied);
        };
        if self.retry {
            // The sender advanced the engine but Nightjar never received
            // this chunk. Re-read only that range from the same pinned file.
            let previous = self.last.as_ref().ok_or(Error::Stale)?;
            let length = self.handle.offset - previous.offset;
            if length == 0 || length > MAX_CHUNK as u64 {
                return Err(Error::Invalid);
            }
            let mut bytes = Zeroizing::new(vec![0; length as usize]);
            let spec = &self.spec;
            verify_source_state(source, spec).map_err(failure)?;
            {
                let mut reader = source
                    .open_at(spec.share, spec.source, spec.file_version, previous.offset)
                    .map_err(|_| Error::Conflict)?;
                read_exact_bounded(&mut reader, &mut bytes).map_err(|_| Error::Unavailable)?;
            }
            verify_source_state(source, spec).map_err(failure)?;
            if Sha256Digest::of_slice(&bytes) != previous.digest {
                return Err(Error::Integrity);
            }
            self.retry = false;
            return Ok(Record::Data {
                offset: previous.offset,
                bytes,
            });
        }
        let receipt = self
            .engine
            .read_chunk(host, &self.owner, request, source, staging)
            .map_err(failure)?;
        let chunk = staging.chunk.take().ok_or(Error::Unavailable)?;
        let Record::Data { bytes, .. } = &chunk else {
            return Err(Error::Unavailable);
        };
        self.advance(receipt, Sha256Digest::of_slice(bytes));
        Ok(chunk)
    }

    fn upload<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        offset: u64,
        bytes: &[u8],
    ) -> Result<(), Error> {
        let request = self.next_chunk();
        if self.retry {
            self.verify(host)?;
        }
        let Object::Upload(staging) = &mut self.object else {
            return Err(Error::Denied);
        };
        let digest = Sha256Digest::of_slice(bytes);
        if self.retry {
            // Only the acknowledgement was lost. No second write, even
            // when the final partial chunk is retransmitted after reconnect.
            let previous = self.last.as_ref().ok_or(Error::Stale)?;
            if offset != previous.offset
                || offset + bytes.len() as u64 != self.handle.offset
                || previous.digest != digest
            {
                return Err(Error::Integrity);
            }
            verify_staged_offset(staging, self.handle.id, self.handle.offset).map_err(failure)?;
            self.retry = false;
            return Ok(());
        }
        if offset != request.offset || bytes.len() != request.size {
            return Err(Error::Stale);
        }
        let receipt = self
            .engine
            .write_chunk(host, &self.owner, request, &mut &bytes[..], staging)
            .map_err(failure)?;
        self.advance(receipt, digest);
        Ok(())
    }

    fn finish<P: WorkstationProvider>(
        mut self,
        host: &mut Coordinator<P>,
        sha256: [u8; 32],
    ) -> Result<Reply, Error> {
        if self.retry
            || self.handle.offset != self.file.size
            || (self.file.direction == Direction::Download && self.last.is_some())
        {
            return Err(Error::Conflict);
        }
        let proof = Sha256Digest::new(sha256);
        if proof != self.spec.expected_sha256 {
            return Err(Error::Integrity);
        }
        let finish = CommitRequest {
            id: self.handle.id,
            token: self.handle.token,
            spec: self.spec,
        };
        let file = match &mut self.object {
            Object::Download { source, staging } => {
                staging.proof = Some(proof);
                self.engine
                    .commit_read(host, &self.owner, finish, source, staging)
                    .map_err(failure)?;
                None
            }
            Object::Upload(staging) => {
                self.engine
                    .commit_write(host, &self.owner, finish, staging)
                    .map_err(failure)?;
                Some(staging.take_committed().ok_or(Error::Integrity)?)
            }
        };
        // Full reads, sync and file metadata inspection may have blocked.
        // Own the handle privately until the last route check succeeds.
        self.verify(host)?;
        let confirmation = self.channel()?.seal(&Record::Commit { sha256 })?;
        Ok(Reply::Committed { confirmation, file })
    }
}

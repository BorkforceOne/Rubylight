//! Opaque per-attachment share selections. Windows holds the directory chain
//! through publication and the source file through all download/resume checks.
pub(super) mod browser;
use super::*;
use anyhow::{Context, bail};
use butterpollo_session::workstation::{
    setup::SharedFolderConfig,
    transfer::{
        DestinationId, FileVersion, Sha256Digest, ShareId, SourceId,
        storage::{PinnedSource, PrivateSlot},
    },
};
use butterpollo_win_io::{
    shared_folder::SharedFolder,
    user_folder::{PartFile, UserFolder, as_user},
    workstation::supervisor::share,
};
use rubylight_wire::work_files::Direction;
use std::{
    collections::{HashMap, VecDeque},
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    time::UNIX_EPOCH,
};

const MAX_CURSORS: usize = 64;
const MAX_ENTRIES: usize = 2048;
const RESERVATION_TTL: Duration = Duration::from_secs(60);

struct Cursors<T>(VecDeque<(String, T)>);
impl<T> Default for Cursors<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}
impl<T> Cursors<T> {
    fn insert(&mut self, token: String, value: T) {
        if self.0.len() == MAX_CURSORS {
            self.0.pop_front();
        }
        self.0.push_back((token, value));
    }
    fn remove(&mut self, token: &str) -> Option<T> {
        let index = self.0.iter().position(|(key, _)| key == token)?;
        self.0.remove(index).map(|(_, value)| value)
    }
    fn clear(&mut self) {
        self.0.clear();
    }
}

fn staging(h: &Shared) -> anyhow::Result<File> {
    let _pin = workstation::supervisor::setup::pin_policy(&h.directory, true)?;
    let path = h
        .directory
        .join(format!("work-{}.part", uuid::Uuid::new_v4()));
    Ok(OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(0x04000000)
        .open(path)?)
}
fn id() -> u64 {
    rand::random::<u64>().max(1)
}
fn names(relative: &str) -> Vec<&str> {
    relative.split('/').filter(|s| !s.is_empty()).collect()
}
pub(super) struct Destination {
    name: String,
    folder: UserFolder,
    root: SharedFolder,
    _pins: Vec<File>,
}
impl Destination {
    fn new(root: &SharedFolderConfig, relative: &str, name: &str) -> anyhow::Result<Self> {
        ensure!(root.allows_write());
        butterpollo_session::file_transfer::check_name(name)?;
        let pins = share::directories(&root.resolve_relative(relative)?)?;
        let root = SharedFolder::open(&root.path)?;
        let folder = root.upload_folder(&names(relative))?;
        Ok(Self {
            name: name.into(),
            folder,
            root,
            _pins: pins,
        })
    }
    fn clipboard(name: &str) -> anyhow::Result<Self> {
        butterpollo_session::file_transfer::check_name(name)?;
        let downloads = UserFolder::open(None)?;
        let _parent = share::directories(downloads.path())?;
        let path = downloads.path().join("Workstation");
        as_user(|| std::fs::create_dir_all(&path))??;
        Self::new(
            &SharedFolderConfig {
                id: 1,
                name: "Workstation".into(),
                path,
                read_only: false,
            },
            "",
            name,
        )
    }
    pub(super) fn stage(
        self,
        mut file: File,
        allowed: &dyn Fn() -> bool,
    ) -> anyhow::Result<Staged> {
        ensure!(allowed());
        file.rewind()?;
        let mut upload = self.root.create_part(&self.folder, &self.name)?;
        let mut buf = vec![0; 65536];
        loop {
            ensure!(allowed());
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            upload.write_all(&buf[..n])?;
        }
        ensure!(allowed());
        Ok(Staged {
            upload,
            destination: self,
        })
    }
}

pub(super) fn source(
    root: &SharedFolderConfig,
    relative: &str,
    entry: u64,
    version: u64,
) -> anyhow::Result<PinnedSource> {
    pin(
        open_source(root, relative)?,
        root.share_id()?,
        entry,
        version,
    )
}

fn open_source(root: &SharedFolderConfig, relative: &str) -> anyhow::Result<File> {
    let path = root.resolve_relative(relative)?;
    let _pins = share::directories(path.parent().context("missing parent")?)?;
    let share = SharedFolder::open(&root.path)?;
    Ok(share.open_work_file(&names(relative))?)
}

fn pin(file: File, share: ShareId, entry: u64, version: u64) -> anyhow::Result<PinnedSource> {
    PinnedSource::new(
        file,
        share,
        SourceId::new(entry).map_err(|_| anyhow::anyhow!("source"))?,
        FileVersion::new(version).map_err(|_| anyhow::anyhow!("version"))?,
    )
    .map_err(|_| anyhow::anyhow!("source changed"))
}

fn clipboard_path<'a>(
    policy: &'a WorkstationProvisioning,
    path: &std::path::Path,
) -> anyhow::Result<(&'a SharedFolderConfig, String)> {
    let (folder, relative) = policy
        .shared_folders
        .iter()
        .find_map(|f| share::relative_path(path, &f.path).map(|r| (f, r)))
        .context("outside approved folders")?;
    Ok((
        folder,
        relative
            .to_str()
            .context("invalid filename")?
            .replace('\\', "/"),
    ))
}

pub(super) struct Staged {
    upload: PartFile,
    destination: Destination,
}
impl Staged {
    fn finish(self) -> anyhow::Result<()> {
        self.upload.finish()?;
        Ok(())
    }
}

struct Selection {
    started: Instant,
    owner: Attachment,
    file: service::DirectFile,
    destination: DestinationId,
    target: Selected,
}
enum Selected {
    Download(PinnedSource),
    Upload(Destination),
}
struct Active {
    device: String,
    link: service::Link,
    download: bool,
    output: Option<Destination>,
    pending: Option<(u32, usize)>,
}
struct PendingFiles {
    revision: u32,
    names: Vec<String>,
    staged: Vec<Option<Staged>>,
}
pub(super) struct Published {
    pub revision: u32,
    pub paths: Vec<PathBuf>,
    staged: Vec<Staged>,
}
impl Published {
    pub fn keep(self) {
        for entry in self.staged {
            entry.upload.keep_published();
        }
    }
}
impl PendingFiles {
    fn publish(self) -> anyhow::Result<Published> {
        let mut staged = self
            .staged
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .context("missing file")?;
        let mut paths = Vec::new();
        for entry in &mut staged {
            let name = entry.upload.publish_pending()?;
            paths.push(entry.destination.folder.path().join(name));
        }
        Ok(Published {
            revision: self.revision,
            paths,
            staged,
        })
    }
}
pub(super) struct Outbound {
    item: clipboard::Item,
    downloads: Vec<Option<PinnedSource>>,
}
struct Entry {
    share: u64,
    relative: String,
    summary: wire::FileEntrySummary,
}
#[derive(Default)]
pub(super) struct Uploads {
    owner: Option<Attachment>,
    entries: HashMap<u64, Entry>,
    entry_order: VecDeque<u64>,
    cursors: Cursors<(u64, Option<u64>, usize)>,
    pub outbound: Option<(clipboard::Revision, Outbound)>,
    direct: Option<Selection>,
    downloads: Vec<Option<PinnedSource>>,
    pending: Option<PendingFiles>,
    proposed_pending: Option<(u32, usize)>,
    proposed: Option<(bool, Option<Destination>)>,
    active: Option<Active>,
}
impl Uploads {
    pub fn expire(&mut self, now: Instant) {
        if self
            .direct
            .as_ref()
            .is_some_and(|s| now.duration_since(s.started) >= RESERVATION_TTL)
        {
            self.direct = None;
        }
    }
    pub fn stat(
        &self,
        owner: &Attachment,
        share: u64,
        entry: u64,
    ) -> anyhow::Result<Option<(String, u64)>> {
        ensure!(self.owner.as_ref() == Some(owner));
        let e = self.entries.get(&entry).context("unknown entry")?;
        ensure!(e.share == share);
        Ok((!e.summary.is_dir).then(|| (e.relative.clone(), e.summary.version)))
    }
    fn parent(&self, share: u64, parent: Option<u64>) -> anyhow::Result<String> {
        let Some(id) = parent else {
            return Ok(String::new());
        };
        let e = self.entries.get(&id).context("unknown parent")?;
        ensure!(e.share == share && e.summary.is_dir);
        Ok(e.relative.clone())
    }
    pub fn browse(
        &mut self,
        owner: &Attachment,
        req: &wire::FilesRequest,
        revision: u64,
        (policy_revision, policy): &(u64, WorkstationProvisioning),
        pin: Option<PinnedSource>,
        allowed: &dyn Fn() -> bool,
    ) -> anyhow::Result<wire::FilesReply> {
        ensure!(allowed() && req.validate().is_ok());
        if self.owner.as_ref() != Some(owner) {
            self.owner = Some(owner.clone());
            self.entries.clear();
            self.entry_order.clear();
            self.cursors.clear();
            self.direct = None;
        }
        let root = |n| {
            policy
                .shared_folders
                .iter()
                .find(|f| f.id == n)
                .context("unknown share")
        };
        let mut result = wire::FilesReply {
            revision,
            generation: owner.generation,
            request_id: req.request_id,
            policy_revision: *policy_revision,
            shares: vec![],
            entries: vec![],
            next_cursor: None,
            entry: None,
            upload: None,
        };
        use wire::FilesOperation::*;
        match &req.operation {
            ListShares {} => {
                result.shares = policy
                    .shared_folders
                    .iter()
                    .map(|f| wire::ShareSummary {
                        share_id: f.id,
                        name: f.name.clone(),
                        read_only: f.read_only,
                    })
                    .collect();
            }
            ListDirectory {
                share,
                parent_entry,
                cursor,
            } => {
                let folder = root(*share)?;
                let parent = self.parent(*share, *parent_entry)?;
                let path = folder.resolve_relative(&parent)?;
                let _pins = share::directories(&path)?;
                let start = if let Some(token) = cursor {
                    let (s, p, n) = self.cursors.remove(token).context("unknown cursor")?;
                    ensure!((s, p) == (*share, *parent_entry));
                    n
                } else {
                    0
                };
                // Bound both the page and the number of untrusted names inspected.
                as_user(|| -> anyhow::Result<()> {
                    for (n, item) in std::fs::read_dir(&path)?.enumerate().skip(start) {
                        ensure!(allowed());
                        if result.entries.len() >= 32 || n - start >= 256 {
                            let token = uuid::Uuid::new_v4().simple().to_string();
                            self.cursors
                                .insert(token.clone(), (*share, *parent_entry, n));
                            result.next_cursor = Some(token);
                            break;
                        }
                        let item = item?;
                        let Ok(name) = item.file_name().into_string() else {
                            continue;
                        };
                        let relative = if parent.is_empty() {
                            name.clone()
                        } else {
                            format!("{parent}/{name}")
                        };
                        if folder.resolve_relative(&relative).is_err() {
                            continue;
                        }
                        let meta = item.metadata()?;
                        if meta.file_attributes() & 0x400 != 0 || !(meta.is_dir() || meta.is_file())
                        {
                            continue;
                        }
                        let entry_id = id();
                        let summary = wire::FileEntrySummary {
                            entry_id,
                            name,
                            is_dir: meta.is_dir(),
                            size: if meta.is_dir() { 0 } else { meta.len() },
                            version: id(),
                            modified_unix_ms: meta
                                .modified()?
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis() as u64,
                            sha256: None,
                        };
                        if summary.validate().is_err() {
                            continue;
                        }
                        ensure!(!self.entries.contains_key(&entry_id));
                        if self.entries.len() >= MAX_ENTRIES
                            && let Some(old) = self.entry_order.pop_front()
                        {
                            self.entries.remove(&old);
                        }
                        self.entry_order.push_back(entry_id);
                        self.entries.insert(
                            entry_id,
                            Entry {
                                share: *share,
                                relative,
                                summary: summary.clone(),
                            },
                        );
                        result.entries.push(summary);
                    }
                    Ok(())
                })??;
            }
            Stat { share, entry } => {
                let e = self.entries.get(entry).context("unknown entry")?;
                ensure!(e.share == *share);
                let mut summary = e.summary.clone();
                let folder = root(*share)?;
                if summary.is_dir {
                    let _pins = share::directories(&folder.resolve_relative(&e.relative)?)?;
                } else {
                    let pin = pin.context("missing pinned file")?;
                    ensure!(
                        pin.size() == summary.size
                            && pin.source().get() == *entry
                            && pin.version().get() == summary.version
                            && pin.share().get() == *share
                    );
                    summary.sha256 = Some(hex::encode(pin.digest().as_bytes()));
                    self.direct = Some(Selection {
                        started: Instant::now(),
                        owner: owner.clone(),
                        file: service::DirectFile::from_pinned(&pin),
                        destination: DestinationId::new(*entry)
                            .map_err(|_| anyhow::anyhow!("invalid destination"))?,
                        target: Selected::Download(pin),
                    });
                }
                result.entry = Some(summary);
            }
            PrepareUpload {
                share,
                parent_entry,
                name,
                size,
                sha256,
            } => {
                let folder = root(*share)?;
                let share_id = folder.share_id()?;
                ensure!(policy.can_write_share(share_id));
                let output = Destination::new(folder, &self.parent(*share, *parent_entry)?, name)?;
                let prepared = wire::PreparedUpload {
                    share_id: *share,
                    source_id: id(),
                    destination_id: id(),
                    version: id(),
                    policy_revision: *policy_revision,
                };
                let digest: [u8; 32] = hex::decode(sha256)?
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("bad hash"))?;
                let file = service::DirectFile {
                    share: share_id,
                    source: SourceId::new(prepared.source_id).unwrap(),
                    version: FileVersion::new(prepared.version).unwrap(),
                    size: *size,
                    sha256: Sha256Digest::new(digest),
                };
                self.direct = Some(Selection {
                    started: Instant::now(),
                    owner: owner.clone(),
                    file,
                    destination: DestinationId::new(prepared.destination_id).unwrap(),
                    target: Selected::Upload(output),
                });
                result.upload = Some(prepared);
            }
        }
        ensure!(allowed() && result.validate().is_ok());
        Ok(result)
    }
    pub fn outbound(
        paths: Vec<PathBuf>,
        policy: &WorkstationProvisioning,
        allowed: &dyn Fn() -> bool,
    ) -> anyhow::Result<Outbound> {
        let mut entries = Vec::new();
        let mut downloads = Vec::new();
        for path in paths {
            ensure!(allowed());
            let (folder, relative) = clipboard_path(policy, &path)?;
            let pin = source(folder, &relative, id(), id())?;
            entries.push(clipboard::FileEntry {
                share: folder.id,
                source: pin.source().get(),
                version: pin.version().get(),
                size: pin.size(),
                sha256: *pin.digest().as_bytes(),
                name: path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .context("invalid name")?
                    .into(),
            });
            downloads.push(Some(pin));
        }
        let item = clipboard::Item::Files(entries);
        ensure!(item.validate().is_ok() && allowed());
        Ok(Outbound { item, downloads })
    }
    pub fn take_outbound(&mut self, revision: clipboard::Revision) -> Option<clipboard::Item> {
        let (_, offer) = self.outbound.take_if(|(at, _)| *at == revision)?;
        self.downloads = offer.downloads;
        Some(offer.item)
    }
    pub fn remember(&mut self, revision: u32, item: &clipboard::Item) {
        self.downloads.clear();
        self.outbound = None;
        self.pending = match item {
            clipboard::Item::Files(entries) => Some(PendingFiles {
                revision,
                names: entries.iter().map(|e| e.name.clone()).collect(),
                staged: (0..entries.len()).map(|_| None).collect(),
            }),
            _ => None,
        };
    }
    pub fn prepare(
        &mut self,
        h: &Shared,
        m: &Attachment,
        offer: Option<service::Offer>,
        kind: u8,
        download: bool,
    ) -> Option<FileRequest> {
        let staging = |share, destination, version| {
            let file = staging(h).ok()?;
            Some(service::Target::Upload {
                staging: PrivateSlot::new(file, share, destination, version).ok()?,
                share,
                destination,
                version,
            })
        };
        self.proposed = None;
        self.proposed_pending = None;
        match kind {
            8 => {
                let active = self.active.as_ref()?;
                (active.device == m.device && active.download == download)
                    .then_some(FileRequest::Resume(active.link))
            }
            7 => {
                let offer = offer?;
                let target = if download {
                    let source = self.downloads.get_mut(offer.index)?.take()?;
                    let destination = DestinationId::new(source.source().get()).ok()?;
                    self.proposed = Some((true, None));
                    service::Target::Download {
                        source,
                        destination,
                    }
                } else {
                    let pending = self.pending.as_ref()?;
                    if pending.staged.get(offer.index)?.is_some() {
                        return None;
                    }
                    self.proposed_pending = Some((pending.revision, offer.index));
                    let name = pending.names.get(offer.index)?;
                    self.proposed = Some((false, Some(Destination::clipboard(name).ok()?)));
                    staging(
                        ShareId::new(1).ok()?,
                        DestinationId::new(1).ok()?,
                        FileVersion::new(1).ok()?,
                    )?
                };
                Some(FileRequest::Begin(Box::new((offer, target))))
            }
            11 => {
                self.expire(Instant::now());
                let selected = self.direct.take()?;
                if selected.owner != *m {
                    return None;
                }
                let Selection {
                    file,
                    destination,
                    target,
                    ..
                } = selected;
                let (direction, target) = match target {
                    Selected::Download(source) if download => {
                        self.proposed = Some((true, None));
                        (
                            Direction::Download,
                            service::Target::Download {
                                source,
                                destination,
                            },
                        )
                    }
                    Selected::Upload(output) if !download => {
                        self.proposed = Some((false, Some(output)));
                        (
                            Direction::Upload,
                            staging(file.share, destination, file.version)?,
                        )
                    }
                    _ => return None,
                };
                Some(FileRequest::Direct(Box::new((
                    file,
                    destination,
                    direction,
                    target,
                ))))
            }
            _ => None,
        }
    }
    pub fn bound(&mut self, m: &Attachment, link: service::Link) {
        if let Some((download, output)) = self.proposed.take() {
            self.active = Some(Active {
                device: m.device.clone(),
                link,
                download,
                output,
                pending: self.proposed_pending.take(),
            });
        } else if let Some(active) = self.active.as_mut() {
            active.link = link;
        }
    }
    pub fn take_destination(
        &mut self,
        m: &Attachment,
        link: service::Link,
    ) -> anyhow::Result<Destination> {
        let active = self.active.as_mut().context("missing transfer")?;
        ensure!(active.device == m.device && active.link == link && !active.download);
        active.output.take().context("no approved destination")
    }
    pub fn downloaded(&mut self, m: &Attachment, link: service::Link) -> bool {
        self.active
            .take_if(|a| a.download && a.device == m.device && a.link == link)
            .is_some()
    }
    pub fn commit(
        &mut self,
        m: &Attachment,
        link: service::Link,
        staged: Staged,
    ) -> anyhow::Result<Option<Published>> {
        let active = self
            .active
            .take_if(|a| !a.download && a.device == m.device && a.link == link)
            .context("no approved transfer")?;
        let Some((revision, index)) = active.pending else {
            staged.finish()?;
            return Ok(None);
        };
        let pending = self.pending.as_mut().context("offer withdrawn")?;
        ensure!(pending.revision == revision);
        let entry = pending
            .staged
            .get_mut(index)
            .context("invalid file index")?;
        ensure!(entry.is_none());
        *entry = Some(staged);
        if pending.staged.iter().all(Option::is_some) {
            return self
                .pending
                .take()
                .context("offer withdrawn")?
                .publish()
                .map(Some);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_rejects_201_utf16_units_before_opening_a_directory() {
        let folder = SharedFolderConfig {
            id: 1,
            name: "test".into(),
            path: PathBuf::new(),
            read_only: false,
        };
        for name in ["x".repeat(201), format!("{}x", "🌠".repeat(100))] {
            let error = Destination::new(&folder, "", &name).err().unwrap();
            assert!(error.is::<butterpollo_session::file_transfer::NameError>());
        }
    }
    #[test]
    fn cursors_are_single_use_and_evict_oldest() {
        let mut cursors = Cursors::default();
        for n in 0..=MAX_CURSORS {
            cursors.insert(n.to_string(), n);
        }
        assert_eq!(cursors.remove("0"), None);
        assert_eq!(cursors.remove("1"), Some(1));
        assert_eq!(cursors.remove("1"), None);
    }
}

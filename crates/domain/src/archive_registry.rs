//! The application-wide registry of archive directories and its active selection.
//!
//! An archive's registry identity is an opaque [`ArchiveId`]. Its location is the
//! normalized final path of the directory handle, so equivalent spellings of one
//! directory (case, short names, verbatim prefixes, trailing separators)
//! resolve to the same entry. Paths through reparse points are
//! refused instead of resolved, as for every archive root.

use std::{
    ffi::OsStr,
    fmt, io,
    path::{Component, Path, PathBuf, Prefix},
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    archive_storage::{
        LAYOUT_V1, NATIVE_METADATA, is_archive_storage_name, open_owned_directory, same_name,
        windows::{drive_absent, open_archive, resolved_path, valid_share},
    },
    durable_commit::{Commit, Revision},
    preferences::{Installation, open_app_data},
    record_file::{Record, RecordData, RecordDirectory, StoreKind, read_record},
};

const REGISTRY: &str = "archives.json";
const MAX_REGISTRY_BYTES: usize = 4 * 1024 * 1024;
const MAX_DISPLAY_NAME_CHARS: usize = 255;

/// Stable registry identity of an archive, independent of its path and name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(transparent)]
pub struct ArchiveId(u64);

impl fmt::Display for ArchiveId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "archive-{}", self.0)
    }
}

/// Whether a registered root can currently be opened as that archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Available,
    /// The storage is present but the directory is not at its registered path.
    Missing,
    /// The storage, share or directory cannot be reached or read, including a
    /// removed drive or an offline network location.
    Inaccessible,
    /// The path now names something that is not a supported archive directory,
    /// such as a file or a reparse point.
    Unsupported,
}

/// Check a registered root without creating or changing anything.
pub fn availability(root: &Path) -> Availability {
    match open_archive(root).and_then(|archive| resolved_path(&archive)) {
        Ok(_) => Availability::Available,
        Err(error) => match error.raw_os_error() {
            // ERROR_FILE_NOT_FOUND and ERROR_PATH_NOT_FOUND on a reachable volume.
            Some(2 | 3) => Availability::Missing,
            // ERROR_DIRECTORY: the leaf is not a directory.
            Some(267) => Availability::Unsupported,
            Some(_) => Availability::Inaccessible,
            None if error.kind() == io::ErrorKind::InvalidInput && !drive_absent(root) => {
                Availability::Unsupported
            }
            None => Availability::Inaccessible,
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisteredArchive {
    pub id: ArchiveId,
    pub display_name: String,
    root: PathBuf,
    pub registered_at_ms: u64,
    pub last_opened_at_ms: Option<u64>,
}

impl RegisteredArchive {
    /// The resolved root, suitable for reopening the archive.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The root without the verbatim prefix, for display and Explorer.
    pub fn display_path(&self) -> PathBuf {
        display_path(&self.root)
    }

    pub fn availability(&self) -> Availability {
        availability(&self.root)
    }
}

/// One accepted revision of the registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    archives: Vec<RegisteredArchive>,
    active: Option<ArchiveId>,
    revision: Revision,
}

impl Registry {
    /// Entries in registration order.
    pub fn archives(&self) -> &[RegisteredArchive] {
        &self.archives
    }

    pub fn get(&self, id: ArchiveId) -> Option<&RegisteredArchive> {
        self.archives.iter().find(|archive| archive.id == id)
    }

    /// The selected archive. It may be unavailable; check before use.
    pub fn active(&self) -> Option<&RegisteredArchive> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }
}

#[derive(Debug)]
pub struct Registration {
    pub id: ArchiveId,
    /// False when the directory was already registered under `id`.
    pub added: bool,
    /// Present when the registry changed.
    pub commit: Option<Commit>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct EntryData {
    id: ArchiveId,
    display_name: String,
    root: String,
    registered_at_ms: u64,
    last_opened_at_ms: Option<u64>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RegistryData {
    next_id: u64,
    archives: Vec<EntryData>,
    active: Option<ArchiveId>,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Revisions {
    registry: Revision,
}

impl RecordData for RegistryData {
    type Revisions = Revisions;

    fn decode(bytes: &[u8]) -> io::Result<Record<Self, Revisions>> {
        let record: Record<Self, Revisions> =
            crate::record_file::decode_record(bytes, Self::VERSION)?;
        record.data.validate()?;
        Ok(record)
    }
}

impl RegistryData {
    fn validate(&self) -> io::Result<()> {
        for (index, entry) in self.archives.iter().enumerate() {
            if entry.id.0 >= self.next_id {
                return Err(invalid("archive registry identity is out of sequence"));
            }
            validate_display_name(&entry.display_name)
                .map_err(|_| invalid("archive registry contains an invalid name"))?;
            if !supported_root(Path::new(&entry.root)) {
                return Err(invalid("archive registry root is not a supported path"));
            }
            if self.archives[..index].iter().any(|prior| {
                prior.id == entry.id || same_name(OsStr::new(&prior.root), OsStr::new(&entry.root))
            }) {
                return Err(invalid("archive registry contains a duplicate archive"));
            }
        }
        if self
            .active
            .is_some_and(|active| !self.archives.iter().any(|entry| entry.id == active))
        {
            return Err(invalid("archive registry selects an unregistered archive"));
        }
        Ok(())
    }

    fn snapshot(self, revisions: Revisions) -> Registry {
        Registry {
            archives: self
                .archives
                .into_iter()
                .map(|entry| RegisteredArchive {
                    id: entry.id,
                    display_name: entry.display_name,
                    root: PathBuf::from(entry.root),
                    registered_at_ms: entry.registered_at_ms,
                    last_opened_at_ms: entry.last_opened_at_ms,
                })
                .collect(),
            active: self.active,
            revision: revisions.registry,
        }
    }
}

/// Validate a user-chosen display name. It never renames the directory.
pub fn validate_display_name(name: &str) -> io::Result<()> {
    if name.trim() != name || name.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "archive name must be non-empty without surrounding whitespace",
        ));
    }
    if name.chars().count() > MAX_DISPLAY_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "archive name is too long or contains control characters",
        ));
    }
    Ok(())
}

/// A stored root has the verbatim form that Windows reports for an opened
/// archive. Its volume may be absent, so this does not consult the filesystem.
fn supported_root(path: &Path) -> bool {
    let mut parts = path.components();
    let prefix = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(_) => true,
            Prefix::VerbatimUNC(server, share) => valid_share(server, share),
            _ => false,
        },
        _ => false,
    };
    prefix
        && parts.next() == Some(Component::RootDir)
        && parts
            .all(|part| matches!(part, Component::Normal(name) if !is_archive_storage_name(name)))
}

fn display_path(root: &Path) -> PathBuf {
    let text = root.as_os_str().to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(local) = text.strip_prefix(r"\\?\") {
        PathBuf::from(local)
    } else {
        root.to_path_buf()
    }
}

/// The directory name, or the displayed path for a volume root or a name
/// with no displayable characters.
fn default_display_name(root: &Path) -> String {
    let usable = |text: &str| -> String {
        let visible: String = text
            .chars()
            .filter(|character| !character.is_control())
            .collect();
        let limited: String = visible
            .trim()
            .chars()
            .take(MAX_DISPLAY_NAME_CHARS)
            .collect();
        limited.trim_end().to_owned()
    };
    let name = root
        .file_name()
        .map(|name| usable(&name.to_string_lossy()))
        .unwrap_or_default();
    if name.is_empty() {
        usable(&display_path(root).to_string_lossy())
    } else {
        name
    }
}

/// The single durable owner of registered archives and the active selection.
#[derive(Debug)]
pub struct ArchiveRegistry {
    directory: RecordDirectory,
    // Serializes this process's access; the store lock refuses other processes.
    access: Mutex<()>,
}

impl ArchiveRegistry {
    /// Open relative to the platform's trusted LocalAppData anchor, beside the
    /// installation's preferences. A corrupt or newer registry is refused, not
    /// replaced.
    pub fn open(local_app_data: &Path, installation: Installation) -> io::Result<Self> {
        let data = open_app_data(local_app_data, installation)?;
        Ok(Self {
            directory: RecordDirectory::open(&data, StoreKind::Registry, |directory| {
                read_record::<RegistryData>(directory, REGISTRY, MAX_REGISTRY_BYTES).map(|_| ())
            })?,
            access: Mutex::new(()),
        })
    }

    pub fn read(&self) -> io::Result<Registry> {
        let _access = self.access()?;
        let (data, revisions) = self.current()?;
        Ok(data.snapshot(revisions))
    }

    /// Register a directory, or find its existing entry under any equivalent
    /// spelling. The root is validated and its native metadata claimed before
    /// the registry is written; nothing is written for a refused root.
    pub fn register(&self, root: &Path) -> io::Result<Registration> {
        let _access = self.access()?;
        let archive = open_archive(root)?;
        let resolved = resolved_path(&archive)?;
        let resolved_text = resolved
            .to_str()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "archive path is not valid Unicode",
                )
            })?
            .to_owned();
        let display_name = default_display_name(&resolved);
        validate_display_name(&display_name)?;
        // Refuse a conflicting spelling before claiming storage. The edit
        // repeats the check against the record it replaces.
        let (current, _) = self.current()?;
        if let Some(entry) = current
            .archives
            .iter()
            .find(|entry| same_name(OsStr::new(&entry.root), OsStr::new(&resolved_text)))
        {
            check_respelling(&entry.root, &resolved)?;
        }
        open_owned_directory(&archive, NATIVE_METADATA, LAYOUT_V1)?;

        let mut registration = None;
        let commit =
            self.directory.edit_if_changed(
                REGISTRY,
                MAX_REGISTRY_BYTES,
                |current: Option<Record<RegistryData, Revisions>>| {
                    let (mut data, mut revisions) = unpack(current);
                    if let Some(entry) = data.archives.iter_mut().find(|entry| {
                        same_name(OsStr::new(&entry.root), OsStr::new(&resolved_text))
                    }) {
                        registration = Some((entry.id, false));
                        if entry.root == resolved_text {
                            return Ok(None);
                        }
                        check_respelling(&entry.root, &resolved)?;
                        entry.root = resolved_text;
                    } else {
                        let id = ArchiveId(data.next_id);
                        data.next_id = data
                            .next_id
                            .checked_add(1)
                            .ok_or_else(|| io::Error::other("archive identities exhausted"))?;
                        data.archives.push(EntryData {
                            id,
                            display_name,
                            root: resolved_text,
                            registered_at_ms: now_ms(),
                            last_opened_at_ms: None,
                        });
                        registration = Some((id, true));
                    }
                    commit_change(data, &mut revisions).map(Some)
                },
            )?;
        let (id, added) =
            registration.ok_or_else(|| io::Error::other("archive registration did not resolve"))?;
        Ok(Registration { id, added, commit })
    }

    /// Select a registered archive as active and record when it was opened.
    /// Callers open and validate the archive before committing the selection.
    pub fn activate(&self, id: ArchiveId) -> io::Result<Commit> {
        let _access = self.access()?;
        self.directory.edit(
            REGISTRY,
            MAX_REGISTRY_BYTES,
            |current: Option<Record<RegistryData, Revisions>>| {
                let (mut data, mut revisions) = unpack(current);
                let entry = data
                    .archives
                    .iter_mut()
                    .find(|entry| entry.id == id)
                    .ok_or_else(not_registered)?;
                entry.last_opened_at_ms = Some(now_ms());
                data.active = Some(id);
                commit_change(data, &mut revisions)
            },
        )
    }

    fn current(&self) -> io::Result<(RegistryData, Revisions)> {
        Ok(unpack(self.directory.read(REGISTRY, MAX_REGISTRY_BYTES)?))
    }

    fn access(&self) -> io::Result<MutexGuard<'_, ()>> {
        self.access
            .lock()
            .map_err(|_| io::Error::other("archive registry access was poisoned"))
    }
}

/// Accept a different spelling of a registered root only when the registered
/// spelling now opens the same directory, as after a case-only rename. In a
/// case-sensitive directory it can still name a different, live directory.
fn check_respelling(registered: &str, resolved: &Path) -> io::Result<()> {
    let current = open_archive(Path::new(registered)).and_then(|archive| resolved_path(&archive));
    if current.ok().as_deref() == Some(resolved) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "a registered archive path differs only by letter case",
        ))
    }
}

fn unpack(current: Option<Record<RegistryData, Revisions>>) -> (RegistryData, Revisions) {
    current.map_or_else(Default::default, |record| (record.data, record.revisions))
}

fn commit_change(
    data: RegistryData,
    revisions: &mut Revisions,
) -> io::Result<(RegistryData, Revisions, Revision)> {
    data.validate()?;
    revisions.registry = revisions.registry.advance(None)?;
    Ok((data, *revisions, revisions.registry))
}

fn not_registered() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "archive is not registered")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

//! The application-wide registry of archive directories and its active selection.
//!
//! An archive's registry identity is an opaque [`ArchiveId`]. Its location is the
//! normalized final path of the directory handle, so equivalent spellings of one
//! directory (case, short names, verbatim prefixes, trailing separators)
//! resolve to the same entry. Paths through reparse points are
//! refused instead of resolved, as for every archive root.

use std::{
    ffi::OsStr,
    fmt,
    fs::File,
    io,
    path::{Component, Path, PathBuf, Prefix},
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    archive_storage::{
        LAYOUT_V1, NATIVE_METADATA, is_archive_storage_name, open_owned_directory, remove_created,
        same_name,
        windows::{
            OpenMode, drive_absent, open_archive, open_relative, rename_relative, resolved_path,
            valid_share,
        },
    },
    durable_commit::{Commit, Revision},
    operation_targets::reserved_device,
    preferences::{Installation, open_app_data},
    record_file::{Record, RecordData, RecordDirectory, StoreKind, read_record},
};

const REGISTRY: &str = "archives.json";
/// The registry's store directory in the installation's data directory.
const STORE: &str = "registry";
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
        Err(error) => unavailable(root, &error),
    }
}

fn unavailable(root: &Path, error: &io::Error) -> Availability {
    match error.raw_os_error() {
        // ERROR_FILE_NOT_FOUND and ERROR_PATH_NOT_FOUND on a reachable volume.
        Some(2 | 3) => Availability::Missing,
        // ERROR_DIRECTORY: the leaf is not a directory.
        Some(267) => Availability::Unsupported,
        Some(_) => Availability::Inaccessible,
        None if error.kind() == io::ErrorKind::InvalidInput && !drive_absent(root) => {
            Availability::Unsupported
        }
        None => Availability::Inaccessible,
    }
}

/// Open a chosen or registered directory and resolve its final path.
fn open_location(root: &Path) -> Result<(File, PathBuf), ArchiveError> {
    open_archive(root)
        .and_then(|archive| resolved_path(&archive).map(|resolved| (archive, resolved)))
        .map_err(|error| ArchiveError::Location(unavailable(root, &error)))
}

/// Why an archive operation was refused or did not complete. The registry is
/// unchanged. `Incomplete` leaves the new folder behind, and a refused or
/// failed `register` or `reconnect` can leave the chosen directory's
/// `.archeion-native` claim, which is idempotent and keeps no registry state.
#[derive(Debug)]
pub enum ArchiveError {
    /// A folder or display name that cannot be used.
    InvalidName(NameProblem),
    /// The chosen or registered location cannot be used now. Never `Available`.
    Location(Availability),
    /// A file or folder already has the new archive's name. Nothing was replaced.
    DestinationExists,
    /// The location belongs to this registered archive.
    Conflict(ArchiveId),
    /// The archive is not registered, or no longer is.
    NotRegistered,
    /// Only an archive whose registered location is unavailable is reconnected.
    StillAvailable,
    /// The registry or archive storage could not be read or written. Retrying
    /// may succeed.
    Failed(io::Error),
    /// Creation failed and the new folder could not be removed. It remains at
    /// `destination` and is not registered.
    Incomplete {
        destination: PathBuf,
        cause: Box<ArchiveError>,
    },
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(problem) => write!(f, "invalid archive name: {problem:?}"),
            Self::Location(availability) => {
                write!(f, "archive location is {availability:?}")
            }
            Self::DestinationExists => f.write_str("the new archive's destination already exists"),
            Self::Conflict(id) => write!(f, "the location belongs to {id}"),
            Self::NotRegistered => f.write_str("archive is not registered"),
            Self::StillAvailable => f.write_str("the registered archive location is available"),
            Self::Failed(error) => write!(f, "archive registry operation failed: {error}"),
            Self::Incomplete { destination, cause } => write!(
                f,
                "{cause}; the new folder {} could not be removed",
                destination.display()
            ),
        }
    }
}

impl std::error::Error for ArchiveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Failed(error) => Some(error),
            Self::Incomplete { cause, .. } => Some(cause.as_ref()),
            _ => None,
        }
    }
}

impl From<io::Error> for ArchiveError {
    fn from(error: io::Error) -> Self {
        Self::Failed(error)
    }
}

/// Why a name cannot be used. Display names are checked for the first three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    /// More than 255 characters, or UTF-16 units for a folder name.
    TooLong,
    ControlCharacter,
    TrailingSpaceOrPeriod,
    PathSeparator,
    /// One of `< > : " | ? *`.
    InvalidCharacter,
    /// A Windows device name such as `CON` or `LPT1`, with or without an extension.
    ReservedDevice,
    /// A name of Archeion's own storage, such as `.archeion`.
    AppOwned,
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
            if entry.display_name.trim() != entry.display_name
                || check_display_name(&entry.display_name).is_err()
            {
                return Err(invalid("archive registry contains an invalid name"));
            }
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

/// Whether `name` can be an archive's display name, as
/// [`ArchiveRegistry::rename`] checks it. A display name is trimmed by its
/// caller. It never renames the directory.
pub fn check_display_name(name: &str) -> Result<(), NameProblem> {
    if name.is_empty() {
        Err(NameProblem::Empty)
    } else if name.chars().count() > MAX_DISPLAY_NAME_CHARS {
        Err(NameProblem::TooLong)
    } else if name.chars().any(char::is_control) {
        Err(NameProblem::ControlCharacter)
    } else {
        Ok(())
    }
}

/// Whether `name` can name a new archive folder, as [`create_destination`]
/// and [`ArchiveRegistry::create`] check it, without touching the
/// filesystem. Leading whitespace is ignored.
pub fn validate_folder_name(name: &str) -> Result<(), NameProblem> {
    check_folder_name(name.trim_start())
}

/// A new archive folder name that Windows and Archeion accept.
fn check_folder_name(name: &str) -> Result<(), NameProblem> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let problem = if name.is_empty() {
        NameProblem::Empty
    } else if name.trim_end() != name || name.ends_with('.') {
        NameProblem::TrailingSpaceOrPeriod
    } else if name.contains(['/', '\\']) {
        NameProblem::PathSeparator
    } else if name.contains(['<', '>', ':', '"', '|', '?', '*']) {
        NameProblem::InvalidCharacter
    } else if name.chars().any(char::is_control) {
        NameProblem::ControlCharacter
    } else if units.len() > 255 {
        NameProblem::TooLong
    } else if is_archive_storage_name(OsStr::new(name)) {
        NameProblem::AppOwned
    } else if reserved_device(&units) {
        NameProblem::ReservedDevice
    } else {
        return Ok(());
    };
    Err(problem)
}

/// A validated new archive folder in an open parent directory.
struct Destination {
    parent: File,
    name: String,
    path: PathBuf,
}

/// Validate a new archive folder without creating anything. Leading
/// whitespace in `name` is ignored.
fn destination(parent: &Path, name: &str) -> Result<Destination, ArchiveError> {
    let name = name.trim_start();
    check_folder_name(name).map_err(ArchiveError::InvalidName)?;
    let (directory, resolved) = open_location(parent)?;
    let path = resolved.join(name);
    root_text(&path)?;
    let taken = match open_relative(&directory, OsStr::new(name), OpenMode::Existing) {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        // A reparse point, or an entry this user cannot open, still takes the name.
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => true,
        Err(error) if error.raw_os_error() == Some(5) => true,
        Err(error) => return Err(ArchiveError::Failed(error)),
    };
    if taken {
        return Err(ArchiveError::DestinationExists);
    }
    Ok(Destination {
        parent: directory,
        name: name.to_owned(),
        path,
    })
}

/// The displayed path of the folder that [`ArchiveRegistry::create`] would
/// create, after validating the name, the parent and that nothing has the name.
pub fn create_destination(parent: &Path, name: &str) -> Result<PathBuf, ArchiveError> {
    Ok(display_path(&destination(parent, name)?.path))
}

fn root_text(resolved: &Path) -> Result<String, ArchiveError> {
    resolved
        .to_str()
        .map(str::to_owned)
        .ok_or(ArchiveError::Location(Availability::Unsupported))
}

/// Errors from claiming native metadata in an opened directory.
fn claim_error(error: io::Error) -> ArchiveError {
    if error.kind() == io::ErrorKind::InvalidData {
        // Unrecognized or newer native storage in this directory.
        ArchiveError::Location(Availability::Unsupported)
    } else if error.raw_os_error() == Some(5) {
        ArchiveError::Location(Availability::Inaccessible)
    } else {
        ArchiveError::Failed(error)
    }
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

    /// Set an unreadable registry aside and open a new, empty one. Only a
    /// registry that [`Self::open`] refuses as corrupt (`InvalidData`) or
    /// unsupported (`Unsupported`) is replaced; any other failure is returned
    /// and a readable registry opens unchanged with no name. The original
    /// store directory keeps its bytes under the returned name, beside the
    /// new one in the installation's data directory (PERS-012).
    pub fn reset(
        local_app_data: &Path,
        installation: Installation,
    ) -> io::Result<(Self, Option<String>)> {
        match Self::open(local_app_data, installation) {
            Ok(registry) => return Ok((registry, None)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::InvalidData | io::ErrorKind::Unsupported
                ) => {}
            Err(error) => return Err(error),
        }
        let data = open_app_data(local_app_data, installation)?;
        // Exclusive: another open handle, such as a second process, refuses.
        let store = open_relative(&data, OsStr::new(STORE), OpenMode::RemoveDirectory)?;
        let stamp = now_ms();
        let mut kept = None;
        for attempt in 0..100u32 {
            let name = match attempt {
                0 => format!("{STORE}.unreadable-{stamp}"),
                _ => format!("{STORE}.unreadable-{stamp}-{attempt}"),
            };
            match rename_relative(&store, &data, OsStr::new(&name), false) {
                Ok(()) => {
                    kept = Some(name);
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let kept = kept.ok_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists))?;
        drop(store);
        Ok((Self::open(local_app_data, installation)?, Some(kept)))
    }

    pub fn read(&self) -> io::Result<Registry> {
        let _access = self.access()?;
        let (data, revisions) = self.current()?;
        Ok(data.snapshot(revisions))
    }

    /// Open an existing directory as an archive: register it, or find its
    /// existing entry under any equivalent spelling. The root is validated and
    /// its native metadata claimed before the registry is written. A refused
    /// root writes nothing; a refusal or failure after the claim leaves only
    /// the claim.
    pub fn register(&self, root: &Path) -> Result<Registration, ArchiveError> {
        let _access = self.access()?;
        let (archive, resolved) = open_location(root)?;
        self.register_opened(&archive, resolved, None)
    }

    /// Create an empty archive folder named `name` in `parent`, initialize it
    /// and register it under that name. An existing file or folder is never
    /// replaced. On failure the new folder is removed again.
    pub fn create(&self, parent: &Path, name: &str) -> Result<Registration, ArchiveError> {
        let _access = self.access()?;
        let destination = destination(parent, name)?;
        // A missing registered archive keeps its location for reconnection.
        let (current, _) = self.current()?;
        if let Some(entry) = matching_entry(&current, &root_text(&destination.path)?) {
            return Err(ArchiveError::Conflict(current.archives[entry].id));
        }
        let created = open_relative(
            &destination.parent,
            OsStr::new(&destination.name),
            OpenMode::CreateOwnedDirectory,
        )
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists | io::ErrorKind::InvalidInput => {
                ArchiveError::DestinationExists
            }
            _ if error.raw_os_error() == Some(5) => {
                ArchiveError::Location(Availability::Inaccessible)
            }
            _ => ArchiveError::Failed(error),
        })?;
        let registered = resolved_path(&created)
            .map_err(ArchiveError::Failed)
            .and_then(|resolved| self.register_opened(&created, resolved, Some(&destination.name)));
        match registered {
            Ok(registration) => Ok(registration),
            Err(cause) => match remove_created(created) {
                Ok(()) => Err(cause),
                Err(_) => Err(ArchiveError::Incomplete {
                    destination: display_path(&destination.path),
                    cause: Box::new(cause),
                }),
            },
        }
    }

    /// Register an opened directory. A `name` marks a directory this operation
    /// created, which never joins an existing entry.
    fn register_opened(
        &self,
        archive: &File,
        resolved: PathBuf,
        name: Option<&str>,
    ) -> Result<Registration, ArchiveError> {
        let root = root_text(&resolved)?;
        let display_name = name.map_or_else(|| default_display_name(&resolved), str::to_owned);
        check_display_name(&display_name).map_err(ArchiveError::InvalidName)?;
        let existing = |data: &RegistryData| -> Result<Option<usize>, ArchiveError> {
            let Some(index) = matching_entry(data, &root) else {
                return Ok(None);
            };
            let entry = &data.archives[index];
            if name.is_some() || (entry.root != root && !same_directory(&entry.root, &resolved)) {
                return Err(ArchiveError::Conflict(entry.id));
            }
            Ok(Some(index))
        };
        // Refuse a conflict before claiming storage, and again under the store lock.
        existing(&self.current()?.0)?;
        open_owned_directory(archive, NATIVE_METADATA, LAYOUT_V1).map_err(claim_error)?;

        let (registration, commit) = self.change(|data| {
            if let Some(index) = existing(data)? {
                let entry = &mut data.archives[index];
                let respelled = entry.root != root;
                entry.root.clone_from(&root);
                return Ok(((entry.id, false), respelled));
            }
            let id = ArchiveId(data.next_id);
            data.next_id = data
                .next_id
                .checked_add(1)
                .ok_or_else(|| io::Error::other("archive identities exhausted"))?;
            data.archives.push(EntryData {
                id,
                display_name,
                root: root.clone(),
                registered_at_ms: now_ms(),
                last_opened_at_ms: None,
            });
            Ok(((id, true), true))
        })?;
        let (id, added) = registration;
        Ok(Registration { id, added, commit })
    }

    /// Select a registered archive as active and record when it was opened.
    /// An unavailable archive is refused and kept for a later retry.
    pub fn activate(&self, id: ArchiveId) -> Result<Commit, ArchiveError> {
        let _access = self.access()?;
        open_location(Path::new(&entry(&self.current()?.0, id)?.root))?;
        let ((), commit) = self.change(|data| {
            let entry = data
                .archives
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or(ArchiveError::NotRegistered)?;
            entry.last_opened_at_ms = Some(now_ms());
            data.active = Some(id);
            Ok(((), true))
        })?;
        committed(commit)
    }

    /// Change the display name. Surrounding whitespace is ignored. The
    /// directory is never renamed. Returns no commit for an unchanged name.
    pub fn rename(&self, id: ArchiveId, name: &str) -> Result<Option<Commit>, ArchiveError> {
        let _access = self.access()?;
        let name = name.trim();
        check_display_name(name).map_err(ArchiveError::InvalidName)?;
        let ((), commit) = self.change(|data| {
            let entry = data
                .archives
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or(ArchiveError::NotRegistered)?;
            let changed = entry.display_name != name;
            name.clone_into(&mut entry.display_name);
            Ok(((), changed))
        })?;
        Ok(commit)
    }

    /// Remove the registry entry and clear it as the active archive. The
    /// directory, its books and its metadata are untouched.
    pub fn forget(&self, id: ArchiveId) -> Result<Commit, ArchiveError> {
        let _access = self.access()?;
        let ((), commit) = self.change(|data| {
            let index = data
                .archives
                .iter()
                .position(|entry| entry.id == id)
                .ok_or(ArchiveError::NotRegistered)?;
            data.archives.remove(index);
            if data.active == Some(id) {
                data.active = None;
            }
            Ok(((), true))
        })?;
        committed(commit)
    }

    /// Point an unavailable archive at the directory the user chose, such as
    /// its new location after a move. The entry keeps its identity, name and
    /// history. A directory registered as another archive is refused.
    pub fn reconnect(&self, id: ArchiveId, root: &Path) -> Result<Option<Commit>, ArchiveError> {
        let _access = self.access()?;
        let (archive, resolved) = open_location(root)?;
        let root = root_text(&resolved)?;
        let eligible = |data: &RegistryData| -> Result<(), ArchiveError> {
            let entry = entry(data, id)?;
            match matching_entry(data, &root) {
                // Its own directory, possibly under a new spelling.
                Some(index)
                    if data.archives[index].id == id
                        && (entry.root == root || same_directory(&entry.root, &resolved)) =>
                {
                    Ok(())
                }
                // A case-sensitive sibling of its own location is another directory.
                Some(index) if data.archives[index].id != id => {
                    Err(ArchiveError::Conflict(data.archives[index].id))
                }
                _ if availability(Path::new(&entry.root)) == Availability::Available => {
                    Err(ArchiveError::StillAvailable)
                }
                _ => Ok(()),
            }
        };
        eligible(&self.current()?.0)?;
        open_owned_directory(&archive, NATIVE_METADATA, LAYOUT_V1).map_err(claim_error)?;
        let ((), commit) = self.change(|data| {
            eligible(data)?;
            let entry = data
                .archives
                .iter_mut()
                .find(|entry| entry.id == id)
                .ok_or(ArchiveError::NotRegistered)?;
            let changed = entry.root != root;
            entry.root.clone_from(&root);
            Ok(((), changed))
        })?;
        Ok(commit)
    }

    /// The displayed path of an available registered archive, for Explorer.
    pub fn reveal_target(&self, id: ArchiveId) -> Result<PathBuf, ArchiveError> {
        let _access = self.access()?;
        let root = PathBuf::from(&entry(&self.current()?.0, id)?.root);
        let (_, resolved) = open_location(&root)?;
        Ok(display_path(&resolved))
    }

    /// Apply `change` under the store lock. It returns its result and whether
    /// it changed the registry; an unchanged registry is not written.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut RegistryData) -> Result<(T, bool), ArchiveError>,
    ) -> Result<(T, Option<Commit>), ArchiveError> {
        let mut refused = None;
        let mut output = None;
        let commit = self.directory.edit_if_changed(
            REGISTRY,
            MAX_REGISTRY_BYTES,
            |current: Option<Record<RegistryData, Revisions>>| {
                let (mut data, mut revisions) = unpack(current);
                match change(&mut data) {
                    Ok((value, changed)) => {
                        output = Some(value);
                        if changed {
                            commit_change(data, &mut revisions).map(Some)
                        } else {
                            Ok(None)
                        }
                    }
                    Err(error) => {
                        refused = Some(error);
                        Err(io::Error::other("archive registry change refused"))
                    }
                }
            },
        );
        if let Some(error) = refused {
            return Err(error);
        }
        let commit = commit?;
        let output =
            output.ok_or_else(|| io::Error::other("archive registry change did not run"))?;
        Ok((output, commit))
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

fn entry(data: &RegistryData, id: ArchiveId) -> Result<&EntryData, ArchiveError> {
    data.archives
        .iter()
        .find(|entry| entry.id == id)
        .ok_or(ArchiveError::NotRegistered)
}

/// The entry whose root has the same Windows spelling as `root`.
fn matching_entry(data: &RegistryData, root: &str) -> Option<usize> {
    data.archives
        .iter()
        .position(|entry| same_name(OsStr::new(&entry.root), OsStr::new(root)))
}

/// A different spelling of a registered root names the same directory only
/// when the registered spelling now opens it, as after a case-only rename. In
/// a case-sensitive directory it can still name a different, live directory.
fn same_directory(registered: &str, resolved: &Path) -> bool {
    open_archive(Path::new(registered))
        .and_then(|archive| resolved_path(&archive))
        .is_ok_and(|current| current == resolved)
}

fn committed(commit: Option<Commit>) -> Result<Commit, ArchiveError> {
    commit.ok_or_else(|| ArchiveError::Failed(io::Error::other("archive registry did not commit")))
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

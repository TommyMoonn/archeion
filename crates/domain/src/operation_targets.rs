//! Windows filesystem authorization for archive and explicitly selected targets.

mod epub_operations;
mod recycle;

pub use epub_operations::{EpubEffect, EpubOperations, EpubOutcome, EpubSettlement};
pub use recycle::{NotRecycled, RecycleOutcome};

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::AsRawHandle,
    },
    path::{Component, Path, Prefix},
};

use epub::location::SourceRevision;
use serde::{Deserialize, Serialize};
use windows_sys::{
    Wdk::Storage::FileSystem::{FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN},
    Win32::Storage::FileSystem::{
        DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_READONLY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS,
        FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FILE_STANDARD_INFO, FILE_TRAVERSE, FileBasicInfo, FileIdInfo,
        FileStandardInfo, GetFileInformationByHandleEx,
    },
};

use crate::archive_storage::{
    LAYOUT_V1, NATIVE_METADATA, is_archive_storage_name, open_layout, open_owned_directory,
    same_name,
    windows::{final_path, local_drive, open_at, open_volume, valid_prefix, verify_leaf},
};

pub(crate) const CACHE: &str = "cache";
const SEPARATORS: [u16; 2] = [b'\\' as u16, b'/' as u16];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Identity {
    volume: u64,
    file: [u8; 16],
    created: i64,
}

#[derive(Debug, Eq, PartialEq)]
struct Revision {
    identity: Identity,
    modified: i64,
    changed: i64,
    bytes: i64,
    epub: Option<SourceRevision>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Epub,
    Folder,
    CacheFile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Access {
    Read,
    Change,
}

/// The user's explicit source choice. Copy provides a read-only source handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportMode {
    Copy,
    Move,
}

/// An existing selected archive. Each authorization reopens its directory chain.
#[derive(Debug)]
pub struct ArchiveTargets {
    path: AbsoluteDirectory,
    identity: Identity,
}

impl ArchiveTargets {
    pub fn open(path: &Path) -> io::Result<Self> {
        let path = AbsoluteDirectory::parse(path, false)?;
        let directories = path.open(0)?;
        let identity = identity(&directories.current)?;
        Ok(Self { path, identity })
    }

    pub fn inspect_epub(&self, path: &Path) -> io::Result<AuthorizedExisting> {
        self.inspect(path, Kind::Epub)
    }

    /// The selected directory's identity, which binds results to this archive.
    pub(crate) fn identity(&self) -> Identity {
        self.identity
    }

    pub(crate) fn open_metadata(&self) -> io::Result<File> {
        let directories = self.path.open(0)?;
        if identity(&directories.current)? != self.identity {
            return Err(changed_target());
        }
        open_owned_directory(&directories.current, NATIVE_METADATA, LAYOUT_V1)
    }

    /// The selected archive directory, opened for listing, if it is still the same directory.
    pub(crate) fn open_root(&self) -> io::Result<File> {
        let directories = self.path.open(FILE_LIST_DIRECTORY)?;
        if identity(&directories.current)? != self.identity {
            return Err(changed_target());
        }
        Ok(directories.current)
    }

    pub(crate) fn reading_epub(
        &self,
        path: &Path,
    ) -> io::Result<(ExistingTarget, AuthorizedExisting)> {
        ExistingTarget::capture_open(self.location(path, Kind::Epub)?, Access::Read)
    }

    pub fn inspect_folder(&self, path: &Path) -> io::Result<AuthorizedExisting> {
        self.inspect(path, Kind::Folder)
    }

    pub fn change_epub(&self, path: &Path) -> io::Result<ExistingTarget> {
        self.existing(path, Kind::Epub, Access::Change)
    }

    pub fn change_folder(&self, path: &Path) -> io::Result<ExistingTarget> {
        self.existing(path, Kind::Folder, Access::Change)
    }

    pub fn new_epub(&self, path: &Path) -> io::Result<NewTarget> {
        NewTarget::capture(self.location(path, Kind::Epub)?)
    }

    pub fn new_folder(&self, path: &Path) -> io::Result<NewTarget> {
        NewTarget::capture(self.location(path, Kind::Folder)?)
    }

    /// A single derived file in the native cache. Requires an existing native layout.
    pub fn cleanup_cache_file(&self, name: &OsStr) -> io::Result<ExistingTarget> {
        validate_name(name)?;
        ExistingTarget::capture(
            Location {
                root: self.path.clone(),
                archive: Some(self.identity),
                parents: Vec::new(),
                name: name.to_owned(),
                kind: Kind::CacheFile,
            },
            Access::Change,
        )
    }

    fn existing(&self, path: &Path, kind: Kind, access: Access) -> io::Result<ExistingTarget> {
        ExistingTarget::capture(self.location(path, kind)?, access)
    }

    fn inspect(&self, path: &Path, kind: Kind) -> io::Result<AuthorizedExisting> {
        let location = self.location(path, kind)?;
        let directories = location.open_parents(0)?;
        let file = location.open_existing(&directories.current, Access::Read)?;
        Ok(AuthorizedExisting {
            file,
            _directories: Some(directories),
        })
    }

    fn location(&self, path: &Path, kind: Kind) -> io::Result<Location> {
        let parts = split_names(&wide(path.as_os_str()), false)?;
        let (name, parents) = parts.split_last().ok_or_else(invalid_path)?;
        Ok(Location {
            root: self.path.clone(),
            archive: Some(self.identity),
            parents: parents.to_vec(),
            name: name.clone(),
            kind,
        })
    }
}

/// An exact existing target and its revision at selection time.
#[derive(Debug)]
pub struct ExistingTarget {
    location: Location,
    parents: Vec<Identity>,
    revision: Revision,
    access: Access,
}

impl ExistingTarget {
    /// Capture exactly the local EPUB selected by the user, including its source mode.
    pub fn import_source(path: &Path, mode: ImportMode) -> io::Result<Self> {
        let access = match mode {
            ImportMode::Copy => Access::Read,
            ImportMode::Move => Access::Change,
        };
        Self::capture(Location::external_epub(path)?, access)
    }

    fn capture(location: Location, access: Access) -> io::Result<Self> {
        Ok(Self::capture_open(location, access)?.0)
    }

    fn capture_open(location: Location, access: Access) -> io::Result<(Self, AuthorizedExisting)> {
        let directories = location.open_parents(0)?;
        let parents = directories.identities()?;
        let file = location.open_existing(&directories.current, access)?;
        let revision = revision(&file, location.kind, access)?;
        Ok((
            Self {
                location,
                parents,
                revision,
                access,
            },
            AuthorizedExisting {
                file,
                _directories: Some(directories),
            },
        ))
    }

    /// Exact EPUB revision captured while authorizing the open file.
    pub(crate) fn source_revision(&self) -> Option<SourceRevision> {
        self.revision.epub
    }

    /// Recheck the actual directory chain and selected revision at execution time.
    pub fn authorize(&self) -> io::Result<AuthorizedExisting> {
        let directories = self.location.open_parents(0)?;
        if directories.identities()? != self.parents {
            return Err(changed_target());
        }
        let file = self.open_checked(&directories.current)?;
        Ok(AuthorizedExisting {
            file,
            _directories: Some(directories),
        })
    }

    fn open_checked(&self, directory: &File) -> io::Result<File> {
        let file = self
            .location
            .open_existing(directory, self.access)
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => changed_target(),
                _ => error,
            })?;
        if self.revision != revision(&file, self.location.kind, self.access)? {
            return Err(changed_target());
        }
        Ok(file)
    }
}

/// An open target and its pinned ancestors. Use the live handle for the effect.
#[derive(Debug)]
pub struct AuthorizedExisting {
    file: File,
    _directories: Option<Directories>,
}

impl AuthorizedExisting {
    pub fn file(&self) -> &File {
        &self.file
    }
}

/// An exact destination selected for a new file or folder.
#[derive(Debug)]
pub struct NewTarget {
    location: Location,
    parents: Vec<Identity>,
}

impl NewTarget {
    /// Capture the exact local output selected for an EPUB export.
    pub fn export_file(path: &Path) -> io::Result<Self> {
        Self::capture(Location::external_epub(path)?)
    }

    fn capture(location: Location) -> io::Result<Self> {
        validate_kind(&location.name, location.kind)?;
        let directories = location.open_parents(location.create_access())?;
        location.require_absent(&directories.current)?;
        let parents = directories.identities()?;
        Ok(Self { location, parents })
    }

    pub fn authorize(&self) -> io::Result<AuthorizedNew> {
        self.authorize_inner(None)
    }

    /// Authorize a new destination for a move within the same archive.
    pub fn authorize_move_from(&self, source: &ExistingTarget) -> io::Result<AuthorizedNew> {
        if self.location.archive.is_none()
            || self.location.archive != source.location.archive
            || self.location.kind != source.location.kind
            || source.access != Access::Change
        {
            return Err(invalid_path());
        }
        self.authorize_inner(Some(source))
    }

    fn authorize_inner(&self, source: Option<&ExistingTarget>) -> io::Result<AuthorizedNew> {
        if source.is_some_and(|source| self.parents.contains(&source.revision.identity)) {
            return Err(invalid_path());
        }
        let directories = self.location.open_parents(self.location.create_access())?;
        if directories.identities()? != self.parents {
            return Err(changed_target());
        }
        self.location.require_absent(&directories.current)?;
        let source = source
            .map(|source| {
                // The destination guard also pins the source parent for a rename
                // within the exact same directory.
                if self.location.root == source.location.root
                    && self.location.parents == source.location.parents
                    && self.parents == source.parents
                {
                    return Ok(AuthorizedExisting {
                        file: source.open_checked(&directories.current)?,
                        _directories: None,
                    });
                }
                source.authorize()
            })
            .transpose()?;
        Ok(AuthorizedNew {
            directories,
            name: self.location.name.clone(),
            source,
        })
    }
}

/// Hold this guard through a native handle-relative, no-replacement operation.
/// Another actor may still create the missing name after authorization.
#[derive(Debug)]
pub struct AuthorizedNew {
    directories: Directories,
    name: OsString,
    source: Option<AuthorizedExisting>,
}

impl AuthorizedNew {
    pub fn parent_and_name(&self) -> (&File, &OsStr) {
        (&self.directories.current, &self.name)
    }

    pub fn move_source(&self) -> Option<&AuthorizedExisting> {
        self.source.as_ref()
    }
}

#[derive(Debug)]
struct Location {
    root: AbsoluteDirectory,
    archive: Option<Identity>,
    parents: Vec<OsString>,
    name: OsString,
    kind: Kind,
}

impl Location {
    fn external_epub(path: &Path) -> io::Result<Self> {
        let (prefix, mut components) = absolute_parts(path, true, false)?;
        let name = components.pop().ok_or_else(invalid_path)?;
        Ok(Self {
            root: AbsoluteDirectory {
                prefix,
                components,
                local: true,
            },
            archive: None,
            parents: Vec::new(),
            name,
            kind: Kind::Epub,
        })
    }

    fn create_access(&self) -> u32 {
        match self.kind {
            Kind::Folder => FILE_ADD_SUBDIRECTORY,
            Kind::Epub | Kind::CacheFile => FILE_ADD_FILE,
        }
    }

    fn open_parents(&self, extra_access: u32) -> io::Result<Directories> {
        let root_is_parent = self.parents.is_empty() && self.kind != Kind::CacheFile;
        let root_access = if root_is_parent { extra_access } else { 0 };
        let mut directories = self.root.open(root_access)?;
        if let Some(expected) = self.archive
            && identity(&directories.current)? != expected
        {
            return Err(changed_target());
        }
        if self.kind == Kind::CacheFile {
            let metadata = open_directory(&directories.current, OsStr::new(NATIVE_METADATA), 0)?;
            verify_leaf(&metadata, OsStr::new(NATIVE_METADATA))?;
            let layout = open_layout(&metadata, LAYOUT_V1)?;
            let cache = open_directory(&metadata, OsStr::new(CACHE), 0)?;
            verify_leaf(&cache, OsStr::new(CACHE))?;
            directories._layout = Some(layout);
            directories.descend(metadata);
            directories.descend(cache);
        }
        for (index, name) in self.parents.iter().enumerate() {
            let access = if index + 1 == self.parents.len() {
                extra_access
            } else {
                0
            };
            let directory = open_directory(&directories.current, name, access)?;
            directories.descend(directory);
        }
        if !self.parents.is_empty() {
            absolute_parts(&final_path(&directories.current)?, self.root.local, true)?;
        }
        Ok(directories)
    }

    fn open_existing(&self, directory: &File, access: Access) -> io::Result<File> {
        let (data, kind, share) = if self.kind == Kind::Folder {
            (
                FILE_LIST_DIRECTORY | FILE_TRAVERSE,
                FILE_DIRECTORY_FILE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
            )
        } else {
            (FILE_READ_DATA, FILE_NON_DIRECTORY_FILE, FILE_SHARE_READ)
        };
        let change = if access == Access::Change { DELETE } else { 0 };
        let file = open_at(
            directory,
            &self.name,
            FILE_READ_ATTRIBUTES | data | change,
            share,
            FILE_OPEN,
            kind,
        )?;
        let resolved = resolved_leaf(&file)?;
        validate_name(&resolved)?;
        validate_kind(&resolved, self.kind)?;
        basic_info(&file)?;
        Ok(file)
    }

    fn require_absent(&self, directory: &File) -> io::Result<()> {
        match open_at(
            directory,
            &self.name,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_OPEN,
            0,
        ) {
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "operation destination already exists",
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AbsoluteDirectory {
    prefix: OsString,
    components: Vec<OsString>,
    local: bool,
}

impl AbsoluteDirectory {
    fn parse(path: &Path, local: bool) -> io::Result<Self> {
        let (prefix, components) = absolute_parts(path, local, true)?;
        Ok(Self {
            prefix,
            components,
            local,
        })
    }

    fn open(&self, extra_access: u32) -> io::Result<Directories> {
        let volume_access = if self.components.is_empty() {
            extra_access
        } else {
            0
        };
        let volume = open_volume(&self.prefix, volume_access)?;
        let current = if self.components.is_empty() {
            volume
        } else {
            // Open the selected directory in one kernel lookup so traverse-only
            // ancestors do not require separate read-attributes permissions.
            let name = self.components.join(OsStr::new(r"\"));
            open_directory(&volume, &name, extra_access)?
        };
        absolute_parts(&final_path(&current)?, self.local, true)?;
        Ok(Directories {
            ancestors: Vec::new(),
            current,
            _layout: None,
        })
    }
}

#[derive(Debug)]
struct Directories {
    ancestors: Vec<File>,
    current: File,
    _layout: Option<File>,
}

impl Directories {
    fn descend(&mut self, child: File) {
        self.ancestors
            .push(std::mem::replace(&mut self.current, child));
    }

    fn identities(&self) -> io::Result<Vec<Identity>> {
        self.ancestors
            .iter()
            .chain([&self.current])
            .map(identity)
            .collect()
    }
}
fn open_directory(directory: &File, name: &OsStr, access: u32) -> io::Result<File> {
    let file = open_at(
        directory,
        name,
        FILE_READ_ATTRIBUTES | FILE_TRAVERSE | access,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
    )?;
    basic_info(&file)?;
    Ok(file)
}

fn absolute_parts(
    path: &Path,
    local: bool,
    directory: bool,
) -> io::Result<(OsString, Vec<OsString>)> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Err(invalid_path());
    };
    if !path.is_absolute() || !allowed_prefix(prefix.kind(), local) {
        return Err(invalid_path());
    }
    let raw = wide(path.as_os_str());
    let suffix = &raw[prefix.as_os_str().encode_wide().count()..];
    let names = match suffix {
        [separator, rest @ ..] if SEPARATORS.contains(separator) => split_names(rest, directory)?,
        [] if directory => Vec::new(),
        _ => return Err(invalid_path()),
    };
    Ok((prefix.as_os_str().to_owned(), names))
}

fn allowed_prefix(prefix: Prefix<'_>, local: bool) -> bool {
    if local {
        return match prefix {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => local_drive(letter),
            _ => false,
        };
    }
    valid_prefix(prefix)
}

fn split_names(units: &[u16], directory: bool) -> io::Result<Vec<OsString>> {
    if directory && units.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = units.split(|unit| SEPARATORS.contains(unit)).peekable();
    let mut names = Vec::new();
    while let Some(part) = parts.next() {
        if directory && part.is_empty() && parts.peek().is_none() {
            break;
        }
        let name = OsString::from_wide(part);
        validate_name(&name)?;
        names.push(name);
    }
    Ok(names)
}

pub(crate) fn validate_name(name: &OsStr) -> io::Result<()> {
    let units = wide(name);
    if units.is_empty()
        || units.len() > 255
        || units.last().is_some_and(|unit| matches!(*unit, 32 | 46))
        || units
            .iter()
            .any(|unit| matches!(*unit, 0..=31 | 34 | 42 | 47 | 58 | 60 | 62 | 63 | 92 | 124))
        || reserved_device(&units)
        || is_archive_storage_name(name)
    {
        return Err(invalid_path());
    }
    Ok(())
}

pub(crate) fn reserved_device(units: &[u16]) -> bool {
    let stem = units
        .split(|unit| *unit == u16::from(b'.'))
        .next()
        .unwrap_or_default();
    let end = stem
        .iter()
        .rposition(|unit| *unit != u16::from(b' '))
        .map_or(0, |index| index + 1);
    // Every device name below has one of these lengths, and names that differ
    // in length are never the same name.
    if !matches!(end, 3 | 4 | 6 | 7) {
        return false;
    }
    let stem = OsString::from_wide(&stem[..end]);
    [
        "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM1", "COM2", "COM3", "COM4", "COM5",
        "COM6", "COM7", "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT1", "LPT2", "LPT3", "LPT4",
        "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
    ]
    .iter()
    .any(|device| same_name(&stem, OsStr::new(device)))
}

fn validate_kind(name: &OsStr, kind: Kind) -> io::Result<()> {
    if kind == Kind::Epub
        && !Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
    {
        return Err(invalid_path());
    }
    Ok(())
}

fn resolved_leaf(file: &File) -> io::Result<OsString> {
    final_path(file)?
        .file_name()
        .map(OsStr::to_owned)
        .ok_or_else(invalid_path)
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().collect()
}

fn identity(file: &File) -> io::Result<Identity> {
    file_identity(file, basic_info(file)?.CreationTime)
}

fn revision(file: &File, kind: Kind, access: Access) -> io::Result<Revision> {
    let basic = basic_info(file)?;
    let mut standard = FILE_STANDARD_INFO::default();
    query(file, FileStandardInfo, &mut standard)?;
    if access == Access::Change && kind != Kind::Folder {
        check_changeable(&basic, &standard)?;
    }
    Ok(Revision {
        identity: file_identity(file, basic.CreationTime)?,
        modified: basic.LastWriteTime,
        changed: basic.ChangeTime,
        bytes: standard.EndOfFile,
        epub: (kind == Kind::Epub)
            .then(|| SourceRevision::from_open_file(file))
            .transpose()?,
    })
}

fn check_changeable(basic: &FILE_BASIC_INFO, standard: &FILE_STANDARD_INFO) -> io::Result<()> {
    if standard.NumberOfLinks != 1 || basic.FileAttributes & FILE_ATTRIBUTE_READONLY != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "read-only or multiply linked operation target",
        ));
    }
    Ok(())
}

fn file_identity(file: &File, created: i64) -> io::Result<Identity> {
    let (volume, file) = file_id(file)?;
    Ok(Identity {
        volume,
        file,
        created,
    })
}

/// The volume serial number and 128-bit file ID of an open file.
pub(crate) fn file_id(file: &File) -> io::Result<(u64, [u8; 16])> {
    let mut info = FILE_ID_INFO::default();
    query(file, FileIdInfo, &mut info)?;
    Ok((info.VolumeSerialNumber, info.FileId.Identifier))
}

/// The last change time of an open file, which moves on any write, rename or
/// attribute change, including one that restores the last write time.
pub(crate) fn change_time(file: &File) -> io::Result<i64> {
    Ok(basic_info(file)?.ChangeTime)
}

fn basic_info(file: &File) -> io::Result<FILE_BASIC_INFO> {
    let mut info = FILE_BASIC_INFO::default();
    query(file, FileBasicInfo, &mut info)?;
    if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid_path());
    }
    Ok(info)
}

fn query<T>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS, info: &mut T) -> io::Result<()> {
    // SAFETY: Each caller supplies the struct for the requested class. The buffer
    // is writable for the supplied size and the file owns the handle.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            class,
            std::ptr::from_mut(info).cast(),
            size_of::<T>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn invalid_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "unsafe or unsupported operation path",
    )
}

/// A previously authorized filesystem target no longer matches its captured identity or revision.
#[derive(Debug)]
pub struct ChangedTarget;

impl std::fmt::Display for ChangedTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("operation target changed after selection")
    }
}

impl std::error::Error for ChangedTarget {}

pub(crate) fn changed_target() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, ChangedTarget)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive_storage::windows::{OpenMode, open_relative};
    use std::{fs, io::Write};

    #[test]
    fn a_pinned_destination_uses_create_new_even_after_a_late_collision() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let archive = ArchiveTargets::open(root).unwrap();
        let target = archive.new_epub(Path::new("Volume.epub")).unwrap();
        let guard = target.authorize().unwrap();
        let (parent, name) = guard.parent_and_name();
        fs::write(root.join("VOLUME.EPUB"), b"unrelated").unwrap();
        assert_eq!(
            open_relative(parent, name, OpenMode::CreateFile)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(root.join("VOLUME.EPUB")).unwrap(), b"unrelated");

        let other = archive
            .new_epub(Path::new("Other.epub"))
            .unwrap()
            .authorize()
            .unwrap();
        let (parent, name) = other.parent_and_name();
        let mut file = open_relative(parent, name, OpenMode::CreateFile).unwrap();
        file.write_all(b"new file").unwrap();
        drop(file);
        assert_eq!(fs::read(root.join("Other.epub")).unwrap(), b"new file");
    }
}

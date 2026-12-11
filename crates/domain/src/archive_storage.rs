use std::{
    cmp::Ordering,
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows_sys::Win32::Globalization::{
    CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringOrdinal,
};

pub(crate) mod windows;

use windows::{OpenMode, discard_staged, open_archive, open_relative, resolved_path, verify_leaf};

const LEGACY_METADATA: &str = ".archeion";
pub(crate) const NATIVE_METADATA: &str = ".archeion-native";
const NATIVE_INITIALIZING: &str = ".archeion-native.initializing";
const LAYOUT_FILE: &str = "layout";
pub(crate) const LAYOUT_V1: &[u8] = b"archeion-native-archive:1\n";

pub const LEGACY_APPLICATION_ID: &str = "com.archeion.desktop";
pub const NATIVE_APPLICATION_ID: &str = "com.archeion.native";
pub const DEVELOPMENT_APPLICATION_ID: &str = "com.archeion.native.dev";

/// Check an enumerated or resolved name before descending into that directory.
/// A user-supplied path can use aliases, so validate its resolved ancestry.
pub fn is_archive_storage_name(name: &OsStr) -> bool {
    [
        LEGACY_METADATA,
        NATIVE_METADATA,
        NATIVE_INITIALIZING,
        LEGACY_APPLICATION_ID,
        NATIVE_APPLICATION_ID,
        DEVELOPMENT_APPLICATION_ID,
    ]
    .iter()
    .any(|reserved| same_name(name, OsStr::new(reserved)))
}

pub(crate) fn same_name(left: &OsStr, right: &OsStr) -> bool {
    if left.as_encoded_bytes().is_ascii() && right.as_encoded_bytes().is_ascii() {
        return left.eq_ignore_ascii_case(right);
    }
    let left: Vec<u16> = left.encode_wide().collect();
    let right: Vec<u16> = right.encode_wide().collect();
    compare_names(&left, &right) == Some(Ordering::Equal)
}

/// Order UTF-16 names or relative paths as Windows compares them, ignoring
/// case. The order is total and agrees with [`same_name`]. `None` only for a
/// length beyond what Windows accepts.
pub(crate) fn compare_names(left: &[u16], right: &[u16]) -> Option<Ordering> {
    let (Ok(left_len), Ok(right_len)) = (i32::try_from(left.len()), i32::try_from(right.len()))
    else {
        return None;
    };
    // SAFETY: Both buffers are readable for the supplied lengths.
    match unsafe { CompareStringOrdinal(left.as_ptr(), left_len, right.as_ptr(), right_len, 1) } {
        CSTR_LESS_THAN => Some(Ordering::Less),
        CSTR_EQUAL => Some(Ordering::Equal),
        CSTR_GREATER_THAN => Some(Ordering::Greater),
        _ => None,
    }
}

#[derive(Debug)]
pub struct ArchiveStorage {
    root: PathBuf,
}

impl ArchiveStorage {
    /// Check the chosen archive and claim the native metadata directory if absent.
    /// A path returned by this operation is descriptive. Later writes must revalidate it.
    pub fn open_or_initialize(root: &Path) -> io::Result<Self> {
        let (root, _) = Self::open_metadata(root)?;
        Ok(Self { root })
    }

    pub(crate) fn open_metadata(root: &Path) -> io::Result<(PathBuf, File)> {
        let archive = open_archive(root)?;
        let root = resolved_path(&archive)?;
        let native = open_owned_directory(&archive, NATIVE_METADATA, LAYOUT_V1)?;
        Ok((root, native))
    }

    pub fn metadata(&self) -> PathBuf {
        self.root.join(NATIVE_METADATA)
    }

    pub fn legacy_metadata(&self) -> PathBuf {
        self.root.join(LEGACY_METADATA)
    }
}

/// Remove a directory that the failed operation created, with any native
/// metadata it began there. Any other entry, such as a file added meanwhile,
/// keeps the directory and fails the removal.
pub(crate) fn remove_created(created: File) -> io::Result<()> {
    for name in [NATIVE_METADATA, NATIVE_INITIALIZING] {
        let directory = match open_relative(&created, OsStr::new(name), OpenMode::RemoveDirectory) {
            Ok(directory) => directory,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        match open_relative(&directory, OsStr::new(LAYOUT_FILE), OpenMode::OpenStageFile) {
            // Deleted when this handle closes, before its directory.
            Ok(layout) => discard_staged(&layout)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        // Fails while the directory holds anything else.
        discard_staged(&directory)?;
    }
    discard_staged(&created)
}

pub(crate) fn open_owned_directory(parent: &File, name: &str, layout: &[u8]) -> io::Result<File> {
    let directory = open_marked_directory(parent, name, LAYOUT_FILE, layout)?;
    open_layout(&directory, layout)?;
    Ok(directory)
}

pub(crate) fn open_marked_directory(
    parent: &File,
    name: &str,
    marker: &str,
    initial_bytes: &[u8],
) -> io::Result<File> {
    // Concurrent initializers share one stage, so all but one can fail.
    // A loser opens the directory the winner completed, or tries again. The
    // winner holds the stage exclusively while it flushes the marker, which a
    // slow disk can stretch well past a few retries, so a sharing violation
    // waits up to a bounded time. Other contention, which a lasting denial
    // also produces, keeps the short attempt limit.
    let deadline = std::time::Instant::now() + SHARED_STAGE_WAIT;
    let mut attempts = 0;
    loop {
        let result = match open_relative(parent, OsStr::new(name), OpenMode::Directory) {
            Ok(directory) => verify_leaf(&directory, OsStr::new(name)).map(|()| directory),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                initialize_marked_directory(parent, name, marker, initial_bytes)
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(directory) => return Ok(directory),
            Err(error)
                if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(error) if attempts < INITIALIZE_ATTEMPTS && contended(&error) => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(error) => return Err(error),
        }
    }
}

const INITIALIZE_ATTEMPTS: usize = 10;
const SHARED_STAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const ERROR_SHARING_VIOLATION: i32 = 32;

/// An error another initializer can cause while it holds or renames the
/// stage: retrying may find its completed directory.
fn contended(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::AlreadyExists | io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
    ) || error.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
}

fn initialize_marked_directory(
    parent: &File,
    name: &str,
    marker: &str,
    initial_bytes: &[u8],
) -> io::Result<File> {
    let staging_name = format!("{name}.initializing");
    let stage = open_relative(parent, OsStr::new(&staging_name), OpenMode::StageDirectory)?;
    verify_leaf(&stage, OsStr::new(&staging_name))?;
    windows::validate_stage_contents(&stage, marker)?;
    complete_initial_marker(&stage, marker, initial_bytes)?;
    #[cfg(test)]
    crate::storage_fault::stop_at(name, "directory-ready");
    // No replacement: a different initializer or an existing foreign store wins.
    if let Err(error) = windows::rename_staged(&stage, parent, name, false) {
        // This stage lost to a completed directory: it would never be used
        // again, so it does not stay in the archive.
        if error.kind() == io::ErrorKind::AlreadyExists {
            discard_stage(&stage, marker);
        }
        return Err(error);
    }
    drop(stage);
    #[cfg(test)]
    crate::storage_fault::stop_at(name, "directory-active");
    let directory = open_relative(parent, OsStr::new(name), OpenMode::Directory)?;
    verify_leaf(&directory, OsStr::new(name))?;
    Ok(directory)
}

/// Removes a stage this initializer holds, marker first. Best effort: a
/// stage left behind is reused by the next initialization.
fn discard_stage(stage: &File, marker: &str) {
    let discarded = open_relative(stage, OsStr::new(marker), OpenMode::OpenStageFile)
        .and_then(|file| windows::discard_staged(&file))
        .and_then(|()| windows::discard_staged(stage));
    if let Err(error) = discarded {
        eprintln!("Could not remove an unused initialization stage: {error}");
    }
}

fn complete_initial_marker(stage: &File, marker: &str, initial_bytes: &[u8]) -> io::Result<()> {
    let name = OsStr::new(marker);
    match open_relative(stage, name, OpenMode::OpenStageFile) {
        Ok(file) => {
            verify_leaf(&file, name)?;
            let mut bytes = Vec::new();
            (&file)
                .take(initial_bytes.len() as u64 + 1)
                .read_to_end(&mut bytes)?;
            if !initial_bytes.starts_with(&bytes) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unrecognized native initialization marker",
                ));
            }
            // The prior process may have exited before flushing even a complete marker.
            windows::discard_staged(&file)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = open_relative(stage, name, OpenMode::CreateFile)?;
    #[cfg(test)]
    crate::storage_fault::stop_at(marker, "marker-created");
    file.write_all(initial_bytes)?;
    file.sync_all()
}

pub(crate) fn open_layout(native: &File, expected: &[u8]) -> io::Result<File> {
    let marker =
        open_relative(native, OsStr::new(LAYOUT_FILE), OpenMode::File).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unrecognized native storage layout",
                )
            } else {
                error
            }
        })?;
    verify_leaf(&marker, OsStr::new(LAYOUT_FILE))?;
    let mut layout = Vec::new();
    (&marker)
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut layout)?;
    if layout != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported native storage layout",
        ));
    }
    Ok(marker)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn created(parent: &Path) -> File {
        let parent = open_archive(parent).unwrap();
        let created =
            open_relative(&parent, OsStr::new("New"), OpenMode::CreateOwnedDirectory).unwrap();
        open_owned_directory(&created, NATIVE_METADATA, LAYOUT_V1).unwrap();
        created
    }

    #[test]
    fn removing_a_created_archive_keeps_anything_it_did_not_create() {
        let fixture = tempfile::tempdir().unwrap();
        remove_created(created(fixture.path())).unwrap();
        assert!(!fixture.path().join("New").exists());

        for foreign in [
            "Book.epub",
            ".archeion-native/records.json",
            ".archeion-native.initializing/other",
        ] {
            let fixture = tempfile::tempdir().unwrap();
            let created = created(fixture.path());
            let path = fixture.path().join("New").join(foreign);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"foreign").unwrap();
            assert!(remove_created(created).is_err(), "{foreign}");
            assert_eq!(fs::read(&path).unwrap(), b"foreign", "{foreign}");
        }
    }
}

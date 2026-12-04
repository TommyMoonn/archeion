use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

mod windows;

use windows::{OpenMode, open_archive, open_relative, resolved_path};

const LEGACY_METADATA: &str = ".archeion";
const NATIVE_METADATA: &str = ".archeion-native";
const LAYOUT_FILE: &str = "layout";
const LAYOUT_V1: &[u8] = b"archeion-native-archive:1\n";

pub const LEGACY_APPLICATION_ID: &str = "com.archeion.desktop";
pub const NATIVE_APPLICATION_ID: &str = "com.archeion.native";
pub const DEVELOPMENT_APPLICATION_ID: &str = "com.archeion.native.dev";

/// Check an enumerated or resolved name before descending into that directory.
/// A user-supplied path can use aliases, so validate its resolved ancestry.
pub fn is_archive_storage_name(name: &OsStr) -> bool {
    let name: Vec<u16> = name.encode_wide().collect();
    let Ok(len) = i32::try_from(name.len()) else {
        return false;
    };
    [
        LEGACY_METADATA,
        NATIVE_METADATA,
        LEGACY_APPLICATION_ID,
        NATIVE_APPLICATION_ID,
        DEVELOPMENT_APPLICATION_ID,
    ]
    .iter()
    .any(|reserved| {
        let reserved: Vec<u16> = reserved.encode_utf16().collect();
        // SAFETY: Both buffers are readable for the supplied lengths.
        (unsafe {
            CompareStringOrdinal(
                name.as_ptr(),
                len,
                reserved.as_ptr(),
                reserved.len() as i32,
                1,
            )
        }) == CSTR_EQUAL
    })
}

#[derive(Debug)]
pub struct ArchiveStorage {
    root: PathBuf,
}

impl ArchiveStorage {
    /// Check the chosen archive and claim the native metadata directory if absent.
    /// A path returned by this operation is descriptive. Later writes must revalidate it.
    pub fn open_or_initialize(root: &Path) -> io::Result<Self> {
        let archive = open_archive(root)?;
        let root = resolved_path(&archive)?;
        let name = OsStr::new(NATIVE_METADATA);
        match open_relative(&archive, name, OpenMode::Directory) {
            Ok(native) => read_layout(&native)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let native = open_relative(&archive, name, OpenMode::CreateDirectory)?;
                let mut marker =
                    open_relative(&native, OsStr::new(LAYOUT_FILE), OpenMode::CreateFile)?;
                marker.write_all(LAYOUT_V1)?;
                marker.sync_all()?;
            }
            Err(error) => return Err(error),
        }
        Ok(Self { root })
    }

    pub fn metadata(&self) -> PathBuf {
        self.root.join(NATIVE_METADATA)
    }

    pub fn legacy_metadata(&self) -> PathBuf {
        self.root.join(LEGACY_METADATA)
    }
}

fn read_layout(native: &File) -> io::Result<()> {
    let marker =
        open_relative(native, OsStr::new(LAYOUT_FILE), OpenMode::File).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unrecognized archive storage layout",
                )
            } else {
                error
            }
        })?;
    let mut layout = Vec::new();
    marker
        .take(LAYOUT_V1.len() as u64 + 1)
        .read_to_end(&mut layout)?;
    if layout != LAYOUT_V1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported archive storage layout",
        ));
    }
    Ok(())
}

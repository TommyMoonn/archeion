//! The archive's derived data in `.archeion-native/cache`. Every file here can
//! be rebuilt from the archive's EPUBs, so an unreadable or damaged file is
//! rebuilt instead of reported as lost data, and a failed write is a warning.

use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Write},
};

use crate::{
    archive_storage::{
        LAYOUT_V1, NATIVE_METADATA, open_layout, open_owned_directory,
        windows::{OpenMode, discard_staged, open_relative, rename_staged, verify_leaf},
    },
    operation_targets::CACHE,
    record_file::open_abandoned_stage,
};

pub(crate) use crate::record_file::read_bounded as read;

/// Open the cache directory of the archive whose verified root directory is
/// `root`. `None` when it does not exist yet and `create` is false.
pub(crate) fn open(root: &File, create: bool) -> io::Result<Option<File>> {
    let metadata = if create {
        open_owned_directory(root, NATIVE_METADATA, LAYOUT_V1)?
    } else {
        let name = OsStr::new(NATIVE_METADATA);
        let metadata = match open_relative(root, name, OpenMode::Directory) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        verify_leaf(&metadata, name)?;
        open_layout(&metadata, LAYOUT_V1)?;
        metadata
    };
    let name = OsStr::new(CACHE);
    let directory = match open_relative(&metadata, name, OpenMode::Directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound && create => {
            match open_relative(&metadata, name, OpenMode::CreateDirectory) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    open_relative(&metadata, name, OpenMode::Directory)
                }
                created => created,
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        opened => opened,
    }?;
    verify_leaf(&directory, name)?;
    Ok(Some(directory))
}

/// Replace `name` with `bytes` atomically. The bytes are not flushed: a file
/// torn by a system failure fails validation when read and is rebuilt.
pub(crate) fn write(directory: &File, name: &str, bytes: &[u8]) -> io::Result<()> {
    let stage = format!("{name}.pending");
    let stage = OsStr::new(&stage);
    let staged = match open_relative(directory, stage, OpenMode::StageFile) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            // A writer that stopped early left its stage behind. A writer that
            // is still running holds the stage exclusively, so this open fails.
            if let Some(abandoned) = open_abandoned_stage(directory, stage)? {
                discard_staged(&abandoned)?;
            }
            open_relative(directory, stage, OpenMode::StageFile)
        }
        opened => opened,
    }?;
    (&staged)
        .write_all(bytes)
        .and_then(|()| rename_staged(&staged, directory, name, true))
        .map_err(|error| match discard_staged(&staged) {
            Ok(()) => error,
            Err(cleanup) => io::Error::new(
                error.kind(),
                format!("cache write failed ({error}) and its cleanup failed ({cleanup})"),
            ),
        })
}

/// Bounded serialization for rebuildable cache files.
pub(crate) struct Limited {
    bytes: Vec<u8>,
    max: usize,
}

impl Limited {
    pub(crate) fn new(max: usize) -> Self {
        Self {
            bytes: Vec::new(),
            max,
        }
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

impl Write for Limited {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > self.max.saturating_sub(self.bytes.len()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "derived cache exceeds its size limit",
            ));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

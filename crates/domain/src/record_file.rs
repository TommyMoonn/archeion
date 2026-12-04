//! A versioned JSON record with a lock scoped to its owning directory.

use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::archive_storage::windows::{
    OpenMode, discard_staged, open_relative, rename_staged, verify_leaf,
};

const VERSION: u64 = 1;
const MAX_SCHEMA_BYTES: usize = 4096;
const STAGE: &str = "records.pending";
const SCHEMA: &str = "schema.json";

#[derive(Deserialize, Serialize)]
struct Version {
    version: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record<T> {
    version: u64,
    data: T,
}

pub(crate) fn open(parent: &File) -> io::Result<File> {
    let name = OsStr::new("records");
    let directory = match open_relative(parent, name, OpenMode::Directory) {
        Ok(directory) => {
            verify_leaf(&directory, name)?;
            directory
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let directory = open_relative(parent, name, OpenMode::CreateDirectory)?;
            let mut marker = open_relative(&directory, OsStr::new(SCHEMA), OpenMode::CreateFile)?;
            let bytes = serde_json::to_vec(&Version { version: VERSION }).map_err(invalid)?;
            marker.write_all(&bytes)?;
            marker.sync_all()?;
            drop(marker);
            directory
        }
        Err(error) => return Err(error),
    };
    check_schema(&directory)?;
    Ok(directory)
}

pub(crate) fn read<T: DeserializeOwned>(
    directory: &File,
    name: &str,
    max_bytes: usize,
) -> io::Result<Option<T>> {
    check_schema(directory)?;
    let Some(bytes) = read_bounded(directory, name, max_bytes)? else {
        return Ok(None);
    };
    check_version(&bytes)?;
    let record: Record<T> = serde_json::from_slice(&bytes).map_err(invalid)?;
    Ok(Some(record.data))
}

fn check_schema(directory: &File) -> io::Result<()> {
    let bytes = read_bounded(directory, SCHEMA, MAX_SCHEMA_BYTES)?
        .ok_or_else(|| invalid("missing native store schema marker"))?;
    check_version(&bytes)
}

fn check_version(bytes: &[u8]) -> io::Result<()> {
    let Version { version } = serde_json::from_slice(bytes).map_err(invalid)?;
    if version == VERSION {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("unsupported native record schema {version}"),
    ))
}

fn read_bounded(directory: &File, name: &str, max_bytes: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match open_relative(directory, OsStr::new(name), OpenMode::File) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(invalid("native record exceeds its size limit"));
    }
    Ok(Some(bytes))
}

pub(crate) fn edit<T: DeserializeOwned + Serialize>(
    directory: &File,
    name: &str,
    max_bytes: usize,
    change: impl FnOnce(Option<T>) -> io::Result<T>,
) -> io::Result<()> {
    check_schema(directory)?;
    let _lock = open_relative(directory, OsStr::new("records.lock"), OpenMode::LockFile)?;
    let current = read(directory, name, max_bytes)?;
    let replace = current.is_some();
    let data = change(current)?;
    let bytes = serde_json::to_vec(&Record {
        version: VERSION,
        data,
    })
    .map_err(invalid)?;
    if bytes.len() > max_bytes {
        return Err(invalid("native record exceeds its size limit"));
    }

    let mut staged = open_relative(directory, OsStr::new(STAGE), OpenMode::StageFile)?;
    let result = staged
        .write_all(&bytes)
        .and_then(|()| staged.sync_all())
        .and_then(|()| rename_staged(&staged, directory, name, replace));
    if let Err(error) = result {
        if let Err(cleanup) = discard_staged(&staged) {
            return Err(io::Error::new(
                error.kind(),
                format!("record commit failed ({error}) and staging cleanup failed ({cleanup})"),
            ));
        }
        return Err(error);
    }
    Ok(())
}

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

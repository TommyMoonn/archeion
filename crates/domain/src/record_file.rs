//! A versioned JSON record with a lock scoped to its owning directory.

use std::{
    collections::HashSet,
    ffi::OsStr,
    fmt,
    fs::File,
    io::{self, Read, Write},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    archive_storage::{
        open_marked_directory,
        windows::{
            OpenMode, discard_staged, open_relative, read_directory, rename_staged, verify_leaf,
        },
    },
    durable_commit::{Commit, Revision},
};

const STORE_VERSION: u64 = 2;
const BASE_RECORD_VERSION: u64 = 1;
const MAX_SCHEMA_BYTES: usize = 4096;
const RECORD_STAGE: &str = "records.pending";
const RECORD_DRAFT: &str = "records.interrupted";
const SCHEMA_STAGE: &str = "schema.pending";
const SCHEMA: &str = "schema.json";
const RECOVERY: &str = "schema.v1.recovery.json";

/// A store marker or record envelope is outside the supported schema versions.
#[derive(Debug)]
pub struct UnsupportedSchemaVersion {
    pub stored: u64,
    pub supported: u64,
    scope: &'static str,
}

impl fmt::Display for UnsupportedSchemaVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let age = if self.stored < self.supported {
            "older"
        } else {
            "newer"
        };
        write!(
            f,
            "unsupported {age} native {} schema {}",
            self.scope, self.stored
        )
    }
}

impl std::error::Error for UnsupportedSchemaVersion {}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StoreKind {
    Books,
    Preferences,
    Reading,
    Registry,
}

impl StoreKind {
    fn directory(self) -> &'static str {
        match self {
            Self::Books => "books",
            Self::Preferences | Self::Reading => "records",
            Self::Registry => "registry",
        }
    }
}

#[derive(Deserialize)]
struct Version {
    version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorSchema {
    version: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Schema {
    version: u64,
    store: StoreKind,
    record_version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorRecord<T> {
    #[serde(rename = "version")]
    _version: u64,
    data: T,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record<T, R> {
    pub(crate) version: u64,
    pub(crate) data: T,
    pub(crate) revisions: R,
}

pub(crate) trait RecordData: DeserializeOwned + Serialize {
    type Revisions: Default + DeserializeOwned + Serialize;
    const VERSION: u64 = 2;

    fn decode(bytes: &[u8]) -> io::Result<Record<Self, Self::Revisions>> {
        decode_record(bytes, Self::VERSION)
    }
}

#[derive(Debug)]
pub(crate) struct RecordDirectory {
    directory: File,
    kind: StoreKind,
}

impl RecordDirectory {
    pub(crate) fn open(
        parent: &File,
        kind: StoreKind,
        validate: impl Fn(&File) -> io::Result<()>,
    ) -> io::Result<Self> {
        let initial = serde_json::to_vec(&Schema {
            version: STORE_VERSION,
            store: kind,
            record_version: BASE_RECORD_VERSION,
        })
        .map_err(invalid)?;
        let directory = open_marked_directory(parent, kind.directory(), SCHEMA, &initial)?;

        if prior_schema(&directory, kind)?.is_some() {
            let _lock = lock(&directory)?;
            // Another process may have upgraded while this opener was inspecting the marker.
            let prior = prior_schema(&directory, kind)?;
            validate(&directory)?;
            if let Some(prior) = prior {
                upgrade_schema(&directory, kind, &prior, &initial)?;
            }
        } else {
            validate(&directory)?;
        }
        Ok(Self { directory, kind })
    }

    fn check_current(&self) -> io::Result<()> {
        if prior_schema(&self.directory, self.kind)?.is_some() {
            return Err(unsupported("store", 1, STORE_VERSION));
        }
        Ok(())
    }

    /// Enumerate names on a freshly opened store, without opening absent records.
    /// Names are only a prefilter: each selected record still goes through `read`.
    pub(crate) fn names(&self) -> io::Result<HashSet<String>> {
        self.check_current()?;
        let mut names = HashSet::new();
        read_directory(&self.directory, |entry| {
            if let Some(name) = entry.name.to_str() {
                names.insert(name.to_ascii_lowercase());
            }
            true
        })?;
        Ok(names)
    }

    pub(crate) fn read<T: RecordData>(
        &self,
        name: &str,
        max_bytes: usize,
    ) -> io::Result<Option<Record<T, T::Revisions>>> {
        self.check_current()?;
        read_record(&self.directory, name, max_bytes)
    }

    /// Inspect the current durable record under the same lock as its writers.
    /// Used to publish derived data tied to a committed revision.
    pub(crate) fn with_current<T: RecordData, R>(
        &self,
        name: &str,
        max_bytes: usize,
        inspect: impl FnOnce(Option<Record<T, T::Revisions>>) -> io::Result<R>,
    ) -> io::Result<R> {
        self.check_current()?;
        let _lock = lock(&self.directory)?;
        inspect(self.read(name, max_bytes)?)
    }

    pub(crate) fn edit<T: RecordData>(
        &self,
        name: &str,
        max_bytes: usize,
        change: impl FnOnce(Option<Record<T, T::Revisions>>) -> io::Result<(T, T::Revisions, Revision)>,
    ) -> io::Result<Commit> {
        self.edit_if_changed(name, max_bytes, |current| change(current).map(Some))
            .and_then(|commit| commit.ok_or_else(|| io::Error::other("record edit did not commit")))
    }

    /// Like `edit`, but a change may decline to write by returning `None`.
    pub(crate) fn edit_if_changed<T: RecordData>(
        &self,
        name: &str,
        max_bytes: usize,
        change: impl FnOnce(
            Option<Record<T, T::Revisions>>,
        ) -> io::Result<Option<(T, T::Revisions, Revision)>>,
    ) -> io::Result<Option<Commit>> {
        self.check_current()?;
        let _lock = lock(&self.directory)?;
        let current = self.read(name, max_bytes)?;
        let replace = current.is_some();
        let Some((data, revisions, revision)) = change(current)? else {
            return Ok(None);
        };
        let bytes = serde_json::to_vec(&Record {
            version: T::VERSION,
            data,
            revisions,
        })
        .map_err(invalid)?;
        if bytes.len() > max_bytes {
            return Err(invalid("native record exceeds its size limit"));
        }
        retain_interrupted_record(&self.directory)?;
        publish(&self.directory, RECORD_STAGE, name, &bytes, replace)?;
        #[cfg(test)]
        crate::storage_fault::stop_at(name, "record-active");
        Ok(Some(Commit::new(revision)))
    }
}

fn lock(directory: &File) -> io::Result<File> {
    open_relative(directory, OsStr::new("records.lock"), OpenMode::LockFile)
}

fn prior_schema(directory: &File, kind: StoreKind) -> io::Result<Option<Vec<u8>>> {
    let bytes = read_bounded(directory, SCHEMA, MAX_SCHEMA_BYTES)?
        .ok_or_else(|| invalid("missing native store schema marker"))?;
    match version(&bytes)? {
        1 => {
            let prior: PriorSchema = serde_json::from_slice(&bytes).map_err(invalid)?;
            if prior.version != 1 {
                return Err(invalid("invalid previous native store schema"));
            }
            Ok(Some(bytes))
        }
        STORE_VERSION => {
            validate_schema(&bytes, kind)?;
            Ok(None)
        }
        other => Err(unsupported("store", other, STORE_VERSION)),
    }
}

fn validate_schema(bytes: &[u8], kind: StoreKind) -> io::Result<()> {
    let schema: Schema = serde_json::from_slice(bytes).map_err(invalid)?;
    if schema.version != STORE_VERSION || schema.store != kind {
        return Err(invalid("native store schema does not match this store"));
    }
    if schema.record_version != BASE_RECORD_VERSION {
        return Err(unsupported(
            "store record baseline",
            schema.record_version,
            BASE_RECORD_VERSION,
        ));
    }
    Ok(())
}

fn upgrade_schema(directory: &File, kind: StoreKind, prior: &[u8], next: &[u8]) -> io::Result<()> {
    // Only the store marker changes. The v1 record envelopes remain active byte for byte.
    validate_schema(next, kind)?;
    let recovery = read_bounded(directory, RECOVERY, MAX_SCHEMA_BYTES)?;
    if recovery.as_deref().is_some_and(|copy| copy != prior) {
        return Err(invalid(
            "native schema recovery copy differs from the active source",
        ));
    }
    if let Some(stage) = open_abandoned_stage(directory, SCHEMA_STAGE)? {
        discard_staged(&stage)?;
    }
    if recovery.is_none() {
        publish(directory, SCHEMA_STAGE, RECOVERY, prior, false)?;
    }
    #[cfg(test)]
    crate::storage_fault::stop_at(SCHEMA, "recovery-ready");
    publish(directory, SCHEMA_STAGE, SCHEMA, next, true)?;
    #[cfg(test)]
    crate::storage_fault::stop_at(SCHEMA, "schema-active");
    Ok(())
}

pub(crate) fn read_record<T: RecordData>(
    directory: &File,
    name: &str,
    max_bytes: usize,
) -> io::Result<Option<Record<T, T::Revisions>>> {
    read_bounded(directory, name, max_bytes)?
        .as_deref()
        .map(T::decode)
        .transpose()
}

pub(crate) fn decode_record<T: DeserializeOwned, R: Default + DeserializeOwned>(
    bytes: &[u8],
    supported: u64,
) -> io::Result<Record<T, R>> {
    match version(bytes)? {
        BASE_RECORD_VERSION => {
            let prior: PriorRecord<T> = serde_json::from_slice(bytes).map_err(invalid)?;
            Ok(Record {
                version: BASE_RECORD_VERSION,
                data: prior.data,
                revisions: R::default(),
            })
        }
        stored if stored == supported => serde_json::from_slice(bytes).map_err(invalid),
        stored => Err(unsupported("record", stored, supported)),
    }
}

pub(crate) fn version(bytes: &[u8]) -> io::Result<u64> {
    let value: Version = serde_json::from_slice(bytes).map_err(invalid)?;
    Ok(value.version)
}

pub(crate) fn read_bounded(
    directory: &File,
    name: &str,
    max_bytes: usize,
) -> io::Result<Option<Vec<u8>>> {
    let file = match open_relative(directory, OsStr::new(name), OpenMode::File) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    verify_leaf(&file, OsStr::new(name))?;
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(invalid("native record exceeds its size limit"));
    }
    Ok(Some(bytes))
}

fn retain_interrupted_record(directory: &File) -> io::Result<()> {
    let Some(stage) = open_abandoned_stage(directory, RECORD_STAGE)? else {
        return Ok(());
    };
    // A prior writer may have flushed authored changes to this file. Keep
    // its bytes available for inspection without acknowledging the edit.
    rename_staged(&stage, directory, RECORD_DRAFT, false).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            io::Error::new(
                error.kind(),
                "an interrupted record draft already exists; both drafts were preserved",
            )
        } else {
            error
        }
    })
}

pub(crate) fn open_abandoned_stage(
    directory: &File,
    name: impl AsRef<OsStr>,
) -> io::Result<Option<File>> {
    let name = name.as_ref();
    match open_relative(directory, name, OpenMode::OpenStageFile) {
        Ok(stage) => {
            verify_leaf(&stage, name)?;
            Ok(Some(stage))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn publish(
    directory: &File,
    stage: &str,
    name: &str,
    bytes: &[u8],
    replace: bool,
) -> io::Result<()> {
    let mut staged = open_relative(directory, OsStr::new(stage), OpenMode::StageFile)?;
    if let Err(error) = staged.write_all(bytes).and_then(|()| staged.sync_all()) {
        return Err(cleanup_failed_stage(&staged, error));
    }
    #[cfg(test)]
    crate::storage_fault::stop_at(name, "file-ready");
    rename_staged(&staged, directory, name, replace).map_err(|error| {
        if stage == RECORD_STAGE {
            // The active record is unchanged. Leave the flushed draft for
            // inspection or retention by a later writer under the store lock.
            error
        } else {
            cleanup_failed_stage(&staged, error)
        }
    })
}

fn cleanup_failed_stage(staged: &File, error: io::Error) -> io::Error {
    match discard_staged(staged) {
        Ok(()) => error,
        Err(cleanup) => io::Error::new(
            error.kind(),
            format!("record commit failed ({error}) and staging cleanup failed ({cleanup})"),
        ),
    }
}

fn unsupported(scope: &'static str, stored: u64, supported: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        UnsupportedSchemaVersion {
            scope,
            stored,
            supported,
        },
    )
}

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

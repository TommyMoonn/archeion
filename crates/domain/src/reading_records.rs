//! Reading records belong to an archive and an independently assigned book ID.

use std::{io, path::Path};

use epub::location::{Address, Location, MAX_ENCODED_BYTES};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use crate::{
    archive_storage::ArchiveStorage,
    durable_commit::{Commit, Revision},
    record_file::{Record, RecordData, RecordDirectory, StoreKind},
};

// Leave room for the escaped book identity, timestamp and record envelope.
const MAX_READING_BYTES: usize = MAX_ENCODED_BYTES + 8 * 1024;

/// Publication layout choice for reflowable books. Fixed layout uses publisher positioning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BookLayout {
    #[default]
    Archeion,
    Publisher,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReadingRecord {
    pub last_opened_at_ms: Option<u64>,
    pub position: Option<Location>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReadingData {
    book_id: String,
    last_opened_at_ms: Option<u64>,
    position: Option<Box<RawValue>>,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Revisions {
    last_opened: Revision,
    position: Revision,
}

impl RecordData for ReadingData {
    type Revisions = Revisions;
}

enum Change {
    LastOpened(u64),
    Position(Box<RawValue>),
}

impl ReadingData {
    fn unpack(&self, book_id: &str) -> io::Result<ReadingRecord> {
        if self.book_id != book_id {
            return Err(invalid("reading record belongs to a different book"));
        }
        let position = self
            .position
            .as_ref()
            .map(|raw| -> io::Result<Location> {
                let location = Location::decode(raw.get().as_bytes()).map_err(invalid)?;
                check_position(book_id, &location)?;
                Ok(location)
            })
            .transpose()?;
        Ok(ReadingRecord {
            last_opened_at_ms: self.last_opened_at_ms,
            position,
        })
    }
}

#[derive(Debug)]
pub struct ReadingRecords {
    directory: RecordDirectory,
}

/// Values and write preconditions for one book in its owning archive.
pub struct ReadingSnapshot<'a> {
    store: &'a ReadingRecords,
    book_id: &'a str,
    record: Option<ReadingRecord>,
    revisions: Revisions,
}

impl ReadingSnapshot<'_> {
    pub fn record(&self) -> Option<&ReadingRecord> {
        self.record.as_ref()
    }

    pub fn set_last_opened(&self, epoch_millis: u64) -> io::Result<Commit> {
        self.store.edit(
            self.book_id,
            Change::LastOpened(epoch_millis),
            Some(self.revisions.last_opened),
        )
    }

    pub fn set_position(&self, position: &Location) -> io::Result<Commit> {
        self.store
            .write_position(self.book_id, position, Some(self.revisions.position))
    }
}

impl ReadingRecords {
    pub fn open(archive_root: &Path) -> io::Result<Self> {
        let (_, metadata) = ArchiveStorage::open_metadata(archive_root)?;
        Ok(Self {
            directory: RecordDirectory::open(&metadata, StoreKind::Reading, |_| Ok(()))?,
        })
    }

    pub fn read(&self, book_id: &str) -> io::Result<Option<ReadingRecord>> {
        Ok(self.snapshot(book_id)?.record)
    }

    pub fn snapshot<'a>(&'a self, book_id: &'a str) -> io::Result<ReadingSnapshot<'a>> {
        let name = record_name(book_id)?;
        let current: Option<Record<ReadingData, Revisions>> =
            self.directory.read(&name, MAX_READING_BYTES)?;
        let (record, revisions) = match current {
            Some(current) => (Some(current.data.unpack(book_id)?), current.revisions),
            None => (None, Revisions::default()),
        };
        Ok(ReadingSnapshot {
            store: self,
            book_id,
            record,
            revisions,
        })
    }

    /// Write an immediate timestamp. Use a snapshot for deferred writes.
    pub fn set_last_opened(&self, book_id: &str, epoch_millis: u64) -> io::Result<Commit> {
        self.edit(book_id, Change::LastOpened(epoch_millis), None)
    }

    /// Write an immediate position. Use a snapshot for deferred writes.
    pub fn set_position(&self, book_id: &str, position: &Location) -> io::Result<Commit> {
        self.write_position(book_id, position, None)
    }

    fn write_position(
        &self,
        book_id: &str,
        position: &Location,
        expected: Option<Revision>,
    ) -> io::Result<Commit> {
        check_position(book_id, position)?;
        let encoded = position.encode().map_err(invalid)?;
        let raw =
            RawValue::from_string(String::from_utf8(encoded).map_err(invalid)?).map_err(invalid)?;
        self.edit(book_id, Change::Position(raw), expected)
    }

    fn edit(
        &self,
        book_id: &str,
        change: Change,
        expected: Option<Revision>,
    ) -> io::Result<Commit> {
        let name = record_name(book_id)?;
        self.directory.edit(
            &name,
            MAX_READING_BYTES,
            |current: Option<Record<ReadingData, Revisions>>| {
                let (mut data, mut revisions) = match current {
                    Some(current) => {
                        current.data.unpack(book_id)?;
                        (current.data, current.revisions)
                    }
                    None => (
                        ReadingData {
                            book_id: book_id.to_owned(),
                            last_opened_at_ms: None,
                            position: None,
                        },
                        Revisions::default(),
                    ),
                };
                let revision = match change {
                    Change::LastOpened(value) => {
                        revisions.last_opened = revisions.last_opened.advance(expected)?;
                        data.last_opened_at_ms = Some(value);
                        revisions.last_opened
                    }
                    Change::Position(value) => {
                        revisions.position = revisions.position.advance(expected)?;
                        data.position = Some(value);
                        revisions.position
                    }
                };
                Ok((data, revisions, revision))
            },
        )
    }
}

fn record_name(book_id: &str) -> io::Result<String> {
    if book_id.len() > 1024 || book_id.trim().is_empty() || book_id.chars().any(char::is_control) {
        return Err(invalid("invalid reading record book identity"));
    }
    Ok(format!(
        "reading-{:x}.json",
        Sha256::digest(book_id.as_bytes())
    ))
}

fn check_position(book_id: &str, location: &Location) -> io::Result<()> {
    if location.publication() != book_id || !matches!(location.address(), Address::Point(_)) {
        return Err(invalid(
            "reading position must be a point in the owning book",
        ));
    }
    Ok(())
}

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

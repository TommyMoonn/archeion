//! Reading records belong to an archive and an independently assigned book ID.

use std::{fs::File, io, path::Path};

use epub::location::{Address, Location, MAX_ENCODED_BYTES};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use crate::{archive_storage::ArchiveStorage, record_file};

// Leave room for the escaped book identity, timestamp and record envelope.
const MAX_READING_BYTES: usize = MAX_ENCODED_BYTES + 8 * 1024;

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
    directory: File,
}

impl ReadingRecords {
    pub fn open(archive_root: &Path) -> io::Result<Self> {
        let (_, metadata) = ArchiveStorage::open_metadata(archive_root)?;
        Ok(Self {
            directory: record_file::open(&metadata)?,
        })
    }

    pub fn read(&self, book_id: &str) -> io::Result<Option<ReadingRecord>> {
        let name = record_name(book_id)?;
        let data: Option<ReadingData> =
            record_file::read(&self.directory, &name, MAX_READING_BYTES)?;
        data.map(|data| data.unpack(book_id)).transpose()
    }

    pub fn set_last_opened(&self, book_id: &str, epoch_millis: u64) -> io::Result<()> {
        self.edit(book_id, |data| data.last_opened_at_ms = Some(epoch_millis))
    }

    pub fn set_position(&self, book_id: &str, position: &Location) -> io::Result<()> {
        check_position(book_id, position)?;
        let encoded = position.encode().map_err(invalid)?;
        let raw =
            RawValue::from_string(String::from_utf8(encoded).map_err(invalid)?).map_err(invalid)?;
        self.edit(book_id, |data| data.position = Some(raw))
    }

    fn edit(&self, book_id: &str, change: impl FnOnce(&mut ReadingData)) -> io::Result<()> {
        let name = record_name(book_id)?;
        record_file::edit(
            &self.directory,
            &name,
            MAX_READING_BYTES,
            |current: Option<ReadingData>| {
                let mut data = ReadingData {
                    book_id: book_id.to_owned(),
                    last_opened_at_ms: None,
                    position: None,
                };
                if let Some(current) = current {
                    current.unpack(book_id)?;
                    data = current;
                }
                change(&mut data);
                Ok(data)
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

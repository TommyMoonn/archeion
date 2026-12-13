//! Archive-owned reading history and revision-bound position commits.

use std::{collections::HashSet, io, path::Path, sync::Arc};

use epub::{
    Publication,
    location::{Address, Location, MAX_ENCODED_BYTES, SourceRevision, VerifiedPoint},
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use crate::{
    durable_commit::{Commit, Revision, StaleRevision},
    operation_targets::{ArchiveTargets, ExistingTarget, changed_target},
    record_file::{Record, RecordData, RecordDirectory, StoreKind, decode_record, version},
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

/// Measured whole-book progress, in hundredths of a percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "u16")]
pub struct BookProgress(u16);

impl BookProgress {
    pub fn basis_points(self) -> u16 {
        self.0
    }
}

impl TryFrom<u16> for BookProgress {
    type Error = io::Error;

    fn try_from(value: u16) -> io::Result<Self> {
        if value > 10_000 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reading progress must be in 0..=10000 basis points",
            ));
        }
        Ok(Self(value))
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReadingRecord {
    pub last_opened_at_ms: Option<u64>,
    pub position: Option<Location>,
    /// This measurement belongs to the position's source revision.
    pub progress: Option<BookProgress>,
    pub layout: BookLayout,
    pub is_favorite: bool,
    pub manually_marked_read: bool,
    unsettled_position: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingStatus {
    Unread,
    InProgress(BookProgress),
    Completed,
}

impl ReadingStatus {
    /// Whole-percent presentation, without rounding an in-progress book to completion.
    pub fn whole_percent(self) -> Option<u16> {
        match self {
            Self::Unread | Self::InProgress(BookProgress(0)) => None,
            Self::InProgress(progress) => Some(((progress.basis_points() + 50) / 100).clamp(1, 99)),
            Self::Completed => Some(100),
        }
    }

    pub fn displayed_progress(self) -> Option<BookProgress> {
        match self {
            Self::Unread => None,
            Self::InProgress(progress) => Some(progress),
            Self::Completed => Some(BookProgress(10_000)),
        }
    }
}

/// Reading facts for the details of one book. Saved progress is only
/// current when its position belongs to the present source.
#[derive(Debug, PartialEq, Eq)]
pub struct ReadingDetails {
    pub is_favorite: bool,
    pub manually_marked_read: bool,
    pub can_clear_progress: bool,
    pub status: Option<ReadingStatus>,
    pub last_opened_at_ms: Option<u64>,
    pub position_unverified: bool,
    pub has_current_position: bool,
}

impl ReadingRecord {
    /// Use measured progress only after resolving its saved source. The
    /// manual flag applies independently of source reconciliation.
    pub fn status(&self, progress_for_current_source: Option<BookProgress>) -> ReadingStatus {
        match progress_for_current_source {
            _ if self.manually_marked_read => ReadingStatus::Completed,
            Some(BookProgress(9950..)) => ReadingStatus::Completed,
            Some(progress @ BookProgress(1..)) => ReadingStatus::InProgress(progress),
            _ => ReadingStatus::Unread,
        }
    }

    /// An accepted update has not published its position. The fields above
    /// still describe the last durable value, including after a restart.
    pub fn has_unsettled_position(&self) -> bool {
        self.unsettled_position
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReadingData {
    book_id: String,
    last_opened_at_ms: Option<u64>,
    position: Option<Box<RawValue>>,
    progress: Option<BookProgress>,
    layout: BookLayout,
    is_favorite: bool,
    manually_marked_read: bool,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Revisions {
    last_opened: Revision,
    position: Revision,
    accepted_position: Revision,
    layout: Revision,
    favorite: Revision,
}

impl Revisions {
    fn supersede_position(&mut self) -> io::Result<Revision> {
        self.accepted_position = self.accepted_position.advance(None)?;
        self.position = self.accepted_position;
        Ok(self.position)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct V3Data {
    book_id: String,
    last_opened_at_ms: Option<u64>,
    position: Option<Box<RawValue>>,
    progress: Option<BookProgress>,
    layout: BookLayout,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct V3Revisions {
    last_opened: Revision,
    position: Revision,
    accepted_position: Revision,
    layout: Revision,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorData {
    book_id: String,
    last_opened_at_ms: Option<u64>,
    position: Option<Box<RawValue>>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorRevisions {
    last_opened: Revision,
    position: Revision,
}

impl RecordData for ReadingData {
    type Revisions = Revisions;
    const VERSION: u64 = 4;

    fn decode(bytes: &[u8]) -> io::Result<Record<Self, Revisions>> {
        let record = match version(bytes)? {
            1 | 2 => {
                let prior: Record<PriorData, PriorRevisions> = decode_record(bytes, 2)?;
                Record {
                    version: prior.version,
                    data: Self {
                        book_id: prior.data.book_id,
                        last_opened_at_ms: prior.data.last_opened_at_ms,
                        position: prior.data.position,
                        progress: None,
                        layout: BookLayout::default(),
                        is_favorite: false,
                        manually_marked_read: false,
                    },
                    revisions: Revisions {
                        last_opened: prior.revisions.last_opened,
                        position: prior.revisions.position,
                        accepted_position: prior.revisions.position,
                        layout: Revision::default(),
                        favorite: Revision::default(),
                    },
                }
            }
            3 => {
                let prior: Record<V3Data, V3Revisions> = decode_record(bytes, 3)?;
                Record {
                    version: prior.version,
                    data: Self {
                        book_id: prior.data.book_id,
                        last_opened_at_ms: prior.data.last_opened_at_ms,
                        position: prior.data.position,
                        progress: prior.data.progress,
                        layout: prior.data.layout,
                        is_favorite: false,
                        manually_marked_read: false,
                    },
                    revisions: Revisions {
                        last_opened: prior.revisions.last_opened,
                        position: prior.revisions.position,
                        accepted_position: prior.revisions.accepted_position,
                        layout: prior.revisions.layout,
                        favorite: Revision::default(),
                    },
                }
            }
            _ => decode_record(bytes, Self::VERSION)?,
        };
        if record.revisions.position > record.revisions.accepted_position
            || (record.data.position.is_none() && record.data.progress.is_some())
        {
            return Err(invalid("inconsistent reading position record"));
        }
        Ok(record)
    }
}

impl ReadingData {
    fn unpack(&self, book_id: &str, revisions: Revisions) -> io::Result<ReadingRecord> {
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
            progress: self.progress,
            layout: self.layout,
            is_favorite: self.is_favorite,
            manually_marked_read: self.manually_marked_read,
            unsettled_position: revisions.position < revisions.accepted_position,
        })
    }
}

#[derive(Debug)]
pub struct ReadingRecords {
    archive: ArchiveTargets,
    directory: Arc<RecordDirectory>,
}

impl ReadingRecords {
    pub fn open(archive_root: &Path) -> io::Result<Self> {
        let archive = ArchiveTargets::open(archive_root)?;
        let metadata = archive.open_metadata()?;
        Ok(Self {
            archive,
            directory: Arc::new(RecordDirectory::open(
                &metadata,
                StoreKind::Reading,
                |_| Ok(()),
            )?),
        })
    }

    pub fn read(&self, book_id: &str) -> io::Result<Option<ReadingRecord>> {
        let current: Option<Record<ReadingData, Revisions>> = self
            .directory
            .read(&record_name(book_id)?, MAX_READING_BYTES)?;
        current
            .map(|current| current.data.unpack(book_id, current.revisions))
            .transpose()
    }

    /// Resolve the selected book's reading facts without opening a reader
    /// session or changing any durable record. No file is opened for an
    /// absent or otherwise unavailable book.
    pub fn details(&self, book_id: &str, path: Option<&Path>) -> io::Result<ReadingDetails> {
        let record = self.read(book_id)?.unwrap_or_default();
        let position_unverified = match (&record.position, path) {
            (Some(position), Some(path)) => {
                !self.matches_source(path, position.source_revision())?
            }
            (Some(_), None) => true,
            (None, _) => false,
        };
        let status = if position_unverified && !record.manually_marked_read {
            None
        } else {
            Some(record.status(if position_unverified {
                None
            } else {
                record.progress
            }))
        };
        Ok(ReadingDetails {
            is_favorite: record.is_favorite,
            manually_marked_read: record.manually_marked_read,
            can_clear_progress: record.position.is_some()
                || record.progress.is_some()
                || record.manually_marked_read
                || record.has_unsettled_position(),
            status,
            last_opened_at_ms: record.last_opened_at_ms,
            position_unverified,
            has_current_position: record.position.is_some() && !position_unverified,
        })
    }

    /// On a newly opened store, identify which catalog identities have record files.
    /// Record contents and identity are still validated through `read`.
    pub(crate) fn existing_ids<'a>(
        &self,
        ids: impl Iterator<Item = &'a str>,
    ) -> io::Result<HashSet<&'a str>> {
        let names = self.directory.names()?;
        let mut present = HashSet::new();
        if !names
            .iter()
            .any(|name| name.starts_with("reading-") && name.ends_with(".json"))
        {
            return Ok(present);
        }
        for id in ids {
            if names.contains(&record_name(id)?) {
                present.insert(id);
            }
        }
        Ok(present)
    }

    /// Compare a saved point with the exact, authorized current EPUB bytes.
    pub(crate) fn matches_source(&self, path: &Path, revision: SourceRevision) -> io::Result<bool> {
        let (target, _source) = match self.archive.reading_epub(path) {
            Ok(source) => source,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        Ok(target.source_revision() == Some(revision))
    }

    /// Update the archive identity owner's tracked book.
    pub fn set_favorite(&self, book_id: &str, is_favorite: bool) -> io::Result<Commit> {
        self.edit(book_id, |data, revisions| {
            revisions.favorite = revisions.favorite.advance(None)?;
            data.is_favorite = is_favorite;
            Ok(revisions.favorite)
        })
    }

    /// Change membership only if the current durable value differs. The check
    /// and edit share the record lock, so a concurrent writer cannot turn an
    /// already-satisfied request into a reported new commit.
    pub fn set_favorite_if_changed(
        &self,
        book_id: &str,
        is_favorite: bool,
    ) -> io::Result<Option<Commit>> {
        edit_record_if_changed(
            &self.directory,
            &record_name(book_id)?,
            book_id,
            |data, revisions| {
                if data.is_favorite == is_favorite {
                    return Ok(None);
                }
                revisions.favorite = revisions.favorite.advance(None)?;
                data.is_favorite = is_favorite;
                Ok(Some(revisions.favorite))
            },
        )
    }

    /// Set or undo explicit completion without changing the last saved point
    /// or measurement. The edit is accepted when it publishes under the lock.
    pub fn set_manual_completion(&self, book_id: &str, completed: bool) -> io::Result<Commit> {
        self.edit(book_id, |data, revisions| {
            data.manually_marked_read = completed;
            revisions.supersede_position()
        })
    }

    /// Clear the saved point, measurement and manual completion in one edit.
    pub fn clear_progress(&self, book_id: &str) -> io::Result<Commit> {
        self.edit(book_id, |data, revisions| {
            data.position = None;
            data.progress = None;
            data.manually_marked_read = false;
            revisions.supersede_position()
        })
    }

    fn edit(
        &self,
        book_id: &str,
        change: impl FnOnce(&mut ReadingData, &mut Revisions) -> io::Result<Revision>,
    ) -> io::Result<Commit> {
        edit_record(&self.directory, &record_name(book_id)?, book_id, change)
    }

    /// Open the archive identity owner's tracked book on its authorized handle.
    /// An opening session carries no reading mutation capability.
    pub fn open_managed(
        &self,
        book_id: &str,
        relative_epub: &Path,
    ) -> io::Result<(Publication, OpeningReadingSession)> {
        let name = record_name(book_id)?;
        let (target, source) = self.archive.reading_epub(relative_epub)?;
        let mut publication =
            Publication::open_authorized(source.file().try_clone()?).map_err(invalid)?;
        let source_revision = publication.source_revision().map_err(invalid)?;
        let opening = OpeningReadingSession(ReadingSession {
            directory: Arc::clone(&self.directory),
            name,
            book_id: book_id.to_owned(),
            target,
            source_revision,
        });
        Ok((publication, opening))
    }
}

/// Admission to the writing service after a managed publication has opened.
pub struct OpeningReadingSession(ReadingSession);

impl OpeningReadingSession {
    /// The publication consumer supplies its initial usable position. A
    /// failed layout drops the opening capability and performs no edit.
    pub fn ready(self, initial_position: &VerifiedPoint) -> io::Result<Arc<ReadingSession>> {
        self.0.check_source_position(initial_position.location())?;
        let _source = self.0.target.authorize()?;
        Ok(Arc::new(self.0))
    }
}

/// Write capability scoped to one ready managed source and its owning record store.
#[derive(Debug)]
pub struct ReadingSession {
    directory: Arc<RecordDirectory>,
    name: String,
    book_id: String,
    target: ExistingTarget,
    source_revision: SourceRevision,
}

impl ReadingSession {
    fn check_source_position(&self, position: &Location) -> io::Result<()> {
        check_position(&self.book_id, position)?;
        if position.source_revision() != self.source_revision {
            return Err(changed_target());
        }
        Ok(())
    }

    fn edit(
        &self,
        change: impl FnOnce(&mut ReadingData, &mut Revisions) -> io::Result<Revision>,
    ) -> io::Result<Commit> {
        // Retain the authorized EPUB and its parent handles through publication
        // so a replacement cannot invalidate the check between read and rename.
        let _source = self.target.authorize()?;
        edit_record(&self.directory, &self.name, &self.book_id, change)
    }
    pub fn record_opened(&self, epoch_millis: u64) -> io::Result<Commit> {
        self.edit(|data, revisions| {
            revisions.last_opened = revisions.last_opened.advance(None)?;
            data.last_opened_at_ms = Some(
                data.last_opened_at_ms
                    .map_or(epoch_millis, |current| current.max(epoch_millis)),
            );
            Ok(revisions.last_opened)
        })
    }

    pub fn set_layout(&self, layout: BookLayout) -> io::Result<Commit> {
        self.edit(|data, revisions| {
            revisions.layout = revisions.layout.advance(None)?;
            data.layout = layout;
            Ok(revisions.layout)
        })
    }

    /// Call once at logical acceptance, before handing the position to a
    /// deferred writer. The reservation is durable, but the location is
    /// saved only when the returned update publishes successfully.
    pub fn accept_position(
        self: &Arc<Self>,
        position: &VerifiedPoint,
        progress: Option<BookProgress>,
    ) -> io::Result<AcceptedPosition> {
        let location = position.location();
        self.check_source_position(location)?;
        let encoded = location.encode().map_err(invalid)?;
        let position =
            RawValue::from_string(String::from_utf8(encoded).map_err(invalid)?).map_err(invalid)?;
        let reserved = self.edit(|_, revisions| {
            revisions.accepted_position = revisions.accepted_position.advance(None)?;
            Ok(revisions.accepted_position)
        })?;
        Ok(AcceptedPosition {
            session: Arc::clone(self),
            revision: reserved.revision(),
            position,
            progress,
        })
    }
}

fn edit_record(
    directory: &RecordDirectory,
    name: &str,
    book_id: &str,
    change: impl FnOnce(&mut ReadingData, &mut Revisions) -> io::Result<Revision>,
) -> io::Result<Commit> {
    edit_record_if_changed(directory, name, book_id, |data, revisions| {
        change(data, revisions).map(Some)
    })?
    .ok_or_else(|| io::Error::other("reading edit did not commit"))
}

fn edit_record_if_changed(
    directory: &RecordDirectory,
    name: &str,
    book_id: &str,
    change: impl FnOnce(&mut ReadingData, &mut Revisions) -> io::Result<Option<Revision>>,
) -> io::Result<Option<Commit>> {
    directory.edit_if_changed(
        name,
        MAX_READING_BYTES,
        |current: Option<Record<ReadingData, Revisions>>| {
            let (mut data, mut revisions) = match current {
                Some(current) => {
                    current.data.unpack(book_id, current.revisions)?;
                    (current.data, current.revisions)
                }
                None => (
                    ReadingData {
                        book_id: book_id.to_owned(),
                        last_opened_at_ms: None,
                        position: None,
                        progress: None,
                        layout: BookLayout::default(),
                        is_favorite: false,
                        manually_marked_read: false,
                    },
                    Revisions::default(),
                ),
            };
            Ok(change(&mut data, &mut revisions)?.map(|revision| (data, revisions, revision)))
        },
    )
}

/// An accepted logical mutation bound to the issuing session. Retry this
/// value after a storage failure; accepting it again would give it a new order.
#[derive(Debug)]
pub struct AcceptedPosition {
    session: Arc<ReadingSession>,
    revision: Revision,
    position: Box<RawValue>,
    progress: Option<BookProgress>,
}

impl AcceptedPosition {
    pub fn commit(&self) -> io::Result<Commit> {
        self.session.edit(|data, revisions| {
            if revisions.accepted_position != self.revision {
                return Err(io::Error::other(StaleRevision {
                    expected: self.revision,
                    current: revisions.accepted_position,
                }));
            }
            if revisions.position == self.revision {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "reading position was already committed",
                ));
            }
            data.position = Some(self.position.clone());
            data.progress = self.progress;
            revisions.position = self.revision;
            Ok(self.revision)
        })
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

#[cfg(test)]
mod presentation_tests {
    use super::*;

    #[test]
    fn reading_progress_does_not_round_in_progress_to_completion() {
        let record = ReadingRecord::default();
        for (basis_points, expected) in [
            (0, None),
            (20, Some(1)),
            (4950, Some(50)),
            (5000, Some(50)),
            (9901, Some(99)),
            (9949, Some(99)),
            (9950, Some(100)),
            (10_000, Some(100)),
        ] {
            let progress = BookProgress::try_from(basis_points).unwrap();
            assert_eq!(
                record.status(Some(progress)).whole_percent(),
                expected,
                "{basis_points} basis points"
            );
        }
    }
}

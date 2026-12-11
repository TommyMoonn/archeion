//! Continue Reading is a bounded projection of durable records and current book identities.

use std::{
    cmp::Reverse,
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::reading_records::{BookProgress, ReadingRecords, ReadingStatus};

use super::{BookIndex, BookSort, Presence};

const PREVIEW_LIMIT: usize = 5;

#[derive(Clone, Copy, Debug)]
pub struct ContinueBook {
    /// Position in the same prepared catalog index.
    pub at: usize,
    pub progress: BookProgress,
}

impl BookIndex {
    /// Resolve only durable in-progress points on an available, unchanged source.
    /// A changed or ambiguous source belongs to the Reader's later recovery path,
    /// not to the continuation preview. No EPUB is opened for an unread book.
    pub fn continue_reading(
        &self,
        root: &Path,
        retired: &AtomicBool,
    ) -> io::Result<Vec<ContinueBook>> {
        if retired.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.books().is_empty() {
            return Ok(Vec::new());
        }
        let records = ReadingRecords::open(root)?;
        let existing = records.existing_ids(
            self.books()
                .iter()
                .filter(|book| book.presence == Presence::Available)
                .map(|book| book.id.as_str()),
        )?;
        let mut candidates = Vec::new();
        for (at, book) in self.books().iter().enumerate() {
            if retired.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if book.presence != Presence::Available || !existing.contains(book.id.as_str()) {
                continue;
            }
            let Some(record) = records.read(book.id.as_str()).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("Reading record for {}: {error}", book.id.as_str()),
                )
            })?
            else {
                continue;
            };
            let (ReadingStatus::InProgress(progress), Some(position)) =
                (record.status(record.progress), record.position)
            else {
                continue;
            };
            candidates.push((
                at,
                record.last_opened_at_ms,
                progress,
                position.source_revision(),
            ));
        }
        // The recent order is independent of the main collection's search or sort.
        candidates.sort_unstable_by(|a, b| {
            Reverse(a.1)
                .cmp(&Reverse(b.1))
                .then_with(|| self.compare(a.0, b.0, BookSort::Title))
        });
        let mut preview = Vec::with_capacity(PREVIEW_LIMIT.min(candidates.len()));
        for (at, _, progress, revision) in candidates {
            if retired.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let book = &self.books()[at];
            if records.matches_source(&book.path, revision)? {
                preview.push(ContinueBook { at, progress });
                if preview.len() == PREVIEW_LIMIT {
                    break;
                }
            }
        }
        Ok(preview)
    }
}

//! Series overview projection of accepted source metadata and authored reading records.
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use super::{
    BookFacts, BookIndex, IndexedBook, Presence,
    text::{series_key, sort_key},
};
use crate::{
    preferences::{BookSort, SeriesSort},
    reading_records::{ReadingRecords, ReadingStatus},
};

#[derive(Debug)]
pub struct SeriesEntry {
    pub key: String,
    pub name: String,
    pub volumes: usize,
    pub started: usize,
    pub completed: usize,
    pub latest_opened: Option<u64>,
    /// A real catalog position, not a synthetic volume identity.
    pub representative: usize,
    title_key: Box<[u8]>,
}

impl SeriesEntry {
    pub fn status_label(&self) -> String {
        if self.completed == self.volumes {
            return "Series complete".into();
        }
        let unread = self.volumes - self.completed - self.started;
        [
            (self.started, "in progress"),
            (self.completed, "complete"),
            (unread, "unread"),
        ]
        .into_iter()
        .filter(|(count, _)| *count != 0)
        .map(|(count, label)| format!("{count} {label}"))
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

#[derive(Debug, Default)]
pub struct SeriesIndex {
    entries: Vec<SeriesEntry>,
}

impl SeriesIndex {
    /// The catalog and facts are immutable within one accepted snapshot.
    pub fn new(
        books: &BookIndex,
        mut facts: impl FnMut(&IndexedBook) -> io::Result<BookFacts>,
    ) -> io::Result<Self> {
        let mut entries: HashMap<&str, (SeriesEntry, usize)> = HashMap::new();
        for (at, book) in books.books().iter().enumerate() {
            let key = book.series_key.as_str();
            if key.is_empty() {
                continue;
            }
            let name = book.metadata.series.as_deref().unwrap_or(key).trim();
            let facts = facts(book)?;
            let (entry, display_at) = entries.entry(key).or_insert_with(|| {
                (
                    SeriesEntry {
                        key: key.into(),
                        name: name.into(),
                        volumes: 0,
                        started: 0,
                        completed: 0,
                        latest_opened: None,
                        representative: at,
                        title_key: sort_key(name),
                    },
                    at,
                )
            });
            entry.volumes += 1;
            match facts.status {
                ReadingStatus::Completed => entry.completed += 1,
                ReadingStatus::InProgress(_) => entry.started += 1,
                ReadingStatus::Unread => {}
            }
            entry.latest_opened = entry.latest_opened.max(facts.last_opened_at_ms);
            // Prefer a present source for the cover. Within that class use stable
            // catalog identity ordering; H.13 owns actual volume sequencing.
            let old = &books.books()[entry.representative];
            if (book.presence != Presence::Available)
                .cmp(&(old.presence != Presence::Available))
                .then_with(|| books.compare(at, entry.representative, BookSort::Title))
                .is_lt()
            {
                entry.representative = at;
            }
            if books.compare(at, *display_at, BookSort::Title).is_lt() {
                *display_at = at;
                entry.name = name.into();
                entry.title_key = sort_key(name);
            }
        }
        let mut entries: Vec<_> = entries.into_values().map(|(entry, _)| entry).collect();
        entries.sort_unstable_by(|a, b| {
            a.title_key
                .cmp(&b.title_key)
                .then_with(|| a.key.cmp(&b.key))
        });
        Ok(Self { entries })
    }

    pub fn entries(&self) -> &[SeriesEntry] {
        &self.entries
    }

    pub fn query(&self, text: &str, sort: SeriesSort) -> Vec<usize> {
        let query = series_key(text);
        let mut positions: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.key.contains(&query))
            .map(|(at, _)| at)
            .collect();
        // Index order is the stable title tie-breaker for every sort.
        if sort != SeriesSort::Title {
            positions.sort_unstable_by(|&a, &b| {
                let (left, right) = (&self.entries[a], &self.entries[b]);
                match sort {
                    SeriesSort::Title => a.cmp(&b),
                    SeriesSort::RecentlyOpened => right
                        .latest_opened
                        .cmp(&left.latest_opened)
                        .then_with(|| a.cmp(&b)),
                    SeriesSort::MostVolumes => {
                        right.volumes.cmp(&left.volumes).then_with(|| a.cmp(&b))
                    }
                }
            });
        }
        positions
    }

    pub fn read(books: &BookIndex, root: &Path, retired: &AtomicBool) -> io::Result<Self> {
        if retired.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if !books.books().iter().any(|book| !book.series_key.is_empty()) {
            return Ok(Self::default());
        }
        let records = ReadingRecords::open(root)?;
        let existing = records.existing_ids(
            books
                .books()
                .iter()
                .filter(|book| !book.series_key.is_empty())
                .map(|book| book.id.as_str()),
        )?;
        Self::new(books, |book| {
            if retired.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if !existing.contains(book.id.as_str()) {
                return Ok(BookFacts::default());
            }
            Ok(records
                .read(book.id.as_str())?
                .map_or_else(BookFacts::default, |record| BookFacts {
                    status: record.status(record.progress),
                    last_opened_at_ms: record.last_opened_at_ms,
                    ..BookFacts::default()
                }))
        })
    }
}

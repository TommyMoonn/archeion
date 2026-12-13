//! Series overview projection of accepted source metadata and authored reading records.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use super::{
    BookFacts, BookIndex, IndexedBook, Outcome, Presence, QueryResult, Search,
    text::{series_key, sort_key},
};
use crate::{
    book_catalog::BookId,
    preferences::{BookSort, SeriesSort},
    reading_records::{ReadingRecords, ReadingStatus},
};

/// A decimal volume number, compared exactly rather than rounding distinct labels together.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Number {
    digits: usize,
    whole: String,
    fraction: String,
}

impl Number {
    fn parse(label: &str) -> Option<Self> {
        let number = ["volume", "vol", "book"]
            .into_iter()
            .find_map(|prefix| label.strip_prefix(prefix))
            .map_or(label, |tail| {
                tail.strip_prefix('.').unwrap_or(tail).trim_start()
            });
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        if whole.is_empty()
            || !whole.bytes().all(|byte| byte.is_ascii_digit())
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
            || (number.contains('.') && fraction.is_empty())
        {
            return None;
        }
        let whole = whole.trim_start_matches('0');
        let whole = if whole.is_empty() { "0" } else { whole };
        Some(Self {
            digits: whole.len(),
            whole: whole.into(),
            fraction: fraction.trim_end_matches('0').into(),
        })
    }

    fn integer(&self) -> Option<u64> {
        if self.fraction.is_empty() {
            self.whole.parse().ok()
        } else {
            None
        }
    }

    fn label(&self) -> String {
        if self.fraction.is_empty() {
            self.whole.clone()
        } else {
            format!("{}.{}", self.whole, self.fraction)
        }
    }
}

/// The outcome is tied to a real catalog identity; callers must revalidate it
/// against their current snapshot before starting a Reader session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SeriesTarget {
    Eligible(BookId),
    Ambiguous,
    Unavailable,
    NoTarget,
}

#[derive(Clone, Debug)]
pub struct SeriesVolume {
    pub at: usize,
    pub id: BookId,
    pub status: ReadingStatus,
    pub status_known: bool,
    presence: Presence,
    last_opened: Option<u64>,
    label: String,
    number: Option<Number>,
}

impl SeriesVolume {
    fn new(at: usize, book: &IndexedBook, facts: BookFacts) -> Self {
        let label = series_key(book.metadata.volume.as_deref().unwrap_or_default());
        Self {
            at,
            id: book.id.clone(),
            status: facts.status,
            status_known: facts.reading_ready && facts.status_known,
            presence: book.presence,
            last_opened: facts.last_opened_at_ms,
            number: Number::parse(&label),
            label,
        }
    }

    fn target(&self) -> SeriesTarget {
        if self.presence == Presence::Available && self.status_known {
            SeriesTarget::Eligible(self.id.clone())
        } else {
            SeriesTarget::Unavailable
        }
    }
}

#[derive(Clone, Debug)]
pub struct SeriesEntry {
    pub key: String,
    pub name: String,
    pub volumes: usize,
    pub started: usize,
    pub completed: usize,
    unavailable: usize,
    pub latest_opened: Option<u64>,
    /// A real catalog position, not a synthetic volume identity.
    pub representative: usize,
    title_key: Box<[u8]>,
    members: Vec<SeriesVolume>,
    by_position: HashMap<usize, usize>,
    by_id: HashMap<BookId, usize>,
    pub repeated_hints: Vec<String>,
    pub gap_hints: Vec<String>,
    pub continuation: SeriesTarget,
}

impl SeriesEntry {
    /// Natural series order is authoritative even when filtering by search text.
    pub fn query(&self, books: &BookIndex, text: &str) -> QueryResult {
        let search = Search::new(text);
        let books: Vec<_> = self
            .members
            .iter()
            .filter(|volume| {
                search
                    .as_ref()
                    .is_none_or(|search| search.score(&books.books()[volume.at]).is_some())
            })
            .map(|volume| volume.at)
            .collect();
        let outcome = if books.is_empty() {
            Outcome::NoSearchMatches
        } else {
            Outcome::Found
        };
        QueryResult { books, outcome }
    }

    pub fn volume(&self, at: usize) -> Option<&SeriesVolume> {
        self.by_position
            .get(&at)
            .map(|&position| &self.members[position])
    }

    pub fn target_volume(&self, id: &BookId) -> Option<&SeriesVolume> {
        self.by_id.get(id).map(|&position| &self.members[position])
    }

    /// Resolve the next known volume only after completion. Repeated current
    /// or next numbers are ambiguous; do not skip a missing source.
    /// The supplied status is the Reader's current authored status, which may
    /// be newer than the snapshot's reading record.
    pub fn next_volume(&self, current: &BookId, status: ReadingStatus) -> SeriesTarget {
        if status != ReadingStatus::Completed {
            return SeriesTarget::NoTarget;
        }
        let Some(&position) = self.by_id.get(current) else {
            return SeriesTarget::NoTarget;
        };
        let current = &self.members[position];
        if current.presence != Presence::Available {
            return SeriesTarget::Unavailable;
        }
        let Some(number) = current.number.as_ref() else {
            return SeriesTarget::Ambiguous;
        };
        if !self.unique_number(position) {
            return SeriesTarget::Ambiguous;
        }
        let Some(next) = self.members.get(position + 1) else {
            return SeriesTarget::NoTarget;
        };
        let Some(next_number) = next.number.as_ref() else {
            return SeriesTarget::Ambiguous;
        };
        if next_number <= number || !self.unique_number(position + 1) {
            return SeriesTarget::Ambiguous;
        }
        next.target()
    }

    fn unique_number(&self, position: usize) -> bool {
        let number = &self.members[position].number;
        number.is_some()
            && position
                .checked_sub(1)
                .is_none_or(|before| &self.members[before].number != number)
            && self
                .members
                .get(position + 1)
                .is_none_or(|after| &after.number != number)
    }

    fn finish(&mut self, books: &BookIndex) {
        self.members.sort_unstable_by(|a, b| {
            match (&a.number, &b.number) {
                (Some(a), Some(b)) => a.cmp(b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
            .then_with(|| {
                books.books()[a.at]
                    .title_key
                    .cmp(&books.books()[b.at].title_key)
            })
            .then_with(|| {
                books.books()[a.at]
                    .path_key
                    .cmp(&books.books()[b.at].path_key)
            })
            .then_with(|| books.books()[a.at].title.cmp(&books.books()[b.at].title))
            .then_with(|| books.books()[a.at].path.cmp(&books.books()[b.at].path))
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
        });
        let mut numbers = BTreeMap::<&Number, usize>::new();
        let mut labels = BTreeMap::<&str, usize>::new();
        for (position, volume) in self.members.iter().enumerate() {
            self.by_position.insert(volume.at, position);
            self.by_id.insert(volume.id.clone(), position);
            if let Some(number) = &volume.number {
                *numbers.entry(number).or_default() += 1;
            } else if !volume.label.is_empty() {
                *labels.entry(&volume.label).or_default() += 1;
            }
        }
        self.repeated_hints = numbers
            .iter()
            .filter(|(_, count)| **count > 1)
            .map(|(number, count)| format!("Volume {} appears {count} times", number.label()))
            .chain(
                labels
                    .iter()
                    .filter(|(_, count)| **count > 1)
                    .map(|(label, count)| format!("\"{label}\" appears {count} times")),
            )
            .collect();
        let mut previous = None;
        for number in numbers.keys().filter_map(|number| number.integer()) {
            if let Some(old) = previous {
                let gap = number - old;
                // Match the legacy's small advisory gaps, not inferred missing files.
                if (2..=11).contains(&gap) {
                    self.gap_hints.extend(
                        (old + 1..number).map(|missing| format!("Volume {missing} may be missing")),
                    );
                }
            }
            previous = Some(number);
        }
        self.update_reading_summary();
    }

    /// Reading changes do not change volume numbers, membership or title ordering.
    fn update_reading_summary(&mut self) {
        self.started = 0;
        self.completed = 0;
        self.unavailable = 0;
        self.latest_opened = None;
        let mut current: Option<&SeriesVolume> = None;
        let mut first_unread = None;
        for (position, volume) in self.members.iter().enumerate() {
            self.latest_opened = self.latest_opened.max(volume.last_opened);
            if !volume.status_known {
                self.unavailable += 1;
                first_unread.get_or_insert(position);
                continue;
            }
            match volume.status {
                ReadingStatus::InProgress(_) => {
                    self.started += 1;
                    if current.is_none_or(|old| volume.last_opened > old.last_opened) {
                        current = Some(volume);
                    }
                }
                ReadingStatus::Completed => self.completed += 1,
                ReadingStatus::Unread => {
                    first_unread.get_or_insert(position);
                }
            }
        }
        self.continuation = if let Some(current) = current {
            current.target()
        } else if let Some(position) = first_unread {
            if self.unique_number(position) {
                self.members[position].target()
            } else {
                SeriesTarget::Ambiguous
            }
        } else {
            SeriesTarget::NoTarget
        };
    }

    pub fn status_label(&self) -> String {
        if self.completed == self.volumes {
            return "Series complete".into();
        }
        let unread = self.volumes - self.completed - self.started - self.unavailable;
        [
            (self.started, "in progress"),
            (self.completed, "complete"),
            (unread, "unread"),
            (self.unavailable, "unavailable"),
        ]
        .into_iter()
        .filter(|(count, _)| *count != 0)
        .map(|(count, label)| format!("{count} {label}"))
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

#[derive(Clone, Debug, Default)]
pub struct SeriesIndex {
    entries: Vec<SeriesEntry>,
    by_key: HashMap<String, usize>,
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
                        unavailable: 0,
                        latest_opened: None,
                        representative: at,
                        title_key: sort_key(name),
                        members: Vec::new(),
                        by_position: HashMap::new(),
                        by_id: HashMap::new(),
                        repeated_hints: Vec::new(),
                        gap_hints: Vec::new(),
                        continuation: SeriesTarget::NoTarget,
                    },
                    at,
                )
            });
            entry.members.push(SeriesVolume::new(at, book, facts));
            entry.volumes += 1;
            // Prefer a present source for the cover. Within that class use stable
            // catalog identity ordering, independent of volume sequencing.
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
        for entry in &mut entries {
            entry.finish(books);
        }
        let by_key = entries
            .iter()
            .enumerate()
            .map(|(at, entry)| (entry.key.clone(), at))
            .collect();
        Ok(Self { entries, by_key })
    }

    /// Refresh reading summaries only for series containing changed records.
    /// Membership and natural volume order belong to the same catalog snapshot.
    pub fn refresh_reading(&self, books: &BookIndex, changed: &HashSet<BookId>) -> Self {
        let mut next = self.clone();
        for entry in &mut next.entries {
            let mut affected = false;
            for volume in &mut entry.members {
                if changed.contains(&volume.id) {
                    let facts = books.books()[volume.at].facts;
                    volume.status = facts.status;
                    volume.status_known = facts.reading_ready && facts.status_known;
                    volume.last_opened = facts.last_opened_at_ms;
                    affected = true;
                }
            }
            if affected {
                entry.update_reading_summary();
            }
        }
        next
    }

    pub fn position(&self, key: &str) -> Option<usize> {
        self.by_key.get(key).copied()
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

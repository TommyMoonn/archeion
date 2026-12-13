//! Library collection queries: the books of one accepted snapshot that a
//! collection, search, filters and sort select, in order, with their count
//! and the reason an empty result is empty (LIB-005, LIB-007 to LIB-010,
//! BE-010).
//!
//! [`BookIndex`] prepares each book's search text and collation keys once
//! per snapshot. [`BookIndex::query`] then derives one [`QueryResult`] from
//! that index alone, so a count, its books and an empty state always answer
//! the same question, and no query reads the archive's folder.

use std::{
    cmp::{Ordering, Reverse},
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
};

use epub::SourceMetadata;

use crate::{
    archive_scan::Inspection,
    book_catalog::{Absence, BookId, Reconciliation},
    preferences::{BookSort, ReadingStatus as StatusFilter},
    reading_records::{ReadingRecords, ReadingStatus},
};

mod continuation;
mod folders;
mod series;
mod text;

pub use continuation::ContinueBook;
pub use folders::{FolderEntry, FolderIndex};
pub use series::{SeriesEntry, SeriesIndex, SeriesTarget, SeriesVolume};

#[cfg(test)]
mod tests;

pub use text::local_date;
use text::{Folded, sort_key};

/// Whether a book's file can be used now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Available,
    /// The file is there but is not a usable EPUB or could not be read.
    Unreadable,
    /// The archive no longer has the book where it was.
    Missing,
    /// The book's folder or file could not be examined, so it may still
    /// exist.
    Unchecked,
}

/// What the archive knows about a book besides its file: reading state and
/// favorite from its reading record, and whether its cover could be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookFacts {
    pub favorite: bool,
    pub status: ReadingStatus,
    pub last_opened_at_ms: Option<u64>,
    pub missing_cover: bool,
    pub reading_ready: bool,
    pub status_known: bool,
    pub manually_marked_read: bool,
    pub can_clear_progress: bool,
    pub has_current_position: bool,
    pub position_unverified: bool,
}

impl Default for BookFacts {
    fn default() -> Self {
        Self {
            favorite: false,
            status: ReadingStatus::Unread,
            last_opened_at_ms: None,
            missing_cover: false,
            reading_ready: true,
            status_known: true,
            manually_marked_read: false,
            can_clear_progress: false,
            has_current_position: false,
            position_unverified: false,
        }
    }
}

/// One book to index.
#[derive(Clone, Debug)]
pub struct BookRecord {
    pub id: BookId,
    /// Relative to the archive's folder.
    pub path: PathBuf,
    pub presence: Presence,
    /// The package's facts; empty when the file could not be inspected. An
    /// absent book keeps the title and author it was last found with.
    pub metadata: SourceMetadata,
    /// When the archive first listed the book, as UTC Unix epoch
    /// milliseconds.
    pub added_at_ms: u64,
    /// The file as the snapshot found it; `None` for an absent book.
    pub source: Option<SourceFile>,
    pub facts: BookFacts,
}

/// The revision of a book's file that a snapshot found, which derived data
/// such as its cover follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SourceFile {
    pub bytes: u64,
    /// Last write time as a Windows FILETIME.
    pub modified: i64,
}

/// A book as a collection presents it.
#[derive(Clone, Debug)]
pub struct IndexedBook {
    pub id: BookId,
    pub path: PathBuf,
    pub presence: Presence,
    /// The source title, or the file's name when the package names none
    /// (LIB-004).
    pub title: String,
    pub author: Option<String>,
    pub metadata: SourceMetadata,
    pub added_at_ms: u64,
    pub source: Option<SourceFile>,
    pub facts: BookFacts,
    series_key: String,
    search: SearchFields,
    title_key: Box<[u8]>,
    /// Empty when the book has no author, which sorts last.
    author_key: Box<[u8]>,
    path_key: Box<[u8]>,
}

/// The fields a search reads, in the order of their weight: a title match
/// outranks an author match, which outranks a match in the file's name,
/// folder or path.
#[derive(Clone, Debug)]
struct SearchFields {
    title: Folded,
    file_title: Folded,
    author: Folded,
    file_name: Folded,
    folder: Folded,
    path: Folded,
    identifier: Folded,
}

const WEIGHTS: [u32; 6] = [12, 10, 8, 5, 4, 3];
const IDENTIFIER_WEIGHT: u32 = 1;
/// An identifier is searched only for a query this long without spaces, so
/// a short word does not match inside an ISBN or UUID.
const IDENTIFIER_QUERY: usize = 4;

impl SearchFields {
    fn new(book: &BookRecord, title: &str) -> Self {
        let name = |path: &Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        Self {
            title: Folded::new(title),
            file_title: Folded::new(&stem(&book.path)),
            author: Folded::new(book.metadata.author.as_deref().unwrap_or_default()),
            file_name: Folded::new(&name(&book.path)),
            folder: Folded::new(&book.path.parent().map(name).unwrap_or_default()),
            path: Folded::new(&book.path.to_string_lossy()),
            identifier: Folded::new(book.metadata.identifier.as_deref().unwrap_or_default()),
        }
    }

    fn weighted(&self, identifier: bool) -> impl Iterator<Item = (&Folded, u32)> {
        [
            &self.title,
            &self.file_title,
            &self.author,
            &self.file_name,
            &self.folder,
            &self.path,
        ]
        .into_iter()
        .zip(WEIGHTS)
        .chain(identifier.then_some((&self.identifier, IDENTIFIER_WEIGHT)))
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn named(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

impl IndexedBook {
    fn new(book: BookRecord) -> Self {
        let title =
            named(book.metadata.title.as_deref()).map_or_else(|| stem(&book.path), str::to_owned);
        let author = named(book.metadata.author.as_deref()).map(str::to_owned);
        let search = SearchFields::new(&book, &title);
        Self {
            title_key: sort_key(&title),
            author_key: author.as_deref().map(sort_key).unwrap_or_default(),
            path_key: sort_key(&book.path.to_string_lossy()),
            search,
            series_key: text::series_key(book.metadata.series.as_deref().unwrap_or_default()),
            title,
            author,
            id: book.id,
            path: book.path,
            presence: book.presence,
            metadata: book.metadata,
            added_at_ms: book.added_at_ms,
            source: book.source,
            facts: book.facts,
        }
    }

    /// Whether the package lacks a usable title or author (LIB-008). A
    /// display fallback does not count as metadata.
    fn missing_metadata(&self) -> bool {
        named(self.metadata.title.as_deref()).is_none()
            || named(self.metadata.author.as_deref()).is_none()
    }

    fn status(&self) -> StatusFilter {
        match self.facts.status {
            ReadingStatus::Unread => StatusFilter::Unread,
            ReadingStatus::InProgress(_) => StatusFilter::InProgress,
            ReadingStatus::Completed => StatusFilter::Completed,
        }
    }
}

/// A collection of books within one archive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Collection {
    #[default]
    Library,
    Favorites,
}

/// Filters that narrow a collection (LIB-008). Values chosen within one
/// category match any of them; active categories all apply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BookFilters {
    pub series: Vec<String>,
    pub subjects: Vec<String>,
    pub languages: Vec<String>,
    pub publishers: Vec<String>,
    pub statuses: Vec<StatusFilter>,
    pub favorites_only: bool,
    pub missing_metadata: bool,
    pub missing_cover: bool,
}

impl BookFilters {
    pub fn is_active(&self) -> bool {
        !(self.series.is_empty()
            && self.subjects.is_empty()
            && self.languages.is_empty()
            && self.publishers.is_empty()
            && self.statuses.is_empty())
            || self.favorites_only
            || self.missing_metadata
            || self.missing_cover
    }

    /// Whether only in-progress books are shown, which orders them by
    /// Recently opened until a sort is chosen for that view (LIB-009).
    pub fn in_progress_only(&self) -> bool {
        self.statuses == [StatusFilter::InProgress]
    }

    /// Drops chosen metadata values that no book of the archive has any
    /// more. Apply it only with the options of a successfully loaded
    /// snapshot of the same archive. Returns whether anything was dropped.
    pub fn retain_options(&mut self, options: &FilterOptions) -> bool {
        fn retain(chosen: &mut Vec<String>, available: &[String], key: fn(&str) -> String) -> bool {
            let before = chosen.len();
            chosen.retain(|value| available.iter().any(|option| key(option) == key(value)));
            chosen.len() != before
        }
        // Evaluate every category; `|` does not short-circuit.
        retain(&mut self.series, &options.series, series_key)
            | retain(&mut self.subjects, &options.subjects, value_key)
            | retain(&mut self.languages, &options.languages, value_key)
            | retain(&mut self.publishers, &options.publishers, value_key)
    }

    fn matches(&self, book: &IndexedBook, favorite: bool) -> bool {
        let one_of = |chosen: &[String], value: Option<&str>, key: fn(&str) -> String| {
            chosen.is_empty()
                || named(value).is_some_and(|value| chosen.iter().any(|c| key(c) == key(value)))
        };
        let metadata = &book.metadata;
        one_of(&self.series, metadata.series.as_deref(), series_key)
            && (self.subjects.is_empty()
                || metadata
                    .subjects
                    .iter()
                    .any(|subject| one_of(&self.subjects, Some(subject), value_key)))
            && one_of(&self.languages, metadata.language.as_deref(), value_key)
            && one_of(&self.publishers, metadata.publisher.as_deref(), value_key)
            && (self.statuses.is_empty()
                || (book.facts.reading_ready
                    && book.facts.status_known
                    && self.statuses.contains(&book.status())))
            && (!self.favorites_only || favorite)
            && (!self.missing_metadata || book.missing_metadata())
            && (!self.missing_cover || book.facts.missing_cover)
    }
}

/// The metadata values a filter can choose from, each once, in collation
/// order, spelled as the first book that has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilterOptions {
    pub series: Vec<String>,
    pub subjects: Vec<String>,
    pub languages: Vec<String>,
    pub publishers: Vec<String>,
}

fn value_key(value: &str) -> String {
    value.trim().to_lowercase()
}

/// Series names match regardless of case and of repeated spaces.
fn series_key(value: &str) -> String {
    text::series_key(value)
}

/// What a collection query asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookQuery {
    pub collection: Collection,
    /// The search text as typed. Blank text does not search.
    pub text: String,
    pub filters: BookFilters,
    pub sort: BookSort,
}

/// The books a query selects, as positions in the index it ran on, in
/// presentation order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryResult {
    pub books: Vec<usize>,
    pub outcome: Outcome,
}

/// Why a result has the books it has (LIB-010, STATE-033).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Found,
    /// The collection itself has no books: an empty archive or no
    /// favorites.
    Empty,
    /// The search matches none of the books the filters leave.
    NoSearchMatches,
    /// The filters leave none of the collection's books.
    NoFilterMatches,
}

/// The prepared books of one snapshot.
#[derive(Clone, Debug, Default)]
pub struct BookIndex {
    books: Vec<IndexedBook>,
}

impl BookIndex {
    pub fn new(books: impl IntoIterator<Item = BookRecord>) -> Self {
        Self {
            books: books.into_iter().map(IndexedBook::new).collect(),
        }
    }

    /// Indexes the present and absent books of an accepted snapshot. `facts`
    /// supplies each book's archive facts.
    pub fn of_snapshot(snapshot: &Reconciliation, facts: impl Fn(&BookId) -> BookFacts) -> Self {
        let present = snapshot
            .scan
            .books
            .iter()
            .zip(&snapshot.present)
            .map(|(scanned, book)| {
                let (metadata, presence) = match &scanned.inspection {
                    Inspection::Metadata(metadata) => ((**metadata).clone(), Presence::Available),
                    Inspection::Invalid(_) | Inspection::Unreadable(_) => {
                        (SourceMetadata::default(), Presence::Unreadable)
                    }
                };
                BookRecord {
                    facts: facts(&book.id),
                    id: book.id.clone(),
                    path: scanned.path.clone(),
                    presence,
                    metadata,
                    added_at_ms: book.added_at_ms,
                    source: Some(SourceFile {
                        bytes: scanned.bytes,
                        modified: scanned.modified,
                    }),
                }
            });
        let absent = snapshot.absent.iter().map(|absent| BookRecord {
            facts: facts(&absent.book.id),
            id: absent.book.id.clone(),
            path: absent.path.clone(),
            presence: match absent.absence {
                Absence::Missing | Absence::Replaced => Presence::Missing,
                Absence::Unavailable => Presence::Unchecked,
            },
            metadata: SourceMetadata {
                title: absent.title.clone(),
                author: absent.author.clone(),
                ..SourceMetadata::default()
            },
            added_at_ms: absent.book.added_at_ms,
            source: None,
        });
        Self::new(present.chain(absent))
    }

    /// Prepare reading facts once per accepted catalog, without scanning the EPUB directory.
    pub fn read_snapshot(snapshot: &Reconciliation, root: &Path, retired: &AtomicBool) -> Self {
        let mut index = Self::of_snapshot(snapshot, |_| BookFacts::default());
        if index.books.is_empty() {
            return index;
        }
        let records = ReadingRecords::open(root);
        let existing = records.as_ref().ok().and_then(|records| {
            records
                .existing_ids(index.books.iter().map(|book| book.id.as_str()))
                .ok()
        });
        // The set borrows the catalog IDs, so collect only the records that need reads first.
        let facts: Vec<_> = index
            .books
            .iter()
            .map(|book| {
                if retired.load(AtomicOrdering::Relaxed) {
                    return BookFacts {
                        reading_ready: false,
                        ..book.facts
                    };
                }
                match (&records, &existing) {
                    (Ok(records), Some(existing)) if existing.contains(book.id.as_str()) => {
                        Self::read_book_facts(records, book)
                    }
                    (Ok(_), Some(_)) => book.facts,
                    _ => BookFacts {
                        reading_ready: false,
                        ..book.facts
                    },
                }
            })
            .collect();
        for (book, facts) in index.books.iter_mut().zip(facts) {
            book.facts = facts;
        }
        index
    }

    fn read_book_facts(records: &ReadingRecords, book: &IndexedBook) -> BookFacts {
        let path = (book.presence == Presence::Available).then_some(book.path.as_path());
        match records.details(book.id.as_str(), path) {
            Ok(reading) => BookFacts {
                favorite: reading.is_favorite,
                status: reading.status.unwrap_or(ReadingStatus::Unread),
                last_opened_at_ms: reading.last_opened_at_ms,
                reading_ready: true,
                status_known: reading.status.is_some(),
                manually_marked_read: reading.manually_marked_read,
                can_clear_progress: reading.can_clear_progress,
                has_current_position: reading.has_current_position,
                position_unverified: reading.position_unverified,
                ..book.facts
            },
            Err(_) => BookFacts {
                reading_ready: false,
                ..book.facts
            },
        }
    }

    /// Reuse search and ordering keys, refreshing only the changed reading records.
    pub fn refresh_reading(&self, records: &ReadingRecords, changed: &HashSet<BookId>) -> Self {
        let mut next = self.clone();
        for book in &mut next.books {
            if changed.contains(&book.id) {
                book.facts = Self::read_book_facts(records, book);
            }
        }
        next
    }

    pub fn cached_continuation(&self) -> io::Result<Vec<ContinueBook>> {
        if self
            .books
            .iter()
            .any(|book| book.presence == Presence::Available && !book.facts.reading_ready)
        {
            return Err(io::Error::other("Reading records could not be loaded"));
        }
        let mut candidates: Vec<_> = self
            .books
            .iter()
            .enumerate()
            .filter_map(|(at, book)| match book.facts.status {
                ReadingStatus::InProgress(progress)
                    if book.presence == Presence::Available
                        && book.facts.reading_ready
                        && book.facts.status_known
                        && book.facts.has_current_position =>
                {
                    Some(ContinueBook { at, progress })
                }
                _ => None,
            })
            .collect();
        candidates.sort_unstable_by(|left, right| {
            self.compare(left.at, right.at, BookSort::RecentlyOpened)
        });
        candidates.truncate(5);
        Ok(candidates)
    }

    pub fn books(&self) -> &[IndexedBook] {
        &self.books
    }

    /// The books `query` selects. Without search text the sort orders
    /// them; with it, relevance does and the sort orders equally relevant
    /// books (LIB-009).
    pub fn query(&self, query: &BookQuery) -> QueryResult {
        self.query_with_membership(query, |_| true, |book| book.facts.favorite)
    }

    /// Queries with favorite membership resolved separately from the catalog.
    /// The same prepared search and ordering keys serve both collections.
    pub fn query_with_favorites(
        &self,
        query: &BookQuery,
        favorites: &HashSet<BookId>,
    ) -> QueryResult {
        self.query_with_membership(query, |_| true, |book| favorites.contains(&book.id))
    }

    /// A folder's direct books, with the same search, filters and ordering
    /// as Books. `favorites` is the separately resolved favorite membership
    /// when the filters need it.
    pub fn query_folder(
        &self,
        folder: &Path,
        query: &BookQuery,
        favorites: Option<&HashSet<BookId>>,
    ) -> QueryResult {
        self.query_with_membership(
            query,
            |book| book.path.parent() == Some(folder),
            |book| {
                favorites.map_or(book.facts.favorite, |favorites| {
                    favorites.contains(&book.id)
                })
            },
        )
    }

    fn query_with_membership(
        &self,
        query: &BookQuery,
        member: impl Fn(&IndexedBook) -> bool,
        favorite: impl Fn(&IndexedBook) -> bool,
    ) -> QueryResult {
        let mut collection = self
            .books
            .iter()
            .enumerate()
            .filter(|(_, book)| {
                (query.collection == Collection::Library || favorite(book)) && member(book)
            })
            .peekable();
        if collection.peek().is_none() {
            return QueryResult {
                books: Vec::new(),
                outcome: Outcome::Empty,
            };
        }
        let filtered: Vec<usize> = collection
            .filter(|(_, book)| {
                query
                    .filters
                    .matches(book, !query.filters.favorites_only || favorite(book))
            })
            .map(|(at, _)| at)
            .collect();
        if filtered.is_empty() {
            return QueryResult {
                books: filtered,
                outcome: Outcome::NoFilterMatches,
            };
        }
        let search = Search::new(&query.text);
        let books = match search {
            None => {
                let mut books = filtered;
                books.sort_by(|a, b| self.compare(*a, *b, query.sort));
                books
            }
            Some(search) => {
                let mut scored: Vec<(u64, usize)> = filtered
                    .into_iter()
                    .filter_map(|at| search.score(&self.books[at]).map(|score| (score, at)))
                    .collect();
                scored.sort_by(|(a_score, a), (b_score, b)| {
                    b_score
                        .cmp(a_score)
                        .then_with(|| self.compare(*a, *b, query.sort))
                });
                if scored.is_empty() {
                    return QueryResult {
                        books: Vec::new(),
                        outcome: Outcome::NoSearchMatches,
                    };
                }
                scored.into_iter().map(|(_, at)| at).collect()
            }
        };
        QueryResult {
            books,
            outcome: Outcome::Found,
        }
    }

    /// Orders two books by `sort`, then by the remaining keys, so equal
    /// books keep one deterministic order (LIB-009).
    fn compare(&self, a: usize, b: usize, sort: BookSort) -> Ordering {
        let (left, right) = (&self.books[a], &self.books[b]);
        let title = || left.title_key.cmp(&right.title_key);
        // An unknown author sorts after every known one.
        let author = || {
            (left.author_key.is_empty(), &left.author_key)
                .cmp(&(right.author_key.is_empty(), &right.author_key))
        };
        // Most recent first; never opened last.
        let opened = || {
            let recency = |book: &IndexedBook| {
                (
                    book.facts.last_opened_at_ms.is_none(),
                    Reverse(book.facts.last_opened_at_ms),
                )
            };
            recency(left).cmp(&recency(right))
        };
        let path = || {
            left.path_key
                .cmp(&right.path_key)
                .then_with(|| left.path.cmp(&right.path))
        };
        match sort {
            BookSort::Title => title().then_with(author).then_with(opened).then_with(path),
            BookSort::Author => author().then_with(title).then_with(opened).then_with(path),
            BookSort::RecentlyOpened => opened().then_with(title).then_with(author).then_with(path),
            // As in the reference: newest first, then title, then the path
            // as written.
            BookSort::RecentlyAdded => right
                .added_at_ms
                .cmp(&left.added_at_ms)
                .then_with(title)
                .then_with(|| left.path.cmp(&right.path)),
        }
        .then_with(|| left.id.cmp(&right.id))
    }

    /// The archive's filter choices (LIB-008).
    pub fn filter_options(&self) -> FilterOptions {
        #[derive(Default)]
        struct Values(HashMap<String, String>);
        impl Values {
            fn add(&mut self, value: Option<&str>, key: fn(&str) -> String) {
                if let Some(value) = named(value) {
                    self.0.entry(key(value)).or_insert_with(|| value.to_owned());
                }
            }
            fn sorted(self) -> Vec<String> {
                let mut values: Vec<(Box<[u8]>, String)> = self
                    .0
                    .into_values()
                    .map(|value| (sort_key(&value), value))
                    .collect();
                values.sort();
                values.into_iter().map(|(_, value)| value).collect()
            }
        }
        let (mut series, mut subjects, mut languages, mut publishers) =
            <(Values, Values, Values, Values)>::default();
        for book in &self.books {
            let metadata = &book.metadata;
            series.add(metadata.series.as_deref(), series_key);
            for subject in &metadata.subjects {
                subjects.add(Some(subject), value_key);
            }
            languages.add(metadata.language.as_deref(), value_key);
            publishers.add(metadata.publisher.as_deref(), value_key);
        }
        FilterOptions {
            series: series.sorted(),
            subjects: subjects.sorted(),
            languages: languages.sorted(),
            publishers: publishers.sorted(),
        }
    }
}

/// A search for every term of a query, each in any field (LIB-007).
struct Search {
    whole: Folded,
    terms: Vec<String>,
    identifier: bool,
}

impl Search {
    fn new(text: &str) -> Option<Self> {
        let whole = Folded::new(text);
        if whole.is_empty() {
            return None;
        }
        Some(Self {
            terms: whole.tokens().map(str::to_owned).collect(),
            identifier: whole.compact.chars().count() >= IDENTIFIER_QUERY,
            whole,
        })
    }

    /// The book's relevance, or `None` when a term matches none of its
    /// fields.
    fn score(&self, book: &IndexedBook) -> Option<u64> {
        let fields = || book.search.weighted(self.identifier);
        let all_terms = self.terms.iter().all(|term| {
            fields().any(|(field, _)| {
                field.normalized.contains(term.as_str()) || field.compact.contains(term.as_str())
            })
        });
        all_terms.then(|| {
            fields()
                .map(|(field, weight)| u64::from(self.field_score(field) * weight))
                .sum()
        })
    }

    /// How well one field matches: the whole query first, then each term.
    fn field_score(&self, field: &Folded) -> u32 {
        if field.is_empty() {
            return 0;
        }
        let whole = &self.whole;
        let mut score = if field.normalized == whole.normalized {
            600
        } else if field.compact == whole.compact {
            560
        } else if field.normalized.starts_with(&whole.normalized) {
            440
        } else if field.compact.starts_with(&whole.compact) {
            400
        } else if field.normalized.contains(&whole.normalized) {
            260
        } else if field.compact.contains(&whole.compact) {
            240
        } else {
            0
        };
        for term in &self.terms {
            let term = term.as_str();
            score += if field.tokens().any(|token| token == term) {
                120
            } else if field.tokens().any(|token| token.starts_with(term)) {
                95
            } else if field.normalized.contains(term) {
                60
            } else if field.compact.contains(term) {
                55
            } else {
                0
            };
        }
        score
    }
}

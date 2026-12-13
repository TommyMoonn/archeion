//! Durable book identity for one archive, reconciled with each scan.
//!
//! A book keeps its ID while its file is renamed or moved, and its reading
//! data stays with the ID. A scan transfers an identity only on evidence that
//! cannot also describe another book. With weaker evidence the old record
//! stays unresolved for recovery, and the file it might match becomes a new
//! book. A record is never attached to a different publication.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fmt, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
};

use epub::SourceMetadata;
use serde::{Deserialize, Serialize};

use crate::{
    archive_scan::{self, ArchiveScan, FileKey, Inspection, ScanError, within},
    archive_storage::compare_names,
    book_covers::{self, CoverResult},
    durable_commit::Revision,
    operation_targets::{ArchiveTargets, Identity, validate_name},
    record_file::{Record, RecordData, RecordDirectory, StoreKind, decode_record},
};

mod snapshot;

const CATALOG: &str = "books.json";
const MAX_CATALOG_BYTES: usize = 64 * 1024 * 1024;
const ID_PREFIX: &str = "book-";
const SEPARATOR: u16 = b'\\' as u16;

/// A book's stable identity within its archive. It never encodes a path.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "String")]
pub struct BookId(String);

impl BookId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn generate() -> io::Result<Self> {
        // SAFETY: CoCreateGuid has no preconditions and does not require COM.
        let guid =
            unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
        Ok(Self(format!("{ID_PREFIX}{:032x}", guid.to_u128())))
    }
}

impl TryFrom<String> for BookId {
    type Error = io::Error;

    fn try_from(value: String) -> io::Result<Self> {
        let valid = value.strip_prefix(ID_PREFIX).is_some_and(|hex| {
            hex.len() == 32
                && hex
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        });
        if !valid {
            return Err(invalid("invalid book identity"));
        }
        Ok(Self(value))
    }
}

impl fmt::Display for BookId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The catalog state that a scan is reconciled against. Capture it before
/// scanning; a change to the catalog since then makes the scan stale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Generation {
    archive: Identity,
    revision: Revision,
}

#[derive(Debug)]
pub enum PublishError {
    /// The catalog changed after the generation was read, or the scan or
    /// generation belongs to another archive. Nothing was written; scan again.
    Stale,
    Storage(io::Error),
}

impl fmt::Display for PublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stale => f.write_str("archive scan is out of date"),
            Self::Storage(error) => write!(f, "book catalog unavailable: {error}"),
        }
    }
}

impl std::error::Error for PublishError {}

/// The accepted result of reconciling one scan with the catalog.
#[derive(Debug)]
pub struct Reconciliation {
    pub generation: Generation,
    pub scan: ArchiveScan,
    /// The book for each entry of `scan.books`, in the same order.
    pub present: Vec<CatalogBook>,
    /// Known books that this scan did not find, in catalog order.
    pub absent: Vec<AbsentBook>,
    restored: bool,
}

impl Reconciliation {
    /// True for the last accepted disk snapshot, not a fresh scan.
    pub fn is_restored(&self) -> bool {
        self.restored
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogBook {
    pub id: BookId,
    /// When the archive first listed this book, as UTC Unix epoch milliseconds.
    pub added_at_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AbsentBook {
    pub book: CatalogBook,
    /// Where the book was last found, relative to the archive root.
    pub path: PathBuf,
    pub title: Option<String>,
    pub author: Option<String>,
    pub absence: Absence,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Absence {
    /// The scan examined the book's place and the book was not there or elsewhere.
    Missing,
    /// The scan could not examine the book's folder or file, so it may still exist.
    Unavailable,
    /// Another publication is at the book's path. The record no longer claims
    /// the path, so the new file does not receive its reading data.
    Replaced,
}

/// The archive's book identity owner. Reading records and other archive data
/// are keyed by the IDs it issues.
#[derive(Debug)]
pub struct BookCatalog {
    archive: ArchiveTargets,
    directory: RecordDirectory,
}

impl BookCatalog {
    pub fn open(archive_root: &Path) -> io::Result<Self> {
        let archive = ArchiveTargets::open(archive_root)?;
        let metadata = archive.open_metadata()?;
        let directory = RecordDirectory::open(&metadata, StoreKind::Books, |_| Ok(()))?;
        Ok(Self { archive, directory })
    }

    pub fn generation(&self) -> io::Result<Generation> {
        let revision = self
            .directory
            .read::<CatalogData>(CATALOG, MAX_CATALOG_BYTES)?
            .map_or_else(Revision::default, |current| current.revisions.generation);
        Ok(Generation {
            archive: self.archive.identity(),
            revision,
        })
    }

    pub fn scan(&self, cancel: &AtomicBool) -> Result<ArchiveScan, ScanError> {
        archive_scan::scan(&self.archive, cancel)
    }

    /// Restore the last accepted snapshot if it still matches this archive and catalog.
    /// Invalid derived data is not an empty archive; the caller must reconcile instead.
    pub fn restore_snapshot(&self) -> io::Result<Option<Reconciliation>> {
        snapshot::restore(self)
    }

    /// Save derived readiness after an accepted reconciliation. Failure cannot
    /// undo the durable catalog commit or prevent presentation of that result.
    pub fn save_snapshot(&self, accepted: &Reconciliation, cancel: &AtomicBool) -> io::Result<()> {
        snapshot::save(self, accepted, cancel)
    }

    /// Reconcile a scan taken after `since` and save the resulting identities.
    /// New books are recorded as added at `now_ms`.
    pub fn publish(
        &self,
        since: Generation,
        scan: ArchiveScan,
        now_ms: u64,
    ) -> Result<Reconciliation, PublishError> {
        let archive = self.archive.identity();
        if since.archive != archive || scan.archive != archive {
            return Err(PublishError::Stale);
        }
        let mut accepted = None;
        self.directory
            .edit_if_changed(
                CATALOG,
                MAX_CATALOG_BYTES,
                |current: Option<Record<CatalogData, Revisions>>| {
                    let (data, revisions) = current.map_or_else(Default::default, |current| {
                        (current.data, current.revisions)
                    });
                    if revisions.generation != since.revision {
                        return Ok(None);
                    }
                    let outcome = reconcile(&data.books, &scan, now_ms, BookId::generate)?;
                    let changed = outcome.books != data.books;
                    let generation = if changed {
                        revisions.generation.advance(None)?
                    } else {
                        revisions.generation
                    };
                    let present = outcome
                        .present
                        .iter()
                        .map(|&index| outcome.books[index].book())
                        .collect();
                    let absent = outcome
                        .absent
                        .iter()
                        .map(|&(index, absence)| {
                            let entry = &outcome.books[index];
                            AbsentBook {
                                book: entry.book(),
                                path: path_buf(&entry.path),
                                title: entry.title.clone(),
                                author: entry.author.clone(),
                                absence,
                            }
                        })
                        .collect();
                    accepted = Some((generation, present, absent));
                    Ok(changed.then_some((
                        CatalogData {
                            books: outcome.books,
                        },
                        Revisions { generation },
                        generation,
                    )))
                },
            )
            .map_err(PublishError::Storage)?;
        let (revision, present, absent) = accepted.ok_or(PublishError::Stale)?;
        Ok(Reconciliation {
            generation: Generation { archive, revision },
            scan,
            present,
            absent,
            restored: false,
        })
    }

    /// The cover of a book at the path where the accepted reconciliation found
    /// it. Run it away from the UI thread; a cache miss reads the EPUB.
    pub fn cover(&self, book: &BookId, path: &Path) -> io::Result<CoverResult> {
        book_covers::cover(&self.archive, book, path)
    }

    /// Returns the cover as decoded RGBA pixels, avoiding another PNG decode
    /// on the native rendering path. Uses the same validated on-disk cache.
    pub fn decoded_cover(
        &self,
        book: &BookId,
        path: &Path,
    ) -> io::Result<CoverResult<image::RgbaImage>> {
        book_covers::decoded_cover(&self.archive, book, path)
    }

    /// Record an application-initiated move before performing it. Each known
    /// book at `from`, or below it when `from` is a folder, is then expected at
    /// the same place under `to`. The next accepted reconciliation finds it at
    /// either path. Scans that began before this call become stale.
    pub fn expect_move(&self, from: &Path, to: &Path) -> io::Result<Generation> {
        let skipped = path_buf(&relative(from)?).components().count();
        let target = path_buf(&relative(to)?);
        let mut generation = None;
        self.directory.edit_if_changed(
            CATALOG,
            MAX_CATALOG_BYTES,
            |current: Option<Record<CatalogData, Revisions>>| {
                let (mut data, revisions) = current.map_or_else(Default::default, |current| {
                    (current.data, current.revisions)
                });
                let mut moved = false;
                for book in data.books.iter_mut().filter(|book| !book.detached) {
                    let path = path_buf(&book.path);
                    if within(&path, from) {
                        let mut destination = target.clone();
                        destination.extend(path.components().skip(skipped));
                        book.moving_to = Some(wide(&destination));
                        moved = true;
                    }
                }
                if !moved {
                    generation = Some(revisions.generation);
                    return Ok(None);
                }
                let next = revisions.generation.advance(None)?;
                generation = Some(next);
                Ok(Some((data, Revisions { generation: next }, next)))
            },
        )?;
        Ok(Generation {
            archive: self.archive.identity(),
            revision: generation
                .ok_or_else(|| io::Error::other("book catalog edit did not run"))?,
        })
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CatalogData {
    books: Vec<Entry>,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Revisions {
    generation: Revision,
}

/// One known book and the evidence that identifies its file.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: BookId,
    /// UTF-16 path relative to the archive root, with `\` separators.
    #[serde(with = "stored_path")]
    path: Vec<u16>,
    /// Another publication replaced this book at `path`, so the record keeps
    /// the path for recovery but no longer claims it.
    detached: bool,
    /// An application move in progress.
    #[serde(with = "stored_path::optional")]
    moving_to: Option<Vec<u16>>,
    file: Option<FileKey>,
    bytes: u64,
    modified: i64,
    identifier: Option<String>,
    title: Option<String>,
    author: Option<String>,
    added_at_ms: u64,
}

impl Entry {
    fn book(&self) -> CatalogBook {
        CatalogBook {
            id: self.id.clone(),
            added_at_ms: self.added_at_ms,
        }
    }

    /// The scanned file holds a different publication from the one recorded.
    /// Unknown content conflicts with nothing.
    fn conflicts(&self, found: &Found<'_>) -> bool {
        let Some(metadata) = found.metadata else {
            return false;
        };
        match (
            normalized(&self.identifier),
            normalized(&metadata.identifier),
        ) {
            (Some(recorded), Some(current)) => recorded != current,
            _ => self.title_differs(found),
        }
    }

    /// Both titles are known and differ. Titles compare after trimming and
    /// lowercasing only, so a rewrite into another Unicode normal form also
    /// differs; that leaves the record unresolved rather than misattached.
    fn title_differs(&self, found: &Found<'_>) -> bool {
        found.metadata.is_some_and(|metadata| {
            matches!(
                (normalized(&self.title), normalized(&metadata.title)),
                (Some(recorded), Some(current)) if recorded != current
            )
        })
    }
}

impl RecordData for CatalogData {
    type Revisions = Revisions;

    fn decode(bytes: &[u8]) -> io::Result<Record<Self, Revisions>> {
        let record: Record<Self, Revisions> = decode_record(bytes, Self::VERSION)?;
        // decode_record also accepts the shared version 1 envelope, which
        // the catalog never wrote.
        if record.version != Self::VERSION {
            return Err(invalid("unsupported book catalog record version"));
        }
        let mut ids = HashSet::new();
        for book in &record.data.books {
            if !ids.insert(&book.id) {
                return Err(invalid("duplicate book identity in the catalog"));
            }
            check_relative(&book.path)?;
            if let Some(to) = &book.moving_to {
                check_relative(to)?;
            }
        }
        Ok(record)
    }
}

/// A scanned EPUB with its comparable evidence.
struct Found<'a> {
    path: Vec<u16>,
    file: Option<FileKey>,
    bytes: u64,
    modified: i64,
    metadata: Option<&'a SourceMetadata>,
}

impl Found<'_> {
    fn signature(&self) -> (u64, i64) {
        (self.bytes, self.modified)
    }
}

struct Outcome {
    books: Vec<Entry>,
    /// The entry for each scanned book.
    present: Vec<usize>,
    absent: Vec<(usize, Absence)>,
}

/// Assign each scanned EPUB to a known book or a new one, strongest evidence first:
/// 1. A pending application move whose file arrived where expected.
/// 2. The same file, by a file ID unique on both sides.
/// 3. The same path.
/// 4. For a book whose old place was examined: a package identifier unique on
///    both sides, or a size and modification time unique on both sides that
///    the file name or the title and author support.
///
/// No step links a file whose title or identifier contradicts the record.
fn reconcile(
    known: &[Entry],
    scan: &ArchiveScan,
    now_ms: u64,
    mut new_id: impl FnMut() -> io::Result<BookId>,
) -> io::Result<Outcome> {
    let found: Vec<Found<'_>> = scan
        .books
        .iter()
        .map(|book| Found {
            path: wide(&book.path),
            file: book.file,
            bytes: book.bytes,
            modified: book.modified,
            metadata: match &book.inspection {
                Inspection::Metadata(metadata) => Some(metadata),
                Inspection::Invalid(_) | Inspection::Unreadable(_) => None,
            },
        })
        .collect();
    let mut links = Links {
        found: vec![None; found.len()],
        known: vec![false; known.len()],
    };
    let found_paths = PathIndex::new(found.iter().map(|book| book.path.as_slice()).enumerate());
    let known_paths = PathIndex::new(
        known
            .iter()
            .enumerate()
            .filter(|(_, book)| !book.detached)
            .map(|(index, book)| (index, book.path.as_slice())),
    );

    for (index, book) in known.iter().enumerate() {
        let Some(to) = &book.moving_to else {
            continue;
        };
        if let Some(scanned) = found_paths.unique(to)
            && same_file(book, &found[scanned])
            && !book.conflicts(&found[scanned])
        {
            links.link(scanned, index);
        }
    }

    let found_files = Unique::new(
        found
            .iter()
            .enumerate()
            .filter_map(|(i, b)| Some((i, b.file?))),
    );
    let known_files = Unique::new(
        known
            .iter()
            .enumerate()
            .filter_map(|(i, b)| Some((i, b.file?))),
    );
    for (scanned, book) in found.iter().enumerate() {
        if let Some(key) = book.file
            && found_files.get(&key) == Some(scanned)
            && let Some(index) = known_files.get(&key)
            && !known[index].conflicts(book)
        {
            links.link(scanned, index);
        }
    }

    // In a case-sensitive folder, names that differ only by case are told
    // apart by their exact spelling.
    let found_exact = Unique::new(found.iter().map(|book| book.path.as_slice()).enumerate());
    let known_exact = Unique::new(
        known
            .iter()
            .enumerate()
            .filter(|(_, book)| !book.detached)
            .map(|(index, book)| (index, book.path.as_slice())),
    );
    for (scanned, book) in found.iter().enumerate() {
        let index = match (
            found_paths.unique(&book.path),
            known_paths.unique(&book.path),
        ) {
            (Some(only), Some(index)) if only == scanned => Some(index),
            _ if found_exact.get(&book.path.as_slice()) == Some(scanned) => {
                known_exact.get(&book.path.as_slice())
            }
            _ => None,
        };
        if let Some(index) = index
            && !known[index].conflicts(book)
        {
            links.link(scanned, index);
        }
    }

    // The old place must have been examined: a book in an unreadable folder
    // may still be there, so a look-alike elsewhere is not evidence of a move.
    let examined: Vec<bool> = known
        .iter()
        .map(|book| scan.examined(&path_buf(&book.path)))
        .collect();
    let found_ids = Unique::new(
        found
            .iter()
            .enumerate()
            .filter_map(|(i, b)| Some((i, normalized(&b.metadata?.identifier)?))),
    );
    let known_ids = Unique::new(
        known
            .iter()
            .enumerate()
            .filter_map(|(i, b)| Some((i, normalized(&b.identifier)?))),
    );
    for (scanned, book) in found.iter().enumerate() {
        if let Some(identifier) = book.metadata.and_then(|m| normalized(&m.identifier))
            && found_ids.get(&identifier) == Some(scanned)
            && let Some(index) = known_ids.get(&identifier)
            && examined[index]
            // Away from its path, a shared placeholder identifier is not enough.
            && !known[index].title_differs(book)
        {
            links.link(scanned, index);
        }
    }
    let found_signatures = Unique::new(found.iter().map(Found::signature).enumerate());
    let known_signatures = Unique::new(known.iter().map(|b| (b.bytes, b.modified)).enumerate());
    for (scanned, book) in found.iter().enumerate() {
        if found_signatures.get(&book.signature()) == Some(scanned)
            && let Some(index) = known_signatures.get(&book.signature())
            && examined[index]
            && supports(&known[index], book)
            && !known[index].conflicts(book)
        {
            links.link(scanned, index);
        }
    }

    let mut books = known.to_vec();
    let mut ids: HashSet<BookId> = books.iter().map(|book| book.id.clone()).collect();
    let mut absent = Vec::new();
    for (index, book) in books.iter_mut().enumerate() {
        if links.known[index] {
            continue;
        }
        // A confirmed absence also retires the file ID: a volume may reuse it
        // for an unrelated file, and an overwrite in place leaves it on the
        // new publication. A scan that races an external move can report a
        // book Missing and so lose this evidence; rescan before relying on it.
        let absence = match found_paths.matches(&book.path) {
            [] if examined[index] => {
                book.file = None;
                Absence::Missing
            }
            [] => Absence::Unavailable,
            [_] => {
                book.detached = true;
                book.file = None;
                Absence::Replaced
            }
            // Names that differ only by case in a case-sensitive folder: one
            // of them may still be this book.
            _ => Absence::Unavailable,
        };
        absent.push((index, absence));
    }

    let mut present = Vec::with_capacity(found.len());
    for (scanned, book) in found.into_iter().enumerate() {
        let index = match links.found[scanned] {
            Some(index) => {
                let entry = &mut books[index];
                // A move is settled only where it was going. Found at its old
                // path, the book may still be about to move.
                if entry
                    .moving_to
                    .as_deref()
                    .is_some_and(|to| order(to, &book.path).is_eq())
                {
                    entry.moving_to = None;
                }
                entry.path = book.path;
                entry.detached = false;
                entry.bytes = book.bytes;
                entry.modified = book.modified;
                // An unopened file keeps its recorded evidence.
                if book.file.is_some() {
                    entry.file = book.file;
                }
                if let Some(metadata) = book.metadata {
                    entry.identifier.clone_from(&metadata.identifier);
                    entry.title.clone_from(&metadata.title);
                    entry.author.clone_from(&metadata.author);
                }
                index
            }
            None => {
                let id = loop {
                    let id = new_id()?;
                    if ids.insert(id.clone()) {
                        break id;
                    }
                };
                books.push(Entry {
                    id,
                    path: book.path,
                    detached: false,
                    moving_to: None,
                    file: book.file,
                    bytes: book.bytes,
                    modified: book.modified,
                    identifier: book.metadata.and_then(|m| m.identifier.clone()),
                    title: book.metadata.and_then(|m| m.title.clone()),
                    author: book.metadata.and_then(|m| m.author.clone()),
                    added_at_ms: now_ms,
                });
                books.len() - 1
            }
        };
        present.push(index);
    }
    Ok(Outcome {
        books,
        present,
        absent,
    })
}

struct Links {
    found: Vec<Option<usize>>,
    known: Vec<bool>,
}

impl Links {
    /// Link both sides if neither is linked yet. Earlier, stronger evidence wins.
    fn link(&mut self, found: usize, known: usize) {
        if self.found[found].is_none() && !self.known[known] {
            self.found[found] = Some(known);
            self.known[known] = true;
        }
    }
}

/// An app move renames the file, which keeps its ID, size and write time.
fn same_file(book: &Entry, found: &Found<'_>) -> bool {
    match (book.file, found.file) {
        (Some(recorded), Some(current)) if recorded.volume == current.volume => {
            recorded.id == current.id
        }
        _ => book.bytes == found.bytes && book.modified == found.modified,
    }
}

fn supports(book: &Entry, found: &Found<'_>) -> bool {
    let name = |path: &[u16]| {
        let start = path
            .iter()
            .rposition(|unit| *unit == SEPARATOR)
            .map_or(0, |i| i + 1);
        path[start..].to_vec()
    };
    if compare_names(&name(&book.path), &name(&found.path)) == Some(std::cmp::Ordering::Equal) {
        return true;
    }
    let Some(metadata) = found.metadata else {
        return false;
    };
    let same = |recorded: &Option<String>, current: &Option<String>| matches!((normalized(recorded), normalized(current)), (Some(a), Some(b)) if a == b);
    same(&book.title, &metadata.title) && same(&book.author, &metadata.author)
}

fn normalized(value: &Option<String>) -> Option<String> {
    let value = value.as_deref()?.trim();
    (!value.is_empty()).then(|| value.to_lowercase())
}

/// Values that occur exactly once on their side.
struct Unique<K>(HashMap<K, Option<usize>>);

impl<K: Eq + std::hash::Hash> Unique<K> {
    fn new(items: impl IntoIterator<Item = (usize, K)>) -> Self {
        let mut map = HashMap::new();
        for (index, key) in items {
            map.entry(key)
                .and_modify(|seen| *seen = None)
                .or_insert(Some(index));
        }
        Self(map)
    }

    fn get(&self, key: &K) -> Option<usize> {
        self.0.get(key).copied().flatten()
    }
}

/// Paths in Windows case-insensitive order. A case-sensitive folder can hold
/// two names that Windows otherwise treats as one; such paths are ambiguous.
struct PathIndex<'a>(Vec<(&'a [u16], usize)>);

impl<'a> PathIndex<'a> {
    fn new(items: impl IntoIterator<Item = (usize, &'a [u16])>) -> Self {
        let mut sorted: Vec<_> = items.into_iter().map(|(i, path)| (path, i)).collect();
        sorted.sort_by(|left, right| order(left.0, right.0));
        Self(sorted)
    }

    fn matches(&self, path: &[u16]) -> &[(&'a [u16], usize)] {
        let start = self.0.partition_point(|item| order(item.0, path).is_lt());
        let end = start + self.0[start..].partition_point(|item| order(item.0, path).is_eq());
        &self.0[start..end]
    }

    fn unique(&self, path: &[u16]) -> Option<usize> {
        match self.matches(path) {
            [(_, index)] => Some(*index),
            _ => None,
        }
    }
}

fn order(left: &[u16], right: &[u16]) -> std::cmp::Ordering {
    // Lengths beyond what Windows compares cannot come from a scan.
    compare_names(left, right).unwrap_or_else(|| left.cmp(right))
}

/// Validate an archive-relative path and return its UTF-16 form.
fn relative(path: &Path) -> io::Result<Vec<u16>> {
    let mut joined = PathBuf::new();
    for component in path.components() {
        let Component::Normal(name) = component else {
            return Err(invalid("book paths must be relative to the archive"));
        };
        validate_name(name)?;
        joined.push(name);
    }
    if joined.as_os_str().is_empty() {
        return Err(invalid("empty book path"));
    }
    Ok(wide(&joined))
}

/// A stored path names entries below the root. Every use reopens it through
/// `ArchiveTargets`, which applies the full Windows name rules; repeating them
/// here for every record on each read would dominate catalog loading.
fn check_relative(path: &[u16]) -> io::Result<()> {
    let escapes = |name: &[u16]| {
        name.is_empty()
            || name == [u16::from(b'.')]
            || name == [u16::from(b'.'); 2]
            || name.iter().any(|unit| matches!(*unit, 0 | 47 | 58))
    };
    if path.split(|unit| *unit == SEPARATOR).any(escapes) {
        return Err(invalid("invalid stored book path"));
    }
    Ok(())
}

/// A path is stored as a JSON string, or as its UTF-16 code units when a
/// name is not valid Unicode.
pub(crate) mod stored_path {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize, Serialize)]
    #[serde(untagged)]
    enum Stored {
        Text(String),
        Units(Vec<u16>),
    }

    impl Stored {
        fn new(units: &[u16]) -> Self {
            String::from_utf16(units).map_or_else(|_| Self::Units(units.to_vec()), Self::Text)
        }

        fn units(self) -> Vec<u16> {
            match self {
                Self::Text(text) => text.encode_utf16().collect(),
                Self::Units(units) => units,
            }
        }
    }

    pub(crate) fn serialize<S: Serializer>(
        units: &[u16],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        Stored::new(units).serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u16>, D::Error> {
        Stored::deserialize(deserializer).map(Stored::units)
    }

    pub(super) mod optional {
        use super::*;

        pub(in super::super) fn serialize<S: Serializer>(
            units: &Option<Vec<u16>>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            units.as_deref().map(Stored::new).serialize(serializer)
        }

        pub(in super::super) fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<Vec<u16>>, D::Error> {
            Ok(Option::<Stored>::deserialize(deserializer)?.map(Stored::units))
        }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().collect()
}

fn path_buf(path: &[u16]) -> PathBuf {
    PathBuf::from(OsString::from_wide(path))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests;

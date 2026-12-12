//! Identity matching over controlled evidence, including volumes without
//! stable file IDs, which the real-filesystem tests cannot produce.

use std::io;

use crate::archive_scan::{IssueKind, ScanIssue, ScanWork, ScannedBook};

use super::*;

const T: i64 = 133_000_000_000_000_000;

struct Book<'a> {
    path: &'a str,
    identifier: Option<&'a str>,
    title: Option<&'a str>,
    bytes: u64,
    file: Option<u8>,
}

fn book(path: &str) -> Book<'_> {
    Book {
        path,
        identifier: None,
        title: None,
        bytes: 2048,
        file: None,
    }
}

impl<'a> Book<'a> {
    fn id(self, identifier: &'a str) -> Self {
        Self {
            identifier: Some(identifier),
            ..self
        }
    }

    fn title(self, title: &'a str) -> Self {
        Self {
            title: Some(title),
            ..self
        }
    }

    fn bytes(self, bytes: u64) -> Self {
        Self { bytes, ..self }
    }

    fn file(self, file: u8) -> Self {
        Self {
            file: Some(file),
            ..self
        }
    }

    fn key(&self) -> Option<FileKey> {
        self.file.map(|file| FileKey {
            volume: 7,
            id: [file; 16],
        })
    }

    fn metadata(&self) -> SourceMetadata {
        SourceMetadata {
            identifier: self.identifier.map(str::to_owned),
            title: self.title.map(str::to_owned),
            ..SourceMetadata::default()
        }
    }

    fn scanned(&self) -> ScannedBook {
        ScannedBook {
            path: self.path.replace('/', "\\").into(),
            bytes: self.bytes,
            modified: T,
            changed: T,
            file: self.key(),
            inspection: Inspection::Metadata(Box::new(self.metadata())),
        }
    }

    fn known(&self, id: u8) -> Entry {
        let metadata = self.metadata();
        Entry {
            id: test_id(id),
            path: self.path.replace('/', "\\").encode_utf16().collect(),
            detached: false,
            moving_to: None,
            file: self.key(),
            bytes: self.bytes,
            modified: T,
            identifier: metadata.identifier,
            title: metadata.title,
            author: None,
            added_at_ms: 1,
        }
    }
}

fn test_id(id: u8) -> BookId {
    BookId(format!("{ID_PREFIX}{id:032x}"))
}

struct Fixture {
    _directory: tempfile::TempDir,
    archive: Identity,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let archive = ArchiveTargets::open(directory.path()).unwrap().identity();
    Fixture {
        _directory: directory,
        archive,
    }
}

impl Fixture {
    fn scan(&self, books: Vec<ScannedBook>, issues: Vec<ScanIssue>) -> ArchiveScan {
        ArchiveScan {
            folders: Vec::new(),
            books,
            issues,
            work: ScanWork::default(),
            cache_warnings: Vec::new(),
            archive: self.archive,
            source_digest: None,
        }
    }
}

/// Run reconciliation; new books get IDs from 100 upward.
fn run(known: &[Entry], scan: &ArchiveScan) -> Outcome {
    let mut next = 100;
    reconcile(known, scan, 9, || {
        next += 1;
        Ok(test_id(next))
    })
    .unwrap()
}

fn present(outcome: &Outcome) -> Vec<BookId> {
    outcome
        .present
        .iter()
        .map(|&index| outcome.books[index].id.clone())
        .collect()
}

fn absent(outcome: &Outcome) -> Vec<(BookId, Absence)> {
    outcome
        .absent
        .iter()
        .map(|&(index, absence)| (outcome.books[index].id.clone(), absence))
        .collect()
}

#[test]
fn an_app_move_keeps_identity_without_file_ids() {
    let fixture = fixture();
    let mut moved = book("Old/Volume 01.epub").id("urn:x").known(1);
    moved.moving_to = Some("New\\Renamed.epub".encode_utf16().collect());
    // A second copy with the same identifier makes the identifier useless as evidence.
    let copy = book("Copy.epub").id("urn:x").known(2);
    let scan = fixture.scan(
        vec![
            book("Copy.epub").id("urn:x").scanned(),
            book("New/Renamed.epub").id("urn:x").scanned(),
        ],
        Vec::new(),
    );

    let outcome = run(&[moved.clone(), copy.clone()], &scan);

    assert_eq!(present(&outcome), [test_id(2), test_id(1)]);
    assert_eq!(outcome.books[0].moving_to, None);
    assert_eq!(
        outcome.books[0].path,
        "New\\Renamed.epub".encode_utf16().collect::<Vec<_>>()
    );

    // A different file at the destination does not confirm the move.
    let scan = fixture.scan(
        vec![
            book("Copy.epub").id("urn:x").scanned(),
            book("New/Renamed.epub").id("urn:x").bytes(4096).scanned(),
        ],
        Vec::new(),
    );
    let outcome = run(&[moved, copy], &scan);
    assert_eq!(present(&outcome), [test_id(2), test_id(101)]);
    assert_eq!(absent(&outcome), [(test_id(1), Absence::Missing)]);
    assert!(
        outcome.books[0].moving_to.is_some(),
        "the move stays pending"
    );
}

#[test]
fn size_and_time_alone_do_not_move_a_record() {
    let fixture = fixture();
    let known = [book("Author/Series/Volume 01.epub").known(1)];

    let renamed = fixture.scan(vec![book("Different.epub").scanned()], Vec::new());
    let outcome = run(&known, &renamed);
    assert_eq!(present(&outcome), [test_id(101)]);
    assert_eq!(absent(&outcome), [(test_id(1), Absence::Missing)]);

    // The same file name supports a unique size and time.
    let moved = fixture.scan(vec![book("Moved/Volume 01.epub").scanned()], Vec::new());
    assert_eq!(present(&run(&known, &moved)), [test_id(1)]);

    // Two candidates are ambiguous.
    let both = fixture.scan(
        vec![
            book("Moved/Volume 01.epub").scanned(),
            book("Other/Volume 01.epub").scanned(),
        ],
        Vec::new(),
    );
    let outcome = run(&known, &both);
    assert_eq!(present(&outcome), [test_id(101), test_id(102)]);
    assert_eq!(absent(&outcome), [(test_id(1), Absence::Missing)]);
}

#[test]
fn a_title_that_contradicts_the_record_blocks_a_size_and_time_match() {
    let fixture = fixture();
    let known = [book("Shelf/Volume 01.epub").title("First").known(1)];
    let scan = fixture.scan(
        vec![book("Moved/Volume 01.epub").title("Second").scanned()],
        Vec::new(),
    );
    assert_eq!(present(&run(&known, &scan)), [test_id(101)]);
}

#[test]
fn duplicate_identifiers_never_transfer_identity() {
    let fixture = fixture();
    let known = [book("Old.epub").id("urn:x").known(1)];
    let scan = fixture.scan(
        vec![
            book("First.epub").id("URN:X ").scanned(),
            book("Second.epub").id("urn:x").scanned(),
        ],
        Vec::new(),
    );
    let outcome = run(&known, &scan);
    assert_eq!(present(&outcome), [test_id(101), test_id(102)]);
    assert_eq!(absent(&outcome), [(test_id(1), Absence::Missing)]);

    // A unique identifier on both sides is a move, regardless of case.
    let scan = fixture.scan(vec![book("First.epub").id("URN:X").scanned()], Vec::new());
    assert_eq!(present(&run(&known, &scan)), [test_id(1)]);

    // Two records with one identifier are ambiguous too.
    let known = [
        book("Old.epub").id("urn:x").known(1),
        book("Older.epub").id("urn:x").known(2),
    ];
    let outcome = run(&known, &scan);
    assert_eq!(present(&outcome), [test_id(101)]);
}

#[test]
fn an_unexamined_place_blocks_weak_matches_but_not_the_same_file() {
    let fixture = fixture();
    let locked = || {
        vec![ScanIssue {
            path: "Locked".into(),
            kind: IssueKind::Unreadable(io::ErrorKind::PermissionDenied),
        }]
    };
    let known = [book("Locked/Book.epub").id("urn:x").file(1).known(1)];

    let copy = fixture.scan(
        vec![book("Elsewhere/Book.epub").id("urn:x").file(2).scanned()],
        locked(),
    );
    let outcome = run(&known, &copy);
    assert_eq!(present(&outcome), [test_id(101)]);
    assert_eq!(absent(&outcome), [(test_id(1), Absence::Unavailable)]);

    let moved = fixture.scan(
        vec![book("Elsewhere/Book.epub").id("urn:x").file(1).scanned()],
        locked(),
    );
    assert_eq!(present(&run(&known, &moved)), [test_id(1)]);
}

#[test]
fn a_replacement_at_the_same_path_is_detached_and_stays_detached() {
    let fixture = fixture();
    let known = [book("Shelf/Book.epub").id("urn:old").known(1)];
    let scan = fixture.scan(
        vec![book("Shelf/Book.epub").id("urn:new").scanned()],
        Vec::new(),
    );

    let first = run(&known, &scan);
    assert_eq!(present(&first), [test_id(101)]);
    assert_eq!(absent(&first), [(test_id(1), Absence::Replaced)]);
    assert!(first.books[0].detached);

    let again = run(&first.books, &scan);
    assert_eq!(present(&again), [test_id(101)]);
    assert_eq!(absent(&again), [(test_id(1), Absence::Replaced)]);
    assert_eq!(again.books, first.books, "a repeat scan changes nothing");

    // When the original returns elsewhere, its identifier is unique again.
    let restored = fixture.scan(
        vec![
            book("Restored.epub").id("urn:old").scanned(),
            book("Shelf/Book.epub").id("urn:new").scanned(),
        ],
        Vec::new(),
    );
    let outcome = run(&first.books, &restored);
    assert_eq!(present(&outcome), [test_id(1), test_id(101)]);
    assert!(!outcome.books[0].detached);
}

#[test]
fn an_overwrite_in_place_does_not_keep_the_old_identity() {
    let fixture = fixture();
    let known = [book("Book.epub").id("urn:old").file(1).known(1)];
    let scan = fixture.scan(
        vec![book("Book.epub").id("urn:new").file(1).scanned()],
        Vec::new(),
    );

    let outcome = run(&known, &scan);

    assert_eq!(present(&outcome), [test_id(101)]);
    assert_eq!(absent(&outcome), [(test_id(1), Absence::Replaced)]);
    assert_eq!(
        outcome.books[0].file, None,
        "the file ID now belongs to the new book"
    );
    assert!(outcome.books[1].file.is_some());
}

#[test]
fn swapped_names_keep_identity_without_file_ids() {
    let fixture = fixture();
    let known = [
        book("a.epub").id("urn:a").known(1),
        book("b.epub").id("urn:b").known(2),
    ];
    let scan = fixture.scan(
        vec![
            book("a.epub").id("urn:b").scanned(),
            book("b.epub").id("urn:a").scanned(),
        ],
        Vec::new(),
    );

    let outcome = run(&known, &scan);

    assert_eq!(present(&outcome), [test_id(2), test_id(1)]);
    assert!(outcome.books.iter().all(|book| !book.detached));
}

#[test]
fn paths_match_as_windows_compares_names() {
    let fixture = fixture();
    let known = [book("Shelf/Ärger.epub").known(1)];
    let scan = fixture.scan(vec![book("SHELF/äRGER.EPUB").scanned()], Vec::new());
    assert_eq!(present(&run(&known, &scan)), [test_id(1)]);

    // A case-sensitive folder can hold both spellings: the exact one keeps the record.
    let both = fixture.scan(
        vec![
            book("SHELF/äRGER.EPUB").scanned(),
            book("Shelf/Ärger.epub").scanned(),
        ],
        Vec::new(),
    );
    let outcome = run(&known, &both);
    assert_eq!(present(&outcome), [test_id(101), test_id(1)]);

    // With neither spelled as recorded, one may still be the book: it is not detached.
    let other = [book("shelf/ärger.epub").known(1)];
    let outcome = run(&other, &both);
    assert_eq!(present(&outcome), [test_id(101), test_id(102)]);
    assert_eq!(absent(&outcome), [(test_id(1), Absence::Unavailable)]);
    assert!(!outcome.books[0].detached);
}

#[test]
fn copies_named_by_case_alone_keep_their_identities() {
    let fixture = fixture();
    let scan = fixture.scan(
        vec![book("Book.epub").scanned(), book("book.epub").scanned()],
        Vec::new(),
    );
    let first = run(&[], &scan);
    let again = run(&first.books, &scan);
    assert_eq!(present(&again), present(&first));
    assert_eq!(again.books, first.books);
}

#[test]
fn a_shared_identifier_with_another_title_does_not_move_a_record() {
    let fixture = fixture();
    let known = [book("Foo.epub").id("urn:uuid:0").title("Foo").known(1)];
    let scan = fixture.scan(
        vec![book("Bar.epub").id("urn:uuid:0").title("Bar").scanned()],
        Vec::new(),
    );
    let outcome = run(&known, &scan);
    assert_eq!(present(&outcome), [test_id(101)]);
    assert_eq!(absent(&outcome), [(test_id(1), Absence::Missing)]);

    // At its own path the identifier still wins, so an edited title is kept.
    let scan = fixture.scan(
        vec![
            book("Foo.epub")
                .id("urn:uuid:0")
                .title("Foo, revised")
                .scanned(),
        ],
        Vec::new(),
    );
    assert_eq!(present(&run(&known, &scan)), [test_id(1)]);
}

#[test]
fn a_scan_during_an_app_move_keeps_the_move_pending() {
    let fixture = fixture();
    let mut moving = book("Old.epub").known(1);
    moving.moving_to = Some(r"Shelf\New name.epub".encode_utf16().collect());

    // The scan ran before the rename: the book is still at its old path.
    let before = fixture.scan(vec![book("Old.epub").scanned()], Vec::new());
    let outcome = run(&[moving], &before);
    assert_eq!(present(&outcome), [test_id(1)]);
    assert!(outcome.books[0].moving_to.is_some());

    // After the rename, size and time alone confirm the recorded move.
    let after = fixture.scan(vec![book("Shelf/New name.epub").scanned()], Vec::new());
    let outcome = run(&outcome.books, &after);
    assert_eq!(present(&outcome), [test_id(1)]);
    assert_eq!(outcome.books[0].moving_to, None);
}

#[test]
fn a_confirmed_absence_retires_the_file_id() {
    let fixture = fixture();
    let known = [book("Gone.epub").id("urn:gone").file(1).known(1)];
    let gone = run(&known, &fixture.scan(Vec::new(), Vec::new()));
    assert_eq!(absent(&gone), [(test_id(1), Absence::Missing)]);
    assert_eq!(gone.books[0].file, None);

    // A volume that reuses the ID for an unrelated file cannot reattach it.
    let reused = fixture.scan(vec![book("New.epub").file(1).scanned()], Vec::new());
    let outcome = run(&gone.books, &reused);
    assert_eq!(present(&outcome), [test_id(101)]);
}

#[test]
fn unknown_content_keeps_the_association_and_its_evidence() {
    let fixture = fixture();
    let known = [book("Book.epub").id("urn:x").known(1)];
    let mut locked = book("Book.epub").bytes(4096).scanned();
    locked.inspection = Inspection::Unreadable(io::ErrorKind::PermissionDenied);
    let scan = fixture.scan(vec![locked], Vec::new());

    let outcome = run(&known, &scan);

    assert_eq!(present(&outcome), [test_id(1)]);
    assert_eq!(outcome.books[0].identifier.as_deref(), Some("urn:x"));
    assert_eq!(outcome.books[0].bytes, 4096);
}

#[test]
fn the_catalog_rejects_malformed_records() {
    let entry = book("Book.epub").known(1);
    let record = |books: Vec<Entry>| {
        serde_json::to_vec(&Record {
            version: CatalogData::VERSION,
            data: CatalogData { books },
            revisions: Revisions::default(),
        })
        .unwrap()
    };
    assert!(CatalogData::decode(&record(vec![entry.clone()])).is_ok());
    assert!(CatalogData::decode(&record(vec![entry.clone(), entry.clone()])).is_err());
    for path in [
        "..\\Book.epub",
        "C:\\Book.epub",
        "Shelf\\\\Book.epub",
        "",
        "a/b.epub",
    ] {
        let mut escaping = entry.clone();
        escaping.path = path.encode_utf16().collect();
        assert!(
            CatalogData::decode(&record(vec![escaping])).is_err(),
            "{path}"
        );
    }
    // A name that is not valid Unicode round-trips as code units.
    let mut unpaired = entry.clone();
    unpaired.path = vec![0xD800, u16::from(b'.'), u16::from(b'e')];
    let decoded = CatalogData::decode(&record(vec![unpaired.clone()])).unwrap();
    assert_eq!(decoded.data.books, [unpaired]);
    let mut bytes = record(vec![entry]);
    let text = String::from_utf8(bytes.clone()).unwrap();
    bytes = text.replace(ID_PREFIX, "BOOK-").into_bytes();
    assert!(CatalogData::decode(&bytes).is_err());
}

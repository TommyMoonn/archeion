#![cfg(windows)]

//! Book identity across real file moves, copies and replacements.

use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, ErrorKind, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

use domain::{
    book_catalog::{Absence, BookCatalog, BookId, PublishError, Reconciliation},
    reading_records::ReadingRecords,
};
use tempfile::tempdir;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn epub(identifier: &str, title: &str) -> Vec<u8> {
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let mut entry = |name: &str, text: String| {
        writer.start_file(name, stored).unwrap();
        writer.write_all(text.as_bytes()).unwrap();
    };
    entry("mimetype", "application/epub+zip".into());
    entry(
        "META-INF/container.xml",
        r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.into(),
    );
    entry(
        "book.opf",
        format!(
            r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="book">{identifier}</dc:identifier><dc:title>{title}</dc:title><dc:language>en</dc:language><meta property="dcterms:modified">2020-01-01T00:00:00Z</meta></metadata><manifest><item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="chapter"/></spine></package>"#
        ),
    );
    entry(
        "chapter.xhtml",
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter</title></head><body><p>Text.</p></body></html>"#.into(),
    );
    writer.finish().unwrap().into_inner()
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn reconcile(catalog: &BookCatalog) -> Reconciliation {
    let since = catalog.generation().unwrap();
    let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
    catalog.publish(since, scan, 1_700_000_000_000).unwrap()
}

/// Each scanned book's path, with `/` separators, and its ID.
fn present(result: &Reconciliation) -> BTreeMap<String, BookId> {
    result
        .scan
        .books
        .iter()
        .zip(&result.present)
        .map(|(scanned, book)| (slashes(&scanned.path), book.id.clone()))
        .collect()
}

/// Absent books by path.
fn absent(result: &Reconciliation) -> Vec<(BookId, String, Absence)> {
    let mut absent: Vec<_> = result
        .absent
        .iter()
        .map(|book| (book.book.id.clone(), slashes(&book.path), book.absence))
        .collect();
    absent.sort_by(|left, right| left.1.cmp(&right.1));
    absent
}

fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Every file under the native metadata directory, by relative path.
fn stored(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let base = root.join(".archeion-native");
    let mut found = BTreeMap::new();
    let mut pending = vec![base.clone()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = fs::read(&path).unwrap();
                found.insert(path.strip_prefix(&base).unwrap().to_path_buf(), bytes);
            }
        }
    }
    found
}

fn catalog_bytes(root: &Path) -> Vec<u8> {
    fs::read(root.join(".archeion-native/books/books.json")).unwrap()
}

#[test]
fn external_renames_and_folder_moves_keep_identity_and_reading_data() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Shelf/Series/One.epub"), &epub("urn:one", "One"));
    write(&root.join("Shelf/Series/Two.epub"), &epub("urn:two", "Two"));
    write(&root.join("Loose.epub"), &epub("urn:loose", "Loose"));
    let catalog = BookCatalog::open(root).unwrap();
    let first = reconcile(&catalog);
    assert!(first.scan.books.iter().all(|book| book.file.is_some()));
    let ids = present(&first);
    let records = ReadingRecords::open(root).unwrap();
    for id in ids.values() {
        records.set_favorite(id.as_str(), true).unwrap();
    }
    records
        .set_manual_completion(ids["Shelf/Series/One.epub"].as_str(), true)
        .unwrap();
    let reading_before: BTreeMap<_, _> = stored(root)
        .into_iter()
        .filter(|(path, _)| path.starts_with("records"))
        .collect();

    fs::rename(root.join("Loose.epub"), root.join("Renamed.epub")).unwrap();
    fs::create_dir(root.join("Moved")).unwrap();
    fs::rename(root.join("Shelf/Series"), root.join("Moved/Series")).unwrap();
    let second = reconcile(&catalog);

    assert_eq!(
        present(&second),
        BTreeMap::from([
            (
                "Moved/Series/One.epub".into(),
                ids["Shelf/Series/One.epub"].clone()
            ),
            (
                "Moved/Series/Two.epub".into(),
                ids["Shelf/Series/Two.epub"].clone()
            ),
            ("Renamed.epub".into(), ids["Loose.epub"].clone()),
        ])
    );
    assert_eq!(absent(&second), []);
    let reading_after: BTreeMap<_, _> = stored(root)
        .into_iter()
        .filter(|(path, _)| path.starts_with("records"))
        .collect();
    assert_eq!(reading_after, reading_before);
    let one = records
        .read(ids["Shelf/Series/One.epub"].as_str())
        .unwrap()
        .unwrap();
    assert!(one.is_favorite && one.manually_marked_read);

    let reopened = BookCatalog::open(root).unwrap();
    let third = reconcile(&reopened);
    assert_eq!(present(&third), present(&second));
    assert_eq!(third.generation, second.generation, "nothing changed");
}

#[test]
fn copies_share_an_identifier_and_get_their_own_identities() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Book.epub"), &epub("urn:book", "Book"));
    let catalog = BookCatalog::open(root).unwrap();
    let original = present(&reconcile(&catalog))["Book.epub"].clone();

    // A copy and delete, as across volumes, keeps one unique identifier.
    fs::copy(root.join("Book.epub"), root.join("Copied.epub")).unwrap();
    fs::remove_file(root.join("Book.epub")).unwrap();
    assert_eq!(present(&reconcile(&catalog))["Copied.epub"], original);

    // Two copies of one publication are ambiguous: neither inherits the record.
    fs::copy(root.join("Copied.epub"), root.join("First.epub")).unwrap();
    fs::copy(root.join("Copied.epub"), root.join("Second.epub")).unwrap();
    fs::remove_file(root.join("Copied.epub")).unwrap();
    let result = reconcile(&catalog);
    let ids = present(&result);
    assert_ne!(ids["First.epub"], original);
    assert_ne!(ids["Second.epub"], original);
    assert_ne!(ids["First.epub"], ids["Second.epub"]);
    assert_eq!(
        absent(&result),
        [(original, "Copied.epub".into(), Absence::Missing)]
    );
}

#[test]
fn a_replacement_does_not_inherit_reading_data() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Renamed over.epub"), &epub("urn:a", "A"));
    write(
        &root.join("Overwritten.epub"),
        include_bytes!("fixtures/original.epub"),
    );
    let catalog = BookCatalog::open(root).unwrap();
    let ids = present(&reconcile(&catalog));
    let records = ReadingRecords::open(root).unwrap();
    for id in ids.values() {
        records.set_favorite(id.as_str(), true).unwrap();
    }

    // One replacement is renamed over the old file; the other overwrites it in place.
    write(&root.join("staged.tmp"), &epub("urn:c", "C"));
    fs::rename(root.join("staged.tmp"), root.join("Renamed over.epub")).unwrap();
    fs::write(
        root.join("Overwritten.epub"),
        include_bytes!("fixtures/other-publication.epub"),
    )
    .unwrap();
    let result = reconcile(&catalog);

    let replaced = present(&result);
    for (path, old) in &ids {
        assert_ne!(&replaced[path], old, "{path}");
        assert_eq!(records.read(replaced[path].as_str()).unwrap(), None);
        assert!(records.read(old.as_str()).unwrap().unwrap().is_favorite);
    }
    assert_eq!(
        absent(&result),
        [
            (
                ids["Overwritten.epub"].clone(),
                "Overwritten.epub".into(),
                Absence::Replaced
            ),
            (
                ids["Renamed over.epub"].clone(),
                "Renamed over.epub".into(),
                Absence::Replaced
            ),
        ]
    );

    // The detached records do not reclaim the path on a later scan.
    let again = reconcile(&catalog);
    assert_eq!(present(&again), replaced);
    assert_eq!(again.generation, result.generation);
}

struct DeniedListing(PathBuf);

impl DeniedListing {
    fn new(path: &Path) -> Self {
        icacls(path, &["/deny", "*S-1-1-0:(RD)"]);
        Self(path.to_path_buf())
    }
}

impl Drop for DeniedListing {
    fn drop(&mut self) {
        icacls(&self.0, &["/remove:d", "*S-1-1-0"]);
    }
}

fn icacls(path: &Path, arguments: &[&str]) {
    let output = Command::new("icacls")
        .arg(path)
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn missing_and_inaccessible_books_are_distinct_and_retained() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Gone.epub"), &epub("urn:gone", "Gone"));
    write(&root.join("Locked/Kept.epub"), &epub("urn:kept", "Kept"));
    let catalog = BookCatalog::open(root).unwrap();
    let ids = present(&reconcile(&catalog));

    fs::remove_file(root.join("Gone.epub")).unwrap();
    let denied = DeniedListing::new(&root.join("Locked"));
    let result = reconcile(&catalog);
    drop(denied);

    assert_eq!(present(&result), BTreeMap::new());
    assert_eq!(
        absent(&result),
        [
            (
                ids["Gone.epub"].clone(),
                "Gone.epub".into(),
                Absence::Missing
            ),
            (
                ids["Locked/Kept.epub"].clone(),
                "Locked/Kept.epub".into(),
                Absence::Unavailable
            ),
        ]
    );
    let gone = result
        .absent
        .iter()
        .find(|book| book.book.id == ids["Gone.epub"]);
    assert_eq!(gone.unwrap().title.as_deref(), Some("Gone"));

    let restored = reconcile(&catalog);
    assert_eq!(
        present(&restored),
        BTreeMap::from([("Locked/Kept.epub".into(), ids["Locked/Kept.epub"].clone())])
    );
}

#[test]
fn an_app_move_is_confirmed_where_the_file_is_found() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Shelf/One.epub"), &epub("urn:one", "One"));
    write(&root.join("Shelf/Two.epub"), &epub("urn:two", "Two"));
    let catalog = BookCatalog::open(root).unwrap();
    let ids = present(&reconcile(&catalog));

    // A folder move that completes. The source compares as Windows names do.
    catalog
        .expect_move(Path::new("SHELF"), Path::new("Archive/Shelf"))
        .unwrap();
    fs::create_dir(root.join("Archive")).unwrap();
    fs::rename(root.join("Shelf"), root.join("Archive/Shelf")).unwrap();
    let moved = present(&reconcile(&catalog));
    assert_eq!(moved["Archive/Shelf/One.epub"], ids["Shelf/One.epub"]);
    assert_eq!(moved["Archive/Shelf/Two.epub"], ids["Shelf/Two.epub"]);

    // A rename that never happens leaves the book where it was.
    catalog
        .expect_move(
            Path::new("Archive/Shelf/One.epub"),
            Path::new("Renamed.epub"),
        )
        .unwrap();
    let kept = present(&reconcile(&catalog));
    assert_eq!(kept["Archive/Shelf/One.epub"], ids["Shelf/One.epub"]);

    for invalid in ["..\\Outside.epub", "C:\\Book.epub", ""] {
        assert!(
            catalog
                .expect_move(Path::new("Archive"), Path::new(invalid))
                .is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn stale_and_other_archive_results_are_not_published() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Book.epub"), &epub("urn:book", "Book"));
    let catalog = BookCatalog::open(root).unwrap();
    reconcile(&catalog);
    let before = catalog_bytes(root);

    // An app move committed while the scan ran makes the scan stale.
    let since = catalog.generation().unwrap();
    let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
    fs::rename(root.join("Book.epub"), root.join("Moved.epub")).unwrap();
    catalog
        .expect_move(Path::new("Book.epub"), Path::new("Moved.epub"))
        .unwrap();
    let moved = catalog_bytes(root);
    assert_ne!(moved, before);
    assert!(matches!(
        catalog.publish(since, scan, 0),
        Err(PublishError::Stale)
    ));
    assert_eq!(catalog_bytes(root), moved);

    // A result or generation from another archive belongs to another scope.
    let other_fixture = tempdir().unwrap();
    write(
        &other_fixture.path().join("Other.epub"),
        &epub("urn:other", "Other"),
    );
    let other = BookCatalog::open(other_fixture.path()).unwrap();
    let other_scan = other.scan(&AtomicBool::new(false)).unwrap();
    assert!(matches!(
        catalog.publish(catalog.generation().unwrap(), other_scan, 0),
        Err(PublishError::Stale)
    ));
    let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
    assert!(matches!(
        catalog.publish(other.generation().unwrap(), scan, 0),
        Err(PublishError::Stale)
    ));
    assert_eq!(catalog_bytes(root), moved);
    assert!(
        !other_fixture
            .path()
            .join(".archeion-native/books/books.json")
            .exists()
    );
}

#[test]
fn cached_scans_keep_identity_evidence_and_a_damaged_cache_loses_no_records() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Shelf/One.epub"), &epub("urn:one", "One"));
    write(&root.join("Two.epub"), &epub("urn:two", "Two"));
    let catalog = BookCatalog::open(root).unwrap();
    let ids = present(&reconcile(&catalog));
    let records = ReadingRecords::open(root).unwrap();
    for id in ids.values() {
        records.set_favorite(id.as_str(), true).unwrap();
    }
    let authored = || {
        stored(root)
            .into_iter()
            .filter(|(path, _)| !path.starts_with("cache"))
            .collect::<BTreeMap<_, _>>()
    };
    let before = authored();

    // Cached facts carry the file IDs that link a moved book.
    let warm = reconcile(&catalog);
    assert_eq!(warm.scan.work.reused, 2);
    assert!(warm.scan.books.iter().all(|book| book.file.is_some()));
    assert_eq!(present(&warm), ids);
    fs::rename(root.join("Two.epub"), root.join("Shelf/Moved.epub")).unwrap();
    let moved = reconcile(&catalog);
    assert_eq!(moved.scan.work.reused, 1);
    assert_eq!(present(&moved)["Shelf/Moved.epub"], ids["Two.epub"]);

    fs::write(root.join(".archeion-native/cache/sources.json"), b"damaged").unwrap();
    let rebuilt = reconcile(&catalog);

    assert_eq!(rebuilt.scan.work.inspected, 2);
    assert_eq!(rebuilt.scan.cache_warnings.len(), 1);
    assert_eq!(present(&rebuilt), present(&moved));
    // Only the catalog's recorded path for the moved book changed.
    let after = authored();
    assert_eq!(after.len(), before.len());
    for (path, bytes) in &before {
        if !path.ends_with("books.json") {
            assert_eq!(&after[path], bytes, "{}", path.display());
        }
    }
    let record = records.read(ids["Two.epub"].as_str()).unwrap().unwrap();
    assert!(record.is_favorite);
}

#[test]
fn a_damaged_catalog_is_reported_and_kept() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Book.epub"), &epub("urn:book", "Book"));
    let catalog = BookCatalog::open(root).unwrap();
    let since = catalog.generation().unwrap();
    let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
    let catalog_path = root.join(".archeion-native/books/books.json");
    fs::write(&catalog_path, b"{\"version\":2,\"data\":").unwrap();

    assert_eq!(
        catalog.generation().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert!(matches!(
        catalog.publish(since, scan, 0),
        Err(PublishError::Storage(error)) if error.kind() == ErrorKind::InvalidData
    ));
    assert_eq!(
        fs::read(&catalog_path).unwrap(),
        b"{\"version\":2,\"data\":"
    );
}

/// Development measurement of reconciliation, excluding the scan. Run with
/// `cargo test --locked --release -p domain --test book_catalog measures_reconciliation -- --ignored --nocapture`.
#[test]
#[ignore = "development-only reconciliation measurement"]
fn measures_reconciliation() {
    use std::time::{Duration, Instant};

    fn report(books: usize, case: &str, mut samples: Vec<Duration>) {
        let raw: Vec<_> = samples.iter().map(Duration::as_micros).collect();
        samples.sort();
        println!(
            "reconciliation measurement: books={books} case={case} median_ms={:.1} min_ms={:.1} max_ms={:.1} samples_us={raw:?}",
            samples[2].as_secs_f64() * 1e3,
            samples[0].as_secs_f64() * 1e3,
            samples[4].as_secs_f64() * 1e3,
        );
    }

    for count in [50_usize, 500, 2_000] {
        let fixture = tempdir().unwrap();
        let root = fixture.path();
        for index in 0..count {
            write(
                &root.join(format!(
                    "Shelf-{:02}/Series-{:02}/Book-{index:04}.epub",
                    index % 20,
                    index % 7
                )),
                &epub(&format!("urn:book:{index}"), &format!("Book {index}")),
            );
        }
        let catalog = BookCatalog::open(root).unwrap();
        let catalog_path = root.join(".archeion-native/books/books.json");
        let publish = |catalog: &BookCatalog| {
            let since = catalog.generation().unwrap();
            let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
            let started = Instant::now();
            let result = catalog.publish(since, scan, 0).unwrap();
            (started.elapsed(), result)
        };
        let (mut new, mut unchanged, mut moved) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..5 {
            let _ = fs::remove_file(&catalog_path);
            let (elapsed, result) = publish(&catalog);
            assert_eq!(result.present.len(), count);
            new.push(elapsed);
            unchanged.push(publish(&catalog).0);
            // Every book moves: its shelf folder is renamed.
            let since = catalog.generation().unwrap();
            for shelf in 0..20.min(count) {
                fs::rename(
                    root.join(format!("Shelf-{shelf:02}")),
                    root.join(format!("Renamed-{shelf:02}")),
                )
                .unwrap();
            }
            let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
            let started = Instant::now();
            let result = catalog.publish(since, scan, 0).unwrap();
            moved.push(started.elapsed());
            assert!(result.absent.is_empty());
            for shelf in 0..20.min(count) {
                fs::rename(
                    root.join(format!("Renamed-{shelf:02}")),
                    root.join(format!("Shelf-{shelf:02}")),
                )
                .unwrap();
            }
        }
        report(count, "all-new", new);
        report(count, "unchanged", unchanged);
        report(count, "all-moved", moved);
    }
}

/// Time to usable data (QLT-022): what the Library waits for before it
/// reveals an archive, from opening the archive to its accepted
/// reconciliation. `first-open` has no catalog or cached facts; `reopen`
/// has both, as when Archeion starts with the last archive.
#[test]
#[ignore = "measurement; run in release with --ignored --nocapture"]
fn measures_time_to_usable_data() {
    use domain::operation_targets::ArchiveTargets;
    use std::time::{Duration, Instant};

    fn usable(root: &Path) -> (Duration, usize) {
        let started = Instant::now();
        ArchiveTargets::open(root).unwrap();
        let catalog = BookCatalog::open(root).unwrap();
        let since = catalog.generation().unwrap();
        let scan = catalog.scan(&AtomicBool::new(false)).unwrap();
        let books = catalog.publish(since, scan, 0).unwrap().present.len();
        (started.elapsed(), books)
    }

    for count in [50_usize, 500, 2_000] {
        let fixture = tempdir().unwrap();
        let root = fixture.path();
        for index in 0..count {
            write(
                &root.join(format!(
                    "Shelf-{:02}/Series-{:02}/Book-{index:04}.epub",
                    index % 20,
                    index % 7
                )),
                &epub(&format!("urn:book:{index}"), &format!("Book {index}")),
            );
        }
        let (mut first, mut reopen) = (Vec::new(), Vec::new());
        for _ in 0..5 {
            let _ = fs::remove_dir_all(root.join(".archeion-native"));
            let (elapsed, books) = usable(root);
            assert_eq!(books, count);
            first.push(elapsed);
            reopen.push(usable(root).0);
        }
        for (case, mut samples) in [("first-open", first), ("reopen", reopen)] {
            let raw: Vec<_> = samples.iter().map(Duration::as_micros).collect();
            samples.sort();
            println!(
                "usable data measurement: books={count} case={case} median_ms={:.1} min_ms={:.1} max_ms={:.1} samples_us={raw:?}",
                samples[2].as_secs_f64() * 1e3,
                samples[0].as_secs_f64() * 1e3,
                samples[4].as_secs_f64() * 1e3,
            );
        }
    }
}

/// Live refresh (ARC-013): from an external change to the reconciliation
/// that includes it. `notice` is the change until the watch wakes; `reconcile`
/// is the whole-archive reconciliation the host then runs, after gathering
/// changes for 250 ms.
#[test]
#[ignore = "measurement; run in release with --ignored --nocapture"]
fn measures_watched_change_to_reconciliation() {
    use domain::{archive_watch::ArchiveWatch, operation_targets::ArchiveTargets};
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    fn report(books: usize, case: &str, mut samples: Vec<Duration>) {
        let raw: Vec<_> = samples.iter().map(Duration::as_micros).collect();
        samples.sort();
        println!(
            "watched change measurement: books={books} case={case} median_ms={:.1} min_ms={:.1} max_ms={:.1} samples_us={raw:?}",
            samples[2].as_secs_f64() * 1e3,
            samples[0].as_secs_f64() * 1e3,
            samples[4].as_secs_f64() * 1e3,
        );
    }

    for count in [50_usize, 500, 2_000] {
        let fixture = tempdir().unwrap();
        let root = fixture.path();
        for index in 0..count {
            write(
                &root.join(format!(
                    "Shelf-{:02}/Series-{:02}/Book-{index:04}.epub",
                    index % 20,
                    index % 7
                )),
                &epub(&format!("urn:book:{index}"), &format!("Book {index}")),
            );
        }
        let catalog = BookCatalog::open(root).unwrap();
        reconcile(&catalog);
        let (wakes, woken) = mpsc::channel();
        let watch = ArchiveWatch::start(&ArchiveTargets::open(root).unwrap(), move || {
            let _ = wakes.send(());
        })
        .unwrap();
        let (mut notice, mut whole, mut moved) = (Vec::new(), Vec::new(), Vec::new());
        for sample in 0..5 {
            let added = root.join(format!("Shelf-00/Added-{sample}.epub"));
            let started = Instant::now();
            write(&added, &epub(&format!("urn:added:{sample}"), "Added"));
            woken.recv_timeout(Duration::from_secs(10)).unwrap();
            notice.push(started.elapsed());
            while woken.recv_timeout(Duration::from_millis(250)).is_ok() {}
            assert!(watch.take().changed);
            let started = Instant::now();
            let result = reconcile(&catalog);
            whole.push(started.elapsed());
            assert_eq!(result.present.len(), count + sample + 1);

            fs::rename(&added, root.join(format!("Shelf-01/Added-{sample}.epub"))).unwrap();
            woken.recv_timeout(Duration::from_secs(10)).unwrap();
            while woken.recv_timeout(Duration::from_millis(250)).is_ok() {}
            assert!(watch.take().changed);
            let started = Instant::now();
            let result = reconcile(&catalog);
            moved.push(started.elapsed());
            assert!(result.absent.is_empty());
        }
        report(count, "notice", notice);
        report(count, "reconcile-added", whole);
        report(count, "reconcile-moved", moved);
    }
}

/// Two openers of a new archive race to create its metadata directory: both
/// must open the one that wins (the Library can prepare an archive while
/// retired work for it is still starting).
#[test]
fn concurrent_first_opens_of_an_archive_all_succeed() {
    for _ in 0..50 {
        let fixture = tempdir().unwrap();
        let root = fixture.path().to_path_buf();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let openers: Vec<_> = (0..4)
            .map(|_| {
                let (root, barrier) = (root.clone(), std::sync::Arc::clone(&barrier));
                std::thread::spawn(move || {
                    barrier.wait();
                    BookCatalog::open(&root).map(|catalog| catalog.generation().is_ok())
                })
            })
            .collect();
        for opener in openers {
            let result = opener.join().unwrap();
            assert!(matches!(result, Ok(true)), "{result:?}");
        }
        // Losing initializers leave no stage behind.
        for directory in [root.clone(), root.join(".archeion-native")] {
            for entry in fs::read_dir(&directory).unwrap() {
                let name = entry.unwrap().file_name();
                assert!(
                    !name.to_string_lossy().ends_with(".initializing"),
                    "{name:?} left in {directory:?}"
                );
            }
        }
    }
}

#[test]
fn the_last_accepted_snapshot_restores_topology_membership_and_availability() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let cancel = AtomicBool::new(false);
    write(&root.join("Shelf/One.epub"), &epub("urn:one", "One"));
    write(&root.join("Missing.epub"), &epub("urn:missing", "Missing"));
    fs::create_dir(root.join("Empty")).unwrap();
    let catalog = BookCatalog::open(root).unwrap();
    assert!(catalog.restore_snapshot().unwrap().is_none());
    let first = reconcile(&catalog);
    let ids = present(&first);
    fs::remove_file(root.join("Missing.epub")).unwrap();
    let accepted = reconcile(&catalog);
    catalog.save_snapshot(&accepted, &cancel).unwrap();

    // Startup without scanning reports the last accepted state, not a
    // mixture of that state and the changed filesystem.
    fs::remove_dir(root.join("Empty")).unwrap();
    write(&root.join("New.epub"), &epub("urn:new", "New"));
    let restored = BookCatalog::open(root)
        .unwrap()
        .restore_snapshot()
        .unwrap()
        .unwrap();
    assert!(restored.is_restored());
    assert_eq!(
        present(&restored),
        BTreeMap::from([("Shelf/One.epub".into(), ids["Shelf/One.epub"].clone())])
    );
    assert_eq!(
        absent(&restored),
        vec![(
            ids["Missing.epub"].clone(),
            "Missing.epub".into(),
            Absence::Missing
        )]
    );
    assert_eq!(
        restored.scan.folders,
        [PathBuf::from("Empty"), PathBuf::from("Shelf")]
    );
    let domain::archive_scan::Inspection::Metadata(metadata) = &restored.scan.books[0].inspection
    else {
        panic!("the saved source metadata must be usable");
    };
    assert_eq!(metadata.title.as_deref(), Some("One"));
}

#[test]
fn an_invalid_or_wrong_scope_snapshot_never_restores_as_an_empty_library() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let cancel = AtomicBool::new(false);
    let first_root = root.join("First");
    let other_root = root.join("Other");
    write(&first_root.join("One.epub"), &epub("urn:one", "One"));
    fs::create_dir(&other_root).unwrap();
    let catalog = BookCatalog::open(&first_root).unwrap();
    let accepted = reconcile(&catalog);
    catalog.save_snapshot(&accepted, &cancel).unwrap();
    let name = ".archeion-native/cache/library.snapshot";
    let saved = fs::read(first_root.join(name)).unwrap();
    let other = BookCatalog::open(&other_root).unwrap();
    let empty = reconcile(&other);
    other.save_snapshot(&empty, &cancel).unwrap();
    assert!(
        other
            .restore_snapshot()
            .unwrap()
            .unwrap()
            .present
            .is_empty()
    );

    // Copying even a valid manifest to another physical archive is invalid.
    fs::write(other_root.join(name), &saved).unwrap();
    assert!(other.restore_snapshot().is_err());

    // An interrupted replacement must not replace the accepted manifest.
    let stage = first_root.join(format!("{name}.pending"));
    fs::write(&stage, b"interrupted").unwrap();
    assert_eq!(
        present(&catalog.restore_snapshot().unwrap().unwrap()),
        present(&accepted)
    );
    fs::create_dir(first_root.join("Empty")).unwrap();
    let changed = reconcile(&catalog);
    catalog.save_snapshot(&changed, &cancel).unwrap();
    assert!(!stage.exists());
    assert_eq!(
        catalog.restore_snapshot().unwrap().unwrap().scan.folders,
        [PathBuf::from("Empty")]
    );

    // An older, cancelled scan with the same catalog generation must not
    // overwrite the accepted folder topology.
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(catalog.save_snapshot(&accepted, &cancel).is_err());
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        catalog.restore_snapshot().unwrap().unwrap().scan.folders,
        [PathBuf::from("Empty")]
    );

    // Damage to either half must cause a fallback, not a definitive zero.
    fs::write(first_root.join(name), b"damaged").unwrap();
    assert!(catalog.restore_snapshot().is_err());
    catalog.save_snapshot(&changed, &cancel).unwrap();
    fs::write(
        first_root.join(".archeion-native/cache/sources.json"),
        b"damaged",
    )
    .unwrap();
    assert!(catalog.restore_snapshot().is_err());
    let repaired = reconcile(&catalog);
    catalog.save_snapshot(&repaired, &cancel).unwrap();
    assert_eq!(
        present(&catalog.restore_snapshot().unwrap().unwrap()),
        present(&accepted)
    );

    // A durable catalog change invalidates the previous manifest even when
    // no filesystem mutation has happened yet.
    catalog
        .expect_move(Path::new("One.epub"), Path::new("Moved.epub"))
        .unwrap();
    assert!(catalog.restore_snapshot().is_err());
}

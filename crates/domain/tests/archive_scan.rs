#![cfg(windows)]

use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, fs::symlink_file},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

use domain::{
    archive_scan::{
        ArchiveScan, CacheWarning, Inspection, IssueKind, MAX_FOLDER_DEPTH, MAX_INSPECTIONS,
        ScanError, scan,
    },
    archive_storage::ArchiveStorage,
    operation_targets::ArchiveTargets,
};
use tempfile::tempdir;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, SetFileAttributesW,
};

const EPUB: &[u8] = include_bytes!("fixtures/original.epub");

fn scan_root(root: &Path) -> Result<ArchiveScan, ScanError> {
    scan(
        &ArchiveTargets::open(root).unwrap(),
        &AtomicBool::new(false),
    )
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn paths<'a>(items: impl IntoIterator<Item = &'a PathBuf>) -> Vec<String> {
    items
        .into_iter()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect()
}

fn books(scan: &ArchiveScan) -> Vec<String> {
    paths(scan.books.iter().map(|book| &book.path))
}

fn issues(scan: &ArchiveScan) -> Vec<(String, IssueKind)> {
    scan.issues
        .iter()
        .map(|issue| (issue.path.to_string_lossy().replace('\\', "/"), issue.kind))
        .collect()
}

/// Every file's bytes under `root`, without following links, except the
/// derived cache that a scan refreshes.
fn contents(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let cache = root.join(".archeion-native").join("cache");
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                if entry.path() != cache {
                    pending.push(entry.path());
                }
            } else if kind.is_file() {
                found.insert(entry.path(), fs::read(entry.path()).unwrap());
            }
        }
    }
    found
}

fn junction(link: &Path, target: &Path) {
    assert!(
        Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "New-Item -ItemType Junction -Path $env:ARCHEION_TEST_LINK -Target $env:ARCHEION_TEST_TARGET -ErrorAction Stop | Out-Null",
            ])
            .env("ARCHEION_TEST_LINK", link)
            .env("ARCHEION_TEST_TARGET", target)
            .status()
            .unwrap()
            .success()
    );
}

fn icacls(path: &Path, arguments: &[&str]) {
    let output = Command::new("icacls")
        .arg(path)
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

fn set_attributes(path: &Path, attributes: u32) {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: The path is a live null-terminated UTF-16 buffer.
    assert_ne!(unsafe { SetFileAttributesW(path.as_ptr(), attributes) }, 0);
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

#[test]
fn discovers_nested_epubs_and_excludes_app_owned_areas() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    ArchiveStorage::open_or_initialize(root).unwrap();
    write(&root.join("Author/Series/Volume 01.EPUB"), EPUB);
    write(&root.join("Author/Series/Volume 02.Epub"), b"not a zip");
    write(&root.join("Author/Series/notes.txt"), b"notes");
    write(&root.join("Loose.epub"), EPUB);
    fs::create_dir_all(root.join("Empty/Inner")).unwrap();
    // Legacy and native app data, backups and an interrupted legacy import.
    write(&root.join(".archeion/backups/Old.epub"), EPUB);
    write(
        &root.join(".archeion-native/epub-operations/1/original.epub"),
        EPUB,
    );
    write(&root.join(".archeion-native.initializing/Stage.epub"), EPUB);
    write(&root.join("com.archeion.desktop/Data.epub"), EPUB);
    write(&root.join("Author/Volume 03.epub.tmp-import-12-34"), EPUB);
    let before = contents(root);

    let scan = scan_root(root).unwrap();

    assert_eq!(
        paths(&scan.folders),
        ["Author", "Author/Series", "Empty", "Empty/Inner"]
    );
    assert_eq!(
        books(&scan),
        [
            "Author/Series/Volume 01.EPUB",
            "Author/Series/Volume 02.Epub",
            "Loose.epub"
        ]
    );
    assert!(scan.issues.is_empty());
    let Inspection::Metadata(metadata) = &scan.books[0].inspection else {
        panic!("{:?}", scan.books[0].inspection);
    };
    assert_eq!(metadata.title.as_deref(), Some("Original"));
    assert_eq!(metadata.identifier.as_deref(), Some("urn:archeion:c6"));
    assert!(matches!(scan.books[1].inspection, Inspection::Invalid(_)));
    assert!(matches!(scan.books[2].inspection, Inspection::Metadata(_)));
    assert_eq!(scan.books[0].bytes, EPUB.len() as u64);
    assert_eq!(scan.books[1].bytes, 9);
    assert!(scan.examined(Path::new("Author/Series/Missing.epub")));
    assert_eq!(contents(root), before);
}

/// An EPUB whose container document is a damaged deflate stream.
fn damaged_deflate_epub() -> Vec<u8> {
    use std::io::{Cursor, Write};
    use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer.start_file("mimetype", stored).unwrap();
    writer.write_all(b"application/epub+zip").unwrap();
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .start_file("META-INF/container.xml", deflated)
        .unwrap();
    writer.write_all(&[b' '; 4096]).unwrap();
    let mut bytes = writer.finish().unwrap().into_inner();
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let start = archive.by_index_raw(1).unwrap().data_start().unwrap();
    // A final block with the reserved block type 3.
    bytes[usize::try_from(start).unwrap()] = 0xFF;
    bytes
}

#[test]
fn damaged_content_is_invalid_not_unreadable() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Damaged.epub"), &damaged_deflate_epub());

    let scan = scan_root(root).unwrap();

    assert!(
        matches!(scan.books[0].inspection, Inspection::Invalid(_)),
        "{:?}",
        scan.books[0].inspection
    );
}

#[test]
fn an_empty_archive_is_a_complete_empty_result() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    ArchiveStorage::open_or_initialize(root).unwrap();

    let scan = scan_root(root).unwrap();

    assert!(scan.folders.is_empty() && scan.books.is_empty() && scan.issues.is_empty());
    assert!(scan.examined(Path::new("Book.epub")));
    assert_eq!(scan.work.inspected, 0);
}

#[test]
fn links_are_reported_and_never_followed() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().join("Archive");
    let outside = fixture.path().join("Outside");
    write(&outside.join("Elsewhere.epub"), EPUB);
    write(&root.join("Shelf/Book.epub"), EPUB);
    junction(&root.join("Shelf/Linked"), &outside);
    junction(&root.join("Loop"), &root);
    let symlinked = match symlink_file(outside.join("Elsewhere.epub"), root.join("Link.epub")) {
        Ok(()) => true,
        Err(error) if error.raw_os_error() == Some(1314) => {
            eprintln!("Symlink creation is unavailable to this Windows user");
            false
        }
        Err(error) => panic!("symlink creation failed: {error}"),
    };

    let scan = scan_root(&root).unwrap();

    assert_eq!(books(&scan), ["Shelf/Book.epub"]);
    assert_eq!(paths(&scan.folders), ["Loop", "Shelf", "Shelf/Linked"]);
    let mut expected = vec![
        ("Loop".to_owned(), IssueKind::Link),
        ("Shelf/Linked".to_owned(), IssueKind::Link),
    ];
    if symlinked {
        expected.insert(0, ("Link.epub".to_owned(), IssueKind::Link));
    }
    assert_eq!(issues(&scan), expected);
    // A link is not archive content, so nothing behind it can be missing.
    assert!(scan.examined(Path::new("Shelf/Linked/Elsewhere.epub")));
    assert_eq!(fs::read(outside.join("Elsewhere.epub")).unwrap(), EPUB);
}

#[test]
fn an_unreadable_folder_or_file_leaves_a_partial_result() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    write(&root.join("Open/Readable.epub"), EPUB);
    write(&root.join("Closed/Hidden.epub"), EPUB);
    write(&root.join("Closed/Inner/Deeper.epub"), EPUB);
    write(&root.join("Held.epub"), EPUB);
    let _denied = DeniedListing::new(&root.join("Closed"));
    let _held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.join("Held.epub"))
        .unwrap();

    let scan = scan_root(root).unwrap();

    assert_eq!(paths(&scan.folders), ["Closed", "Open"]);
    assert_eq!(books(&scan), ["Held.epub", "Open/Readable.epub"]);
    assert!(matches!(
        scan.books[0].inspection,
        Inspection::Unreadable(_)
    ));
    assert_eq!(
        issues(&scan),
        [(
            "Closed".to_owned(),
            IssueKind::Unreadable(ErrorKind::PermissionDenied)
        )]
    );
    assert!(!scan.examined(Path::new("Closed/Hidden.epub")));
    assert!(!scan.examined(Path::new("Closed/Inner/Deeper.epub")));
    // Windows names compare case-insensitively.
    assert!(!scan.examined(Path::new("CLOSED/hidden.epub")));
    assert!(scan.examined(Path::new("Open/Gone.epub")));
}

#[test]
fn unsupported_names_and_protected_system_folders_are_not_listed_as_books() {
    let fixture = tempdir().unwrap();
    // Verbatim paths create names that ordinary Windows paths cannot reach.
    let root = fixture.path().canonicalize().unwrap();
    write(&root.join("CON.epub"), EPUB);
    write(&root.join("Trailing./Inside.epub"), EPUB);
    write(&root.join("$RECYCLE.BIN/S-1-5-21/$R1.epub"), EPUB);
    write(&root.join("Hidden only/Kept.epub"), EPUB);
    write(&root.join("Hidden only/Protected/Also kept.epub"), EPUB);
    set_attributes(
        &root.join("$RECYCLE.BIN"),
        FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM,
    );
    set_attributes(&root.join("Hidden only"), FILE_ATTRIBUTE_HIDDEN);
    // Only a volume root holds protected system folders; deeper ones are the user's.
    set_attributes(
        &root.join("Hidden only/Protected"),
        FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM,
    );

    let scan = scan_root(&root).unwrap();

    assert_eq!(
        books(&scan),
        [
            "Hidden only/Kept.epub",
            "Hidden only/Protected/Also kept.epub"
        ]
    );
    assert_eq!(
        paths(&scan.folders),
        ["Hidden only", "Hidden only/Protected", "Trailing."]
    );
    assert_eq!(
        issues(&scan),
        [
            ("CON.epub".to_owned(), IssueKind::Unsupported),
            ("Trailing.".to_owned(), IssueKind::Unsupported),
        ]
    );
    assert!(!scan.examined(Path::new("Trailing./Inside.epub")));
    assert!(!scan.examined(Path::new("CON.epub")));
}

#[test]
fn folders_beyond_the_depth_limit_are_reported_unexamined() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let mut deepest_listed = PathBuf::new();
    for _ in 0..MAX_FOLDER_DEPTH {
        deepest_listed.push("d");
    }
    write(&root.join(&deepest_listed).join("Deep.epub"), EPUB);
    write(&root.join(&deepest_listed).join("d/Too deep.epub"), EPUB);

    let scan = scan_root(&root).unwrap();

    assert_eq!(scan.folders.len(), MAX_FOLDER_DEPTH + 1);
    assert_eq!(
        books(&scan),
        [paths([&deepest_listed.join("Deep.epub")])[0].clone()]
    );
    let too_deep = deepest_listed.join("d");
    assert_eq!(
        issues(&scan),
        [(paths([&too_deep])[0].clone(), IssueKind::TooDeep)]
    );
    assert!(!scan.examined(&too_deep.join("Too deep.epub")));
}

#[test]
fn a_missing_or_replaced_root_is_unavailable_not_empty() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().join("Archive");
    write(&root.join("Book.epub"), EPUB);
    let archive = ArchiveTargets::open(&root).unwrap();
    let cancel = AtomicBool::new(false);

    fs::rename(&root, fixture.path().join("Moved")).unwrap();
    assert!(matches!(
        scan(&archive, &cancel),
        Err(ScanError::Unavailable(error)) if error.kind() == ErrorKind::NotFound
    ));
    // Same path, different directory: the selection no longer applies.
    fs::create_dir(&root).unwrap();
    assert!(matches!(
        scan(&archive, &cancel),
        Err(ScanError::Unavailable(_))
    ));
    assert_eq!(
        fs::read(fixture.path().join("Moved/Book.epub")).unwrap(),
        EPUB
    );
}

#[test]
fn a_cancelled_scan_returns_no_result_and_changes_nothing() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    for index in 0..8 {
        write(&root.join(format!("Shelf {index}/Book.epub")), EPUB);
    }
    let before = contents(root);

    let cancelled = scan(&ArchiveTargets::open(root).unwrap(), &AtomicBool::new(true));

    assert!(matches!(cancelled, Err(ScanError::Cancelled)));
    assert_eq!(contents(root), before);
    assert!(!root.join(".archeion-native").exists());
}

#[test]
fn inspection_runs_on_a_bounded_number_of_files() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    for index in 0..40 {
        write(
            &root.join(format!("Shelf {}/Book {index:02}.epub", index % 3)),
            EPUB,
        );
    }

    let scan = scan_root(root).unwrap();

    assert_eq!(scan.books.len(), 40);
    assert!(
        scan.books
            .iter()
            .all(|book| matches!(book.inspection, Inspection::Metadata(_)))
    );
    assert_eq!(scan.work.inspected, 40);
    // Each inspection holds the only open handle to its EPUB.
    assert!((1..=MAX_INSPECTIONS).contains(&scan.work.peak_inspections));
}

fn cache_file(root: &Path) -> PathBuf {
    root.join(".archeion-native/cache/sources.json")
}

/// Each book's path, facts and file key, for comparing two scans.
fn facts(scan: &ArchiveScan) -> Vec<String> {
    scan.books
        .iter()
        .map(|book| {
            format!(
                "{} {} {} {:?} {:?}",
                book.path.display(),
                book.bytes,
                book.modified,
                book.file,
                book.inspection
            )
        })
        .collect()
}

#[test]
fn unchanged_epubs_reuse_cached_facts_without_being_opened() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    ArchiveStorage::open_or_initialize(root).unwrap();
    write(&root.join("Shelf/Book.epub"), EPUB);
    write(&root.join("Shelf/Damaged.epub"), b"not a zip");
    write(&root.join("Loose.epub"), EPUB);

    let cold = scan_root(root).unwrap();
    assert_eq!((cold.work.inspected, cold.work.reused), (3, 0));
    assert!(cold.cache_warnings.is_empty(), "{:?}", cold.cache_warnings);
    let saved = fs::metadata(cache_file(root)).unwrap().modified().unwrap();

    // An EPUB that cannot be opened now proves the warm scan did not open it.
    let _held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.join("Shelf/Book.epub"))
        .unwrap();
    let warm = scan_root(root).unwrap();

    assert_eq!((warm.work.inspected, warm.work.reused), (0, 3));
    assert!(warm.cache_warnings.is_empty(), "{:?}", warm.cache_warnings);
    // Facts, diagnoses and file keys are those of the inspection.
    assert_eq!(facts(&warm), facts(&cold));
    assert!(matches!(warm.books[2].inspection, Inspection::Invalid(_)));
    // An unchanged result is not written again.
    assert_eq!(
        fs::metadata(cache_file(root)).unwrap().modified().unwrap(),
        saved
    );
}

#[test]
fn a_changed_or_replaced_epub_is_inspected_again() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    ArchiveStorage::open_or_initialize(root).unwrap();
    for name in ["Edited", "Kept", "Touched", "Recopied", "Same"] {
        write(&root.join(format!("{name}.epub")), EPUB);
    }
    write(&root.join("Repaired.epub"), b"not a zip");
    let cold = scan_root(root).unwrap();
    let key = |scan: &ArchiveScan, name: &str| {
        scan.books
            .iter()
            .find(|book| book.path == Path::new(name))
            .map(|book| (book.file, book.modified))
            .unwrap()
    };
    let (recopied_key, recopied_time) = key(&cold, "Recopied.epub");

    // Same size, other bytes: a damaged copy of the fixture.
    let mut edited = EPUB.to_vec();
    let last = edited.len() - 1;
    edited[last] ^= 0xff;
    fs::write(root.join("Edited.epub"), &edited).unwrap();
    // Only the write time moves.
    fs::OpenOptions::new()
        .write(true)
        .open(root.join("Touched.epub"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
        .unwrap();
    // A new file with the same name, size and write time.
    fs::remove_file(root.join("Recopied.epub")).unwrap();
    write(&root.join("Recopied.epub"), EPUB);
    let recopied = fs::OpenOptions::new()
        .write(true)
        .open(root.join("Recopied.epub"))
        .unwrap();
    recopied
        .set_modified(
            std::time::UNIX_EPOCH
                + std::time::Duration::from_nanos(
                    u64::try_from(recopied_time - 116_444_736_000_000_000).unwrap() * 100,
                ),
        )
        .unwrap();
    drop(recopied);
    write(&root.join("Repaired.epub"), EPUB);
    write(&root.join("Added.epub"), EPUB);
    fs::remove_file(root.join("Same.epub")).unwrap();
    write(&root.join("Shelf/Same.epub"), EPUB);

    let warm = scan_root(root).unwrap();

    assert_eq!(
        books(&warm),
        [
            "Added.epub",
            "Edited.epub",
            "Kept.epub",
            "Recopied.epub",
            "Repaired.epub",
            "Shelf/Same.epub",
            "Touched.epub"
        ]
    );
    // Only Kept.epub is unchanged at its path.
    assert_eq!((warm.work.inspected, warm.work.reused), (6, 1));
    assert!(matches!(warm.books[1].inspection, Inspection::Invalid(_)));
    assert!(matches!(warm.books[4].inspection, Inspection::Metadata(_)));
    let (key_now, time_now) = key(&warm, "Recopied.epub");
    assert_eq!(time_now, recopied_time);
    if recopied_key.is_some() {
        assert_ne!(key_now, recopied_key);
    }
    // The refreshed cache now serves every book.
    let again = scan_root(root).unwrap();
    assert_eq!((again.work.inspected, again.work.reused), (0, 7));
    assert_eq!(facts(&again), facts(&warm));
}

#[test]
fn unreadable_epubs_are_not_cached() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    ArchiveStorage::open_or_initialize(root).unwrap();
    for name in ["Held", "Locked", "Open"] {
        write(&root.join(format!("{name}.epub")), EPUB);
    }
    // One EPUB cannot be opened; another opens but its bytes cannot be read.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.join("Held.epub"))
        .unwrap();
    let locked = fs::File::open(root.join("Locked.epub")).unwrap();
    locked.lock().unwrap();
    let first = scan_root(root).unwrap();
    drop((held, locked));
    for book in &first.books[..2] {
        assert!(
            matches!(book.inspection, Inspection::Unreadable(_)),
            "{:?}",
            book.inspection
        );
    }

    let second = scan_root(root).unwrap();

    assert_eq!((second.work.inspected, second.work.reused), (2, 1));
    assert!(
        second
            .books
            .iter()
            .all(|book| matches!(book.inspection, Inspection::Metadata(_)))
    );
}

#[test]
fn a_damaged_or_foreign_cache_is_discarded_and_rebuilt() {
    let duplicated = |saved: Vec<u8>| {
        let mut stored: serde_json::Value = serde_json::from_slice(&saved).unwrap();
        let sources = stored["sources"].as_array_mut().unwrap();
        sources.push(sources[0].clone());
        serde_json::to_vec(&stored).unwrap()
    };
    let replaced = |bytes: &'static [u8]| move |_: Vec<u8>| bytes.to_vec();
    let damages: [&dyn Fn(Vec<u8>) -> Vec<u8>; 5] = [
        &replaced(b"{ not json"),
        &replaced(br#"{"version":99,"inspection":1,"sources":[]}"#),
        &replaced(br#"{"version":1,"inspection":0,"sources":[]}"#),
        &replaced(br#"{"version":1,"inspection":1,"sources":[{"path":"Book.epub"}]}"#),
        &duplicated,
    ];
    for damage in damages {
        let fixture = tempdir().unwrap();
        let root = fixture.path();
        ArchiveStorage::open_or_initialize(root).unwrap();
        write(&root.join("Book.epub"), EPUB);
        let cold = scan_root(root).unwrap();
        fs::write(
            cache_file(root),
            damage(fs::read(cache_file(root)).unwrap()),
        )
        .unwrap();

        let rebuilt = scan_root(root).unwrap();

        assert_eq!((rebuilt.work.inspected, rebuilt.work.reused), (1, 0));
        assert!(
            matches!(
                rebuilt.cache_warnings.as_slice(),
                [CacheWarning::Discarded(error)] if error.kind() == ErrorKind::InvalidData
            ),
            "{:?}",
            rebuilt.cache_warnings
        );
        assert_eq!(facts(&rebuilt), facts(&cold));
        let warm = scan_root(root).unwrap();
        assert_eq!((warm.work.inspected, warm.work.reused), (0, 1));
        assert!(warm.cache_warnings.is_empty());
    }
}

#[test]
fn a_cache_that_cannot_be_saved_leaves_a_complete_result() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    ArchiveStorage::open_or_initialize(root).unwrap();
    write(&root.join("Book.epub"), EPUB);
    fs::create_dir_all(root.join(".archeion-native/cache")).unwrap();
    let cache = root.join(".archeion-native/cache");
    icacls(&cache, &["/deny", "*S-1-1-0:(WD,AD)"]);
    let scanned = scan_root(root);
    let again = scan_root(root);
    icacls(&cache, &["/remove:d", "*S-1-1-0"]);

    for scan in [scanned.unwrap(), again.unwrap()] {
        assert_eq!(books(&scan), ["Book.epub"]);
        assert!(matches!(scan.books[0].inspection, Inspection::Metadata(_)));
        assert_eq!(scan.work.inspected, 1);
        assert!(
            matches!(
                scan.cache_warnings.as_slice(),
                [CacheWarning::NotSaved(error)] if error.kind() == ErrorKind::PermissionDenied
            ),
            "{:?}",
            scan.cache_warnings
        );
    }
    assert!(!cache_file(root).exists());
}

#[test]
fn an_abandoned_cache_stage_does_not_block_saving() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    ArchiveStorage::open_or_initialize(root).unwrap();
    write(&root.join("Book.epub"), EPUB);
    let stage = root.join(".archeion-native/cache/sources.json.pending");
    write(&stage, b"left by a writer that stopped");

    let scan = scan_root(root).unwrap();

    assert!(scan.cache_warnings.is_empty(), "{:?}", scan.cache_warnings);
    assert!(!stage.exists());
    assert_eq!(scan_root(root).unwrap().work.reused, 1);
}

/// Development measurement of complete scans with and without cached facts,
/// and of cancellation. Run with
/// `cargo test --locked --release -p domain --test archive_scan measures_scan_workloads -- --ignored --nocapture`.
#[test]
#[ignore = "development-only scan measurement"]
fn measures_scan_workloads() {
    use std::{
        sync::atomic::Ordering,
        thread,
        time::{Duration, Instant},
    };

    fn report(books: usize, case: &str, mut runs: Vec<(Duration, String)>) {
        let samples: Vec<_> = runs.iter().map(|(time, _)| time.as_micros()).collect();
        runs.sort_by_key(|(time, _)| *time);
        let (median, work) = &runs[runs.len() / 2];
        println!(
            "scan measurement: books={books} case={case} runs={} median_ms={:.1} min_ms={:.1} max_ms={:.1} samples_us={samples:?} {work}",
            runs.len(),
            median.as_secs_f64() * 1e3,
            runs[0].0.as_secs_f64() * 1e3,
            runs[runs.len() - 1].0.as_secs_f64() * 1e3,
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
                EPUB,
            );
        }
        ArchiveStorage::open_or_initialize(root).unwrap();
        let archive = ArchiveTargets::open(root).unwrap();
        // The source cache is removed before each run, so every scan inspects
        // every EPUB and saves a new cache. The fixture was just written, so
        // the system file cache is warm.
        for cached in [false, true] {
            let mut runs = Vec::new();
            for _ in 0..5 {
                if !cached {
                    match fs::remove_file(cache_file(root)) {
                        Err(error) if error.kind() != ErrorKind::NotFound => panic!("{error}"),
                        _ => {}
                    }
                }
                let started = Instant::now();
                let scan = scan(&archive, &AtomicBool::new(false)).unwrap();
                let elapsed = started.elapsed();
                assert_eq!(scan.books.len(), count);
                assert!(scan.cache_warnings.is_empty());
                assert_eq!(scan.work.reused, if cached { count } else { 0 });
                runs.push((
                    elapsed,
                    format!(
                        "inspected={} reused={} peak_inspections={} folders={} cache_bytes={}",
                        scan.work.inspected,
                        scan.work.reused,
                        scan.work.peak_inspections,
                        scan.folders.len(),
                        fs::metadata(cache_file(root)).unwrap().len()
                    ),
                ));
            }
            report(count, if cached { "cached" } else { "uncached" }, runs);
        }
        let mut runs = Vec::new();
        for _ in 0..5 {
            let cancel = AtomicBool::new(false);
            let outcome = thread::scope(|scope| {
                let canceller = scope.spawn(|| {
                    thread::sleep(Duration::from_millis(5));
                    cancel.store(true, Ordering::Release);
                    Instant::now()
                });
                let result = scan(&archive, &cancel);
                let returned = Instant::now();
                (
                    result,
                    returned.saturating_duration_since(canceller.join().unwrap()),
                )
            });
            let (result, latency) = outcome;
            runs.push((
                latency,
                format!("cancelled={}", matches!(result, Err(ScanError::Cancelled))),
            ));
        }
        report(count, "cancel-after-5ms", runs);
    }
}

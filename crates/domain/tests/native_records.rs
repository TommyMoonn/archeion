#![cfg(windows)]

use std::{
    env, fs,
    io::ErrorKind,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    sync::Arc,
    thread,
};

use domain::{
    UnsupportedSchemaVersion,
    durable_commit::StaleRevision,
    operation_targets::ChangedTarget,
    preferences::{Installation, PreferenceChange, PreferencesStore},
    reading_records::{
        BookLayout, BookProgress, ReadingRecord, ReadingRecords, ReadingSession, ReadingStatus,
    },
};
use epub::{
    Publication,
    location::{
        Address, Boundary, Endpoint, Location, RecoveryContext, Resolution, TextProjection,
        VerifiedPoint,
    },
};
use tempfile::tempdir;
use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};

#[test]
fn reading_position_and_open_time_survive_independent_edits_and_archive_move() {
    let fixture = tempdir().unwrap();
    let archive = fixture.path().join("original");
    fs::create_dir(&archive).unwrap();
    let mut publication = fixture_book(&archive);
    fs::write(archive.join("other.epub"), ORIGINAL).unwrap();
    let original = ReadingRecords::open(&archive).unwrap();
    let other_handle = ReadingRecords::open(&archive).unwrap();
    let book = "archive book/identity";
    assert!(original.read(book).unwrap().is_none());
    let early_point = point(&mut publication, book, 16);
    let position = point(&mut publication, book, 9);
    let first = ready(&original, book);
    let second = ready(&other_handle, book);
    let (mut other_publication, other_opening) = original
        .open_managed("other book", Path::new("other.epub"))
        .unwrap();
    let other_book = other_opening
        .ready(&point(&mut other_publication, "other book", 0))
        .unwrap();
    let older = first.accept_position(&early_point, None).unwrap();
    let newer = second
        .accept_position(&position, Some(BookProgress::try_from(3400).unwrap()))
        .unwrap();
    first.record_opened(2026).unwrap();
    second.record_opened(2025).unwrap();
    first.set_layout(BookLayout::Publisher).unwrap();
    other_book.record_opened(73).unwrap();
    assert!(other_book.accept_position(&position, None).is_err());
    drop((first, second, other_book));
    drop((original, other_handle, publication, other_publication));
    thread::spawn(move || newer.commit().unwrap())
        .join()
        .unwrap();
    let stale = thread::spawn(move || older.commit().unwrap_err())
        .join()
        .unwrap();
    assert!(stale.get_ref().unwrap().is::<StaleRevision>());

    let moved = fixture.path().join("moved");
    fs::rename(&archive, &moved).unwrap();
    let reopened = ReadingRecords::open(&moved).unwrap();
    let actual = reopened.read(book).unwrap().unwrap();
    assert_eq!(actual.last_opened_at_ms, Some(2026));
    assert_eq!(actual.position.as_ref(), Some(position.location()));
    assert_eq!(actual.progress.unwrap().basis_points(), 3400);
    assert_eq!(actual.layout, BookLayout::Publisher);
    assert!(!actual.has_unsettled_position());
    let mut publication = Publication::open(&moved.join("book.epub")).unwrap();
    assert!(matches!(
        resolve_saved(&actual.position.unwrap(), &mut publication, book),
        Resolution::Valid(restored) if &restored == position.location()
    ));
    let other = reopened.read("other book").unwrap().unwrap();
    assert_eq!(other.last_opened_at_ms, Some(73));
    assert!(other.position.is_none());
    assert_eq!(other.layout, BookLayout::Archeion);
    assert_eq!(fs::read(moved.join("book.epub")).unwrap(), ORIGINAL);
}

#[test]
fn reading_record_retains_a_large_prior_location_for_recovery() {
    let fixture = tempdir().unwrap();
    let mut publication = fixture_book(fixture.path());
    let store = ReadingRecords::open(fixture.path()).unwrap();
    let original = raw_point(&mut publication, "large point", 9);
    let Address::Point(mut endpoint) = original.address().clone() else {
        panic!("expected fixture point");
    };
    endpoint.document.resource_id = "x".repeat(1024 * 1024 + 1);
    let position = Location::new(
        original.publication(),
        original.source_revision(),
        Address::Point(endpoint),
        original.context().clone(),
    )
    .unwrap();
    ready(&store, "large point").record_opened(1).unwrap();
    let path = reading_file(fixture.path());
    let previous = serde_json::to_vec(&serde_json::json!({
        "version": 2,
        "data": {
            "book_id": "large point",
            "last_opened_at_ms": 1,
            "position": serde_json::from_slice::<serde_json::Value>(&position.encode().unwrap()).unwrap()
        },
        "revisions": { "last_opened": 1, "position": 1 }
    })).unwrap();
    fs::write(&path, &previous).unwrap();
    assert!(matches!(
        resolve_saved(&position, &mut publication, "large point"),
        Resolution::Invalid
    ));
    assert!(
        VerifiedPoint::verify(position.clone(), &mut publication, |_, _, _| {
            panic!("an unknown resource must be rejected before projection")
        })
        .is_err()
    );
    assert_eq!(
        store.read("large point").unwrap().unwrap().position,
        Some(position)
    );
    assert_eq!(fs::read(path).unwrap(), previous);
}

#[test]
fn reading_record_rejects_blank_book_identity_before_creating_a_record() {
    let fixture = tempdir().unwrap();
    fixture_book(fixture.path());
    let store = ReadingRecords::open(fixture.path()).unwrap();
    assert!(matches!(
        store.open_managed(" \u{2003}", Path::new("book.epub")),
        Err(error) if error.kind() == ErrorKind::InvalidData
    ));
    let directory = fixture.path().join(".archeion-native/records");
    assert!(!fs::read_dir(directory).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("reading-")
    }));
}

const ORIGINAL: &[u8] = include_bytes!("fixtures/original.epub");
const REPLACEMENT: &[u8] = include_bytes!("fixtures/replacement.epub");
const CHAPTER: &str = "Archeion test publication.";

fn fixture_book(root: &Path) -> Publication {
    let path = root.join("book.epub");
    fs::write(&path, ORIGINAL).unwrap();
    Publication::open(&path).unwrap()
}

fn ready(store: &ReadingRecords, book: &str) -> Arc<ReadingSession> {
    let (mut publication, opening) = store.open_managed(book, Path::new("book.epub")).unwrap();
    opening.ready(&point(&mut publication, book, 0)).unwrap()
}

fn point(publication: &mut Publication, book: &str, scalar: u32) -> VerifiedPoint {
    let location = raw_point(publication, book, scalar);
    VerifiedPoint::verify(location, publication, |_, _, _| {
        TextProjection::from_blocks([CHAPTER])
    })
    .unwrap()
}

fn raw_point(publication: &mut Publication, book: &str, scalar: u32) -> Location {
    Location::new(
        book,
        publication.source_revision().unwrap(),
        Address::Point(Endpoint {
            document: publication.spine_document(0).unwrap(),
            text_revision: TextProjection::from_blocks([CHAPTER]).unwrap().revision(),
            boundary: Boundary::Text(scalar),
        }),
        RecoveryContext::default(),
    )
    .unwrap()
}

fn resolve_saved(position: &Location, publication: &mut Publication, book: &str) -> Resolution {
    position.resolve(publication, Some(book), None, |publication, document, _| {
        let bytes = publication.read_resource(&document.resource_id)?;
        let xhtml = std::str::from_utf8(&bytes)?;
        let text = xhtml
            .split_once("<p>")
            .unwrap()
            .1
            .split_once("</p>")
            .unwrap()
            .0;
        assert_eq!(text, CHAPTER);
        TextProjection::from_blocks([text])
    })
}

#[test]
fn managed_scope_and_exact_source_evidence_guard_position_writes() {
    let fixture = tempdir().unwrap();
    let archive = fixture.path().join("archive");
    let other_archive = fixture.path().join("other");
    fs::create_dir(&archive).unwrap();
    fs::create_dir(&other_archive).unwrap();
    let mut publication = fixture_book(&archive);
    let temporary = fixture_book(&other_archive);
    let store = ReadingRecords::open(&archive).unwrap();
    let other_store = ReadingRecords::open(&other_archive).unwrap();
    let book = "same-archive-local-id";
    let baseline = point(&mut publication, book, 9);
    let this_reader = ready(&store, book);
    this_reader
        .accept_position(&baseline, None)
        .unwrap()
        .commit()
        .unwrap();
    let record_file = reading_file(&archive);
    let previous = fs::read(&record_file).unwrap();

    let invalid_boundary = raw_point(&mut publication, book, 99_999);
    assert!(
        VerifiedPoint::verify(invalid_boundary, &mut publication, |_, _, _| {
            TextProjection::from_blocks([CHAPTER])
        })
        .is_err()
    );
    assert_eq!(fs::read(&record_file).unwrap(), previous);
    assert!(!store.read(book).unwrap().unwrap().has_unsettled_position());

    // Opening and closing a source without an accepted position makes no edit.
    let opening = store.open_managed(book, Path::new("book.epub")).unwrap();
    drop(opening);
    fs::write(archive.join("broken.epub"), b"not an EPUB").unwrap();
    assert!(store.open_managed(book, Path::new("broken.epub")).is_err());
    let (_, wrong_scope) = store
        .open_managed("another-book", Path::new("book.epub"))
        .unwrap();
    assert!(wrong_scope.ready(&baseline).is_err());
    // A temporary source cannot use its absolute path or escape a managed root.
    for outside in [
        other_archive.join("book.epub"),
        PathBuf::from("../other/book.epub"),
    ] {
        assert!(store.open_managed(book, &outside).is_err());
    }
    drop(temporary);
    let foreign = ready(&other_store, book);
    foreign.record_opened(88).unwrap();
    foreign.set_layout(BookLayout::Publisher).unwrap();
    assert_eq!(fs::read(&record_file).unwrap(), previous);
    assert!(BookProgress::try_from(10_001).is_err());

    let moved_to = archive.join("old.epub");
    let path = archive.join("book.epub");
    let next = point(&mut publication, book, 17);
    let accepted = this_reader.accept_position(&next, None).unwrap();
    drop(publication);
    fs::rename(&path, &moved_to).unwrap();
    fs::write(&path, REPLACEMENT).unwrap();
    assert!(
        accepted
            .commit()
            .unwrap_err()
            .get_ref()
            .unwrap()
            .is::<ChangedTarget>()
    );
    assert!(this_reader.set_layout(BookLayout::Publisher).is_err());
    assert!(this_reader.record_opened(99).is_err());
    assert!(this_reader.accept_position(&next, None).is_err());
    drop((accepted, this_reader, store));

    let mut replacement = Publication::open(&path).unwrap();
    let reopened = ReadingRecords::open(&archive).unwrap();
    let opened = ready(&reopened, book);
    let active = reopened.read(book).unwrap().unwrap();
    assert!(active.has_unsettled_position());
    let saved = active.position.unwrap();
    assert_eq!(&saved, baseline.location());
    assert!(
        opened
            .accept_position(&baseline, None)
            .unwrap_err()
            .get_ref()
            .unwrap()
            .is::<ChangedTarget>()
    );
    assert!(matches!(
        resolve_saved(&saved, &mut replacement, book),
        Resolution::Unresolved
    ));
    assert_eq!(active.layout, BookLayout::Archeion);
    assert!(active.last_opened_at_ms.is_none());
    assert_eq!(fs::read(path).unwrap(), REPLACEMENT);
    assert_eq!(fs::read(moved_to).unwrap(), ORIGINAL);
    assert_eq!(
        other_store.read(book).unwrap().unwrap().last_opened_at_ms,
        Some(88)
    );
}

#[test]
fn failed_position_publication_can_retry_with_the_same_acceptance() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let mut publication = fixture_book(root);
    let store = ReadingRecords::open(root).unwrap();
    let reader = ready(&store, "book");
    let baseline = point(&mut publication, "book", 9);
    let last = point(&mut publication, "book", 0);
    reader
        .accept_position(&baseline, None)
        .unwrap()
        .commit()
        .unwrap();
    let accepted = reader
        .accept_position(&last, Some(BookProgress::try_from(0).unwrap()))
        .unwrap();
    let path = reading_file(root);
    let previous = fs::read(&path).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(accepted.commit().is_err());
    assert_eq!(fs::read(&path).unwrap(), previous);
    let draft_path = path.with_file_name("records.pending");
    let draft = fs::read(&draft_path).unwrap();
    drop(lock);
    let reopened = ReadingRecords::open(root).unwrap();
    let record = reopened.read("book").unwrap().unwrap();
    assert!(record.has_unsettled_position());
    assert_eq!(record.position.as_ref(), Some(baseline.location()));
    ready(&reopened, "book")
        .set_layout(BookLayout::Publisher)
        .unwrap();
    assert_eq!(
        fs::read(path.with_file_name("records.interrupted")).unwrap(),
        draft
    );
    assert!(!draft_path.exists());
    accepted.commit().unwrap();
    assert!(accepted.commit().is_err());
    let record = reopened.read("book").unwrap().unwrap();
    assert!(!record.has_unsettled_position());
    assert_eq!(record.position.as_ref(), Some(last.location()));
    assert_eq!(record.progress.unwrap().basis_points(), 0);
    assert_eq!(record.layout, BookLayout::Publisher);
}

fn reading_file(root: &Path) -> PathBuf {
    fs::read_dir(root.join(".archeion-native/records"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("reading-")
        })
        .unwrap()
}

#[test]
fn reading_status_uses_measured_progress_and_independent_manual_completion() {
    let mut record = ReadingRecord::default();
    assert!(!record.is_favorite);
    assert!(!record.manually_marked_read);
    assert_eq!(record.status(None), ReadingStatus::Unread);
    for (measured, display) in [
        (0, None),
        (1, Some(1)),
        (9949, Some(9949)),
        (9950, Some(10000)),
    ] {
        let progress = BookProgress::try_from(measured).unwrap();
        let expected = match display {
            None => ReadingStatus::Unread,
            Some(10000) => ReadingStatus::Completed,
            Some(_) => ReadingStatus::InProgress(progress),
        };
        assert_eq!(record.status(Some(progress)), expected);
        assert_eq!(
            expected
                .displayed_progress()
                .map(BookProgress::basis_points),
            display
        );
    }
    record.manually_marked_read = true;
    assert_eq!(record.status(None), ReadingStatus::Completed);
    assert!(record.position.is_none());
}

#[test]
fn favorite_intent_does_not_commit_an_already_satisfied_record() {
    let fixture = tempdir().unwrap();
    let store = ReadingRecords::open(fixture.path()).unwrap();
    let book = "book";
    assert!(
        store
            .set_favorite_if_changed(book, false)
            .unwrap()
            .is_none()
    );
    assert!(store.read(book).unwrap().is_none());
    assert!(store.set_favorite_if_changed(book, true).unwrap().is_some());
    let path = reading_file(fixture.path());
    let favorite_bytes = fs::read(&path).unwrap();
    let reopened = ReadingRecords::open(fixture.path()).unwrap();
    assert!(reopened.read(book).unwrap().unwrap().is_favorite);
    assert!(
        reopened
            .set_favorite_if_changed(book, true)
            .unwrap()
            .is_none()
    );
    assert_eq!(fs::read(&path).unwrap(), favorite_bytes);
    assert!(
        store
            .set_favorite_if_changed(book, false)
            .unwrap()
            .is_some()
    );
    let removed_bytes = fs::read(&path).unwrap();
    assert!(
        reopened
            .set_favorite_if_changed(book, false)
            .unwrap()
            .is_none()
    );
    assert!(!reopened.read(book).unwrap().unwrap().is_favorite);
    assert_eq!(fs::read(path).unwrap(), removed_bytes);
}

#[test]
fn explicit_reading_edits_survive_process_exit_and_supersede_queued_positions() {
    const ROOT: &str = "ARCHEION_TEST_EXPLICIT_READING_ROOT";
    const ACTION: &str = "ARCHEION_TEST_EXPLICIT_READING_ACTION";
    const EXIT: i32 = 84;
    const BOOK: &str = "book";
    if let Some(root) = env::var_os(ROOT) {
        let store = ReadingRecords::open(Path::new(&root)).unwrap();
        match env::var(ACTION).unwrap().as_str() {
            "complete" => store.set_manual_completion(BOOK, true).unwrap(),
            "reset" => store.clear_progress(BOOK).unwrap(),
            action => panic!("unknown child action {action}"),
        };
        process::exit(EXIT);
    }
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let mut publication = fixture_book(root);
    let store = ReadingRecords::open(root).unwrap();
    let reader = ready(&store, BOOK);
    let original = point(&mut publication, BOOK, 9);
    let later = point(&mut publication, BOOK, 16);
    let progress = BookProgress::try_from(9949).unwrap();
    let full_progress = BookProgress::try_from(9950).unwrap();
    let annotations = root.join(".archeion/annotations.json");
    fs::create_dir(annotations.parent().unwrap()).unwrap();
    let annotation_bytes = br#"{"version":1,"books":{"book":{"annotations":[{"id":"bookmark","type":"bookmark","createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T00:00:00Z"}]}}}"#;
    fs::write(&annotations, annotation_bytes).unwrap();
    reader.record_opened(42).unwrap();
    reader.set_layout(BookLayout::Publisher).unwrap();
    reader
        .accept_position(&original, Some(progress))
        .unwrap()
        .commit()
        .unwrap();
    store.set_favorite("another book", true).unwrap();

    let run_child = |action| {
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "explicit_reading_edits_survive_process_exit_and_supersede_queued_positions",
            ])
            .env(ROOT, root)
            .env(ACTION, action)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        // SAFETY: The child owns the live process handle throughout the wait.
        let wait = unsafe { WaitForSingleObject(child.as_raw_handle(), 10_000) };
        if wait != WAIT_OBJECT_0 {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("explicit reading writer did not exit within 10 seconds ({wait})");
        }
        assert_eq!(child.wait().unwrap().code(), Some(EXIT));
    };
    let assert_stale = |error: std::io::Error| {
        assert!(error.get_ref().unwrap().is::<StaleRevision>());
    };

    let queued = reader.accept_position(&later, Some(full_progress)).unwrap();
    store.set_favorite(BOOK, true).unwrap();
    assert!(store.read(BOOK).unwrap().unwrap().has_unsettled_position());
    run_child("complete");
    assert_stale(queued.commit().unwrap_err());
    let reopened = ReadingRecords::open(root).unwrap();
    let complete = reopened.read(BOOK).unwrap().unwrap();
    assert!(complete.is_favorite && complete.manually_marked_read);
    assert!(!complete.has_unsettled_position());
    assert_eq!(complete.position.as_ref(), Some(original.location()));
    assert_eq!(complete.progress, Some(progress));
    assert_eq!(complete.status(complete.progress), ReadingStatus::Completed);
    assert_eq!(
        complete.status(complete.progress).whole_percent(),
        Some(100)
    );

    let queued = reader.accept_position(&later, Some(full_progress)).unwrap();
    reopened.set_manual_completion(BOOK, false).unwrap();
    assert_stale(queued.commit().unwrap_err());
    let undone = reopened.read(BOOK).unwrap().unwrap();
    assert_eq!(undone.position, complete.position);
    assert_eq!(
        undone.status(undone.progress),
        ReadingStatus::InProgress(progress)
    );

    assert_eq!(undone.status(undone.progress).whole_percent(), Some(99));

    reopened.set_manual_completion(BOOK, true).unwrap();
    let current = reader.accept_position(&later, Some(full_progress)).unwrap();
    reopened.set_favorite(BOOK, false).unwrap();
    current.commit().unwrap();
    let advanced = reopened.read(BOOK).unwrap().unwrap();
    assert!(!advanced.is_favorite);
    assert!(advanced.manually_marked_read);
    assert_eq!(advanced.position.as_ref(), Some(later.location()));
    assert_eq!(advanced.progress, Some(full_progress));
    reopened.set_manual_completion(BOOK, false).unwrap();
    let automatic = reopened.read(BOOK).unwrap().unwrap();
    assert_eq!(
        automatic.status(automatic.progress),
        ReadingStatus::Completed
    );

    reopened.set_favorite(BOOK, true).unwrap();
    reopened.set_manual_completion(BOOK, true).unwrap();
    let queued = reader.accept_position(&original, Some(progress)).unwrap();
    run_child("reset");
    assert_stale(queued.commit().unwrap_err());
    let restarted = ReadingRecords::open(root).unwrap();
    let cleared = restarted.read(BOOK).unwrap().unwrap();
    assert!(cleared.is_favorite);
    assert!(!cleared.manually_marked_read);
    assert!(!cleared.has_unsettled_position());
    assert!(cleared.position.is_none());
    assert!(cleared.progress.is_none());
    assert_eq!(cleared.status(None), ReadingStatus::Unread);
    assert_eq!(cleared.status(None).whole_percent(), None);
    assert_eq!(cleared.last_opened_at_ms, Some(42));
    assert_eq!(cleared.layout, BookLayout::Publisher);
    assert!(restarted.read("another book").unwrap().unwrap().is_favorite);
    assert_eq!(fs::read(annotations).unwrap(), annotation_bytes);
    assert_eq!(fs::read(root.join("book.epub")).unwrap(), ORIGINAL);
}

#[test]
fn explicit_reading_edit_preserves_failed_queue_and_draft_until_successful_retry() {
    for reset in [false, true] {
        let fixture = tempdir().unwrap();
        let root = fixture.path();
        let mut publication = fixture_book(root);
        let store = ReadingRecords::open(root).unwrap();
        let reader = ready(&store, "book");
        let original = point(&mut publication, "book", 9);
        let later = point(&mut publication, "book", 16);
        reader
            .accept_position(&original, None)
            .unwrap()
            .commit()
            .unwrap();
        let queued = reader.accept_position(&later, None).unwrap();
        let path = reading_file(root);
        let pending = path.with_file_name("records.pending");
        let interrupted = path.with_file_name("records.interrupted");
        let previous = fs::read(&path).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        let action = |store: &ReadingRecords| {
            if reset {
                store.clear_progress("book")
            } else {
                store.set_manual_completion("book", true)
            }
        };
        assert!(action(&store).is_err());
        let action_draft = fs::read(&pending).unwrap();
        assert_eq!(fs::read(&path).unwrap(), previous);
        let reopened = ReadingRecords::open(root).unwrap();
        let unchanged = reopened.read("book").unwrap().unwrap();
        assert_eq!(unchanged.position.as_ref(), Some(original.location()));
        assert!(unchanged.has_unsettled_position());
        assert!(!unchanged.manually_marked_read);
        assert!(queued.commit().is_err());
        let queue_draft = fs::read(&pending).unwrap();
        assert_eq!(fs::read(&interrupted).unwrap(), action_draft);
        assert_ne!(queue_draft, action_draft);
        drop(lock);

        // The owner must recover or remove the previous interrupted draft
        // before either writer can displace the second draft.
        assert!(action(&reopened).is_err());
        assert_eq!(fs::read(&interrupted).unwrap(), action_draft);
        assert_eq!(fs::read(&pending).unwrap(), queue_draft);
        fs::rename(&interrupted, path.with_file_name("saved-draft.json")).unwrap();
        action(&reopened).unwrap();
        assert_eq!(fs::read(interrupted).unwrap(), queue_draft);
        assert!(
            queued
                .commit()
                .unwrap_err()
                .get_ref()
                .unwrap()
                .is::<StaleRevision>()
        );
        let committed = ReadingRecords::open(root)
            .unwrap()
            .read("book")
            .unwrap()
            .unwrap();
        assert_eq!(committed.manually_marked_read, !reset);
        assert_eq!(
            committed.position.as_ref(),
            (!reset).then_some(original.location())
        );
        assert!(!committed.has_unsettled_position());
    }
}

#[test]
fn explicit_reading_edit_upgrades_only_the_successfully_edited_prior_record() {
    for version in [1, 2, 3] {
        let fixture = tempdir().unwrap();
        let root = fixture.path();
        let mut publication = fixture_book(root);
        let store = ReadingRecords::open(root).unwrap();
        let position = point(&mut publication, "book", 9);
        store.set_favorite("book", true).unwrap();
        let path = reading_file(root);
        let schema_path = path.with_file_name("schema.json");
        let schema = fs::read(&schema_path).unwrap();
        let mut prior = serde_json::json!({
            "version": version,
            "data": {
                "book_id": "book",
                "last_opened_at_ms": 271,
                "position": serde_json::from_slice::<serde_json::Value>(
                    &position.location().encode().unwrap()
                ).unwrap()
            }
        });
        if version >= 2 {
            prior["revisions"] = serde_json::json!({ "last_opened": 7, "position": 4 });
        }
        if version == 3 {
            prior["revisions"]["accepted_position"] = 5.into();
            prior["revisions"]["layout"] = 2.into();
            prior["data"]["progress"] = 3400.into();
            prior["data"]["layout"] = "publisher".into();
        }
        let bytes = serde_json::to_vec_pretty(&prior).unwrap();
        fs::write(&path, &bytes).unwrap();
        let reopened = ReadingRecords::open(root).unwrap();
        let previous = reopened.read("book").unwrap().unwrap();
        assert!(!previous.is_favorite && !previous.manually_marked_read);
        assert_eq!(previous.has_unsettled_position(), version == 3);
        assert_eq!(previous.position.as_ref(), Some(position.location()));
        assert_eq!(previous.last_opened_at_ms, Some(271));
        assert_eq!(
            previous.progress.map(BookProgress::basis_points),
            (version == 3).then_some(3400)
        );
        assert_eq!(
            previous.layout,
            if version == 3 {
                BookLayout::Publisher
            } else {
                BookLayout::Archeion
            }
        );
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert!(reopened.set_manual_completion("book", true).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let draft = fs::read(path.with_file_name("records.pending")).unwrap();
        drop(lock);

        reopened.set_manual_completion("book", true).unwrap();
        let upgraded = reopened.read("book").unwrap().unwrap();
        assert!(upgraded.manually_marked_read);
        assert!(!upgraded.has_unsettled_position());
        assert_eq!(upgraded.position, previous.position);
        assert_eq!(upgraded.progress, previous.progress);
        assert_eq!(upgraded.layout, previous.layout);
        assert_eq!(upgraded.last_opened_at_ms, previous.last_opened_at_ms);
        assert_eq!(
            fs::read(path.with_file_name("records.interrupted")).unwrap(),
            draft
        );
        assert_eq!(fs::read(schema_path).unwrap(), schema);
        let active: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(active["version"], 4);
        let latest = [1, 5, 6][version - 1];
        assert_eq!(active["revisions"]["position"], latest);
        assert_eq!(active["revisions"]["accepted_position"], latest);
    }
}

#[test]
fn explicit_reading_edits_reject_invalid_current_and_unknown_records() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let store = ReadingRecords::open(root).unwrap();
    store.set_favorite("book", true).unwrap();
    let path = reading_file(root);
    let current: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut invalid = current.clone();
    invalid["data"]
        .as_object_mut()
        .unwrap()
        .remove("is_favorite");
    let mut invalid_flag = current.clone();
    invalid_flag["data"]["manually_marked_read"] = "true".into();
    let mut invalid_book = current.clone();
    invalid_book["data"]["book_id"] = "other book".into();
    let mut invalid_order = current.clone();
    invalid_order["revisions"]["position"] = 1.into();
    let mut invalid_version = current;
    invalid_version["version"] = 5.into();

    for record in [
        invalid,
        invalid_flag,
        invalid_book,
        invalid_order,
        invalid_version,
    ] {
        let bytes = serde_json::to_vec_pretty(&record).unwrap();
        fs::write(&path, &bytes).unwrap();
        let error = store.read("book").unwrap_err();
        if record["version"] == 5 {
            assert_eq!(error.kind(), ErrorKind::Unsupported);
            assert!(error.get_ref().unwrap().is::<UnsupportedSchemaVersion>());
        } else {
            assert_eq!(error.kind(), ErrorKind::InvalidData);
        }
        assert!(store.set_favorite("book", false).is_err());
        assert!(store.set_manual_completion("book", true).is_err());
        assert!(store.clear_progress("book").is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!path.with_file_name("records.pending").exists());
    }
}

#[test]
fn position_order_survives_a_competing_process_exit() {
    const ROOT: &str = "ARCHEION_TEST_READING_CHILD_ROOT";
    const PUBLISH: &str = "ARCHEION_TEST_READING_CHILD_PUBLISH";
    const EXIT: i32 = 83;
    if let Some(root) = env::var_os(ROOT) {
        let store = ReadingRecords::open(Path::new(&root)).unwrap();
        let (mut publication, opening) =
            store.open_managed("book", Path::new("book.epub")).unwrap();
        let position = point(&mut publication, "book", 4);
        let ready = opening.ready(&position).unwrap();
        let accepted = ready.accept_position(&position, None).unwrap();
        if env::var_os(PUBLISH).is_some() {
            accepted.commit().unwrap();
        }
        process::exit(EXIT);
    }
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let mut publication = fixture_book(root);
    let store = ReadingRecords::open(root).unwrap();
    let reader = ready(&store, "book");
    let baseline = point(&mut publication, "book", 9);
    let older = point(&mut publication, "book", 16);
    let newest = point(&mut publication, "book", 4);
    reader
        .accept_position(&baseline, None)
        .unwrap()
        .commit()
        .unwrap();
    let queued = reader.accept_position(&older, None).unwrap();
    for publish in [false, true] {
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "position_order_survives_a_competing_process_exit",
            ])
            .env(ROOT, root)
            .env_remove(PUBLISH)
            .stdin(Stdio::null());
        if publish {
            command.env(PUBLISH, "1");
        }
        let mut child = command.spawn().unwrap();
        // SAFETY: The child owns the live process handle throughout the wait.
        let wait = unsafe { WaitForSingleObject(child.as_raw_handle(), 10_000) };
        if wait != WAIT_OBJECT_0 {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("reading writer did not exit within 10 seconds ({wait})");
        }
        assert_eq!(child.wait().unwrap().code(), Some(EXIT));
        assert!(
            queued
                .commit()
                .unwrap_err()
                .get_ref()
                .unwrap()
                .is::<StaleRevision>()
        );
        let reopened = ReadingRecords::open(root).unwrap();
        let record = reopened.read("book").unwrap().unwrap();
        assert_eq!(record.has_unsettled_position(), !publish);
        assert_eq!(
            record.position.as_ref(),
            Some(if publish {
                newest.location()
            } else {
                baseline.location()
            })
        );
    }
}

#[test]
fn preferences_merge_fields_and_isolate_native_installations() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let legacy = root.join("com.archeion.desktop");
    fs::create_dir(&legacy).unwrap();
    let source = legacy.join("preferences.json");
    fs::write(&source, b"legacy settings").unwrap();
    let installed = PreferencesStore::open(root, Installation::Installed).unwrap();
    let other = PreferencesStore::open(root, Installation::Installed).unwrap();
    let development = PreferencesStore::open(root, Installation::Development).unwrap();
    assert!(installed.read().unwrap().automatic_update_checks);
    assert!(installed.read().unwrap().confirm_destructive_actions);
    let earlier = installed.snapshot().unwrap();
    let independent = other.snapshot().unwrap();
    let first = installed
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap();
    let second = other
        .update(PreferenceChange::AutomaticUpdateChecks(true))
        .unwrap();
    assert!(second.revision() > first.revision());
    let path = preferences_dir(root).join("preferences.json");
    let accepted = fs::read(&path).unwrap();
    let stale = earlier
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap_err();
    let conflict = stale
        .get_ref()
        .unwrap()
        .downcast_ref::<StaleRevision>()
        .unwrap();
    assert_eq!(conflict.current, second.revision());
    assert_eq!(fs::read(path).unwrap(), accepted);
    independent
        .update(PreferenceChange::ConfirmDestructiveActions(false))
        .unwrap();
    installed
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap();
    drop((installed, other));

    let current = PreferencesStore::open(root, Installation::Installed)
        .unwrap()
        .read()
        .unwrap();
    assert!(!current.automatic_update_checks);
    assert!(!current.confirm_destructive_actions);
    assert!(development.read().unwrap().automatic_update_checks);
    assert!(development.read().unwrap().confirm_destructive_actions);
    assert_eq!(fs::read(source).unwrap(), b"legacy settings");
}

#[test]
fn unsupported_and_corrupt_records_are_preserved() {
    let fixture = tempdir().unwrap();
    let store = PreferencesStore::open(fixture.path(), Installation::Installed).unwrap();
    let file = preferences_dir(fixture.path()).join("preferences.json");
    for (bytes, kind, expected_version) in [
        (
            br#"{"version":6,"future_payload":[1,2]}"#.as_slice(),
            ErrorKind::Unsupported,
            Some(6),
        ),
        (
            br#"{"version":5,"future_payload":[1,2]}"#,
            ErrorKind::InvalidData,
            None,
        ),
        (
            br#"{"version":0,"old_payload":true}"#,
            ErrorKind::Unsupported,
            Some(0),
        ),
        (
            br#"{"version":1,"data":{"confirm_destructive_actions":true}}"#,
            ErrorKind::InvalidData,
            None,
        ),
        (
            br#"{"version":1,"version":2,"data":{}}"#,
            ErrorKind::InvalidData,
            None,
        ),
        (
            br#"{"version":2,"data":{"automatic_update_checks":true,"confirm_destructive_actions":true},"revisions":{"automatic_update_checks":1}}"#,
            ErrorKind::InvalidData,
            None,
        ),
    ] {
        fs::write(&file, bytes).unwrap();
        let error = store.read().unwrap_err();
        assert_eq!(error.kind(), kind);
        let version = error
            .get_ref()
            .and_then(|err| err.downcast_ref::<UnsupportedSchemaVersion>());
        assert_eq!(
            version.map(|version| (version.stored, version.supported)),
            expected_version.map(|stored| (stored, 5))
        );
        assert_eq!(
            store
                .update(PreferenceChange::AutomaticUpdateChecks(false))
                .unwrap_err()
                .kind(),
            kind
        );
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
    assert!(!file.with_file_name("records.pending").exists());
}

#[test]
fn newer_store_refuses_even_previously_open_handles_and_missing_records() {
    let fixture = tempdir().unwrap();
    fixture_book(fixture.path());
    let records = ReadingRecords::open(fixture.path()).unwrap();
    let reader = ready(&records, "new book");
    let directory = fixture.path().join(".archeion-native/records");
    let schema = directory.join("schema.json");
    let newer = br#"{"version":3,"future_configuration":true}"#;
    fs::write(&schema, newer).unwrap();
    assert_eq!(
        ReadingRecords::open(fixture.path()).unwrap_err().kind(),
        ErrorKind::Unsupported
    );
    assert_eq!(
        records.read("new book").unwrap_err().kind(),
        ErrorKind::Unsupported
    );
    assert_eq!(
        reader.record_opened(9).unwrap_err().kind(),
        ErrorKind::Unsupported
    );
    assert_eq!(fs::read(schema).unwrap(), newer);
    assert!(!directory.join("records.lock").exists());
    assert!(!fs::read_dir(directory).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("reading-")
    }));
}

#[test]
fn preference_open_distinguishes_absence_corruption_and_inaccessibility() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let dir = preferences_dir(root);
    let path = dir.join("preferences.json");
    let absent = PreferencesStore::open(root, Installation::Installed).unwrap();
    assert!(absent.read().unwrap().automatic_update_checks);
    assert!(!path.exists());

    let schema = dir.join("schema.json");
    for malformed in [b"not json".as_slice(), br#"{"version":1,"future":true}"#] {
        fs::write(&schema, malformed).unwrap();
        let error = PreferencesStore::open(root, Installation::Installed).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert_eq!(fs::read(&schema).unwrap(), malformed);
    }
    let old = br#"{"version":1}"#;
    fs::write(&schema, old).unwrap();
    fs::write(&path, b"corrupt preferences").unwrap();
    assert_eq!(
        PreferencesStore::open(root, Installation::Installed)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    let deny = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let error = PreferencesStore::open(root, Installation::Installed).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(32));
    drop(deny);
    assert_eq!(fs::read(&path).unwrap(), b"corrupt preferences");
    assert_eq!(fs::read(&schema).unwrap(), old);
    assert!(!dir.join("schema.v1.recovery.json").exists());
}

#[test]
fn reading_upgrade_preserves_records_and_prefers_current_over_recovery() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let mut publication = fixture_book(root);
    let records = ReadingRecords::open(root).unwrap();
    let chapter = point(&mut publication, "book", 9);
    let reader = ready(&records, "book");
    reader
        .accept_position(&chapter, None)
        .unwrap()
        .commit()
        .unwrap();
    reader.record_opened(271).unwrap();
    drop(reader);
    drop(records);

    let directory = root.join(".archeion-native/records");
    let reading_file = reading_file(root);
    let original = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "data": {
            "book_id": "book",
            "last_opened_at_ms": 271,
            "position": serde_json::from_slice::<serde_json::Value>(&chapter.location().encode().unwrap()).unwrap()
        }
    }))
    .unwrap();
    fs::write(&reading_file, &original).unwrap();
    let schema = directory.join("schema.json");
    let current = fs::read(&schema).unwrap();
    let prior = b"{ \"version\": 1 }\n";
    let recovery = directory.join("schema.v1.recovery.json");
    fs::write(&schema, prior).unwrap();
    fs::write(&recovery, b"unrelated recovery artifact").unwrap();
    assert_eq!(
        ReadingRecords::open(root).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(fs::read(&schema).unwrap(), prior);
    assert_eq!(fs::read(&recovery).unwrap(), b"unrelated recovery artifact");

    fs::write(&recovery, prior).unwrap();
    let upgraded = ReadingRecords::open(root).unwrap();
    assert_eq!(fs::read(&schema).unwrap(), current);
    assert_eq!(fs::read(&recovery).unwrap(), prior);
    let restored = upgraded.read("book").unwrap().unwrap();
    assert_eq!(restored.position.as_ref(), Some(chapter.location()));
    assert_eq!(restored.last_opened_at_ms, Some(271));
    assert_eq!(fs::read(&reading_file).unwrap(), original);

    let mut v2: serde_json::Value = serde_json::from_slice(&original).unwrap();
    v2["version"] = 2.into();
    v2["revisions"] = serde_json::json!({ "last_opened": 7, "position": 4 });
    let v2 = serde_json::to_vec(&v2).unwrap();
    fs::write(&reading_file, &v2).unwrap();
    assert_eq!(upgraded.read("book").unwrap().unwrap(), restored);
    assert_eq!(fs::read(&reading_file).unwrap(), v2);

    // An inaccessible obsolete copy cannot override valid current data.
    let deny = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&recovery)
        .unwrap();
    let reopened = ReadingRecords::open(root).unwrap();
    ready(&reopened, "book").record_opened(314).unwrap();
    let edited = reopened.read("book").unwrap().unwrap();
    assert_eq!(edited.last_opened_at_ms, Some(314));
    assert_eq!(edited.position, restored.position);
    assert_eq!(edited.layout, BookLayout::Archeion);
    assert!(edited.progress.is_none());
    assert!(!edited.has_unsettled_position());
    let upgraded: serde_json::Value =
        serde_json::from_slice(&fs::read(&reading_file).unwrap()).unwrap();
    assert_eq!(upgraded["version"], 4);
    assert_eq!(upgraded["revisions"]["position"], 4);
    assert_eq!(upgraded["revisions"]["accepted_position"], 4);
    drop(deny);
    assert_eq!(fs::read(&recovery).unwrap(), prior);
}

#[test]
fn initialization_refuses_unrecognized_active_and_staged_directories() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let layout = root.join(".archeion-native");
    let stage = root.join(".archeion-native.initializing");
    fs::create_dir(&stage).unwrap();
    let foreign = stage.join("original.epub");
    fs::write(&foreign, b"foreign bytes").unwrap();
    assert_eq!(
        ReadingRecords::open(root).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert!(!layout.exists());
    assert_eq!(fs::read(&foreign).unwrap(), b"foreign bytes");

    fs::remove_file(foreign).unwrap();
    fs::write(stage.join("layout"), b"archeion-native-arch").unwrap();
    assert!(
        ReadingRecords::open(root)
            .unwrap()
            .read("book")
            .unwrap()
            .is_none()
    );
    assert!(!stage.exists());

    let file = layout.join("records/schema.json");
    let unrelated = layout.join("records/other.json");
    fs::write(&unrelated, b"preserve me").unwrap();
    fs::remove_file(&file).unwrap();
    assert_eq!(
        ReadingRecords::open(root).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert!(!file.exists());
    assert_eq!(fs::read(unrelated).unwrap(), b"preserve me");
}

#[test]
fn locked_destination_keeps_the_previous_commit_and_permits_a_retry() {
    let fixture = tempdir().unwrap();
    let store = PreferencesStore::open(fixture.path(), Installation::Installed).unwrap();
    store
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap();
    let path = preferences_dir(fixture.path()).join("preferences.json");
    let original = fs::read(&path).unwrap();
    let snapshot = store.snapshot().unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(
        snapshot
            .update(PreferenceChange::ConfirmDestructiveActions(false))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    let pending = path.with_file_name("records.pending");
    let retained = path.with_file_name("records.interrupted");
    let draft = fs::read(&pending).unwrap();
    let decoded: serde_json::Value = serde_json::from_slice(&draft).unwrap();
    assert_eq!(decoded["data"]["confirm_destructive_actions"], false);
    drop(lock);
    let other = PreferencesStore::open(fixture.path(), Installation::Installed).unwrap();
    assert!(other.read().unwrap().confirm_destructive_actions);
    other
        .update(PreferenceChange::AutomaticUpdateChecks(true))
        .unwrap();
    assert_eq!(fs::read(&retained).unwrap(), draft);
    assert!(!pending.exists());
    snapshot
        .update(PreferenceChange::ConfirmDestructiveActions(false))
        .unwrap();
    assert!(!store.read().unwrap().confirm_destructive_actions);
    assert!(store.read().unwrap().automatic_update_checks);
}

#[test]
fn failed_refresh_retains_acknowledgment_and_the_reopened_commit() {
    let fixture = tempdir().unwrap();
    let store = PreferencesStore::open(fixture.path(), Installation::Installed).unwrap();
    let pending = store.snapshot().unwrap();
    let commit = pending
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap();
    let accepted_revision = commit.revision();
    let outcome = commit.refresh(|| {
        let path = preferences_dir(fixture.path()).join("preferences.json");
        let _lock = fs::OpenOptions::new().read(true).share_mode(0).open(path)?;
        store.read()
    });
    assert_eq!(outcome.refreshed.unwrap_err().raw_os_error(), Some(32));
    assert_eq!(outcome.commit.revision(), accepted_revision);
    let reopened = PreferencesStore::open(fixture.path(), Installation::Installed).unwrap();
    assert!(!reopened.read().unwrap().automatic_update_checks);
    assert!(reopened.read().unwrap().confirm_destructive_actions);
}

#[test]
fn v1_preferences_remain_unchanged_until_a_scoped_commit() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let store = PreferencesStore::open(root, Installation::Installed).unwrap();
    let file = preferences_dir(root).join("preferences.json");
    let v1 = br#"{"version":1,"data":{"automatic_update_checks":false,"confirm_destructive_actions":false}}"#;
    fs::write(&file, v1).unwrap();
    let original = store.snapshot().unwrap();
    assert!(!original.values().automatic_update_checks);
    assert!(!original.values().confirm_destructive_actions);
    assert_eq!(fs::read(&file).unwrap(), v1);
    original
        .update(PreferenceChange::AutomaticUpdateChecks(true))
        .unwrap();
    let reopened = PreferencesStore::open(root, Installation::Installed).unwrap();
    assert!(reopened.read().unwrap().automatic_update_checks);
    assert!(!reopened.read().unwrap().confirm_destructive_actions);
}

#[test]
fn refuses_redirected_and_unowned_app_data() {
    let fixture = tempdir().unwrap();
    let outside = fixture.path().join("outside");
    let native = fixture.path().join(Installation::Installed.identity());
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&native).unwrap();
    let data = native.join("data");
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command",
            "New-Item -ItemType Junction -Path $env:ARCHEION_TEST_LINK -Target $env:ARCHEION_TEST_TARGET -ErrorAction Stop | Out-Null"])
        .env("ARCHEION_TEST_LINK", &data)
        .env("ARCHEION_TEST_TARGET", &outside)
        .status()
        .unwrap();
    assert!(status.success());
    let original = outside.join("preferences.json");
    fs::write(&original, b"outside source").unwrap();
    assert_eq!(
        PreferencesStore::open(fixture.path(), Installation::Installed)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(fs::read(&original).unwrap(), b"outside source");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);

    fs::remove_dir(&data).unwrap();
    fs::create_dir(&data).unwrap();
    let foreign = data.join("preferences.json");
    fs::write(&foreign, b"foreign source").unwrap();
    assert_eq!(
        PreferencesStore::open(fixture.path(), Installation::Installed)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(fs::read(foreign).unwrap(), b"foreign source");
    assert!(!data.join("records").exists());
}

fn preferences_dir(root: &Path) -> PathBuf {
    root.join(Installation::Installed.identity())
        .join("data/records")
}

#[test]
fn book_details_reading_facts_follow_current_source() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let mut publication = fixture_book(root);
    let records = ReadingRecords::open(root).unwrap();
    let id = "details book";
    let path = Path::new("book.epub");
    assert_eq!(
        records.details(id, Some(path)).unwrap().status,
        Some(ReadingStatus::Unread)
    );
    let reader = ready(&records, id);
    reader.record_opened(123).unwrap();
    reader
        .accept_position(
            &point(&mut publication, id, 9),
            Some(BookProgress::try_from(3400).unwrap()),
        )
        .unwrap()
        .commit()
        .unwrap();
    drop((reader, publication));
    let saved = records.details(id, Some(path)).unwrap();
    assert_eq!(
        saved.status,
        Some(ReadingStatus::InProgress(
            BookProgress::try_from(3400).unwrap()
        ))
    );
    assert_eq!(saved.last_opened_at_ms, Some(123));
    assert!(saved.has_current_position);
    assert!(saved.can_clear_progress);
    assert!(!saved.is_favorite);
    assert!(!saved.manually_marked_read);
    fs::write(root.join(path), REPLACEMENT).unwrap();
    let replaced = records.details(id, Some(path)).unwrap();
    assert_eq!(replaced.status, None);
    assert!(replaced.position_unverified);
    assert!(!replaced.has_current_position);
    assert_eq!(records.details(id, None).unwrap(), replaced);
    records.set_favorite(id, true).unwrap();
    records.set_manual_completion(id, true).unwrap();
    let completed = records.details(id, None).unwrap();
    assert_eq!(completed.status, Some(ReadingStatus::Completed));
    assert!(completed.is_favorite);
    assert!(completed.manually_marked_read);
    assert!(completed.can_clear_progress);
    records.clear_progress(id).unwrap();
    let cleared = records.details(id, None).unwrap();
    assert_eq!(cleared.status, Some(ReadingStatus::Unread));
    assert!(cleared.is_favorite);
    assert!(!cleared.manually_marked_read);
    assert!(!cleared.can_clear_progress);
    assert_eq!(cleared.last_opened_at_ms, Some(123));
    fs::write(reading_file(root), b"invalid record").unwrap();
    assert!(records.details(id, Some(path)).is_err());
}

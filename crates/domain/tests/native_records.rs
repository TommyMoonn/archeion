#![cfg(windows)]

use std::{
    fs,
    io::ErrorKind,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};

use domain::{
    preferences::{Installation, PreferenceChange, PreferencesStore},
    reading_records::ReadingRecords,
};
use epub::location::{
    Address, Boundary, DocumentIdentity, DocumentOrigin, Endpoint, Location, RecoveryContext,
    SourceRevision, TextProjection,
};
use tempfile::tempdir;

#[test]
fn reading_position_and_open_time_survive_independent_edits_and_archive_move() {
    let fixture = tempdir().unwrap();
    let archive = fixture.path().join("original");
    fs::create_dir(&archive).unwrap();
    fs::write(archive.join("book.epub"), b"source bytes").unwrap();
    let original = ReadingRecords::open(&archive).unwrap();
    let other_handle = ReadingRecords::open(&archive).unwrap();
    let book = "archive book/identity";
    assert!(original.read(book).unwrap().is_none());
    let position = point(book, "ch1".into());
    original.set_position(book, &position).unwrap();
    other_handle.set_last_opened(book, 2026).unwrap();
    original.set_last_opened("other book", 73).unwrap();
    assert!(other_handle.set_position("other book", &position).is_err());
    drop((original, other_handle));

    let moved = fixture.path().join("moved");
    fs::rename(&archive, &moved).unwrap();
    let reopened = ReadingRecords::open(&moved).unwrap();
    let actual = reopened.read(book).unwrap().unwrap();
    assert_eq!(actual.last_opened_at_ms, Some(2026));
    assert_eq!(actual.position.as_ref(), Some(&position));
    assert_eq!(actual.position.unwrap().source_revision().digest(), [7; 32]);
    let other = reopened.read("other book").unwrap().unwrap();
    assert_eq!(other.last_opened_at_ms, Some(73));
    assert!(other.position.is_none());
    assert_eq!(fs::read(moved.join("book.epub")).unwrap(), b"source bytes");
}

#[test]
fn reading_record_accepts_a_large_location_supported_by_the_epub_codec() {
    let fixture = tempdir().unwrap();
    let store = ReadingRecords::open(fixture.path()).unwrap();
    let position = point("large point", "x".repeat(1024 * 1024 + 1));
    store.set_position("large point", &position).unwrap();
    assert_eq!(
        store.read("large point").unwrap().unwrap().position,
        Some(position)
    );
}

#[test]
fn reading_record_rejects_blank_book_identity_before_creating_a_record() {
    let fixture = tempdir().unwrap();
    let store = ReadingRecords::open(fixture.path()).unwrap();
    assert_eq!(
        store.set_last_opened(" \u{2003}", 9).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    let directory = fixture.path().join(".archeion-native/records");
    assert!(!fs::read_dir(directory).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("reading-")
    }));
}

fn point(book: &str, resource_id: String) -> Location {
    let projection = TextProjection::from_blocks(["Alpha"]).unwrap();
    Location::new(
        book,
        SourceRevision::from_digest([7; 32]),
        Address::Point(Endpoint {
            document: DocumentIdentity {
                package_member: "OPS/package.opf".into(),
                origin: DocumentOrigin::Spine {
                    idref: "ch1".into(),
                },
                resource_id,
                member: "OPS/ch1.xhtml".into(),
            },
            text_revision: projection.revision(),
            boundary: Boundary::Text(3),
        }),
        RecoveryContext {
            before: "Alp".into(),
            after: "ha".into(),
        },
    )
    .unwrap()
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
    installed
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap();
    other
        .update(PreferenceChange::ConfirmDestructiveActions(false))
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
    for (bytes, kind) in [
        (
            br#"{"version":2,"future_payload":[1,2]}"#.as_slice(),
            ErrorKind::Unsupported,
        ),
        (
            br#"{"version":0,"old_payload":true}"#,
            ErrorKind::Unsupported,
        ),
        (
            br#"{"version":1,"data":{"confirm_destructive_actions":true}}"#,
            ErrorKind::InvalidData,
        ),
        (
            br#"{"version":1,"version":2,"data":{}}"#,
            ErrorKind::InvalidData,
        ),
    ] {
        fs::write(&file, bytes).unwrap();
        assert_eq!(store.read().unwrap_err().kind(), kind);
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
    let records = ReadingRecords::open(fixture.path()).unwrap();
    let directory = fixture.path().join(".archeion-native/records");
    let schema = directory.join("schema.json");
    let newer = br#"{"version":2,"future_configuration":true}"#;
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
        records.set_last_opened("new book", 9).unwrap_err().kind(),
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
fn locked_destination_keeps_the_previous_commit_and_permits_a_retry() {
    let fixture = tempdir().unwrap();
    let store = PreferencesStore::open(fixture.path(), Installation::Installed).unwrap();
    store
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap();
    let path = preferences_dir(fixture.path()).join("preferences.json");
    let original = fs::read(&path).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(
        store
            .update(PreferenceChange::ConfirmDestructiveActions(false))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    drop(lock);
    store
        .update(PreferenceChange::ConfirmDestructiveActions(false))
        .unwrap();
    assert!(!store.read().unwrap().confirm_destructive_actions);
    assert!(!store.read().unwrap().automatic_update_checks);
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

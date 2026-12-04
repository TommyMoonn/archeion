#![cfg(windows)]

use std::{
    fs,
    io::ErrorKind,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};

use domain::{
    UnsupportedSchemaVersion,
    durable_commit::StaleRevision,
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
    let old_position = original.snapshot(book).unwrap();
    let other_field = other_handle.snapshot(book).unwrap();
    let other_book = original.snapshot("other book").unwrap();
    other_field.set_position(&position).unwrap();
    old_position.set_last_opened(2026).unwrap();
    other_book.set_last_opened(73).unwrap();
    let stale = old_position
        .set_position(&point(book, "outdated".into()))
        .unwrap_err();
    assert!(stale.get_ref().unwrap().is::<StaleRevision>());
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
            br#"{"version":5,"future_payload":[1,2]}"#.as_slice(),
            ErrorKind::Unsupported,
            Some(5),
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
            expected_version.map(|stored| (stored, 4))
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
    let records = ReadingRecords::open(fixture.path()).unwrap();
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
    let records = ReadingRecords::open(root).unwrap();
    let chapter = point("book", "ch1".into());
    records.set_position("book", &chapter).unwrap();
    records.set_last_opened("book", 271).unwrap();
    drop(records);

    let directory = root.join(".archeion-native/records");
    let reading_file = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("reading-")
        })
        .unwrap();
    let original = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "data": {
            "book_id": "book",
            "last_opened_at_ms": 271,
            "position": serde_json::from_slice::<serde_json::Value>(&chapter.encode().unwrap()).unwrap()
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
    assert_eq!(restored.position, Some(chapter));
    assert_eq!(restored.last_opened_at_ms, Some(271));
    assert_eq!(fs::read(&reading_file).unwrap(), original);

    // An inaccessible obsolete copy cannot override valid current data.
    let deny = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&recovery)
        .unwrap();
    let reopened = ReadingRecords::open(root).unwrap();
    reopened.set_last_opened("book", 314).unwrap();
    let edited = reopened.read("book").unwrap().unwrap();
    assert_eq!(edited.last_opened_at_ms, Some(314));
    assert_eq!(edited.position, restored.position);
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

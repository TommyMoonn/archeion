#![cfg(windows)]

use std::{ffi::OsStr, fs, io::ErrorKind, os::windows::fs::OpenOptionsExt, path::Path};

use domain::archive_storage::{ArchiveStorage, is_archive_storage_name};
use tempfile::tempdir;

#[test]
fn initializes_beside_preserved_legacy_books_and_recovery() {
    let archive = tempdir().unwrap();
    let root = archive.path();
    let sources = [
        ("Books/Volume 01.EPUB", b"original epub bytes".as_slice()),
        (".ARCHEION/books.json", b"{\"version\":1}"),
        (
            ".ARCHEION/backups/Volume 01.epub",
            b"older original epub bytes",
        ),
    ];
    for (name, bytes) in sources {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let paths = ArchiveStorage::open_or_initialize(root).unwrap();
    assert_eq!(
        paths.metadata(),
        root.canonicalize().unwrap().join(".archeion-native")
    );
    assert_eq!(
        fs::read(paths.legacy_metadata().join("books.json")).unwrap(),
        sources[1].1
    );
    fs::create_dir(paths.metadata().join("recovery")).unwrap();
    fs::write(
        paths.metadata().join("recovery/copy.epub"),
        b"native recovery",
    )
    .unwrap();
    let initializing = root.join(".ARCHEION-NATIVE.INITIALIZING");
    fs::create_dir(&initializing).unwrap();
    assert_eq!(
        ArchiveStorage::open_or_initialize(root).unwrap().metadata(),
        paths.metadata()
    );

    let mut visible_names = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        if !is_archive_storage_name(&entry.file_name()) {
            visible_names.push(entry.file_name());
        }
    }
    assert_eq!(visible_names, [OsStr::new("Books")]);
    let legacy_app = root.join("com.archeion.desktop");
    fs::create_dir(&legacy_app).unwrap();
    fs::write(legacy_app.join("settings.json"), b"legacy preferences").unwrap();
    for reserved in [
        paths.metadata().join("recovery"),
        initializing,
        root.join(".archeion/backups"),
        legacy_app.clone(),
    ] {
        assert_eq!(
            ArchiveStorage::open_or_initialize(&reserved)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
    }
    for (name, bytes) in sources {
        assert_eq!(fs::read(root.join(name)).unwrap(), bytes);
    }
    assert_eq!(
        fs::read(paths.metadata().join("recovery/copy.epub")).unwrap(),
        b"native recovery"
    );
    assert_eq!(
        fs::read(legacy_app.join("settings.json")).unwrap(),
        b"legacy preferences"
    );
    assert!(!legacy_app.join(".archeion-native").exists());
}

#[test]
fn initializes_an_empty_archive() {
    let fixture = tempdir().unwrap();
    let paths = ArchiveStorage::open_or_initialize(fixture.path()).unwrap();
    assert!(paths.metadata().is_dir());
    assert!(!paths.legacy_metadata().exists());
    ArchiveStorage::open_or_initialize(fixture.path()).unwrap();
}

#[test]
fn refuses_missing_foreign_and_newer_storage_without_claiming_it() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let missing = root.join("removed archive");
    assert_eq!(
        ArchiveStorage::open_or_initialize(&missing)
            .unwrap_err()
            .kind(),
        ErrorKind::NotFound
    );
    assert!(!missing.exists());

    let native = root.join(".archeion-native");
    fs::create_dir(&native).unwrap();
    let legacy_record = native.join("books.json");
    fs::write(&legacy_record, b"foreign source").unwrap();
    let marker = native.join("layout");
    assert_eq!(
        ArchiveStorage::open_or_initialize(root).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert!(!marker.exists());

    let newer = b"archeion-native-archive:4294967296\n";
    fs::write(&marker, newer).unwrap();
    assert_eq!(
        ArchiveStorage::open_or_initialize(root).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(fs::read(marker).unwrap(), newer);
    assert_eq!(fs::read(legacy_record).unwrap(), b"foreign source");
}

#[test]
fn treats_sharing_denied_root_as_unavailable() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let _exclusive = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(0x02000000) // FILE_FLAG_BACKUP_SEMANTICS permits a directory handle.
        .open(root)
        .unwrap();
    let error = ArchiveStorage::open_or_initialize(root).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(32)); // ERROR_SHARING_VIOLATION
    assert!(!root.join(".archeion-native").exists());
}

#[test]
fn rejects_junctions_at_the_root_ancestor_and_native_sidecar() {
    let fixture = tempdir().unwrap();
    let outside = fixture.path().join("target");
    fs::create_dir_all(outside.join("child")).unwrap();
    fs::write(outside.join("book.epub"), b"outside source").unwrap();
    let archive = fixture.path().join("archive");
    fs::create_dir(&archive).unwrap();
    for (link, child) in [
        (fixture.path().join("junction"), ""),
        (fixture.path().join("junction"), "child"),
        (archive.join(".archeion-native"), ""),
    ] {
        let existing = link.exists();
        if !existing {
            let status = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command",
                    "New-Item -ItemType Junction -Path $env:ARCHEION_TEST_LINK -Target $env:ARCHEION_TEST_TARGET -ErrorAction Stop | Out-Null"])
                .env("ARCHEION_TEST_LINK", &link)
                .env("ARCHEION_TEST_TARGET", &outside)
                .status()
                .unwrap();
            assert!(status.success(), "failed to create junction at {link:?}");
        }
        let selected = if link.starts_with(&archive) {
            archive.clone()
        } else {
            link.join(child)
        };
        assert_eq!(
            ArchiveStorage::open_or_initialize(&selected)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
    }
    assert_eq!(
        fs::read(outside.join("book.epub")).unwrap(),
        b"outside source"
    );
    assert!(!outside.join("layout").exists());
    assert!(!outside.join(".archeion-native").exists());
    assert!(!outside.join("child/.archeion-native").exists());
}

#[test]
fn refuses_unsupported_namespace_without_using_it() {
    for path in [
        r"relative\archive",
        r"\\example.invalid\PIPE\archive",
        r"\\example.invalid\.archeion\backup",
        r"\\.\PhysicalDrive0",
        r"C:archive",
    ] {
        assert_eq!(
            ArchiveStorage::open_or_initialize(Path::new(path))
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
    }
}

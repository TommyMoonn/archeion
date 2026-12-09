#![cfg(windows)]

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::ErrorKind,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
};

use domain::{
    UnsupportedSchemaVersion,
    archive_registry::{ArchiveError, ArchiveRegistry, Availability, availability},
    preferences::{Installation, PreferenceChange, PreferencesStore},
};
use tempfile::{TempDir, tempdir};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetShortPathNameW};

fn open(app_data: &Path) -> ArchiveRegistry {
    ArchiveRegistry::open(app_data, Installation::Installed).unwrap()
}

fn store_path(app_data: &Path) -> PathBuf {
    app_data.join("com.archeion.native/data/registry/archives.json")
}

/// Every entry under `root`: file bytes, or `None` for a directory or link.
/// Links are not followed.
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut entries = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let relative = entry.path().strip_prefix(root).unwrap().to_path_buf();
            if kind.is_file() {
                entries.insert(relative, Some(fs::read(entry.path()).unwrap()));
            } else {
                if kind.is_dir() {
                    pending.push(entry.path());
                }
                entries.insert(relative, None);
            }
        }
    }
    entries
}

fn junction(link: &Path, target: &Path) {
    let status = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
}

fn short_path(path: &Path) -> PathBuf {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut buffer = vec![0u16; 1024];
    // SAFETY: Both buffers are live, the input is NUL-terminated and the
    // output length is the buffer's capacity in UTF-16 units.
    let length =
        unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
    assert!(length > 0 && (length as usize) < buffer.len());
    PathBuf::from(OsString::from_wide(&buffer[..length as usize]))
}

struct Fixture {
    _directory: TempDir,
    app_data: PathBuf,
    archives: PathBuf,
}

fn fixture() -> Fixture {
    let directory = tempdir().unwrap();
    let app_data = directory.path().join("LocalAppData");
    let archives = directory.path().join("Archives");
    fs::create_dir(&app_data).unwrap();
    fs::create_dir(&archives).unwrap();
    Fixture {
        app_data,
        archives,
        _directory: directory,
    }
}

#[test]
fn equivalent_spellings_resolve_one_entry_without_rewriting_the_registry() {
    let fixture = fixture();
    let root = fixture.archives.join("Long Library Name");
    fs::create_dir_all(root.join("Fiction/Nested")).unwrap();
    let registry = open(&fixture.app_data);
    assert!(registry.read().unwrap().archives().is_empty());

    let first = registry.register(&root).unwrap();
    assert!(first.added && first.commit.is_some());
    let stored = fs::read(store_path(&fixture.app_data)).unwrap();

    let text = root.to_str().unwrap();
    let spellings = [
        PathBuf::from(text.to_uppercase()),
        PathBuf::from(text.to_lowercase()),
        PathBuf::from(format!(r"{text}\")),
        PathBuf::from(text.replace('\\', "/")),
        PathBuf::from(format!(r"\\?\{text}")),
        short_path(&root),
        root.join("Fiction").join(".."),
    ];
    for spelling in &spellings[..6] {
        let again = registry.register(spelling).unwrap();
        assert_eq!((again.id, again.added), (first.id, false), "{spelling:?}");
        assert!(again.commit.is_none());
    }
    // A parent traversal is not an archive root spelling; it is refused.
    assert!(matches!(
        registry.register(&spellings[6]).unwrap_err(),
        ArchiveError::Location(Availability::Unsupported)
    ));
    assert_eq!(fs::read(store_path(&fixture.app_data)).unwrap(), stored);

    drop(registry);
    let reopened = open(&fixture.app_data).read().unwrap();
    let [entry] = reopened.archives() else {
        panic!("expected one registered archive");
    };
    assert_eq!(entry.id, first.id);
    assert_eq!(entry.display_name, "Long Library Name");
    let canonical = root.canonicalize().unwrap();
    let expected = canonical.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
    assert_eq!(entry.display_path(), Path::new(expected));
    assert_eq!(entry.availability(), Availability::Available);
    assert!(reopened.active().is_none());
}

#[test]
fn a_case_only_rename_keeps_the_entry_and_records_the_new_spelling() {
    let fixture = fixture();
    let root = fixture.archives.join("books");
    fs::create_dir(&root).unwrap();
    let registry = open(&fixture.app_data);
    let first = registry.register(&root).unwrap();

    let renamed = fixture.archives.join("Books");
    fs::rename(&root, &renamed).unwrap();
    let again = registry.register(&renamed).unwrap();
    assert_eq!((again.id, again.added), (first.id, false));
    assert!(again.commit.is_some());
    let snapshot = registry.read().unwrap();
    assert_eq!(snapshot.archives().len(), 1);
    assert!(snapshot.archives()[0].root().ends_with("Books"));
    assert_eq!(snapshot.archives()[0].display_name, "books");
}

#[test]
fn distinct_directories_receive_distinct_stable_identities() {
    let fixture = fixture();
    let registry = open(&fixture.app_data);
    let outer = fixture.archives.join("Outer");
    let inner = outer.join("Inner");
    fs::create_dir_all(&inner).unwrap();
    let outer_id = registry.register(&outer).unwrap().id;
    let inner_id = registry.register(&inner).unwrap().id;
    assert_ne!(outer_id, inner_id);
    let ids: Vec<_> = registry
        .read()
        .unwrap()
        .archives()
        .iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(ids, [outer_id, inner_id]);
}

#[test]
fn invalid_and_unsupported_roots_are_refused_before_any_write() {
    let fixture = fixture();
    let registry = open(&fixture.app_data);
    let kept = fixture.archives.join("Kept");
    fs::create_dir(&kept).unwrap();
    registry.register(&kept).unwrap();

    let target = fixture.archives.join("Target");
    fs::create_dir(&target).unwrap();
    let link = fixture.archives.join("Link");
    junction(&link, &target);
    let file = fixture.archives.join("book.epub");
    fs::write(&file, b"not a directory").unwrap();
    let legacy = fixture.archives.join("Legacy/.archeion");
    fs::create_dir_all(legacy.join("covers")).unwrap();

    let before_store = tree(&fixture.app_data);
    let before_archives = tree(&fixture.archives);
    let refused = [
        (fixture.archives.join("Missing"), Availability::Missing),
        (
            fixture.archives.join("Missing/Nested"),
            Availability::Missing,
        ),
        (file.clone(), Availability::Unsupported),
        (link.clone(), Availability::Unsupported),
        (link.join("Child"), Availability::Unsupported),
        (legacy.clone(), Availability::Unsupported),
        (legacy.join("covers"), Availability::Unsupported),
        (kept.join(".archeion-native"), Availability::Unsupported),
        (PathBuf::from(r"Archives\Kept"), Availability::Unsupported),
        (
            PathBuf::from(r"\\.\pipe\archive"),
            Availability::Unsupported,
        ),
    ];
    for (path, expected) in refused {
        match registry.register(&path) {
            Err(ArchiveError::Location(found)) => assert_eq!(found, expected, "{path:?}"),
            other => panic!("{path:?}: {other:?}"),
        }
    }
    assert_eq!(tree(&fixture.app_data), before_store);
    assert_eq!(tree(&fixture.archives), before_archives);
    assert!(!target.join(".archeion-native").exists());
    assert_eq!(registry.read().unwrap().archives().len(), 1);
}

#[test]
fn registering_a_legacy_archive_leaves_its_books_and_legacy_data_unchanged() {
    let fixture = fixture();
    let root = fixture.archives.join("Legacy Library");
    let sources: [(&str, &[u8]); 5] = [
        ("Novel.EPUB", b"original epub bytes"),
        ("Series/Volume 01.epub", b"nested epub bytes"),
        (".archeion/books.json", br#"{"version":1,"books":[]}"#),
        (".archeion/annotations/book-1.json", b"[]"),
        (".archeion/backups/Novel.epub", b"older original bytes"),
    ];
    for (name, bytes) in sources {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let before = tree(&root);

    let registry = open(&fixture.app_data);
    let first = registry.register(&root).unwrap();
    let again = open_again(&fixture, &root);
    assert_eq!(again, first.id);

    let mut after = tree(&root);
    after.retain(|path, _| !path.starts_with(".archeion-native"));
    assert_eq!(after, before);
    assert!(root.join(".archeion-native").is_dir());
}

fn open_again(fixture: &Fixture, root: &Path) -> domain::archive_registry::ArchiveId {
    // A later launch reopens the same store and finds the same entry.
    let registry = open(&fixture.app_data);
    let registration = registry.register(root).unwrap();
    assert!(!registration.added);
    registration.id
}

#[test]
fn availability_distinguishes_missing_inaccessible_and_unsupported_roots() {
    let fixture = fixture();
    let registry = open(&fixture.app_data);
    let root = fixture.archives.join("Library");
    fs::create_dir(&root).unwrap();
    let id = registry.register(&root).unwrap().id;
    let entry = || registry.read().unwrap().get(id).unwrap().clone();
    assert_eq!(entry().availability(), Availability::Available);

    let moved = fixture.archives.join("Moved");
    fs::rename(&root, &moved).unwrap();
    assert_eq!(entry().availability(), Availability::Missing);
    assert_eq!(
        availability(&fixture.archives.join("Absent/Library")),
        Availability::Missing
    );
    // The entry is retained, not replaced by the directory at its new location.
    assert_eq!(registry.read().unwrap().archives().len(), 1);

    fs::write(&root, b"a file where the archive was").unwrap();
    assert_eq!(entry().availability(), Availability::Unsupported);
    fs::remove_file(&root).unwrap();
    junction(&root, &moved);
    assert_eq!(entry().availability(), Availability::Unsupported);
    fs::remove_dir(&root).unwrap();
    fs::rename(&moved, &root).unwrap();
    assert_eq!(entry().availability(), Availability::Available);

    {
        let _denied = DeniedListing::new(&root);
        assert_eq!(entry().availability(), Availability::Inaccessible);
    }
    assert_eq!(entry().availability(), Availability::Available);

    let absent_drive = (b'D'..=b'Z')
        .rev()
        .map(|letter| PathBuf::from(format!(r"{}:\", letter as char)))
        .find(|drive| {
            let root: Vec<u16> = drive.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: The drive root is a NUL-terminated UTF-16 string.
            // DRIVE_NO_ROOT_DIR: no volume is mounted at this letter.
            unsafe { GetDriveTypeW(root.as_ptr()) == 1 }
        })
        .expect("an unused drive letter");
    assert_eq!(
        availability(&absent_drive.join("Library")),
        Availability::Inaccessible
    );
    assert_eq!(registry.read().unwrap().get(id), Some(&entry()));
}

/// Deny listing the directory to Everyone for the guard's lifetime.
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
fn the_active_selection_persists_and_requires_a_registered_archive() {
    let fixture = fixture();
    let first = fixture.archives.join("First");
    let second = fixture.archives.join("Second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let registry = open(&fixture.app_data);
    let first = registry.register(&first).unwrap().id;
    let second = registry.register(&second).unwrap().id;

    let commit = registry.activate(second).unwrap();
    let snapshot = registry.read().unwrap();
    assert_eq!(snapshot.revision(), commit.revision());
    assert_eq!(snapshot.active().map(|entry| entry.id), Some(second));
    assert!(snapshot.get(second).unwrap().last_opened_at_ms.is_some());
    assert!(snapshot.get(first).unwrap().last_opened_at_ms.is_none());

    let stored = fs::read(store_path(&fixture.app_data)).unwrap();
    let unknown_id = foreign_id(3);
    assert!(matches!(
        registry.activate(unknown_id).unwrap_err(),
        ArchiveError::NotRegistered
    ));
    assert_eq!(fs::read(store_path(&fixture.app_data)).unwrap(), stored);

    drop(registry);
    let reopened = open(&fixture.app_data).read().unwrap();
    assert_eq!(reopened.active().map(|entry| entry.id), Some(second));
}

/// The last of `count` identities issued by an unrelated store.
fn foreign_id(count: usize) -> domain::archive_registry::ArchiveId {
    let other = fixture();
    let registry = open(&other.app_data);
    let mut last = None;
    for index in 0..count {
        let root = other.archives.join(format!("Other {index}"));
        fs::create_dir(&root).unwrap();
        last = Some(registry.register(&root).unwrap().id);
    }
    last.unwrap()
}

#[test]
fn corrupt_unsupported_and_inconsistent_registries_are_refused_unchanged() {
    let fixture = fixture();
    let root = fixture.archives.join("Library");
    fs::create_dir(&root).unwrap();
    let registry = open(&fixture.app_data);
    registry.register(&root).unwrap();
    drop(registry);
    let path = store_path(&fixture.app_data);
    let valid = fs::read_to_string(&path).unwrap();

    let duplicate = valid.replacen(
        r#""archives":["#,
        &format!(
            r#""archives":[{},"#,
            serde_json::to_string(
                &serde_json::from_str::<serde_json::Value>(&valid).unwrap()["data"]["archives"][0]
            )
            .unwrap()
        ),
        1,
    );
    let cases = [
        ("{ not json".to_owned(), ErrorKind::InvalidData),
        (
            valid.replacen(r#""version":2"#, r#""version":9"#, 1),
            ErrorKind::Unsupported,
        ),
        (duplicate, ErrorKind::InvalidData),
        (
            valid.replacen(r#""active":null"#, r#""active":7"#, 1),
            ErrorKind::InvalidData,
        ),
        (
            valid.replacen(r#""next_id":1"#, r#""next_id":0"#, 1),
            ErrorKind::InvalidData,
        ),
        (
            valid.replacen(r#""display_name":"Library""#, r#""display_name":" ""#, 1),
            ErrorKind::InvalidData,
        ),
        (
            // The non-verbatim spelling of the same root.
            valid.replacen(r#""root":"\\\\?\\"#, r#""root":""#, 1),
            ErrorKind::InvalidData,
        ),
    ];
    for (bytes, kind) in cases {
        assert_ne!(bytes, valid);
        fs::write(&path, &bytes).unwrap();
        let error = ArchiveRegistry::open(&fixture.app_data, Installation::Installed).unwrap_err();
        assert_eq!(error.kind(), kind, "{bytes}: {error}");
        if kind == ErrorKind::Unsupported {
            assert!(
                error
                    .get_ref()
                    .is_some_and(|inner| inner.is::<UnsupportedSchemaVersion>())
            );
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    }

    fs::remove_file(&path).unwrap();
    assert!(
        open(&fixture.app_data)
            .read()
            .unwrap()
            .archives()
            .is_empty()
    );
}

#[test]
fn reset_sets_an_unreadable_registry_aside_and_never_a_readable_one() {
    let fixture = fixture();
    let root = fixture.archives.join("Library");
    fs::create_dir(&root).unwrap();
    let registry = open(&fixture.app_data);
    registry.register(&root).unwrap();
    drop(registry);
    let path = store_path(&fixture.app_data);
    let store = path.parent().unwrap().to_path_buf();
    let data = store.parent().unwrap().to_path_buf();
    let valid = fs::read(&path).unwrap();
    let archive = tree(&root);

    // A readable registry is opened as it is.
    let (registry, kept) =
        ArchiveRegistry::reset(&fixture.app_data, Installation::Installed).unwrap();
    assert_eq!(kept, None);
    assert_eq!(registry.read().unwrap().archives().len(), 1);
    drop(registry);
    assert_eq!(fs::read(&path).unwrap(), valid);

    let newer = String::from_utf8(valid.clone())
        .unwrap()
        .replacen(r#""version":2"#, r#""version":9"#, 1)
        .into_bytes();
    for unreadable in [b"{ not json".to_vec(), newer] {
        fs::write(&path, &unreadable).unwrap();
        let before = tree(&store);
        let (registry, kept) =
            ArchiveRegistry::reset(&fixture.app_data, Installation::Installed).unwrap();
        let kept = kept.expect("the unreadable registry is set aside");
        assert!(kept.starts_with("registry.unreadable-"), "{kept}");
        // The original store keeps every byte under its new name.
        assert_eq!(tree(&data.join(&kept)), before);
        assert!(registry.read().unwrap().archives().is_empty());
        // The new store works and the archive itself is untouched.
        registry.register(&root).unwrap();
        drop(registry);
        assert_eq!(tree(&root), archive);
        assert_eq!(open(&fixture.app_data).read().unwrap().archives().len(), 1);
    }

    // Another failure is returned without moving anything.
    fs::write(&path, b"{ not json").unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS opens the directory.
        .open(&store)
        .unwrap();
    let listing = fs::read_dir(&data).unwrap().count();
    assert!(ArchiveRegistry::reset(&fixture.app_data, Installation::Installed).is_err());
    drop(held);
    assert_eq!(fs::read_dir(&data).unwrap().count(), listing);
    assert_eq!(fs::read(&path).unwrap(), b"{ not json");
}

#[test]
fn concurrent_registration_of_one_directory_creates_one_entry() {
    let fixture = fixture();
    let root = fixture.archives.join("Shared");
    fs::create_dir(&root).unwrap();
    let others: Vec<_> = (0..4)
        .map(|index| {
            let path = fixture.archives.join(format!("Other {index}"));
            fs::create_dir(&path).unwrap();
            path
        })
        .collect();
    let text = root.to_str().unwrap().to_owned();
    let mut spellings = vec![
        root.clone(),
        PathBuf::from(text.to_uppercase()),
        PathBuf::from(text.to_lowercase()),
        PathBuf::from(format!(r"\\?\{text}")),
        PathBuf::from(format!(r"{text}\")),
        short_path(&root),
    ];
    spellings.extend(others.iter().cloned());

    let registry = Arc::new(open(&fixture.app_data));
    let results: Vec<_> = spellings
        .into_iter()
        .map(|path| {
            let registry = Arc::clone(&registry);
            thread::spawn(move || (path.clone(), registry.register(&path).unwrap()))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();

    let shared: Vec<_> = results
        .iter()
        .filter(|(path, _)| !others.contains(path))
        .collect();
    assert!(shared.iter().all(|(_, result)| result.id == shared[0].1.id));
    assert_eq!(shared.iter().filter(|(_, result)| result.added).count(), 1);
    let snapshot = registry.read().unwrap();
    assert_eq!(snapshot.archives().len(), 5);
    let mut ids: Vec<_> = snapshot.archives().iter().map(|entry| entry.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 5);
}

#[test]
fn the_registry_is_a_separate_store_beside_preferences() {
    let fixture = fixture();
    let preferences = PreferencesStore::open(&fixture.app_data, Installation::Installed).unwrap();
    preferences
        .update(PreferenceChange::ConfirmDestructiveActions(false))
        .unwrap();
    let root = fixture.archives.join("Library");
    fs::create_dir(&root).unwrap();
    let registry = open(&fixture.app_data);
    registry.register(&root).unwrap();
    assert!(!preferences.read().unwrap().confirm_destructive_actions);

    let development = ArchiveRegistry::open(&fixture.app_data, Installation::Development).unwrap();
    assert!(development.read().unwrap().archives().is_empty());
    assert_eq!(registry.read().unwrap().archives().len(), 1);
}

#[test]
fn a_case_sensitive_sibling_is_refused_instead_of_replacing_the_entry() {
    let fixture = fixture();
    let parent = fixture.archives.join("Case Sensitive");
    fs::create_dir(&parent).unwrap();
    let enabled = Command::new("fsutil")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(&parent)
        .arg("enable")
        .output()
        .unwrap();
    assert!(enabled.status.success(), "{enabled:?}");
    let upper = parent.join("Books");
    let lower = parent.join("books");
    fs::create_dir(&upper).unwrap();
    fs::create_dir(&lower).unwrap();

    let registry = open(&fixture.app_data);
    let id = registry.register(&upper).unwrap().id;
    let before_store = tree(&fixture.app_data);
    let before_lower = tree(&lower);
    let error = registry.register(&lower).unwrap_err();
    assert!(
        matches!(error, ArchiveError::Conflict(found) if found == id),
        "{error}"
    );
    assert_eq!(tree(&fixture.app_data), before_store);
    assert_eq!(tree(&lower), before_lower);
    let snapshot = registry.read().unwrap();
    assert_eq!(snapshot.archives().len(), 1);
    assert!(snapshot.get(id).unwrap().root().ends_with("Books"));
    // Reconnecting the available entry to its sibling is refused too.
    assert!(matches!(
        registry.reconnect(id, &lower),
        Err(ArchiveError::StillAvailable)
    ));
    assert_eq!(tree(&fixture.app_data), before_store);
    assert_eq!(tree(&lower), before_lower);

    // Clear the attribute so the temporary tree can be removed normally.
    for directory in [&upper, &lower] {
        fs::remove_dir_all(directory).unwrap();
    }
    let disabled = Command::new("fsutil")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(&parent)
        .arg("disable")
        .output()
        .unwrap();
    assert!(disabled.status.success(), "{disabled:?}");
}

#[test]
fn a_directory_name_without_visible_characters_gets_its_path_as_the_name() {
    let fixture = fixture();
    // Only a verbatim path keeps the trailing spaces of a directory name.
    let blank = fixture.archives.canonicalize().unwrap().join("  ");
    fs::create_dir(&blank).unwrap();
    let registry = open(&fixture.app_data);
    let id = registry.register(&blank).unwrap().id;
    let snapshot = registry.read().unwrap();
    let entry = snapshot.get(id).unwrap();
    assert_eq!(
        entry.display_name,
        entry.display_path().to_str().unwrap().trim_end()
    );
    assert!(entry.display_name.ends_with(r"Archives\"));
}

fn books(root: &Path) {
    let sources: [(&str, &[u8]); 4] = [
        ("Novel.epub", b"original epub bytes"),
        ("Series/Part One/Volume 01.EPUB", b"nested epub bytes"),
        ("Series/Empty Folder/.keep", b""),
        (".archeion/books.json", br#"{"version":1,"books":[]}"#),
    ];
    for (name, bytes) in sources {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

fn without_native(
    mut entries: BTreeMap<PathBuf, Option<Vec<u8>>>,
) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    entries.retain(|path, _| !path.starts_with(".archeion-native"));
    entries
}

#[test]
fn empty_and_nested_roots_open_as_archives_with_their_books_unchanged() {
    let fixture = fixture();
    let empty = fixture.archives.join("Empty");
    let nested = fixture.archives.join("Nested");
    fs::create_dir(&empty).unwrap();
    books(&nested);
    let before = tree(&nested);

    let registry = open(&fixture.app_data);
    for root in [&empty, &nested] {
        let opened = registry.register(root).unwrap();
        assert!(opened.added);
        let commit = registry.activate(opened.id).unwrap();
        let snapshot = registry.read().unwrap();
        assert_eq!(snapshot.revision(), commit.revision());
        assert_eq!(snapshot.active().map(|entry| entry.id), Some(opened.id));
    }
    assert_eq!(without_native(tree(&nested)), before);
    assert_eq!(
        tree(&empty).into_keys().collect::<Vec<_>>(),
        [
            PathBuf::from(".archeion-native"),
            PathBuf::from(".archeion-native/layout")
        ]
    );
}

#[test]
fn creation_previews_and_registers_an_empty_archive_under_its_name() {
    let fixture = fixture();
    let parent = fixture.archives.join("Parent");
    fs::create_dir(&parent).unwrap();
    fs::write(parent.join("Unrelated.epub"), b"unrelated").unwrap();
    let registry = open(&fixture.app_data);

    let expected = parent.canonicalize().unwrap().join("Light Novels");
    let expected = PathBuf::from(expected.to_str().unwrap().strip_prefix(r"\\?\").unwrap());
    let spelling = PathBuf::from(parent.to_str().unwrap().to_uppercase());
    assert_eq!(
        domain::archive_registry::create_destination(&spelling, "  Light Novels").unwrap(),
        expected
    );
    assert!(!expected.exists());

    let created = registry.create(&spelling, "  Light Novels").unwrap();
    assert!(created.added && created.commit.is_some());
    let snapshot = registry.read().unwrap();
    let entry = snapshot.get(created.id).unwrap();
    assert_eq!(entry.display_name, "Light Novels");
    assert_eq!(entry.display_path(), expected);
    assert_eq!(entry.availability(), Availability::Available);
    assert!(snapshot.active().is_none());
    assert_eq!(
        fs::read(expected.join(".archeion-native/layout")).unwrap(),
        b"archeion-native-archive:1\n"
    );
    assert_eq!(
        fs::read(parent.join("Unrelated.epub")).unwrap(),
        b"unrelated"
    );

    // The created folder is now an existing destination, not a second archive.
    assert!(matches!(
        registry.create(&parent, "LIGHT NOVELS").unwrap_err(),
        ArchiveError::DestinationExists
    ));
    assert_eq!(registry.read().unwrap().archives().len(), 1);
}

#[test]
fn invalid_names_and_unusable_destinations_are_refused_without_writing() {
    use domain::archive_registry::{NameProblem, create_destination};

    let fixture = fixture();
    let parent = fixture.archives.join("Parent");
    fs::create_dir(&parent).unwrap();
    fs::create_dir(parent.join("Books")).unwrap();
    fs::write(parent.join("Notes"), b"a file").unwrap();
    let target = fixture.archives.join("Target");
    fs::create_dir(&target).unwrap();
    junction(&parent.join("Link"), &target);
    let file = fixture.archives.join("book.epub");
    fs::write(&file, b"not a directory").unwrap();
    let legacy = fixture.archives.join("Legacy/.archeion");
    fs::create_dir_all(&legacy).unwrap();
    let denied = fixture.archives.join("Denied");
    fs::create_dir(&denied).unwrap();
    let read_only = fixture.archives.join("Read Only");
    fs::create_dir(&read_only).unwrap();

    let registry = open(&fixture.app_data);
    let moved = fixture.archives.join("Moved Away");
    fs::create_dir(&moved).unwrap();
    let missing_id = registry.register(&moved).unwrap().id;
    fs::rename(&moved, fixture.archives.join("Elsewhere")).unwrap();

    let names = [
        ("", NameProblem::Empty),
        ("   ", NameProblem::Empty),
        ("Books.", NameProblem::TrailingSpaceOrPeriod),
        ("Books ", NameProblem::TrailingSpaceOrPeriod),
        ("Books\u{3000}", NameProblem::TrailingSpaceOrPeriod),
        ("Books\u{a0}", NameProblem::TrailingSpaceOrPeriod),
        ("Books/Novels", NameProblem::PathSeparator),
        (r"Books\Novels", NameProblem::PathSeparator),
        ("..", NameProblem::TrailingSpaceOrPeriod),
        ("Books:", NameProblem::InvalidCharacter),
        ("A<B>", NameProblem::InvalidCharacter),
        ("Tab\tName", NameProblem::ControlCharacter),
        ("CON", NameProblem::ReservedDevice),
        ("lpt1.txt", NameProblem::ReservedDevice),
        ("COM\u{b9}", NameProblem::ReservedDevice),
        ("con .books", NameProblem::ReservedDevice),
        (".archeion", NameProblem::AppOwned),
        (".ARCHEION-NATIVE", NameProblem::AppOwned),
        ("com.archeion.native", NameProblem::AppOwned),
    ];
    let long = "n".repeat(256);
    let names = names
        .iter()
        .map(|(name, problem)| (*name, *problem))
        .chain([(long.as_str(), NameProblem::TooLong)]);
    let destinations = [
        (parent.clone(), "Books"),
        (parent.clone(), "BOOKS"),
        (parent.clone(), "Notes"),
        (parent.clone(), "Link"),
    ];
    let parents = [
        (fixture.archives.join("Missing"), Availability::Missing),
        (file.clone(), Availability::Unsupported),
        (parent.join("Link"), Availability::Unsupported),
        (legacy.clone(), Availability::Unsupported),
        (PathBuf::from("Archives"), Availability::Unsupported),
    ];

    let before_store = tree(&fixture.app_data);
    let before_archives = tree(&fixture.archives);
    let refuse = |parent: &Path, name: &str, check: &dyn Fn(&ArchiveError) -> bool| {
        let preview = create_destination(parent, name).unwrap_err();
        assert!(check(&preview), "preview {parent:?} {name:?}: {preview:?}");
        let created = registry.create(parent, name).unwrap_err();
        assert!(check(&created), "create {parent:?} {name:?}: {created:?}");
    };
    for (name, problem) in names {
        refuse(
            &parent,
            name,
            &|error| matches!(error, ArchiveError::InvalidName(found) if *found == problem),
        );
    }
    for (parent, name) in &destinations {
        refuse(parent, name, &|error| {
            matches!(error, ArchiveError::DestinationExists)
        });
    }
    for (parent, availability) in &parents {
        refuse(
            parent,
            "New",
            &|error| matches!(error, ArchiveError::Location(found) if found == availability),
        );
    }
    {
        let _denied = DeniedListing::new(&denied);
        refuse(&denied, "New", &|error| {
            matches!(error, ArchiveError::Location(Availability::Inaccessible))
        });
    }
    // The location of a missing registered archive stays reserved for reconnection.
    assert!(matches!(
        registry.create(&fixture.archives, "Moved Away").unwrap_err(),
        ArchiveError::Conflict(id) if id == missing_id
    ));
    // A parent that refuses new folders passes the preview and fails creation.
    icacls(&read_only, &["/deny", "*S-1-1-0:(AD)"]);
    assert!(create_destination(&read_only, "New").is_ok());
    let error = registry.create(&read_only, "New").unwrap_err();
    icacls(&read_only, &["/remove:d", "*S-1-1-0"]);
    assert!(
        matches!(error, ArchiveError::Location(Availability::Inaccessible)),
        "{error:?}"
    );

    assert_eq!(tree(&fixture.app_data), before_store);
    assert_eq!(tree(&fixture.archives), before_archives);
    assert_eq!(registry.read().unwrap().archives().len(), 1);
}

#[test]
fn a_failed_creation_removes_its_new_folder_and_registers_nothing() {
    let fixture = fixture();
    let registry = open(&fixture.app_data);
    let parent = fixture.archives.join("Parent");
    fs::create_dir(&parent).unwrap();
    let kept = parent.join("Kept");
    fs::create_dir(&kept).unwrap();
    registry.register(&kept).unwrap();
    let before_store = tree(&fixture.app_data);
    let before_parent = tree(&parent);

    // The registry store is locked by another process after the folder is
    // initialized; the folder and its native metadata are removed again.
    {
        let _lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(
                fixture
                    .app_data
                    .join("com.archeion.native/data/registry/records.lock"),
            )
            .unwrap();
        let error = registry.create(&parent, "Locked").unwrap_err();
        assert!(matches!(error, ArchiveError::Failed(_)), "{error:?}");
    }
    // New folders may not receive subdirectories, then files: the native
    // claim fails before staging, then while staging its layout.
    for denied in ["(OI)(CI)(IO)(AD)", "(CI)(IO)(WD)"] {
        icacls(&parent, &["/deny", &format!("*S-1-1-0:{denied}")]);
        let error = registry.create(&parent, "Denied");
        icacls(&parent, &["/remove:d", "*S-1-1-0"]);
        assert!(
            matches!(
                error,
                Err(ArchiveError::Location(Availability::Inaccessible))
            ),
            "{denied}: {error:?}"
        );
    }
    assert_eq!(tree(&parent), before_parent);
    assert_eq!(tree(&fixture.app_data), before_store);

    // The same request succeeds once the failure is gone.
    let created = registry.create(&parent, "Locked").unwrap();
    assert!(created.added);
    assert_eq!(registry.read().unwrap().archives().len(), 2);
}

#[test]
fn display_rename_and_forget_change_only_the_registry() {
    use domain::archive_registry::NameProblem;

    let fixture = fixture();
    let root = fixture.archives.join("Library");
    books(&root);
    let registry = open(&fixture.app_data);
    let id = registry.register(&root).unwrap().id;
    registry.activate(id).unwrap();
    let before = tree(&root);

    let commit = registry.rename(id, "  Weekend Reading ").unwrap();
    assert!(commit.is_some());
    let snapshot = registry.read().unwrap();
    assert_eq!(snapshot.get(id).unwrap().display_name, "Weekend Reading");
    assert!(snapshot.get(id).unwrap().root().ends_with("Library"));
    let stored = fs::read(store_path(&fixture.app_data)).unwrap();
    assert!(registry.rename(id, "Weekend Reading").unwrap().is_none());
    let long = "n".repeat(256);
    for (name, problem) in [
        ("", NameProblem::Empty),
        (" \t ", NameProblem::Empty),
        ("Line\nBreak", NameProblem::ControlCharacter),
        (long.as_str(), NameProblem::TooLong),
    ] {
        assert!(
            matches!(registry.rename(id, name), Err(ArchiveError::InvalidName(found)) if found == problem),
            "{name:?}"
        );
    }
    assert_eq!(fs::read(store_path(&fixture.app_data)).unwrap(), stored);

    let commit = registry.forget(id).unwrap();
    let snapshot = registry.read().unwrap();
    assert_eq!(snapshot.revision(), commit.revision());
    assert!(snapshot.archives().is_empty() && snapshot.active().is_none());
    assert_eq!(tree(&root), before);
    let stored = fs::read(store_path(&fixture.app_data)).unwrap();
    assert!(matches!(
        registry.forget(id),
        Err(ArchiveError::NotRegistered)
    ));
    assert!(matches!(
        registry.rename(id, "Again"),
        Err(ArchiveError::NotRegistered)
    ));
    assert!(matches!(
        registry.reveal_target(id),
        Err(ArchiveError::NotRegistered)
    ));
    assert_eq!(fs::read(store_path(&fixture.app_data)).unwrap(), stored);

    // Opening the directory again registers it under a new identity.
    let again = registry.register(&root).unwrap();
    assert!(again.added && again.id != id);
    assert_eq!(
        registry.read().unwrap().get(again.id).unwrap().display_name,
        "Library"
    );
    assert_eq!(tree(&root), before);
}

#[test]
fn an_unavailable_archive_is_kept_for_retry_and_reconnected_where_the_user_chooses() {
    let fixture = fixture();
    let root = fixture.archives.join("Library");
    books(&root);
    let other = fixture.archives.join("Other");
    fs::create_dir(&other).unwrap();
    let registry = open(&fixture.app_data);
    let id = registry.register(&root).unwrap().id;
    let other_id = registry.register(&other).unwrap().id;
    registry.rename(id, "My Books").unwrap();
    let registered_at = registry.read().unwrap().get(id).unwrap().registered_at_ms;
    let before = tree(&root);

    // Available: revealing returns its displayed path; reconnecting elsewhere
    // is refused.
    let expected = root.canonicalize().unwrap();
    let expected = expected.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
    assert_eq!(registry.reveal_target(id).unwrap(), Path::new(expected));
    let elsewhere = fixture.archives.join("Elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    assert!(matches!(
        registry.reconnect(id, &elsewhere),
        Err(ArchiveError::StillAvailable)
    ));
    assert!(registry.reconnect(id, &root).unwrap().is_none());

    // Missing: opening and revealing fail, the entry stays, and a retry
    // succeeds once the directory is back.
    let moved = fixture.archives.join("Moved");
    fs::rename(&root, &moved).unwrap();
    let stored = fs::read(store_path(&fixture.app_data)).unwrap();
    for error in [
        registry.activate(id).unwrap_err(),
        registry.reveal_target(id).unwrap_err(),
    ] {
        assert!(
            matches!(error, ArchiveError::Location(Availability::Missing)),
            "{error:?}"
        );
    }
    assert_eq!(fs::read(store_path(&fixture.app_data)).unwrap(), stored);
    fs::rename(&moved, &root).unwrap();
    registry.activate(id).unwrap();
    fs::rename(&root, &moved).unwrap();
    let stored = fs::read(store_path(&fixture.app_data)).unwrap();

    // Reconnection refuses another archive's directory and unusable choices.
    let link = fixture.archives.join("Link");
    junction(&link, &moved);
    let denied = fixture.archives.join("Denied");
    fs::create_dir(&denied).unwrap();
    let refusals = [
        (other.clone(), "conflict"),
        (link.clone(), "unsupported"),
        (fixture.archives.join("Absent"), "missing"),
    ];
    for (target, expected) in refusals {
        let error = registry.reconnect(id, &target).unwrap_err();
        let matched = match expected {
            "conflict" => matches!(error, ArchiveError::Conflict(found) if found == other_id),
            "unsupported" => matches!(error, ArchiveError::Location(Availability::Unsupported)),
            _ => matches!(error, ArchiveError::Location(Availability::Missing)),
        };
        assert!(matched, "{target:?}: {error:?}");
    }
    {
        let _denied = DeniedListing::new(&denied);
        assert!(matches!(
            registry.reconnect(id, &denied),
            Err(ArchiveError::Location(Availability::Inaccessible))
        ));
    }
    assert!(matches!(
        registry.reconnect(foreign_id(5), &moved),
        Err(ArchiveError::NotRegistered)
    ));
    assert_eq!(fs::read(store_path(&fixture.app_data)).unwrap(), stored);
    assert!(!denied.join(".archeion-native").exists());
    assert!(!fixture.archives.join("Absent").exists());

    // Reconnecting keeps the identity, name, history and active selection.
    let commit = registry.reconnect(id, &moved).unwrap();
    assert!(commit.is_some());
    let snapshot = registry.read().unwrap();
    let entry = snapshot.get(id).unwrap();
    assert!(entry.root().ends_with("Moved"));
    assert_eq!(entry.display_name, "My Books");
    assert_eq!(entry.registered_at_ms, registered_at);
    assert_eq!(snapshot.active().map(|entry| entry.id), Some(id));
    assert_eq!(snapshot.archives().len(), 2);
    assert_eq!(tree(&moved), before);
    registry.activate(id).unwrap();
}

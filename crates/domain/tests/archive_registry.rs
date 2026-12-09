#![cfg(windows)]

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::ErrorKind,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
};

use domain::{
    UnsupportedSchemaVersion,
    archive_registry::{ArchiveRegistry, Availability, availability},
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
    assert_eq!(
        registry.register(&spellings[6]).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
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
        (fixture.archives.join("Missing"), ErrorKind::NotFound),
        (fixture.archives.join("Missing/Nested"), ErrorKind::NotFound),
        (file.clone(), ErrorKind::NotADirectory),
        (link.clone(), ErrorKind::InvalidInput),
        (link.join("Child"), ErrorKind::InvalidInput),
        (legacy.clone(), ErrorKind::InvalidInput),
        (legacy.join("covers"), ErrorKind::InvalidInput),
        (kept.join(".archeion-native"), ErrorKind::InvalidInput),
        (PathBuf::from(r"Archives\Kept"), ErrorKind::InvalidInput),
        (PathBuf::from(r"\\.\pipe\archive"), ErrorKind::InvalidInput),
    ];
    for (path, kind) in refused {
        let error = registry.register(&path).unwrap_err();
        assert_eq!(error.kind(), kind, "{path:?}: {error}");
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
    assert_eq!(
        registry.activate(unknown_id).unwrap_err().kind(),
        ErrorKind::NotFound
    );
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
    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{error}");
    assert_eq!(tree(&fixture.app_data), before_store);
    assert_eq!(tree(&lower), before_lower);
    let snapshot = registry.read().unwrap();
    assert_eq!(snapshot.archives().len(), 1);
    assert!(snapshot.get(id).unwrap().root().ends_with("Books"));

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

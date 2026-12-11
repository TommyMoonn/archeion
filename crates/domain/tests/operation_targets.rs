#![cfg(windows)]

use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, ErrorKind, Read},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{OpenOptionsExt, symlink_file},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    process::Command,
};

use domain::{
    archive_storage::ArchiveStorage,
    operation_targets::{ArchiveTargets, ExistingTarget, ImportMode, NewTarget},
};
use tempfile::tempdir;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_BASIC_INFO, FILE_DISPOSITION_INFO, FILE_WRITE_ATTRIBUTES, FileBasicInfo,
    FileDispositionInfo, GetFileInformationByHandleEx, GetShortPathNameW,
    SetFileInformationByHandle,
};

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

fn bytes(mut file: &fs::File) -> Vec<u8> {
    let mut result = Vec::new();
    file.read_to_end(&mut result).unwrap();
    result
}

fn mark_for_deletion(file: &fs::File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: The handle and the input structure remain live for the call.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[test]
fn accepts_real_windows_names_and_refuses_unsafe_paths() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().join("Books");
    fs::create_dir_all(root.join("Éditions/Vol 01")).unwrap();
    fs::write(root.join("Éditions/Vol 01/book.EPUB"), b"book").unwrap();
    fs::write(fixture.path().join("outside.epub"), b"outside").unwrap();
    let archive = ArchiveTargets::open(&root).unwrap();
    let book = archive
        .inspect_epub(Path::new(r"ÉDITIONS\Vol 01/book.epub"))
        .unwrap();
    assert_eq!(bytes(book.file()), b"book");
    for name in [
        "",
        r"\outside.epub",
        r"C:outside.epub",
        r"C:\outside.epub",
        r"\\?\C:\outside.epub",
        r"\\.\NUL.epub",
        r"\\server.invalid\share\outside.epub",
        "../outside.epub",
        "Éditions/../outside.epub",
        "Éditions/./book.epub",
        "Éditions//book.epub",
        "Éditions /book.epub",
        "book.epub/",
        "book.epub:stream",
        "book.epub.",
        "name?.epub",
        "nul.epub",
        "COM¹.epub",
        "lPt² .epub",
        "conin$.epub",
        "CONOUT$ .epub",
        "notes.txt",
        ".ARCHEION/book.epub",
        ".Archeion-Native/book.epub",
        "nested/.archeion-native.initializing/book.epub",
        "com.archeion.desktop/book.epub",
    ] {
        assert_eq!(
            archive.new_epub(Path::new(name)).unwrap_err().kind(),
            ErrorKind::InvalidInput,
            "{name:?}"
        );
    }
    for path in [
        root.join("Éditions/../here"),
        root.join("Éditions/./Vol 01"),
    ] {
        assert_eq!(
            ArchiveTargets::open(&path).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }
    let canonical = root.canonicalize().unwrap();
    ArchiveTargets::open(&canonical).unwrap();
    assert_eq!(
        fs::read(fixture.path().join("outside.epub")).unwrap(),
        b"outside"
    );
    assert!(!root.join(".archeion-native").exists());
}

#[test]
fn inspects_an_epub_under_a_long_local_path() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let mut folder = PathBuf::new();
    for index in 0..6 {
        folder.push(format!("Series {index} {}", "x".repeat(90)));
    }
    let long_directory = root.join(&folder);
    assert!(long_directory.as_os_str().encode_wide().count() > 512);
    fs::create_dir_all(long_directory).unwrap();
    let relative = folder.join("Volume.epub");
    fs::write(root.join(&relative), b"long path").unwrap();
    let archive = ArchiveTargets::open(&root).unwrap();
    assert_eq!(
        bytes(archive.inspect_epub(&relative).unwrap().file()),
        b"long path"
    );
}

#[test]
fn refuses_junctions_including_a_cycle_and_a_rebound_parent() {
    let fixture = tempdir().unwrap();
    let outside = fixture.path().join("Archive sibling");
    let root = fixture.path().join("Archive");
    fs::create_dir_all(root.join("Real")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("book.epub"), b"outside").unwrap();
    let archive = ArchiveTargets::open(&root).unwrap();
    let destination = archive.new_epub(Path::new("Real/new.epub")).unwrap();
    fs::rename(root.join("Real"), root.join("Former")).unwrap();
    junction(&root.join("Real"), &outside);
    junction(&root.join("loop"), &root);
    assert_eq!(
        destination.authorize().unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    assert!(archive.inspect_epub(Path::new("Real/book.epub")).is_err());
    assert!(archive.inspect_folder(Path::new("loop")).is_err());
    assert!(ArchiveTargets::open(&root.join("Real")).is_err());
    assert!(ExistingTarget::import_source(&root.join("Real/book.epub"), ImportMode::Copy).is_err());
    assert_eq!(fs::read(outside.join("book.epub")).unwrap(), b"outside");
    assert!(!outside.join("new.epub").exists());
}

#[test]
fn refuses_a_file_symlink_where_creation_is_available() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().join("archive");
    fs::create_dir(&root).unwrap();
    let outside = fixture.path().join("unrelated.epub");
    fs::write(&outside, b"unrelated").unwrap();
    let relative = Path::new("Book.epub");
    let link = root.join(relative);
    match symlink_file(&outside, &link) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(1314) => {
            eprintln!("Symlink creation is unavailable to this Windows user");
            return;
        }
        Err(error) => panic!("symlink creation failed: {error}"),
    }
    let archive = ArchiveTargets::open(&root).unwrap();
    assert_eq!(
        archive.inspect_epub(relative).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    assert!(archive.change_epub(relative).is_err());
    assert!(archive.new_epub(relative).is_err());
    assert!(ExistingTarget::import_source(&link, ImportMode::Move).is_err());
    assert_eq!(fs::read(outside).unwrap(), b"unrelated");
}

fn short_name(path: &Path) -> OsString {
    let input: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut output = [0; 1024];
    // SAFETY: The input is null terminated and the output is writable for its supplied length.
    let length =
        unsafe { GetShortPathNameW(input.as_ptr(), output.as_mut_ptr(), output.len() as u32) };
    assert!(length > 0 && (length as usize) < output.len());
    PathBuf::from(OsString::from_wide(&output[..length as usize]))
        .file_name()
        .unwrap()
        .to_owned()
}

#[test]
fn resolves_short_names_for_collisions_and_protected_ancestry() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let metadata = root.join(".archeion-native");
    let ordinary = root.join("Ordinary folder with a long name");
    fs::create_dir(&metadata).unwrap();
    fs::create_dir(&ordinary).unwrap();
    fs::write(metadata.join("saved.epub"), b"protected").unwrap();
    let long_book = ordinary.join("An ordinary volume.epub");
    fs::write(&long_book, b"ordinary").unwrap();
    let archive = ArchiveTargets::open(root).unwrap();
    let metadata_alias = short_name(&metadata);
    let ordinary_alias = short_name(&ordinary);
    if metadata_alias == metadata.file_name().unwrap()
        || ordinary_alias == ordinary.file_name().unwrap()
    {
        eprintln!("Volume did not supply distinct 8.3 aliases");
        return;
    }
    let metadata_alias = Path::new(&metadata_alias);
    assert!(root.join(metadata_alias).is_dir());
    assert!(ArchiveTargets::open(&root.join(metadata_alias)).is_err());
    assert!(archive.inspect_folder(metadata_alias).is_err());
    assert!(
        archive
            .inspect_epub(&metadata_alias.join("saved.epub"))
            .is_err()
    );
    assert!(archive.new_epub(&metadata_alias.join("new.epub")).is_err());
    assert!(
        ExistingTarget::import_source(
            &root.join(metadata_alias).join("saved.epub"),
            ImportMode::Move
        )
        .is_err()
    );
    let ordinary_alias = Path::new(&ordinary_alias);
    assert!(archive.inspect_folder(ordinary_alias).is_ok());
    assert_eq!(
        archive.new_folder(ordinary_alias).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    let book_alias = short_name(&long_book);
    assert_ne!(book_alias, long_book.file_name().unwrap());
    let alias = ordinary_alias.join(book_alias);
    assert_eq!(
        bytes(archive.inspect_epub(&alias).unwrap().file()),
        b"ordinary"
    );
    let import = ExistingTarget::import_source(&root.join(alias), ImportMode::Copy).unwrap();
    assert_eq!(bytes(import.authorize().unwrap().file()), b"ordinary");
    let other_file = ordinary.join("An ordinary document.eputext");
    fs::write(&other_file, b"other format").unwrap();
    let alias = ordinary_alias.join(short_name(&other_file));
    assert_eq!(
        archive.inspect_epub(&alias).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        ExistingTarget::import_source(&root.join(alias), ImportMode::Copy)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(fs::read(metadata.join("saved.epub")).unwrap(), b"protected");
    assert!(!metadata.join("new.epub").exists());
}

fn basic_info(path: &Path) -> FILE_BASIC_INFO {
    let file = fs::File::open(path).unwrap();
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: The file and the writable buffer remain live for the call.
    assert_ne!(
        unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                std::ptr::from_mut(&mut info).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        },
        0,
        "{}",
        io::Error::last_os_error()
    );
    info
}

#[test]
fn refuses_different_bytes_even_when_windows_timestamps_were_restored() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let relative = Path::new("Book.epub");
    let path = root.join(relative);
    fs::write(&path, b"old").unwrap();
    let archive = ArchiveTargets::open(root).unwrap();
    let selection = archive.change_epub(relative).unwrap();
    let old = basic_info(&path);
    fs::write(&path, b"new").unwrap();
    let handle = fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .open(&path)
        .unwrap();
    // SAFETY: The file and the input structure remain live for the call.
    assert_ne!(
        unsafe {
            SetFileInformationByHandle(
                handle.as_raw_handle(),
                FileBasicInfo,
                std::ptr::from_ref(&old).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        },
        0,
        "{}",
        io::Error::last_os_error()
    );
    drop(handle);
    let restored = basic_info(&path);
    assert_eq!(restored.CreationTime, old.CreationTime);
    assert_eq!(restored.LastWriteTime, old.LastWriteTime);
    assert_eq!(restored.ChangeTime, old.ChangeTime);
    assert_eq!(
        selection.authorize().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(fs::read(path).unwrap(), b"new");
}

#[test]
fn rechecks_target_revision_before_opening_a_handle_for_change() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let path = root.join("Title.epub");
    let relative = Path::new("Title.epub");
    fs::write(&path, b"old contents").unwrap();
    let archive = ArchiveTargets::open(root).unwrap();
    let selection = archive.change_epub(relative).unwrap();
    let original_time = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, b"new contents").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(original_time)
        .unwrap();
    assert_eq!(
        selection.authorize().unwrap_err().kind(),
        ErrorKind::InvalidData
    );

    let selection = archive.change_epub(relative).unwrap();
    fs::rename(&path, root.join("Original.epub")).unwrap();
    fs::write(&path, b"new contents").unwrap();
    assert_eq!(
        selection.authorize().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(fs::read(&path).unwrap(), b"new contents");
    assert_eq!(
        fs::read(root.join("Original.epub")).unwrap(),
        b"new contents"
    );
}

#[test]
fn detects_replaced_archive_parent_and_destination_collision() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().join("Archive");
    fs::create_dir_all(root.join("Books")).unwrap();
    let archive = ArchiveTargets::open(&root).unwrap();
    let relative = Path::new("Books/Volume.epub");
    let selection = archive.new_epub(relative).unwrap();
    let guard = selection.authorize().unwrap();
    assert_eq!(guard.parent_and_name().1, "Volume.epub");
    assert!(fs::rename(root.join("Books"), root.join("Old")).is_err());
    // A new writer can still reserve the name. Reauthorization sees the actual collision.
    fs::write(root.join("Books/VOLUME.EPUB"), b"collision").unwrap();
    assert_eq!(
        selection.authorize().unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    drop(guard);

    fs::rename(root.join("Books"), root.join("Old")).unwrap();
    fs::create_dir(root.join("Books")).unwrap();
    assert_eq!(
        selection.authorize().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    let destination = archive.new_epub(relative).unwrap();
    fs::rename(&root, fixture.path().join("Previous archive")).unwrap();
    fs::create_dir_all(root.join("Books")).unwrap();
    assert_eq!(
        destination.authorize().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert!(archive.new_epub(relative).is_err());
    assert_eq!(
        fs::read(fixture.path().join("Previous archive/Old/VOLUME.EPUB")).unwrap(),
        b"collision"
    );
    assert!(!root.join(relative).exists());
}

#[test]
fn grants_only_selected_import_and_export_permissions() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let source = root.join("selected.epub");
    let unrelated = root.join("other.epub");
    fs::write(&source, b"source").unwrap();
    fs::write(&unrelated, b"unrelated").unwrap();
    let read = ExistingTarget::import_source(&source, ImportMode::Copy).unwrap();
    let copy = read.authorize().unwrap();
    assert_eq!(bytes(copy.file()), b"source");
    assert_eq!(
        mark_for_deletion(copy.file()).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert!(fs::write(&source, b"unrelated change").is_err());
    drop(copy);

    let destination = root.join("new export.epub");
    let export = NewTarget::export_file(&destination).unwrap();
    assert_eq!(
        export.authorize().unwrap().parent_and_name().1,
        "new export.epub"
    );
    fs::write(&destination, b"existing").unwrap();
    assert_eq!(
        export.authorize().unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    for rejected in [
        Path::new(r"\\server.invalid\share\book.epub"),
        Path::new(r"\\?\UNC\server.invalid\share\book.epub"),
        Path::new(r"\\.\C:\book.epub"),
        Path::new("relative.epub"),
    ] {
        assert_eq!(
            ExistingTarget::import_source(rejected, ImportMode::Move)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            NewTarget::export_file(rejected).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }
    let move_source = ExistingTarget::import_source(&source, ImportMode::Move).unwrap();
    let authorized = move_source.authorize().unwrap();
    mark_for_deletion(authorized.file()).unwrap();
    drop(authorized);
    assert!(!source.exists());
    assert_eq!(fs::read(unrelated).unwrap(), b"unrelated");
    assert_eq!(fs::read(destination).unwrap(), b"existing");
}

#[test]
fn epub_revision_refuses_an_oversized_source() {
    let fixture = tempdir().unwrap();
    let path = fixture.path().join("Large.epub");
    fs::File::create(&path)
        .unwrap()
        .set_len(epub::MAX_LOCAL_EPUB_BYTES + 1)
        .unwrap();
    assert_eq!(
        ExistingTarget::import_source(&path, ImportMode::Copy)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(
        fs::metadata(path).unwrap().len(),
        epub::MAX_LOCAL_EPUB_BYTES + 1
    );
}

#[test]
fn rejects_locked_read_only_and_hard_linked_changes() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let path = root.join("Book.epub");
    fs::write(&path, b"original").unwrap();
    let archive = ArchiveTargets::open(root).unwrap();
    let relative = Path::new("Book.epub");
    let selected = archive.change_epub(relative).unwrap();
    let exclusive = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert_eq!(selected.authorize().unwrap_err().raw_os_error(), Some(32));
    drop(exclusive);

    let permissions = fs::metadata(&path).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    assert!(archive.inspect_epub(relative).is_ok());
    assert_eq!(
        archive.change_epub(relative).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    fs::set_permissions(&path, permissions).unwrap();

    let outside = root.join("other.epub");
    fs::hard_link(&path, &outside).unwrap();
    assert_eq!(
        archive.change_epub(relative).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(&outside).unwrap(), b"original");
}

#[test]
fn rejects_folder_moves_into_their_own_tree_or_other_archives() {
    let fixture = tempdir().unwrap();
    let root = fixture.path().join("main");
    let other = fixture.path().join("other");
    fs::create_dir_all(root.join("Collection/Nested")).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(root.join("Collection/book.epub"), b"book").unwrap();
    let archive = ArchiveTargets::open(&root).unwrap();
    let folder = archive.change_folder(Path::new("Collection")).unwrap();
    let inside = archive
        .new_folder(Path::new("COLLECTION/Nested/Changed"))
        .unwrap();
    assert_eq!(
        inside.authorize_move_from(&folder).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );

    let outside = ArchiveTargets::open(&other)
        .unwrap()
        .new_folder(Path::new("Destination"))
        .unwrap();
    assert_eq!(
        outside.authorize_move_from(&folder).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    let sibling = archive.new_folder(Path::new("Collection sibling")).unwrap();
    assert!(
        sibling
            .authorize_move_from(&folder)
            .unwrap()
            .move_source()
            .is_some()
    );
    assert_eq!(
        fs::read(root.join("Collection/book.epub")).unwrap(),
        b"book"
    );
    assert!(!other.join("Destination").exists());
}

#[test]
fn a_move_to_the_same_parent_still_checks_the_source_revision() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    fs::write(root.join("Volume.epub"), b"old").unwrap();
    let archive = ArchiveTargets::open(root).unwrap();
    let source = archive.change_epub(Path::new("Volume.epub")).unwrap();
    let destination = archive.new_epub(Path::new("Renamed.epub")).unwrap();
    fs::write(root.join("Volume.epub"), b"new contents").unwrap();
    assert_eq!(
        destination.authorize_move_from(&source).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(fs::read(root.join("Volume.epub")).unwrap(), b"new contents");
    assert!(!root.join("Renamed.epub").exists());
}

#[test]
fn cleanup_is_limited_to_direct_files_in_a_recognized_native_cache() {
    let fixture = tempdir().unwrap();
    let root = fixture.path();
    let archive = ArchiveTargets::open(root).unwrap();
    assert!(archive.cleanup_cache_file(OsStr::new("cover.bin")).is_err());
    assert!(!root.join(".archeion-native").exists());
    let storage = ArchiveStorage::open_or_initialize(root).unwrap();
    let cache = storage.metadata().join("cache");
    let recovery = storage.metadata().join("recovery");
    fs::create_dir_all(cache.join("unknown directory")).unwrap();
    fs::create_dir(&recovery).unwrap();
    fs::write(cache.join("cover.bin"), b"derived").unwrap();
    fs::write(recovery.join("saved.epub"), b"recovery").unwrap();
    fs::write(root.join("book.epub"), b"book").unwrap();
    fs::hard_link(recovery.join("saved.epub"), cache.join("alias.epub")).unwrap();
    junction(&cache.join("redirect"), &recovery);
    for rejected in [
        "../recovery/saved.epub",
        "unknown directory",
        "redirect",
        "alias.epub",
    ] {
        assert!(archive.cleanup_cache_file(OsStr::new(rejected)).is_err());
    }

    let cleanup = archive.cleanup_cache_file(OsStr::new("cover.bin")).unwrap();
    let authorized = cleanup.authorize().unwrap();
    mark_for_deletion(authorized.file()).unwrap();
    drop(authorized);
    assert!(!cache.join("cover.bin").exists());
    assert_eq!(fs::read(recovery.join("saved.epub")).unwrap(), b"recovery");
    assert_eq!(fs::read(root.join("book.epub")).unwrap(), b"book");
    fs::write(storage.metadata().join("layout"), b"newer layout").unwrap();
    assert_eq!(
        archive
            .cleanup_cache_file(OsStr::new("alias.epub"))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
}

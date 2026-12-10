use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::{Mutex, mpsc},
    time::Duration,
};

use windows_sys::Win32::Storage::FileSystem::SetFileAttributesW;

use super::*;

const TIMEOUT: Duration = Duration::from_secs(20);

fn watched(root: &Path) -> (ArchiveWatch, mpsc::Receiver<()>) {
    let (wakes, woken) = mpsc::channel();
    let archive = ArchiveTargets::open(root).unwrap();
    let watch = ArchiveWatch::start(&archive, move || {
        let _ = wakes.send(());
    })
    .unwrap();
    (watch, woken)
}

/// Waits until the watch has news and returns all of it.
fn next(watch: &ArchiveWatch, woken: &mpsc::Receiver<()>) -> Observed {
    woken
        .recv_timeout(TIMEOUT)
        .expect("the watch reported nothing");
    watch.take()
}

fn protect(path: &Path) {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is a NUL-terminated path that outlives the call.
    let set = unsafe {
        SetFileAttributesW(
            wide.as_ptr(),
            FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_DIRECTORY,
        )
    };
    assert_ne!(set, 0, "{}", io::Error::last_os_error());
}

#[test]
fn books_and_folders_affect_the_archive_but_other_files_and_storage_do_not() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    for folder in [
        "Fiction/.archeion",
        ".archeion-native/books",
        "$RECYCLE.BIN",
        "Fiction/Kept",
    ] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    for file in ["Book.epub", "notes.txt", "Fiction/cover.jpg"] {
        fs::write(root.join(file), []).unwrap();
    }
    protect(&root.join("$RECYCLE.BIN"));
    // Below the top level, a protected folder belongs to the user.
    protect(&root.join("Fiction/Kept"));
    let directory = ArchiveTargets::open(root).unwrap().open_root().unwrap();
    let affects = |name: &str| affects(&directory, Path::new(name));

    assert!(affects("Book.epub"));
    assert!(affects(r"Fiction\Gone.EPUB"));
    // A short alias may hide an EPUB's extension.
    assert!(affects("BOOK~1.EPU"));
    assert!(affects("Fiction"));
    assert!(affects(r"Fiction\Kept\Book.epub"));
    // A removed name may have been a folder.
    assert!(affects("Removed"));
    assert!(affects(r"Fiction\removed.txt"));

    assert!(!affects("notes.txt"));
    assert!(!affects(r"Fiction\cover.jpg"));
    assert!(!affects(".archeion-native"));
    assert!(!affects(r".archeion-native\books\books.json"));
    assert!(!affects(r"Fiction\.archeion\Book.epub"));
    assert!(!affects("$RECYCLE.BIN"));
    assert!(!affects(r"$RECYCLE.BIN\$R1.epub"));
}

#[test]
fn a_malformed_batch_counts_as_a_change() {
    fn record(next: u32, name: &str) -> Vec<u8> {
        let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut record = Vec::new();
        record.extend(next.to_le_bytes());
        record.extend(1u32.to_le_bytes());
        record.extend(u32::try_from(name.len()).unwrap().to_le_bytes());
        record.extend(name);
        record
    }
    let named = |batch: &[u8]| records(batch).collect::<Vec<_>>();

    let mut batch = record(24, "a.epub");
    batch.resize(24, 0);
    batch.extend(record(0, r"b\c"));
    assert_eq!(
        named(&batch),
        [Some(PathBuf::from("a.epub")), Some(PathBuf::from(r"b\c"))]
    );

    // A name past the batch, an odd name length, a header past the batch
    // and a next record inside this one's header.
    let past = record(0, "a.epub");
    assert_eq!(named(&past[..past.len() - 2]), [None]);
    let mut odd = record(0, "a");
    odd[8] = 1;
    assert_eq!(named(&odd), [None]);
    assert_eq!(named(&record(0, "a")[..10]), [None]);
    assert_eq!(named(&record(4, "a")), [None]);
    let mut beyond = record(16, "a");
    beyond.extend([0; 4]);
    assert_eq!(named(&beyond), [Some(PathBuf::from("a")), None]);
}

#[test]
fn external_book_and_folder_changes_wake_the_watch() {
    type Change = fn(&Path);
    let changes: [(&str, Change); 6] = [
        ("add", |root| {
            fs::write(root.join("New.epub"), b"new").unwrap()
        }),
        ("modify", |root| {
            fs::write(root.join("Fiction/Book.epub"), b"changed").unwrap();
        }),
        ("rename", |root| {
            fs::rename(
                root.join("Fiction/Book.epub"),
                root.join("Fiction/Renamed.epub"),
            )
            .unwrap();
        }),
        ("move", |root| {
            fs::rename(root.join("Fiction/Book.epub"), root.join("Moved.epub")).unwrap();
        }),
        ("remove", |root| {
            fs::remove_file(root.join("Fiction/Book.epub")).unwrap()
        }),
        ("rename a folder", |root| {
            fs::rename(root.join("Fiction"), root.join("Novels")).unwrap();
        }),
    ];
    for (kind, change) in changes {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("Fiction")).unwrap();
        fs::write(root.path().join("Fiction/Book.epub"), b"book").unwrap();
        let (watch, woken) = watched(root.path());
        change(root.path());
        let observed = next(&watch, &woken);
        assert!(observed.changed, "{kind}");
        assert!(!observed.overflowed, "{kind}");
        assert!(observed.interrupted.is_none(), "{kind}");
    }
}

#[test]
fn notifications_lost_to_an_overflow_count_as_a_change() {
    let root = tempfile::tempdir().unwrap();
    let archive = ArchiveTargets::open(root.path()).unwrap();
    let (wakes, woken) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    // The watch's thread stays in `wake` until released, so the kernel has
    // to keep every later notification itself.
    let watch = ArchiveWatch::start(&archive, move || {
        let _ = wakes.send(());
        let _ = held.lock().unwrap().recv_timeout(TIMEOUT);
    })
    .unwrap();
    fs::write(root.path().join("First.epub"), []).unwrap();
    woken.recv_timeout(TIMEOUT).unwrap();
    let first = watch.take();
    assert!(first.changed && !first.overflowed);

    // Unrelated files can fill the 64 KiB kernel buffer before the EPUB arrives.
    let suffix = "x".repeat(128);
    for index in 0..400 {
        let name = format!("{index:03}-{suffix}.tmp");
        fs::write(root.path().join(name), []).unwrap();
    }
    fs::write(root.path().join("Missed.epub"), []).unwrap();
    drop(release);
    let overflowed = (0..4).any(|_| {
        woken.recv_timeout(TIMEOUT).unwrap();
        let observed = watch.take();
        assert!(observed.interrupted.is_none());
        observed.overflowed && observed.changed
    });
    assert!(overflowed);
}

#[test]
fn removing_the_watched_folder_interrupts_the_watch() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("Archive");
    fs::create_dir(&root).unwrap();
    let (watch, woken) = watched(&root);
    // The watch never keeps the user from removing the folder.
    fs::remove_dir(&root).unwrap();
    let observed = next(&watch, &woken);
    assert!(observed.interrupted.is_some(), "{observed:?}");
    drop(watch);
    assert!(!root.exists());
}

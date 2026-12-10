//! Live refresh of the presented archive (ARC-013, BE-009, RT-010, RT-013).
//!
//! Each test changes a real archive folder outside the host process and
//! checks what the Library presents and what the book catalog records.

use std::{
    io::{Cursor, Write},
    process::Command,
    time::SystemTime,
};

use domain::preferences::{PreferenceChange, PreferencesStore};
use serde_json::Value;
use windows::Win32::UI::Accessibility::UIA_ButtonControlTypeId;
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE, LocalFree},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        Threading::{GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION},
    },
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{
    archives::{
        add_books, catalog, hold_scan, identity, invoke, named, only, resume_scan, seed, shows,
        wait_named, wait_shows,
    },
    commands::requests,
    *,
};

/// One book record in the archive's saved catalog.
#[derive(Debug)]
struct Record {
    id: String,
    path: String,
    detached: bool,
    title: Option<String>,
    modified: i64,
}

fn records(folder: &Path) -> Vec<Record> {
    let Ok(bytes) = fs::read(catalog(folder)) else {
        return Vec::new();
    };
    let catalog: Value = serde_json::from_slice(&bytes).unwrap();
    catalog["data"]["books"]
        .as_array()
        .unwrap()
        .iter()
        .map(|book| Record {
            id: book["id"].as_str().unwrap().to_owned(),
            path: book["path"].as_str().unwrap().to_owned(),
            detached: book["detached"].as_bool().unwrap(),
            title: book["title"].as_str().map(str::to_owned),
            modified: book["modified"].as_i64().unwrap(),
        })
        .collect()
}

/// The book recorded at `path`, once there is one that `accept` accepts.
fn wait_record(folder: &Path, path: &str, accept: impl Fn(&Record) -> bool) -> Record {
    wait_for(&format!("the record of {path}"), || {
        records(folder)
            .into_iter()
            .find(|record| record.path == path && !record.detached && accept(record))
    })
}

/// Whether the host process runs a thread named `archive-watch`.
fn watching(process: &Process) -> bool {
    let pid = process.0.id();
    // SAFETY: Takes a snapshot of the system's threads; closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    assert_ne!(snapshot, INVALID_HANDLE_VALUE);
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut found = false;
    // SAFETY: `entry` is sized for the snapshot calls, and each thread handle
    // and description is released after use.
    unsafe {
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more && !found {
            if entry.th32OwnerProcessID == pid {
                let thread = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    let mut name = std::ptr::null_mut();
                    if GetThreadDescription(thread, &mut name) >= 0 && !name.is_null() {
                        let length = (0..).take_while(|&i| *name.add(i) != 0).count();
                        found = String::from_utf16_lossy(std::slice::from_raw_parts(name, length))
                            == "archive-watch";
                        LocalFree(name.cast());
                    }
                    CloseHandle(thread);
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

/// A minimal EPUB of the publication `identifier` titled `title`.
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
            r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="book">{identifier}</dc:identifier><dc:title>{title}</dc:title><dc:language>en</dc:language></metadata><manifest><item id="chapter" href="chapter.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="chapter"/></spine></package>"#
        ),
    );
    entry(
        "chapter.xhtml",
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter</title></head><body><p>Text.</p></body></html>"#.into(),
    );
    writer.finish().unwrap().into_inner()
}

#[test]
fn external_changes_update_the_presented_library_and_keep_book_identity() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub", "Fiction/Two.epub"]);
    let mut process = Process::spawn(root.path(), &identity("live"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "2 books in 1 folder.");
    let one = wait_record(&alpha, "One.epub", |_| true);
    let two = wait_record(&alpha, r"Fiction\Two.epub", |_| true);

    // Add.
    add_books(&alpha, &["Three.epub"]);
    wait_shows(main, "3 books in 1 folder.");
    let three = wait_record(&alpha, "Three.epub", |_| true);

    // Rename and move keep each book's identity.
    fs::rename(alpha.join("One.epub"), alpha.join("First.epub")).unwrap();
    wait_record(&alpha, "First.epub", |record| record.id == one.id);
    fs::create_dir(alpha.join("Moved")).unwrap();
    fs::rename(alpha.join("Fiction/Two.epub"), alpha.join("Moved/Two.epub")).unwrap();
    wait_shows(main, "3 books in 2 folders.");
    wait_record(&alpha, r"Moved\Two.epub", |record| record.id == two.id);

    // Modify.
    let earlier = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(alpha.join("Three.epub"))
        .unwrap()
        .set_modified(earlier)
        .unwrap();
    wait_record(&alpha, "Three.epub", |record| {
        record.id == three.id && record.modified != three.modified
    });

    // Remove: the record stays, reported missing.
    fs::remove_file(alpha.join("First.epub")).unwrap();
    wait_shows(main, "2 books in 2 folders.");
    assert!(shows(main, "1 book is missing."));
    assert!(records(&alpha).iter().any(|record| record.id == one.id));
    close(main);
    assert!(process.exit().success());
}

#[test]
fn unsafe_or_conflicting_targets_never_take_over_a_record() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub", "Two.epub"]);
    let outside = root.path().join("Outside");
    add_books(&outside, &["Elsewhere.epub", "Also.epub"]);
    let mut process = Process::spawn(root.path(), &identity("unsafe"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "2 books.");
    let one = wait_record(&alpha, "One.epub", |_| true);

    // Another publication overwrites a book in place: it becomes a new book
    // and the old record keeps its place for recovery.
    fs::write(alpha.join("One.epub"), epub("urn:archeion:other", "Other")).unwrap();
    wait_shows(main, "1 book is missing.");
    let replacement = wait_record(&alpha, "One.epub", |record| {
        record.title.as_deref() == Some("Other")
    });
    assert_ne!(replacement.id, one.id);
    let kept = records(&alpha)
        .into_iter()
        .find(|record| record.id == one.id)
        .unwrap();
    assert!(kept.detached);
    assert_eq!(kept.title.as_deref(), Some("Original"));

    // A junction to another folder is reported, never followed.
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(alpha.join("Linked"))
        .arg(&outside)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    wait_shows(main, "Some folders or files could not be read.");
    assert!(shows(main, "2 books in 1 folder."));
    assert!(
        records(&alpha)
            .iter()
            .all(|record| !record.path.starts_with("Linked"))
    );
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_change_during_running_work_is_reconciled_after_it() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let mut process = Process::spawn(root.path(), &identity("again"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");

    // The refresh for Two lists the folder, then waits to publish while
    // Three arrives: Three is reconciled by the work that follows (RT-010).
    fs::write(root.path().join("hold-library-publish-Alpha"), []).unwrap();
    add_books(&alpha, &["Two.epub"]);
    wait_for("the listed refresh", || {
        root.path()
            .join("library-publish-Alpha-started")
            .exists()
            .then_some(())
    });
    add_books(&alpha, &["Three.epub"]);
    let settled = requests(root.path(), "library-settled");
    fs::write(root.path().join("resume-library-publish-Alpha"), []).unwrap();
    wait_shows(main, "3 books.");
    assert_eq!(requests(root.path(), "library-settled") - settled, 2);
    wait_record(&alpha, "Three.epub", |_| true);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_failed_refresh_keeps_the_books_and_offers_a_rescan() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let mut process = Process::spawn(root.path(), &identity("failed-refresh"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");

    fs::write(catalog(&alpha), "not a catalog").unwrap();
    add_books(&alpha, &["Two.epub"]);
    wait_named(main, "Live refresh paused");
    assert!(shows(main, "1 book."));
    assert!(!named(main, "Could not open this archive"));

    fs::remove_file(catalog(&alpha)).unwrap();
    invoke(main, "Rescan archive", UIA_ButtonControlTypeId);
    wait_shows(main, "2 books.");
    wait_for("the notice retired", || {
        (!named(main, "Live refresh paused")).then_some(())
    });
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_burst_that_overflows_reconciles_the_whole_archive_once_it_settles() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    // The watch's thread waits at its first news, so later notifications
    // collect in the kernel until they overflow.
    fs::write(root.path().join("hold-library-watch-Alpha"), []).unwrap();
    let mut process = Process::spawn(root.path(), &identity("overflow"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");
    add_books(&alpha, &["Two.epub"]);
    wait_for("the held watch", || {
        root.path()
            .join("library-watch-Alpha-started")
            .exists()
            .then_some(())
    });
    let burst: Vec<String> = (0..600)
        .map(|index| format!("Burst/{index:03} a book whose long name fills the buffer.epub"))
        .collect();
    let burst: Vec<&str> = burst.iter().map(String::as_str).collect();
    add_books(&alpha, &burst);
    let settled = requests(root.path(), "library-settled");
    fs::write(root.path().join("resume-library-watch-Alpha"), []).unwrap();

    wait_shows(main, "602 books in 1 folder.");
    assert!(requests(root.path(), "library-overflow") >= 1);
    let present = records(&alpha)
        .iter()
        .filter(|record| !record.detached)
        .count();
    assert_eq!(present, 602);
    // The whole burst reconciles in a few passes, not one per change.
    assert!(requests(root.path(), "library-settled") - settled <= 3);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_stopped_watch_is_reported_and_a_rescan_resumes_live_refresh() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let mut process = Process::spawn(root.path(), &identity("stopped"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");
    assert!(watching(&process));

    // Removing the folder stops the watch. The Library keeps its snapshot
    // and says that it may fall behind (STATE-025, ARC-013).
    fs::remove_dir_all(&alpha).unwrap();
    wait_named(main, "Live refresh paused");
    wait_for("the stopped watch released", || {
        (!watching(&process)).then_some(())
    });
    assert!(!named(main, "Could not open this archive"));

    // The folder returns; a rescan reconciles it and watches it again.
    add_books(&alpha, &["One.epub", "Two.epub"]);
    invoke(main, "Rescan archive", UIA_ButtonControlTypeId);
    wait_shows(main, "2 books.");
    wait_for("the notice retired", || {
        (!named(main, "Live refresh paused")).then_some(())
    });
    assert!(watching(&process));
    assert_eq!(requests(root.path(), "library-rescan"), 1);
    add_books(&alpha, &["Three.epub"]);
    wait_shows(main, "3 books.");
    close(main);
    assert!(process.exit().success());
}

#[test]
fn live_refresh_follows_its_preference_and_ends_with_the_library_window() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let store = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    store.update(PreferenceChange::LiveWatcher(false)).unwrap();
    let identity = identity("preference");

    // Off: the archive is reconciled but not watched (SET-002).
    hold_scan(root.path(), "Alpha");
    let mut process = Process::spawn(root.path(), &identity);
    let main = only(&process, WindowKind::Main);
    resume_scan(root.path(), "Alpha");
    wait_shows(main, "1 book.");
    assert!(!watching(&process));
    close(main);
    assert!(process.exit().success());

    // On: the watch lives while Main presents the archive (RT-013).
    store.update(PreferenceChange::LiveWatcher(true)).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");
    assert!(watching(&process));
    invoke_ready_button(main, WindowKind::About.title());
    let about = wait_for("About", || {
        process.windows(WindowKind::About.title()).first().copied()
    });
    close(main);
    wait_for("the watch released with Main", || {
        (!watching(&process)).then_some(())
    });
    close(about);
    assert!(process.exit().success());
}

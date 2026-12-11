//! Startup routing and live refresh in the production host (ARC-005 to
//! ARC-008, ARC-013, DAM-005).
//!
//! Each test runs the production host in its own process over a disposable
//! data root and archive folders, and reads what it presents through UI
//! Automation. Window-free archive and Library behavior is covered by the
//! headless tests in `host::library` and `views`.

use domain::archive_registry::ArchiveRegistry;
use windows::Win32::{
    System::Variant::VARIANT,
    UI::Accessibility::{
        TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
        UIA_FullDescriptionPropertyId, UIA_ListItemControlTypeId, UIA_NamePropertyId,
        UIA_TextControlTypeId,
    },
};
use windows::core::BSTR;

use super::*;

const OPEN_FOLDER: &str = "Open existing folder…";
const CREATE: &str = "Create new archive…";

fn registry(root: &Path) -> ArchiveRegistry {
    ArchiveRegistry::open(root, Installation::Development).unwrap()
}

/// Registers a new folder `name` in `root`, active when `active`.
fn seed(root: &Path, name: &str, active: bool) -> PathBuf {
    let folder = root.join(name);
    fs::create_dir(&folder).unwrap();
    let registry = registry(root);
    let id = registry.register(&folder).unwrap().id;
    if active {
        registry.activate(id).unwrap();
    }
    folder
}

fn add_books(folder: &Path, books: &[&str]) {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../domain/tests/fixtures/original.epub");
    for book in books {
        let path = folder.join(book);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(&fixture, path).unwrap();
    }
}

fn identity(case: &str) -> String {
    format!(
        "com.archeion.native.test.archives.{case}.{}",
        std::process::id()
    )
}

/// Waits for the one window of `kind`, and checks that the other of Main
/// and Archive Manager is not open beside it.
fn only(process: &Process, kind: WindowKind) -> HWND {
    let other = match kind {
        WindowKind::Main => WindowKind::ArchiveManager,
        _ => WindowKind::Main,
    };
    let window = wait_for(kind.title(), || {
        let windows = process.windows(kind.title());
        assert!(windows.len() <= 1, "two {} windows", kind.title());
        windows.first().copied()
    });
    // A window that just closed can still be listed for a moment.
    wait_for(&format!("{} alone", kind.title()), || {
        process.windows(other.title()).is_empty().then_some(())
    });
    window
}

/// Whether the window shows text with this exact accessible name now.
fn shows(window: HWND, text: &str) -> bool {
    with_automation(|automation| {
        // SAFETY: Builds a condition and queries the host's window on this thread.
        unsafe {
            let condition = automation
                .CreateAndCondition(
                    &automation
                        .CreatePropertyCondition(
                            UIA_NamePropertyId,
                            &VARIANT::from(BSTR::from(text)),
                        )
                        .unwrap(),
                    &automation
                        .CreatePropertyCondition(
                            UIA_ControlTypePropertyId,
                            &VARIANT::from(UIA_TextControlTypeId.0),
                        )
                        .unwrap(),
                )
                .unwrap();
            automation
                .ElementFromHandle(AutomationWindow(window))
                .and_then(|root| root.FindFirst(TreeScope_Descendants, &condition))
                .is_ok()
        }
    })
}

fn enabled(window: HWND, label: &str) -> bool {
    // SAFETY: Reads a property of an element of the host's window.
    find(
        window,
        label,
        Some(UIA_ButtonControlTypeId),
        |element| unsafe {
            element
                .CurrentIsEnabled()
                .ok()
                .map(|enabled| enabled.as_bool())
        },
    )
}

/// The accessible description of an archive row.
fn row(window: HWND, archive: &str) -> String {
    // SAFETY: Reads a property of an element of the host's window.
    find(
        window,
        archive,
        Some(UIA_ListItemControlTypeId),
        |element| unsafe {
            let value = element
                .GetCurrentPropertyValue(UIA_FullDescriptionPropertyId)
                .ok()?;
            Some(BSTR::try_from(&value).ok()?.to_string())
        },
    )
}

/// The book rows the list presents, as their accessible descriptions with
/// `/` separators, sorted. A description is the book's file relative to the
/// archive, then `Missing` when the archive no longer has it there
/// (LIB-001). The fixture has no author, so nothing precedes the file.
fn books(window: HWND) -> Vec<String> {
    with_automation(|automation| {
        // SAFETY: Builds a condition and reads the host's window on this thread.
        unsafe {
            let items = automation
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_ListItemControlTypeId.0),
                )
                .unwrap();
            let Ok(all) = automation
                .ElementFromHandle(AutomationWindow(window))
                .and_then(|root| root.FindAll(TreeScope_Descendants, &items))
            else {
                return Vec::new();
            };
            let mut rows: Vec<String> = (0..all.Length().unwrap_or(0))
                .filter_map(|index| all.GetElement(index).ok())
                .filter_map(|item| {
                    let value = item
                        .GetCurrentPropertyValue(UIA_FullDescriptionPropertyId)
                        .ok()?;
                    Some(BSTR::try_from(&value).ok()?.to_string().replace('\\', "/"))
                })
                .filter(|description| description.contains(".epub"))
                .collect();
            rows.sort();
            rows
        }
    })
}

/// Waits until the list presents exactly `expected`.
fn wait_books(window: HWND, expected: &[&str]) {
    wait_for(&format!("the books {expected:?}"), || {
        (books(window) == expected).then_some(())
    });
}

#[test]
fn a_first_launch_waits_for_an_archive_and_closing_archive_manager_exits() {
    let root = tempfile::tempdir().unwrap();
    let mut process = Process::spawn(root.path(), &identity("first"));
    let manager = only(&process, WindowKind::ArchiveManager);
    find(manager, "No archives yet", None, |_| Some(()));
    assert!(enabled(manager, OPEN_FOLDER));
    assert!(enabled(manager, CREATE));

    // A cancelled picker returns to the same list and changes nothing.
    fs::write(root.path().join("pick-cancel"), []).unwrap();
    invoke_ready_button(manager, OPEN_FOLDER);
    wait_for("the cancelled picker", || {
        (!root.path().join("pick-cancel").exists()).then_some(())
    });
    wait_for("the list available again", || {
        enabled(manager, OPEN_FOLDER).then_some(())
    });
    assert!(process.windows(WindowKind::Main.title()).is_empty());

    // Closing without a selection exits without fabricating a Library.
    close(manager);
    assert!(process.exit().success());
    assert!(registry(root.path()).read().unwrap().archives().is_empty());
}

#[test]
fn the_last_archive_opens_directly_and_an_unavailable_one_waits_for_recovery() {
    let root = tempfile::tempdir().unwrap();
    let identity = identity("last");
    let library = seed(root.path(), "Library", true);

    let mut process = Process::spawn(root.path(), &identity);
    let main = only(&process, WindowKind::Main);
    find(main, "Library", None, |_| Some(()));
    close(main);
    assert!(process.exit().success());

    // An unavailable last archive is never presented: Archive Manager
    // explains it and Main never opens (ARC-006, DAM-005).
    fs::rename(&library, root.path().join("Moved")).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let manager = only(&process, WindowKind::ArchiveManager);
    wait_for("the unavailable row", || {
        row(manager, "Library")
            .contains("Folder not found")
            .then_some(())
    });
    assert!(process.windows(WindowKind::Main.title()).is_empty());
    close(manager);
    assert!(process.exit().success());
}

/// Changes made to a real archive folder outside the host reach the
/// presented Library through the Windows directory watch (ARC-013). An
/// external move keeps the book's record at its new path instead of leaving
/// it missing beside a new book, and a deleted file stays listed as missing.
/// The catalog's identity evidence is covered by the `domain` tests.
#[test]
fn external_changes_update_the_presented_library() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub", "Fiction/Two.epub"]);
    let mut process = Process::spawn(root.path(), &identity("live"));
    let main = only(&process, WindowKind::Main);
    wait_books(main, &["Fiction/Two.epub", "One.epub"]);

    add_books(&alpha, &["Three.epub"]);
    wait_books(main, &["Fiction/Two.epub", "One.epub", "Three.epub"]);
    assert!(shows(main, "3 books"));

    fs::create_dir(alpha.join("Moved")).unwrap();
    fs::rename(alpha.join("Fiction/Two.epub"), alpha.join("Moved/Two.epub")).unwrap();
    wait_books(main, &["Moved/Two.epub", "One.epub", "Three.epub"]);

    fs::remove_file(alpha.join("One.epub")).unwrap();
    wait_books(main, &["Moved/Two.epub", "One.epub. Missing", "Three.epub"]);
    assert!(shows(main, "3 books"));
    close(main);
    assert!(process.exit().success());
}

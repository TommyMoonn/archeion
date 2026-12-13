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
        UIA_FullDescriptionPropertyId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
        UIA_NamePropertyId,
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

/// The availability of each book the Library's collection presents, as
/// `Missing` or `Available`, sorted: whether an item's description names it
/// missing (LIB-001). The fixture books share one title, so the collection
/// tells them apart only by their availability and count.
fn books(window: HWND) -> Vec<&'static str> {
    with_automation(|automation| {
        // SAFETY: Builds conditions and reads the host's window on this thread.
        unsafe {
            let list = automation
                .CreateAndCondition(
                    &automation
                        .CreatePropertyCondition(
                            UIA_ControlTypePropertyId,
                            &VARIANT::from(UIA_ListControlTypeId.0),
                        )
                        .unwrap(),
                    &automation
                        .CreatePropertyCondition(
                            UIA_NamePropertyId,
                            &VARIANT::from(BSTR::from("Books")),
                        )
                        .unwrap(),
                )
                .unwrap();
            let items = automation
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_ListItemControlTypeId.0),
                )
                .unwrap();
            let Ok(all) = automation
                .ElementFromHandle(AutomationWindow(window))
                .and_then(|root| root.FindFirst(TreeScope_Descendants, &list))
                .and_then(|list| list.FindAll(TreeScope_Descendants, &items))
            else {
                return Vec::new();
            };
            let mut books: Vec<&'static str> = (0..all.Length().unwrap_or(0))
                .filter_map(|index| all.GetElement(index).ok())
                .map(|item| {
                    let missing = item
                        .GetCurrentPropertyValue(UIA_FullDescriptionPropertyId)
                        .ok()
                        .and_then(|value| BSTR::try_from(&value).ok())
                        .is_some_and(|description| {
                            description
                                .to_string()
                                .split(". ")
                                .any(|part| part == "Missing")
                        });
                    if missing { "Missing" } else { "Available" }
                })
                .collect();
            books.sort_unstable();
            books
        }
    })
}

/// Waits until the collection presents exactly `expected`.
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
/// it missing beside a new book, and a deleted file stays listed as missing:
/// after both, three books show, one of them missing, where an unreconciled
/// move would show four with two missing. The catalog's identity evidence is
/// covered by the `domain` tests.
#[test]
fn external_changes_update_the_presented_library() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub", "Fiction/Two.epub"]);
    let mut process = Process::spawn(root.path(), &identity("live"));
    let main = only(&process, WindowKind::Main);
    wait_books(main, &["Available", "Available"]);

    add_books(&alpha, &["Three.epub"]);
    wait_books(main, &["Available", "Available", "Available"]);

    fs::create_dir(alpha.join("Moved")).unwrap();
    fs::rename(alpha.join("Fiction/Two.epub"), alpha.join("Moved/Two.epub")).unwrap();
    fs::remove_file(alpha.join("One.epub")).unwrap();
    wait_books(main, &["Available", "Available", "Missing"]);
    close(main);
    assert!(process.exit().success());
}

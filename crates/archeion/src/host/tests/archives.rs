//! Archive Manager and startup routing in the native host (ARC-005 to
//! ARC-008, DAM-001 to DAM-010).
//!
//! Each test runs the production host in its own process over a disposable
//! data root and archive folders. Controls are driven through UI
//! Automation patterns and the folder picker is scripted, so no test needs
//! the desktop foreground.

use domain::archive_registry::{ArchiveRegistry, Availability, create_destination};
use domain::book_catalog::BookCatalog;
use domain::preferences::{PreferenceChange, StartupBehavior};
use windows::{
    Win32::UI::Accessibility::{
        IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationValuePattern,
        UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID, UIA_ExpandCollapsePatternId,
        UIA_InvokePatternId, UIA_ListItemControlTypeId, UIA_MenuControlTypeId,
        UIA_MenuItemControlTypeId, UIA_ProgressBarControlTypeId, UIA_TextControlTypeId,
        UIA_ValuePatternId,
    },
    core::BSTR,
};

use super::{
    accessibility::{focused, in_foreground},
    choices::bounds,
    choices::{enabled, find},
    commands::requests,
    menus::{description, present, wait_closed, wait_for_count, wait_open, with_automation},
    *,
};

const OPEN_FOLDER: &str = "Open existing folder…";
const CREATE: &str = "Create new archive…";

fn registry(root: &Path) -> ArchiveRegistry {
    ArchiveRegistry::open(root, Installation::Development).unwrap()
}

/// Registers a new folder `name` in `root`, active when `active`.
pub(super) fn seed(root: &Path, name: &str, active: bool) -> PathBuf {
    let folder = root.join(name);
    fs::create_dir(&folder).unwrap();
    let registry = registry(root);
    let id = registry.register(&folder).unwrap().id;
    if active {
        registry.activate(id).unwrap();
    }
    folder
}

pub(super) fn identity(case: &str) -> String {
    format!(
        "com.archeion.native.test.archives.{case}.{}",
        std::process::id()
    )
}

/// Waits for the one window of `kind`, and checks that the other of Main
/// and Archive Manager is not open beside it.
pub(super) fn only(process: &Process, kind: WindowKind) -> HWND {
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

/// The accessible description of an archive row.
fn row(window: HWND, archive: &str) -> String {
    description(window, archive, UIA_ListItemControlTypeId)
}

/// Whether the window exposes an element with this accessible name now.
pub(super) fn named(window: HWND, label: &str) -> bool {
    use windows::Win32::{
        System::Variant::VARIANT,
        UI::Accessibility::{TreeScope_Descendants, UIA_NamePropertyId},
    };
    with_automation(window, |automation, root| {
        // SAFETY: Builds a condition and queries the host's window on this thread.
        unsafe {
            let condition = automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(label)))
                .unwrap();
            root.FindFirst(TreeScope_Descendants, &condition).is_ok()
        }
    })
}

pub(super) fn wait_named(window: HWND, label: &str) {
    wait_for(label, || named(window, label).then_some(()));
}

fn set_text(window: HWND, label: &str, text: &str) {
    with_named_element(window, label, |field| unsafe {
        let value: IUIAutomationValuePattern =
            field.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        value.SetValue(&BSTR::from(text)).ok()
    });
}

pub(super) fn invoke(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) {
    // SAFETY: Invokes a control of the host's window.
    find(window, label, control_type, |element| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            .ok()?
            .Invoke()
            .ok()
    });
}

/// Runs an action from an archive row's overflow menu.
fn row_action(window: HWND, archive: &str, action: &str) {
    let menu = format!("Actions for {archive}");
    // SAFETY: Expands a menu button of the host's window.
    find(window, &menu, UIA_ButtonControlTypeId, |element| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .ok()?
            .Expand()
            .ok()
    });
    wait_open(window, &menu, UIA_MenuControlTypeId);
    invoke(window, action, UIA_MenuItemControlTypeId);
    wait_closed(window, &menu, UIA_MenuControlTypeId);
}

fn pick(root: &Path, folder: &Path) {
    fs::write(root.join("pick-folder"), folder.to_str().unwrap()).unwrap();
}

#[test]
fn a_first_launch_waits_for_an_archive_and_closing_archive_manager_exits() {
    let root = tempfile::tempdir().unwrap();
    let mut process = Process::spawn(root.path(), &identity("first"));
    let manager = only(&process, WindowKind::ArchiveManager);
    wait_named(manager, "No archives yet");
    assert!(enabled(manager, OPEN_FOLDER, UIA_ButtonControlTypeId));
    assert!(enabled(manager, CREATE, UIA_ButtonControlTypeId));

    // A cancelled picker returns to the same list and changes nothing.
    fs::write(root.path().join("pick-cancel"), []).unwrap();
    invoke(manager, OPEN_FOLDER, UIA_ButtonControlTypeId);
    wait_for("the cancelled picker", || {
        (!root.path().join("pick-cancel").exists()).then_some(())
    });
    wait_for("the list available again", || {
        enabled(manager, OPEN_FOLDER, UIA_ButtonControlTypeId).then_some(())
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
    wait_named(main, "Library");
    close(main);
    assert!(process.exit().success());

    // An unavailable last archive is never presented: Archive Manager
    // explains it and Main never opens (ARC-006, DAM-005).
    let moved = root.path().join("Moved");
    fs::rename(&library, &moved).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let manager = only(&process, WindowKind::ArchiveManager);
    wait_for("the unavailable row", || {
        row(manager, "Library")
            .contains("Folder not found")
            .then_some(())
    });
    row_action(manager, "Library", "Open");
    wait_named(manager, "Could not open Library");
    assert!(process.windows(WindowKind::Main.title()).is_empty());

    // Locating the moved folder reconnects the same archive.
    pick(root.path(), &moved);
    row_action(manager, "Library", "Locate folder…");
    wait_named(manager, "Library is available again.");
    wait_for("the row available again", || {
        (!row(manager, "Library").contains("Folder not found")).then_some(())
    });
    let current = registry(root.path()).read().unwrap();
    assert_eq!(current.archives().len(), 1);
    assert_eq!(
        current.archives()[0].availability(),
        Availability::Available
    );
    assert!(process.windows(WindowKind::Main.title()).is_empty());

    // Locating is not a selection: closing still exits (ARC-008).
    close(manager);
    assert!(process.exit().success());
}

#[test]
fn closing_a_startup_archive_manager_resumes_with_the_last_archive() {
    let root = tempfile::tempdir().unwrap();
    let identity = identity("resume");
    seed(root.path(), "Library", true);
    PreferencesStore::open(root.path(), Installation::Development)
        .unwrap()
        .update(PreferenceChange::StartupBehavior(
            StartupBehavior::ShowArchiveManager,
        ))
        .unwrap();

    let mut process = Process::spawn(root.path(), &identity);
    let manager = only(&process, WindowKind::ArchiveManager);
    wait_for("the current archive's row", || {
        row(manager, "Library")
            .contains("Current archive")
            .then_some(())
    });
    close(manager);
    let main = only(&process, WindowKind::Main);
    wait_named(main, "Library");

    // Normal activation focuses the open Library instead of routing again,
    // and Archive Manager is one window however often it is requested.
    assert!(Process::spawn(root.path(), &identity).exit().success());
    assert_eq!(process.windows(WindowKind::Main.title()), [main]);
    assert!(
        process
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
    );
    invoke_ready_button(main, WindowKind::ArchiveManager.title());
    let manager = wait_for("Archive Manager from the Library", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    invoke_ready_button(main, WindowKind::ArchiveManager.title());
    assert!(Process::spawn(root.path(), &identity).exit().success());
    assert_eq!(
        process.windows(WindowKind::ArchiveManager.title()),
        [manager]
    );

    // During normal use, closing Archive Manager keeps the Library.
    close(manager);
    wait_for("Archive Manager closed", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
            .then_some(())
    });
    assert_eq!(process.windows(WindowKind::Main.title()), [main]);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_held_open_is_guarded_and_settles_after_archive_manager_closes() {
    let root = tempfile::tempdir().unwrap();
    let identity = identity("held");
    let library = root.path().join("Library");
    fs::create_dir(&library).unwrap();
    // Hold the activation itself: the Library is ready by then.
    fs::write(root.path().join("hold-archive-commit"), []).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let manager = only(&process, WindowKind::ArchiveManager);
    pick(root.path(), &library);
    invoke(manager, OPEN_FOLDER, UIA_ButtonControlTypeId);
    wait_for("the held open", || {
        root.path()
            .join("archive-commit-started")
            .exists()
            .then_some(())
    });

    // One operation at a time: every action that starts another is
    // unavailable and refuses automation (DAM-008).
    wait_for("unavailable actions", || {
        (!enabled(manager, OPEN_FOLDER, UIA_ButtonControlTypeId)).then_some(())
    });
    assert!(!enabled(manager, CREATE, UIA_ButtonControlTypeId));
    // SAFETY: Reads a pattern of the host's own window.
    find(
        manager,
        OPEN_FOLDER,
        UIA_ButtonControlTypeId,
        |button| unsafe {
            if let Ok(invoke) =
                button.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            {
                assert!(invoke.Invoke().is_err());
            }
            Some(())
        },
    );
    assert_eq!(requests(root.path(), "archive-request"), 1);
    assert_eq!(requests(root.path(), "picker"), 1);
    // The window shows one busy indicator, owned by Archive Manager (STATE-006).
    wait_for_count(
        manager,
        "the busy indicator",
        Some("Archive Manager"),
        UIA_ProgressBarControlTypeId,
        1,
    );
    assert_eq!(present(manager, None, UIA_ProgressBarControlTypeId), 1);
    assert!(process.windows(WindowKind::Main.title()).is_empty());

    // Dismissal does not abandon the durable commit (DAM-010): the window
    // closes, the process waits for the operation and then exits.
    close(manager);
    wait_for("Archive Manager closed", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
            .then_some(())
    });
    assert!(process.0.try_wait().unwrap().is_none());
    fs::write(root.path().join("resume-archive-commit"), []).unwrap();
    assert!(process.exit().success());
    let current = registry(root.path()).read().unwrap();
    let active = current.active().expect("the committed activation");
    assert_eq!(active.display_name, "Library");

    // The committed archive is the usable last archive of the next launch.
    fs::remove_file(root.path().join("hold-archive-commit")).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let main = only(&process, WindowKind::Main);
    wait_named(main, "Library");
    close(main);
    assert!(process.exit().success());
}

#[test]
fn create_validates_beside_its_fields_and_opens_the_new_archive() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("Parent");
    fs::create_dir_all(parent.join("Existing")).unwrap();
    let mut process = Process::spawn(root.path(), &identity("create"));
    let manager = only(&process, WindowKind::ArchiveManager);
    invoke(manager, CREATE, UIA_ButtonControlTypeId);
    let submit = "Create archive";
    wait_for("the create form", || {
        (!enabled(manager, submit, UIA_ButtonControlTypeId)).then_some(())
    });

    set_text(manager, "Folder name", "a<b");
    wait_named(manager, "A folder name cannot contain < > : \" | ? or *.");
    pick(root.path(), &parent);
    invoke(manager, "Browse…", UIA_ButtonControlTypeId);
    set_text(manager, "Folder name", "Existing");
    wait_named(
        manager,
        "A file or folder with this name already exists in this location. Choose another name.",
    );
    assert!(!enabled(manager, submit, UIA_ButtonControlTypeId));

    // The actual destination shows before creation is offered (DAM-007).
    set_text(manager, "Folder name", "Novels");
    let destination = create_destination(&parent, "Novels").unwrap();
    wait_named(manager, &destination.display().to_string());
    wait_for("creation offered", || {
        enabled(manager, submit, UIA_ButtonControlTypeId).then_some(())
    });
    invoke(manager, submit, UIA_ButtonControlTypeId);
    let main = wait_for("the Library with the new archive", || {
        process.windows(WindowKind::Main.title()).first().copied()
    });
    wait_named(main, "Novels");
    wait_for("Archive Manager closed", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
            .then_some(())
    });
    assert!(parent.join("Novels").join(".archeion-native").exists());
    close(main);
    assert!(process.exit().success());
    let current = registry(root.path()).read().unwrap();
    assert_eq!(current.active().unwrap().display_name, "Novels");
}

#[test]
fn rename_reveal_and_forget_change_only_the_registry() {
    let root = tempfile::tempdir().unwrap();
    let library = seed(root.path(), "Library", false);
    let other = seed(root.path(), "Other", false);
    let mut process = Process::spawn(root.path(), &identity("rows"));
    let manager = only(&process, WindowKind::ArchiveManager);
    wait_named(manager, "Actions for Other");

    // Renaming changes the display name only (DAM-004).
    row_action(manager, "Library", "Rename…");
    wait_named(manager, "Rename Library");
    set_text(manager, "Archive name", "Light novels");
    invoke(manager, "Save", UIA_ButtonControlTypeId);
    wait_named(manager, "Actions for Light novels");
    assert!(library.exists());

    // A folder that disappears after the listing is reported, not opened.
    fs::rename(&other, root.path().join("Gone")).unwrap();
    row_action(manager, "Other", "Show in Explorer");
    wait_named(manager, "Could not show Other in Explorer");

    // Forgetting keeps the folder and its data (ARC-004).
    row_action(manager, "Light novels", "Forget…");
    wait_named(manager, "Forget Light novels?");
    invoke(manager, "Forget", UIA_ButtonControlTypeId);
    wait_for("the forgotten row", || {
        (!named(manager, "Actions for Light novels")).then_some(())
    });
    assert!(library.join(".archeion-native").exists());
    let current = registry(root.path()).read().unwrap();
    let names: Vec<_> = current
        .archives()
        .iter()
        .map(|archive| archive.display_name.as_str())
        .collect();
    assert_eq!(names, ["Other"]);
    close(manager);
    assert!(process.exit().success());
}

#[test]
fn an_unreadable_archive_list_is_set_aside_only_on_request() {
    let root = tempfile::tempdir().unwrap();
    drop(registry(root.path()));
    let data = root
        .path()
        .join(Installation::Development.identity())
        .join("data");
    let damaged = b"{ not json";
    fs::write(data.join("registry/archives.json"), damaged).unwrap();
    let mut process = Process::spawn(root.path(), &identity("unreadable"));
    let manager = only(&process, WindowKind::ArchiveManager);
    wait_named(manager, "The archive list could not be read");
    assert!(!enabled(manager, OPEN_FOLDER, UIA_ButtonControlTypeId));
    assert!(!enabled(manager, CREATE, UIA_ButtonControlTypeId));
    assert_eq!(
        fs::read(data.join("registry/archives.json")).unwrap(),
        damaged
    );

    // Starting a new list keeps the damaged one beside it (PERS-012).
    invoke(manager, "Start a new list", UIA_ButtonControlTypeId);
    wait_named(manager, "Started a new archive list.");
    wait_named(manager, "No archives yet");
    assert!(enabled(manager, OPEN_FOLDER, UIA_ButtonControlTypeId));
    let kept: Vec<_> = fs::read_dir(&data)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("registry.unreadable-")
        })
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(fs::read(kept[0].join("archives.json")).unwrap(), damaged);
    close(manager);
    assert!(process.exit().success());
}

#[test]
fn the_library_shell_opens_a_selected_epub_in_a_standalone_reader() {
    let root = tempfile::tempdir().unwrap();
    let book = root.path().join("Selected.epub");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../domain/tests/fixtures/original.epub"),
        &book,
    )
    .unwrap();
    seed(root.path(), "Library", true);
    let mut process = Process::spawn(root.path(), &identity("epub"));
    let main = only(&process, WindowKind::Main);
    // The interim D.4 input moved from Archive Manager to the Main shell; its
    // selection is owned by Main until H replaces it.
    pick(root.path(), &book);
    invoke_ready_button(main, "Open EPUB");
    let reader = wait_for("the standalone Reader", || {
        process
            .windows("Selected.epub - Archeion Reader")
            .first()
            .copied()
    });
    close(reader);
    close(main);
    assert!(process.exit().success());
}

/// Keyboard focus moves with each task and comes back to where it began
/// (A11Y-030, DAM-007), and the actions stay in a narrow window
/// (DAM-002). Needs an idle desktop: keyboard focus is read in the
/// foreground.
#[test]
fn archive_manager_moves_focus_with_its_tasks_and_keeps_actions_when_narrow() {
    const TAB: usize = 0x09;
    const ENTER: usize = 0x0d;
    const ESCAPE: usize = 0x1b;
    let root = tempfile::tempdir().unwrap();
    seed(root.path(), "Library", false);
    let mut process = Process::spawn(root.path(), &identity("focus"));
    let manager = only(&process, WindowKind::ArchiveManager);
    wait_named(manager, "Actions for Library");
    in_foreground(manager);

    // Rows come first, then the page actions.
    press(manager, TAB);
    wait_for("the row focused", || {
        focused(manager, "Library").then_some(())
    });
    for label in ["Actions for Library", OPEN_FOLDER, CREATE] {
        press(manager, TAB);
        wait_for(label, || focused(manager, label).then_some(()));
    }
    // Create moves focus to the name; Escape returns to Create.
    press(manager, ENTER);
    wait_for("the name field", || {
        focused(manager, "Folder name").then_some(())
    });
    press(manager, ESCAPE);
    wait_for("Create again", || focused(manager, CREATE).then_some(()));

    // Forget opens on Cancel; Escape closes it and returns to the row.
    row_action(manager, "Library", "Forget…");
    wait_named(manager, "Forget Library?");
    wait_for("Cancel first", || focused(manager, "Cancel").then_some(()));
    press(manager, ESCAPE);
    wait_for("the dialog closed", || {
        (!named(manager, "Forget Library?")).then_some(())
    });
    // Focus returns to the menu button whose action opened the dialog.
    wait_for("the row's menu button again", || {
        focused(manager, "Actions for Library").then_some(())
    });
    assert_eq!(registry(root.path()).read().unwrap().archives().len(), 1);

    // A narrow window keeps both page actions inside it.
    let mut narrow = outer_bounds(manager);
    narrow.right = narrow.left + 360;
    move_for_test(manager, narrow);
    wait_for("both actions inside the narrow window", || {
        let mut client = RECT::default();
        // SAFETY: Reads the client area of the host's own window.
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(manager, &mut client) };
        [OPEN_FOLDER, CREATE]
            .iter()
            .all(|label| {
                let action = bounds(manager, label, UIA_ButtonControlTypeId);
                action.left >= 0 && action.right <= client.right
            })
            .then_some(())
    });
    close(manager);
    assert!(process.exit().success());
}

#[test]
fn managing_other_archives_keeps_a_presented_archive_whose_drive_is_away() {
    let root = tempfile::tempdir().unwrap();
    let library = seed(root.path(), "Library", true);
    seed(root.path(), "Other", false);
    let mut process = Process::spawn(root.path(), &identity("away"));
    let main = only(&process, WindowKind::Main);
    wait_named(main, "Library");

    // The presented archive's folder goes away while the Library shows it.
    fs::rename(&library, root.path().join("Away")).unwrap();
    invoke_ready_button(main, WindowKind::ArchiveManager.title());
    let manager = wait_for("Archive Manager from the Library", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    row_action(manager, "Other", "Rename…");
    wait_named(manager, "Rename Other");
    set_text(manager, "Archive name", "Essays");
    invoke(manager, "Save", UIA_ButtonControlTypeId);
    wait_named(manager, "Actions for Essays");

    // A change to another archive never discards the presented one.
    assert!(named(main, "Library"));
    assert!(!named(main, "No archive is open."));
    close(manager);
    close(main);
    assert!(process.exit().success());
}

/// Copies the representative EPUB to each path below `folder`.
pub(super) fn add_books(folder: &Path, books: &[&str]) {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../domain/tests/fixtures/original.epub");
    for book in books {
        let path = folder.join(book);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(&fixture, path).unwrap();
    }
}

/// Holds the Library work for the archive folder `name` before it starts.
pub(super) fn hold_scan(root: &Path, name: &str) {
    fs::write(root.join(format!("hold-library-scan-{name}")), []).unwrap();
}

/// Holds the next Library work for `name` again after an earlier resume.
fn rehold_scan(root: &Path, name: &str) {
    fs::remove_file(root.join(format!("resume-library-scan-{name}"))).unwrap();
    fs::remove_file(root.join(format!("library-scan-{name}-started"))).unwrap();
    hold_scan(root, name);
}

pub(super) fn resume_scan(root: &Path, name: &str) {
    fs::write(root.join(format!("resume-library-scan-{name}")), []).unwrap();
}

fn scan_started(root: &Path, name: &str) {
    let started = root.join(format!("library-scan-{name}-started"));
    wait_for(&format!("the held scan of {name}"), || {
        started.exists().then_some(())
    });
}

/// The archive's saved book catalog, written only by an accepted
/// reconciliation.
pub(super) fn catalog(folder: &Path) -> PathBuf {
    folder
        .join(".archeion-native")
        .join("books")
        .join("books.json")
}

fn active_name(root: &Path) -> Option<String> {
    registry(root)
        .read()
        .unwrap()
        .active()
        .map(|archive| archive.display_name.clone())
}

/// Whether the window shows this exact text.
pub(super) fn shows(window: HWND, text: &str) -> bool {
    present(window, Some(text), UIA_TextControlTypeId) > 0
}

pub(super) fn wait_shows(window: HWND, text: &str) {
    wait_for(text, || shows(window, text).then_some(()));
}

fn indicators(window: HWND) -> usize {
    present(window, None, UIA_ProgressBarControlTypeId)
}

fn archive_manager_from(process: &Process, main: HWND) -> HWND {
    invoke_ready_button(main, WindowKind::ArchiveManager.title());
    wait_for("Archive Manager from the Library", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    })
}

#[test]
fn the_library_reveals_its_counts_once_the_archive_is_reconciled() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(
        &alpha,
        &["One.epub", "Fiction/Two.EPUB", "Fiction/Short/Three.epub"],
    );
    hold_scan(root.path(), "Alpha");
    let mut process = Process::spawn(root.path(), &identity("reveal"));
    let main = only(&process, WindowKind::Main);
    scan_started(root.path(), "Alpha");

    // One indicator, owned by the Library, with no provisional count, empty
    // state or archive heading (STATE-007, STATE-008, STATE-050).
    wait_for_count(
        main,
        "the Library's indicator",
        Some("Alpha"),
        UIA_ProgressBarControlTypeId,
        1,
    );
    assert_eq!(indicators(main), 1);
    assert!(!named(main, "No books in this archive"));
    assert!(!shows(main, "0 books."));
    assert!(!catalog(&alpha).exists());

    resume_scan(root.path(), "Alpha");
    wait_shows(main, "3 books in 2 folders.");
    wait_for_count(
        main,
        "the ended episode",
        None,
        UIA_ProgressBarControlTypeId,
        0,
    );
    assert!(catalog(&alpha).exists());
    close(main);
    assert!(process.exit().success());
}

#[test]
fn an_empty_archive_is_confirmed_and_a_failed_one_recovers_with_try_again() {
    let root = tempfile::tempdir().unwrap();
    let identity = identity("empty");
    let empty = seed(root.path(), "Empty", true);
    let mut process = Process::spawn(root.path(), &identity);
    let main = only(&process, WindowKind::Main);
    wait_named(main, "No books in this archive");
    assert_eq!(indicators(main), 0);
    close(main);
    assert!(process.exit().success());

    // The folder goes away after startup chose it: the Library fails in its
    // own region with Try again, never as an empty archive (STATE-038).
    hold_scan(root.path(), "Empty");
    let mut process = Process::spawn(root.path(), &identity);
    let main = only(&process, WindowKind::Main);
    scan_started(root.path(), "Empty");
    let away = root.path().join("Away");
    fs::rename(&empty, &away).unwrap();
    resume_scan(root.path(), "Empty");
    wait_named(main, "Could not open this archive");
    assert!(!named(main, "No books in this archive"));
    assert_eq!(indicators(main), 0);

    fs::rename(&away, &empty).unwrap();
    invoke(main, "Try again", UIA_ButtonControlTypeId);
    wait_named(main, "No books in this archive");
    assert!(!named(main, "Could not open this archive"));
    assert_eq!(requests(root.path(), "library-retry"), 1);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn archive_manager_opens_an_archive_only_once_its_library_is_ready() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let beta = seed(root.path(), "Beta", false);
    add_books(&beta, &["One.epub", "Two.epub"]);
    // A damaged catalog cannot be reconciled.
    let gamma = seed(root.path(), "Gamma", false);
    BookCatalog::open(&gamma).unwrap();
    fs::write(catalog(&gamma), "not a catalog").unwrap();
    PreferencesStore::open(root.path(), Installation::Development)
        .unwrap()
        .update(PreferenceChange::StartupBehavior(
            StartupBehavior::ShowArchiveManager,
        ))
        .unwrap();

    hold_scan(root.path(), "Beta");
    let mut process = Process::spawn(root.path(), &identity("prepare"));
    let manager = only(&process, WindowKind::ArchiveManager);
    row_action(manager, "Beta", "Open");
    scan_started(root.path(), "Beta");

    // While Beta's Library is prepared, Archive Manager keeps its one
    // indicator, nothing is activated and no Library is presented (DAM-009).
    wait_for_count(
        manager,
        "the busy indicator",
        Some("Archive Manager"),
        UIA_ProgressBarControlTypeId,
        1,
    );
    assert!(process.windows(WindowKind::Main.title()).is_empty());
    assert_eq!(active_name(root.path()).as_deref(), Some("Alpha"));

    // It appears with its counts at once, and only then becomes active.
    // Main opens with the ready snapshot: its first frame has the counts
    // and it never shows an indicator of its own.
    resume_scan(root.path(), "Beta");
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "2 books.");
    assert!(named(main, "Beta"));
    assert_eq!(indicators(main), 0);
    assert_eq!(active_name(root.path()).as_deref(), Some("Beta"));

    // A Library that cannot be prepared leaves the registry and the
    // presented archive as they were (ARC-007).
    let manager = archive_manager_from(&process, main);
    row_action(manager, "Gamma", "Open");
    wait_named(manager, "Could not open Gamma");
    assert_eq!(active_name(root.path()).as_deref(), Some("Beta"));
    assert!(shows(main, "2 books."));
    assert!(!named(main, "Gamma"));
    assert_eq!(fs::read(catalog(&gamma)).unwrap(), b"not a catalog");
    close(manager);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_retired_archive_is_cancelled_and_never_publishes() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let beta = seed(root.path(), "Beta", false);
    add_books(&beta, &["One.epub", "Two.epub"]);
    let gamma = seed(root.path(), "Gamma", false);
    BookCatalog::open(&gamma).unwrap();
    fs::write(catalog(&gamma), "not a catalog").unwrap();
    hold_scan(root.path(), "Alpha");
    let mut process = Process::spawn(root.path(), &identity("retired"));
    let main = only(&process, WindowKind::Main);
    scan_started(root.path(), "Alpha");
    wait_for_count(
        main,
        "the Library's indicator",
        Some("Alpha"),
        UIA_ProgressBarControlTypeId,
        1,
    );

    // Another archive's failure settles while Alpha is pending: it is
    // reported in Archive Manager only, never as Alpha's (STATE-003).
    let manager = archive_manager_from(&process, main);
    row_action(manager, "Gamma", "Open");
    wait_named(manager, "Could not open Gamma");
    assert!(!named(main, "Could not open this archive"));
    assert_eq!(
        present(main, Some("Alpha"), UIA_ProgressBarControlTypeId),
        1
    );

    // Another archive opens while the first is still pending.
    row_action(manager, "Beta", "Open");
    wait_shows(main, "2 books.");
    assert!(named(main, "Beta"));
    wait_for("Archive Manager closed", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .is_empty()
            .then_some(())
    });

    // The retired work finishes late, cancelled: nothing of Alpha appears
    // and its catalog is not written (STATE-011).
    resume_scan(root.path(), "Alpha");
    wait_for("both reconciliations settled", || {
        (requests(root.path(), "library-settled") == 3).then_some(())
    });
    assert!(shows(main, "2 books."));
    assert!(!shows(main, "1 book."));
    assert!(!named(main, "Alpha"));
    assert_eq!(indicators(main), 0);
    close(main);
    assert!(process.exit().success());
    assert!(!catalog(&alpha).exists());
    assert_eq!(active_name(root.path()).as_deref(), Some("Beta"));
}

#[test]
fn reopening_the_presented_archive_keeps_its_books_until_the_refresh_is_ready() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let mut process = Process::spawn(root.path(), &identity("refresh"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");

    add_books(&alpha, &["Two.epub"]);
    hold_scan(root.path(), "Alpha");
    let manager = archive_manager_from(&process, main);
    row_action(manager, "Alpha", "Open");
    scan_started(root.path(), "Alpha");
    // The accepted snapshot stays without a second indicator (STATE-025).
    wait_for_count(
        manager,
        "the busy indicator",
        Some("Archive Manager"),
        UIA_ProgressBarControlTypeId,
        1,
    );
    assert!(shows(main, "1 book."));
    assert_eq!(indicators(main), 0);

    resume_scan(root.path(), "Alpha");
    wait_shows(main, "2 books.");

    // A refresh that fails is reported where it was asked for; the Library
    // keeps the accepted snapshot instead of failing (STATE-025).
    rehold_scan(root.path(), "Alpha");
    let manager = archive_manager_from(&process, main);
    row_action(manager, "Alpha", "Open");
    scan_started(root.path(), "Alpha");
    fs::write(catalog(&alpha), "not a catalog").unwrap();
    resume_scan(root.path(), "Alpha");
    wait_named(manager, "Could not open Alpha");
    assert!(shows(main, "2 books."));
    assert!(!named(main, "Could not open this archive"));
    assert_eq!(indicators(main), 0);
    close(manager);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn locating_the_presented_archive_elsewhere_prepares_that_folder() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let other = root.path().join("Other");
    add_books(&other, &["One.epub", "Two.epub", "Three.epub"]);
    let mut process = Process::spawn(root.path(), &identity("locate"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");

    // The folder goes away and the archive is located at another folder: a
    // new scope, so the old folder's books are never shown for it (STATE-003).
    fs::rename(&alpha, root.path().join("Away")).unwrap();
    hold_scan(root.path(), "Other");
    let manager = archive_manager_from(&process, main);
    pick(root.path(), &other);
    row_action(manager, "Alpha", "Locate folder…");
    scan_started(root.path(), "Other");
    wait_for_count(
        main,
        "the Library's indicator",
        Some("Alpha"),
        UIA_ProgressBarControlTypeId,
        1,
    );
    assert!(!shows(main, "1 book."));
    resume_scan(root.path(), "Other");
    wait_shows(main, "3 books.");
    assert_eq!(indicators(main), 0);
    close(manager);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn an_archive_opened_again_after_its_work_was_retired_gets_fresh_work() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let beta = seed(root.path(), "Beta", false);
    add_books(&beta, &["One.epub", "Two.epub"]);
    hold_scan(root.path(), "Alpha");
    let mut process = Process::spawn(root.path(), &identity("again"));
    let main = only(&process, WindowKind::Main);
    scan_started(root.path(), "Alpha");
    let manager = archive_manager_from(&process, main);
    row_action(manager, "Beta", "Open");
    wait_shows(main, "2 books.");

    // Alpha's first work is cancelled but still held; opening Alpha again
    // must not join it (STATE-012).
    fs::remove_file(root.path().join("library-scan-Alpha-started")).unwrap();
    let manager = archive_manager_from(&process, main);
    row_action(manager, "Alpha", "Open");
    scan_started(root.path(), "Alpha");
    assert_eq!(requests(root.path(), "library-settled"), 1);
    resume_scan(root.path(), "Alpha");
    wait_shows(main, "1 book.");
    assert!(named(main, "Alpha"));
    wait_for("both of Alpha's works settled", || {
        (requests(root.path(), "library-settled") == 3).then_some(())
    });
    close(main);
    assert!(process.exit().success());
    assert_eq!(active_name(root.path()).as_deref(), Some("Alpha"));
}

#[test]
fn closing_during_a_held_scan_cancels_it_without_publishing() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    hold_scan(root.path(), "Alpha");
    let mut process = Process::spawn(root.path(), &identity("closing"));
    let main = only(&process, WindowKind::Main);
    scan_started(root.path(), "Alpha");
    close(main);
    wait_for("Main closed", || {
        process
            .windows(WindowKind::Main.title())
            .is_empty()
            .then_some(())
    });
    // The process waits for the work to settle, then exits.
    assert!(process.0.try_wait().unwrap().is_none());
    resume_scan(root.path(), "Alpha");
    assert!(process.exit().success());
    assert!(!catalog(&alpha).exists());
}

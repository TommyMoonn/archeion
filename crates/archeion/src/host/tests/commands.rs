//! Configurable command shortcuts through real Windows keyboard input
//! (CMD-002, CMD-005, FUN-001, FE-014–FE-016, INT-005).
//!
//! The host tests press Ctrl+, in the production windows: it must open
//! Settings exactly as the Settings button does, and only where that
//! operation is available.

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_F4, VK_MENU, VK_OEM_COMMA, VK_RETURN, VK_TAB,
};

use super::{
    text::{keyboard, send},
    *,
};

const SETTINGS: &str = "open-Settings";

fn chord(modifier: u16, key: u16) -> Vec<INPUT> {
    vec![
        keyboard(modifier, 0, 0),
        keyboard(key, 0, 0),
        keyboard(key, 0, KEYEVENTF_KEYUP),
        keyboard(modifier, 0, KEYEVENTF_KEYUP),
    ]
}

fn ctrl_comma(window: HWND) {
    send(window, chord(VK_CONTROL, VK_OEM_COMMA));
}

/// Requests a view delivered under `name`, including refused requests.
pub(super) fn requests(root: &Path, name: &str) -> usize {
    fs::read(root.join(format!("{name}-activations"))).map_or(0, |log| log.len())
}

#[test]
fn open_settings_runs_from_its_shortcut_and_button_only_where_available() {
    let root = tempfile::tempdir().unwrap();
    let identity = format!("com.archeion.native.test.commands.{}", std::process::id());
    let store = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    store
        .update(PreferenceChange::RememberWindowPlacement(true))
        .unwrap();
    let mut process = Process::spawn(root.path(), &identity);

    // Archive Manager offers no configurable commands. Input arrives in
    // order, so once Tab and Enter open an archive from its first control,
    // Open existing folder, the window has handled the shortcut before them.
    let library = root.path().join("Library");
    fs::create_dir(&library).unwrap();
    fs::write(root.path().join("pick-folder"), library.to_str().unwrap()).unwrap();
    let manager = wait_for("Archive Manager", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    let mut input = chord(VK_CONTROL, VK_OEM_COMMA);
    input.extend(
        [VK_TAB, VK_RETURN]
            .iter()
            .flat_map(|&key| [keyboard(key, 0, 0), keyboard(key, 0, KEYEVENTF_KEYUP)]),
    );
    send(manager, input);
    let main = wait_for("Main from the opened archive", || {
        process.windows(WindowKind::Main.title()).first().copied()
    });
    wait_for("Archive Manager closed after opening", || {
        (!process
            .windows(WindowKind::ArchiveManager.title())
            .contains(&manager))
        .then_some(())
    });
    assert_eq!(requests(root.path(), SETTINGS), 0);
    assert!(process.windows(WindowKind::Settings.title()).is_empty());

    // In Main the shortcut and the visible button request the same window
    // through the same operation.
    ctrl_comma(main);
    let settings = wait_for("Settings from Ctrl+,", || {
        process
            .windows(WindowKind::Settings.title())
            .first()
            .copied()
    });
    wait_for("the request is recorded", || {
        (requests(root.path(), SETTINGS) == 1).then_some(())
    });
    close(settings);
    wait_for("Settings closed", || {
        process
            .windows(WindowKind::Settings.title())
            .is_empty()
            .then_some(())
    });
    invoke_ready_button(main, WindowKind::Settings.title());
    let settings = wait_for("Settings from its button", || {
        process
            .windows(WindowKind::Settings.title())
            .first()
            .copied()
    });
    wait_for("the request is recorded", || {
        (requests(root.path(), SETTINGS) == 2).then_some(())
    });
    close(settings);
    wait_for("Settings closed", || {
        process
            .windows(WindowKind::Settings.title())
            .is_empty()
            .then_some(())
    });

    // While Main waits to close for its placement write, neither its
    // shortcut nor its button opens a window. Archive Manager is open, so
    // the application itself is not closing.
    invoke_ready_button(main, WindowKind::ArchiveManager.title());
    let manager = wait_for("Archive Manager from the Library", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    // Normal activation brings the Library forward again for its shortcut.
    assert!(Process::spawn(root.path(), &identity).exit().success());
    fs::write(root.path().join("hold-placement-write"), []).unwrap();
    // Main stays in its deferred close for the rest of this test.
    fs::write(root.path().join("hold-close-deadline"), []).unwrap();
    let bounds = outer_bounds(main);
    let moved = RECT {
        left: bounds.left + 8,
        right: bounds.right + 8,
        ..bounds
    };
    move_for_test(main, moved);
    wait_for("new Main placement", || {
        (coordinates(outer_bounds(main)) == coordinates(moved)).then_some(())
    });
    close(main);
    wait_for("Main placement write started", || {
        root.path()
            .join("placement-write-started")
            .exists()
            .then_some(())
    });
    ctrl_comma(main);
    wait_for("the closing Main delivers its shortcut", || {
        (requests(root.path(), SETTINGS) == 3).then_some(())
    });
    invoke_ready_button(main, WindowKind::Settings.title());
    wait_for("the closing Main delivers its button", || {
        (requests(root.path(), SETTINGS) == 4).then_some(())
    });
    // The host records a request after deciding it, so a refused one has
    // opened nothing by now.
    assert!(process.windows(WindowKind::Settings.title()).is_empty());
    fs::write(root.path().join("resume-placement-write"), []).unwrap();
    wait_for("Main closed after its write", || {
        process
            .windows(WindowKind::Main.title())
            .is_empty()
            .then_some(())
    });
    close(manager);
    assert!(process.exit().success());
}

#[test]
fn open_settings_is_refused_while_preferences_are_unavailable() {
    let root = tempfile::tempdir().unwrap();
    let identity = format!(
        "com.archeion.native.test.commands-failed.{}",
        std::process::id()
    );
    let store = PreferencesStore::open(root.path(), Installation::Development).unwrap();
    store
        .update(PreferenceChange::RememberWindowPlacement(true))
        .unwrap();
    let record = root
        .path()
        .join(Installation::Development.identity())
        .join("data/records/preferences.json");
    fs::write(&record, b"{broken").unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let main = wait_for("Main after failed startup", || {
        process.windows(WindowKind::Main.title()).first().copied()
    });
    // Input arrives in order, so Alt+F4 closes Main only after Ctrl+, was
    // handled. The window's view refuses before asking the host.
    ctrl_comma(main);
    send(main, chord(VK_MENU, VK_F4));
    process.expect_error("could not start");
    assert_eq!(requests(root.path(), SETTINGS), 0);
}

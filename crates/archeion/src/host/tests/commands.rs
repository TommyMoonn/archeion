//! Configurable command shortcuts through real Windows keyboard input
//! (CMD-002, CMD-005, FUN-001, FE-014–FE-016, INT-005).
//!
//! The host tests press Ctrl+, in the production windows: it must open
//! Settings exactly as the Settings button does, and only where that
//! operation is available. The probe composes the production dispatcher
//! with the production text field, as the feature views that adopt it will,
//! to check that keys typed as text and held-key repeats run no command.

use domain::preferences::{ShortcutCommand, ShortcutContext, ShortcutOverrides};
use gpui::{
    AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{FocusModality, TextInput};
use views::{Dispatch, Shortcuts, dispatch_commands};
use windows::Win32::UI::Accessibility::{IUIAutomationValuePattern, UIA_ValuePatternId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_F4, VK_MENU, VK_OEM_COMMA, VK_RETURN, VK_TAB,
};

use super::{
    accessibility::{focused, in_foreground},
    text::{keyboard, keys, send},
    *,
};

const PROBE: &str = "Archeion command probe";
const FIELD: &str = "Archive name";
const SETTINGS: &str = "open-Settings";
const B: u16 = b'B' as u16;
const T: u16 = b'T' as u16;
const X: u16 = b'X' as u16;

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

struct Probe {
    navigation: FocusHandle,
    field: Entity<TextInput>,
    modality: FocusModality,
}

impl Probe {
    fn run(&mut self, command: ShortcutCommand, _: &mut Window, _: &mut Context<Self>) -> Dispatch {
        record_activation(command.label());
        Dispatch::Ran
    }
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.modality.track(div().id("probe"), &self.navigation);
        dispatch_commands(
            root,
            ShortcutContext::ManagedReader,
            &self.modality,
            cx,
            Self::run,
        )
        .size_full()
        .p_6()
        .on_key_down(|event, window, cx| {
            if event.keystroke.key == "tab" {
                window.focus_next(cx);
                cx.stop_propagation();
            }
        })
        .child(self.field.clone())
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    configure_dpi().unwrap();
    gpui_platform::application().run(|cx| {
        ui::register_fonts(cx).unwrap();
        ui::bind_text_input_keys(cx);
        cx.set_global(super::controls::probe_theme(ui::Density::Comfortable));
        cx.set_global(Shortcuts(ShortcutOverrides::default()));
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                None,
                size(px(420.), px(240.)),
                cx,
            ))),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            window.set_window_title(PROBE);
            // A second tab stop, so Tab can leave the field.
            let navigation = cx.focus_handle().tab_stop(true);
            window.focus(&navigation, cx);
            let modality = FocusModality::default();
            cx.new(|cx| Probe {
                navigation,
                field: cx.new(|cx| TextInput::new("archive-name", FIELD, &modality, cx)),
                modality,
            })
        })
        .unwrap();
        cx.activate(true);
    });
}

fn field_value(window: HWND) -> String {
    with_named_element(window, FIELD, |field| unsafe {
        let value: IUIAutomationValuePattern =
            field.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        Some(value.CurrentValue().ok()?.to_string())
    })
}

#[test]
fn command_keys_run_once_per_press_and_never_from_text_entry() {
    let root = tempfile::tempdir().unwrap();
    let mut process = Process(
        Command::new(std::env::current_exe().expect("current test executable"))
            .args([
                "--ignored",
                "--exact",
                "--nocapture",
                "--",
                "host::tests::commands::probe",
            ])
            .env(TEST_ROOT, root.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("launch command probe process"),
    );
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    in_foreground(window);
    let count = |command: ShortcutCommand| requests(root.path(), command.label());
    let bookmark = ShortcutCommand::ToggleBookmark;
    let navigation = ShortcutCommand::ToggleBookNavigation;
    let settings = ShortcutCommand::OpenSettings;

    // Outside text entry a plain letter runs its command once.
    keys(window, &[B]);
    wait_for("B runs Toggle bookmark", || {
        (count(bookmark) == 1).then_some(())
    });

    // Holding the key repeats its key-down without running it again. T,
    // pressed afterwards, shows the repeats were handled.
    send(
        window,
        vec![
            keyboard(B, 0, 0),
            keyboard(B, 0, 0),
            keyboard(B, 0, 0),
            keyboard(B, 0, KEYEVENTF_KEYUP),
        ],
    );
    keys(window, &[T]);
    wait_for("T runs Toggle book navigation", || {
        (count(navigation) == 1).then_some(())
    });
    assert_eq!(count(bookmark), 2);

    // In the text field the same keys are text, and Ctrl+, does nothing.
    keys(window, &[VK_TAB]);
    wait_for("keyboard focus in the field", || {
        focused(window, FIELD).then_some(())
    });
    keys(window, &[B, T]);
    ctrl_comma(window);
    keys(window, &[X]);
    wait_for("typed text after the shortcut", || {
        (field_value(window) == "btx").then_some(())
    });
    assert_eq!(
        [count(bookmark), count(navigation), count(settings)],
        [2, 1, 0]
    );

    // Leaving the field restores the commands.
    keys(window, &[VK_TAB]);
    wait_for("keyboard focus leaves the field", || {
        (!focused(window, FIELD)).then_some(())
    });
    ctrl_comma(window);
    wait_for("Ctrl+, runs Open Settings", || {
        (count(settings) == 1).then_some(())
    });
    close(window);
    assert!(process.exit().success());
}

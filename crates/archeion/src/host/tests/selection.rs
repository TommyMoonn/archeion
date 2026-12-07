//! Buttons, toggles and selection through native input and UI Automation
//! (CMP-003, CMP-006–CMP-008, CMP-011, CMP-020, CMP-036, A11Y-003, A11Y-005,
//! A11Y-007, A11Y-024, CLR-008, CLR-020, INT-006, INT-007).
//!
//! A probe process composes the production `ui` controls the way the first
//! Archive Manager and Library consumers will: a primary and destructive
//! action, an explained (blocked) and an unexplained (unavailable) action, a
//! checkbox, an icon toggle and selectable rows with nested actions. The owner
//! records every activation it receives, so the test observes which control
//! acted, never how. A distinctive focus color lets captures find the focus
//! indicator; a second run uses a contrast palette.

use domain::theme::{Color, ContrastColors, ResolvedTheme};
use gpui::{
    App, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use ui::{Availability, ButtonVariant, CheckState, Control, Density, FocusModality, IconRole};
use windows::{
    Win32::UI::Accessibility::{
        IUIAutomationElement, IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern,
        IUIAutomationTogglePattern, ToggleState, ToggleState_Indeterminate, ToggleState_Off,
        ToggleState_On, UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID, UIA_CheckBoxControlTypeId,
        UIA_FullDescriptionPropertyId, UIA_InvokePatternId, UIA_ListItemControlTypeId,
        UIA_SelectionItemPatternId, UIA_TogglePatternId,
    },
    core::BSTR,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP},
};

use super::{
    accessibility::click,
    appearance::{Capture, capture},
    controls::probe_theme,
    *,
};

const PROBE: &str = "Archeion selection probe";
const CONTRAST: &str = "ARCHEION_SELECTION_PROBE_CONTRAST";
const OPEN: &str = "Open archive";
const FORGET: &str = "Forget archive";
const MOVE: &str = "Move file";
const MOVE_REASON: &str = "Choose a destination first.";
const RENAME: &str = "Rename";
const SELECT_ALL: &str = "Select all books";
const FAVORITE: &str = "Favorite";
/// A toggle that is on while unavailable.
const PINNED: &str = "Pinned";
const ROWS: [&str; 2] = ["Archive One", "Archive Two"];
const MORE: [&str; 2] = ["More for Archive One", "More for Archive Two"];
/// An unavailable action inside the first row.
const REVEAL: &str = "Reveal Archive One";
/// Not a production color: only the focus indicator uses it.
const FOCUS: u32 = 0xFF00FF;
const TAB: usize = 0x09;
const ENTER: usize = 0x0d;
const SPACE: usize = 0x20;

/// The probe's focus handles, by control.
const H_OPEN: usize = 0;
const H_FORGET: usize = 1;
const H_MOVE: usize = 2;
const H_RENAME: usize = 3;
const H_SELECT_ALL: usize = 4;
const H_FAVORITE: usize = 5;
const H_ROWS: [usize; 2] = [6, 7];
const H_MORE: [usize; 2] = [8, 9];
const H_REVEAL: usize = 10;
const H_PINNED: usize = 11;

/// Distinct system colors, as a Windows contrast theme supplies them.
pub(super) const SYSTEM: ContrastColors = ContrastColors {
    window: Color::opaque(0x000000),
    window_text: Color::opaque(0xFFFFFF),
    highlight: Color::opaque(0x1AEBFF),
    highlight_text: Color::opaque(0x202020),
    hot_light: Color::opaque(0xFFFF00),
    gray_text: Color::opaque(0x3FF23F),
};

pub(super) fn rgb(color: Color) -> u32 {
    u32::from_be_bytes([0, color.red, color.green, color.blue])
}

struct Probe {
    /// Holds focus before the first Tab, so key input reaches the probe.
    root: FocusHandle,
    focus: [FocusHandle; 12],
    modality: FocusModality,
    select_all: CheckState,
    favorite: bool,
    selected: usize,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let modality = &self.modality;
        let focus = &self.focus;
        let control = |label: &'static str, handle: usize, availability| Control {
            id: label,
            label: label.into(),
            description: None,
            focus: &focus[handle],
            availability,
        };
        let record =
            |label: &'static str| move |_: &mut Window, _: &mut App| record_activation(label);
        let button = |label, variant, handle, availability| {
            ui::button(
                control(label, handle, availability),
                variant,
                &theme,
                modality,
                window,
                record(label),
            )
        };
        let more = |index: usize, availability| {
            ui::icon_button(
                control(MORE[index], H_MORE[index], availability),
                IconRole::More,
                &theme,
                modality,
                window,
                record(MORE[index]),
            )
        };
        let entity = cx.entity();
        let rows = ROWS.iter().enumerate().map(|(index, &label)| {
            let entity = entity.clone();
            ui::list_row(
                control(label, H_ROWS[index], Availability::Available),
                self.selected == index,
                &theme,
                modality,
                window,
                move |_, cx| {
                    record_activation(label);
                    entity.update(cx, |probe, cx| {
                        probe.selected = index;
                        cx.notify();
                    });
                },
            )
            .gap(theme.density.control_gap())
            .child(div().flex_1().child(label))
            .when(index == 0, |row| {
                row.child(ui::icon_button(
                    control(
                        REVEAL,
                        H_REVEAL,
                        Availability::Unavailable("The archive is missing."),
                    ),
                    IconRole::FolderOpen,
                    &theme,
                    modality,
                    window,
                    record(REVEAL),
                ))
            })
            .child(more(index, Availability::Available))
        });
        let check = entity.clone();
        let favorite = entity.clone();
        let gap = theme.density.control_gap();
        self.modality
            .track(div().id("probe"))
            .track_focus(&self.root)
            .size_full()
            .flex()
            .flex_col()
            .gap(gap)
            .p(theme.density.content_inset())
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    window.focus_next(cx);
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .flex()
                    .gap(gap)
                    .child(button(
                        OPEN,
                        ButtonVariant::Primary,
                        H_OPEN,
                        Availability::Available,
                    ))
                    .child(button(
                        FORGET,
                        ButtonVariant::Destructive,
                        H_FORGET,
                        Availability::Available,
                    ))
                    .child(button(
                        MOVE,
                        ButtonVariant::Secondary,
                        H_MOVE,
                        Availability::Blocked(MOVE_REASON),
                    ))
                    .child(button(
                        RENAME,
                        ButtonVariant::Ghost,
                        H_RENAME,
                        Availability::Unavailable("Unavailable while an operation is in progress."),
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(gap)
                    .child(ui::checkbox(
                        control(SELECT_ALL, H_SELECT_ALL, Availability::Available),
                        self.select_all,
                        &theme,
                        modality,
                        window,
                        move |_, cx| {
                            record_activation(SELECT_ALL);
                            check.update(cx, |probe, cx| {
                                probe.select_all = match probe.select_all {
                                    CheckState::Checked => CheckState::Unchecked,
                                    _ => CheckState::Checked,
                                };
                                cx.notify();
                            });
                        },
                    ))
                    .child(ui::icon_toggle(
                        control(FAVORITE, H_FAVORITE, Availability::Available),
                        IconRole::Favorite,
                        self.favorite,
                        &theme,
                        modality,
                        window,
                        move |_, cx| {
                            record_activation(FAVORITE);
                            favorite.update(cx, |probe, cx| {
                                probe.favorite = !probe.favorite;
                                cx.notify();
                            });
                        },
                    ))
                    .child(ui::icon_toggle(
                        control(
                            PINNED,
                            H_PINNED,
                            Availability::Unavailable(
                                "Unavailable while an operation is in progress.",
                            ),
                        ),
                        IconRole::Favorite,
                        true,
                        &theme,
                        modality,
                        window,
                        record(PINNED),
                    )),
            )
            .child(div().flex().flex_col().children(rows))
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    let contrast = std::env::var_os(CONTRAST).is_some();
    configure_dpi().unwrap();
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(move |cx| {
            ui::register_fonts(cx).unwrap();
            let mut theme = probe_theme(Density::Comfortable);
            if contrast {
                theme.dark = true;
                theme.colors =
                    archeion::appearance::palette(&ResolvedTheme::system_contrast(SYSTEM));
            } else {
                theme.colors.focus = gpui::rgb(FOCUS).into();
            }
            cx.set_global(theme);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    size(px(640.), px(480.)),
                    cx,
                ))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                window.set_window_title(PROBE);
                let root = cx.focus_handle().tab_stop(true);
                window.focus(&root, cx);
                cx.new(|cx| Probe {
                    root,
                    focus: std::array::from_fn(|_| cx.focus_handle()),
                    modality: FocusModality::default(),
                    select_all: CheckState::Mixed,
                    favorite: false,
                    selected: 0,
                })
            })
            .unwrap();
        });
}

struct Shown {
    process: Process,
    window: HWND,
    root: tempfile::TempDir,
}

fn show(contrast: bool) -> Shown {
    // SAFETY: UI Automation bounds and captures are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let root = tempfile::tempdir().unwrap();
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--ignored",
            "--exact",
            "--nocapture",
            "--",
            "host::tests::selection::probe",
        ])
        .env(TEST_ROOT, root.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if contrast {
        command.env(CONTRAST, "1");
    }
    let process = Process(command.spawn().expect("launch selection probe process"));
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    // The rows are the last controls to lay out.
    bounds(window, MORE[1]);
    Shown {
        process,
        window,
        root,
    }
}

impl Shown {
    fn activations(&self, label: &str) -> usize {
        fs::read(self.root.path().join(format!("{label}-activations"))).map_or(0, |log| log.len())
    }

    /// Waits until each control has delivered exactly the given activations.
    fn expect(&self, description: &str, counts: &[(&str, usize)]) {
        wait_for(description, || {
            counts
                .iter()
                .all(|&(label, count)| self.activations(label) == count)
                .then_some(())
        });
    }

    fn keys(&self, keys: &[usize]) {
        for &key in keys {
            press(self.window, key);
        }
    }

    fn capture(&self) -> Capture {
        wait_for("a capture of the probe", || capture(self.window))
    }

    fn close(mut self) {
        close(self.window);
        assert!(self.process.exit().success());
    }
}

/// Posts a press and release at the center of each control, back to back.
fn burst(window: HWND, labels: &[&str]) {
    let points: Vec<isize> = labels
        .iter()
        .map(|&label| {
            let rect = bounds(window, label);
            let (x, y) = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
            ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as isize
        })
        .collect();
    for position in points {
        // SAFETY: Posts ordinary pointer input to this test's own window.
        unsafe {
            assert_ne!(PostMessageW(window, WM_LBUTTONDOWN, 1, position), 0);
            assert_ne!(PostMessageW(window, WM_LBUTTONUP, 0, position), 0);
        }
    }
}

/// A control's bounds in physical client coordinates.
pub(super) fn bounds(window: HWND, label: &str) -> RECT {
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: Converts the client origin of this test's own live window.
    assert_ne!(unsafe { ClientToScreen(window, &mut origin) }, 0);
    with_named_element(window, label, |element| {
        // SAFETY: Reads a property of an element of the probe's window.
        let rect = unsafe { element.CurrentBoundingRectangle() }.ok()?;
        (rect.right > rect.left).then_some(RECT {
            left: rect.left - origin.x,
            top: rect.top - origin.y,
            right: rect.right - origin.x,
            bottom: rect.bottom - origin.y,
        })
    })
}

fn inspect<T>(window: HWND, label: &str, read: impl Fn(&IUIAutomationElement) -> Option<T>) -> T {
    with_named_element(window, label, |element| read(&element))
}

fn control_type(window: HWND, label: &str) -> UIA_CONTROLTYPE_ID {
    // SAFETY: Reads a property of an element of the probe's window.
    inspect(window, label, |element| unsafe {
        element.CurrentControlType().ok()
    })
}

fn focusable(window: HWND, label: &str) -> bool {
    // SAFETY: As above.
    inspect(window, label, |element| unsafe {
        element
            .CurrentIsKeyboardFocusable()
            .ok()
            .map(|focusable| focusable.as_bool())
    })
}

fn enabled(window: HWND, label: &str) -> bool {
    // SAFETY: As above.
    inspect(window, label, |element| unsafe {
        element
            .CurrentIsEnabled()
            .ok()
            .map(|enabled| enabled.as_bool())
    })
}

fn invocable(window: HWND, label: &str) -> bool {
    // SAFETY: As above.
    inspect(window, label, |element| unsafe {
        Some(
            element
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .is_ok(),
        )
    })
}

fn toggle_state(window: HWND, label: &str) -> ToggleState {
    // SAFETY: As above.
    inspect(window, label, |element| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            .ok()?
            .CurrentToggleState()
            .ok()
    })
}

fn wait_for_toggle(window: HWND, label: &str, state: ToggleState) {
    wait_for(label, || {
        (toggle_state(window, label) == state).then_some(())
    });
}

fn selected_rows(window: HWND) -> [bool; 2] {
    ROWS.map(|row| {
        // SAFETY: As above.
        inspect(window, row, |element| unsafe {
            element
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                )
                .ok()?
                .CurrentIsSelected()
                .ok()
                .map(|selected| selected.as_bool())
        })
    })
}

fn wait_for_selection(window: HWND, selection: [bool; 2]) {
    wait_for("row selection", || {
        (selected_rows(window) == selection).then_some(())
    });
}

/// Pixels of `color` inside a client rectangle.
pub(super) fn count(capture: &Capture, area: RECT, color: u32) -> usize {
    pixels(capture, area)
        .filter(|&pixel| pixel == color)
        .count()
}

fn pixels(capture: &Capture, area: RECT) -> impl Iterator<Item = u32> + '_ {
    (area.top.max(0)..area.bottom.min(capture.height)).flat_map(move |y| {
        (area.left.max(0)..area.right.min(capture.width)).map(move |x| capture.pixel(x, y))
    })
}

fn area(rect: RECT) -> usize {
    ((rect.right - rect.left) * (rect.bottom - rect.top)) as usize
}

fn darkest(capture: &Capture, area: RECT) -> u32 {
    pixels(capture, area)
        .map(|pixel| (pixel >> 16 & 0xFF) + (pixel >> 8 & 0xFF) + (pixel & 0xFF))
        .min()
        .unwrap()
}

#[test]
fn controls_expose_state_activate_once_and_keep_their_geometry() {
    let shown = show(false);
    let window = shown.window;
    let stable = [
        OPEN, MOVE, SELECT_ALL, FAVORITE, ROWS[0], ROWS[1], MORE[0], MORE[1],
    ];
    let before = stable.map(|label| coordinates(bounds(window, label)));

    // Semantics (CMP-003, CMP-011, CMP-020, CMP-036, A11Y-005, A11Y-007).
    for label in [OPEN, FORGET, MORE[0], MORE[1]] {
        assert_eq!(
            control_type(window, label),
            UIA_ButtonControlTypeId,
            "{label}"
        );
        assert!(enabled(window, label), "{label}");
        assert!(invocable(window, label), "{label}");
    }
    for label in [MOVE, RENAME, REVEAL, PINNED] {
        assert!(!enabled(window, label), "{label} reports itself available");
        assert!(!invocable(window, label), "{label} can be invoked");
    }
    // A blocked action stays reachable; an unavailable one takes no focus.
    assert!(focusable(window, MOVE));
    for label in [RENAME, REVEAL, PINNED] {
        assert!(!focusable(window, label), "{label} is focusable");
    }
    assert_eq!(toggle_state(window, PINNED), ToggleState_On);
    // SAFETY: Reads a property of an element of the probe's window.
    let description = inspect(window, MOVE, |element| unsafe {
        let value = element
            .GetCurrentPropertyValue(UIA_FullDescriptionPropertyId)
            .ok()?;
        Some(BSTR::try_from(&value).ok()?.to_string())
    });
    assert!(description.contains(MOVE_REASON), "{description}");
    assert_eq!(control_type(window, SELECT_ALL), UIA_CheckBoxControlTypeId);
    assert_eq!(toggle_state(window, SELECT_ALL), ToggleState_Indeterminate);
    assert_eq!(control_type(window, FAVORITE), UIA_ButtonControlTypeId);
    assert_eq!(toggle_state(window, FAVORITE), ToggleState_Off);
    for row in ROWS {
        assert_eq!(
            control_type(window, row),
            UIA_ListItemControlTypeId,
            "{row}"
        );
    }
    assert_eq!(selected_rows(window), [true, false]);
    let magenta = |capture: &Capture| capture.pixels.iter().filter(|&&p| p == FOCUS).count();
    assert_eq!(magenta(&shown.capture()), 0, "focus shown before input");

    // Keyboard: Tab order and one activation per Enter or Space (CMP-003,
    // INT-006). A blocked action is a tab stop; an unavailable one is not.
    shown.keys(&[TAB, ENTER]);
    shown.expect("Enter on the primary action", &[(OPEN, 1)]);
    // A 2-pixel ring around a button adds well over 40 focus pixels.
    wait_for("the keyboard focus indicator", || {
        (magenta(&shown.capture()) > 40).then_some(())
    });
    shown.keys(&[TAB, SPACE]);
    shown.expect("Space on the destructive action", &[(OPEN, 1), (FORGET, 1)]);
    shown.keys(&[TAB, ENTER, SPACE]);
    // The faded blocked action still shows its indicator at full strength.
    let around = |rect: RECT| RECT {
        left: rect.left - 8,
        top: rect.top - 8,
        right: rect.right + 8,
        bottom: rect.bottom + 8,
    };
    wait_for("the focus indicator on the blocked action", || {
        let capture = shown.capture();
        (count(&capture, around(bounds(window, MOVE)), FOCUS) > 40).then_some(())
    });
    shown.keys(&[TAB, SPACE]);
    wait_for_toggle(window, SELECT_ALL, ToggleState_On);
    shown.expect(
        "the blocked action takes focus but no activation",
        &[(OPEN, 1), (FORGET, 1), (SELECT_ALL, 1)],
    );
    shown.keys(&[TAB, SPACE]);
    wait_for_toggle(window, FAVORITE, ToggleState_On);
    shown.keys(&[TAB, ENTER]);
    shown.expect("Enter on the first row", &[(ROWS[0], 1)]);
    // A row draws its indicator inside its bounds.
    wait_for("the focus indicator inside the row", || {
        let capture = shown.capture();
        (count(&capture, bounds(window, ROWS[0]), FOCUS) > 40).then_some(())
    });
    shown.keys(&[TAB, SPACE]);
    shown.expect(
        "Space on a nested action activates only that action",
        &[(MORE[0], 1), (ROWS[0], 1)],
    );
    shown.keys(&[TAB, SPACE]);
    shown.expect("Space on the second row", &[(ROWS[1], 1)]);
    wait_for_selection(window, [false, true]);

    // Pointer: a nested action keeps its own activation and the pointer
    // hides the keyboard focus indicator (A11Y-003, CMP-036).
    click(window, MORE[1]);
    shown.expect("a click on a nested action", &[(MORE[1], 1), (ROWS[1], 1)]);
    wait_for("the pointer to hide the focus indicator", || {
        (magenta(&shown.capture()) == 0).then_some(())
    });
    // Clicks posted in one burst reach the same frame, so a press that a
    // containing row recorded would still be pending at the next release.
    burst(window, &[REVEAL, MOVE, RENAME, MORE[0], RENAME]);
    // Input is handled in order; the barrier proves the earlier clicks ran.
    click(window, SELECT_ALL);
    wait_for_toggle(window, SELECT_ALL, ToggleState_Off);
    shown.expect(
        "clicks on unavailable and nested controls activate no row",
        &[
            (REVEAL, 0),
            (MORE[0], 2),
            (ROWS[0], 1),
            (ROWS[1], 1),
            (SELECT_ALL, 2),
            (OPEN, 1),
            (FORGET, 1),
        ],
    );
    // The pointer focuses a blocked action, so Tab continues from it.
    click(window, MOVE);
    shown.keys(&[TAB, SPACE]);
    wait_for_toggle(window, SELECT_ALL, ToggleState_On);
    shown.expect("Tab from the clicked blocked action", &[(SELECT_ALL, 3)]);
    click(window, ROWS[0]);
    shown.expect("a click on the row body", &[(ROWS[0], 2)]);
    wait_for_selection(window, [true, false]);
    // Assistive technology toggles through the same activation.
    // SAFETY: Toggles a control of the probe's window.
    inspect(window, SELECT_ALL, |element| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            .ok()?
            .Toggle()
            .ok()
    });
    wait_for_toggle(window, SELECT_ALL, ToggleState_Off);
    shown.expect("the accessible toggle", &[(SELECT_ALL, 4), (PINNED, 0)]);

    // No state, focus or selection change moves a control (INT-007).
    let after = stable.map(|label| coordinates(bounds(window, label)));
    assert_eq!(before, after);
    // An unavailable glyph is visibly fainter than an available one beside it.
    let capture = shown.capture();
    assert!(
        darkest(&capture, bounds(window, REVEAL)) > darkest(&capture, bounds(window, MORE[0])),
        "the unavailable action is not distinguished"
    );
    shown.close();
}

#[test]
fn a_contrast_theme_shows_boundaries_selection_and_unavailability_in_system_colors() {
    let shown = show(true);
    let window = shown.window;
    let [window_text, highlight, gray_text] =
        [SYSTEM.window_text, SYSTEM.highlight, SYSTEM.gray_text].map(rgb);
    let capture = wait_for("the contrast canvas", || {
        let capture = shown.capture();
        (capture.pixel(capture.width - 8, capture.height - 8) == rgb(SYSTEM.window))
            .then_some(capture)
    });
    // A ghost control shows its boundary: a top edge in the text color.
    let ghost = bounds(window, MORE[1]);
    let inset = (ghost.right - ghost.left) / 4;
    let top = (ghost.top..ghost.top + 3).any(|y| {
        let edge = RECT {
            left: ghost.left + inset,
            right: ghost.right - inset,
            top: y,
            bottom: y + 1,
        };
        count(&capture, edge, window_text) == area(edge)
    });
    assert!(top, "the ghost action has no visible boundary");
    // Selection and the primary action use the highlight color.
    let row = bounds(window, ROWS[0]);
    assert!(count(&capture, row, highlight) * 2 > area(row));
    let primary = bounds(window, OPEN);
    assert!(count(&capture, primary, highlight) * 2 > area(primary));
    let destructive = bounds(window, FORGET);
    assert!(count(&capture, destructive, window_text) * 2 > area(destructive));
    assert!(count(&capture, bounds(window, SELECT_ALL), highlight) > 20);
    // Unavailable controls use the system's disabled color, not opacity.
    for label in [MOVE, RENAME, REVEAL] {
        assert!(
            count(&capture, bounds(window, label), gray_text) > 20,
            "{label} is not drawn in the disabled color"
        );
    }
    // An unavailable toggle that is on keeps its fill, in that color.
    let pinned = bounds(window, PINNED);
    assert!(count(&capture, pinned, gray_text) * 2 > area(pinned));
    // Keyboard focus on the selected row stays visible over its highlight.
    let row_text = |capture: &Capture| count(capture, row, rgb(SYSTEM.highlight_text));
    let unfocused = row_text(&capture);
    // Tab past Open, Forget, blocked Move, the checkbox and Favorite.
    shown.keys(&[TAB; 6]);
    wait_for("the focus indicator on the selected row", || {
        (row_text(&shown.capture()) > unfocused + 40).then_some(())
    });
    shown.close();
}

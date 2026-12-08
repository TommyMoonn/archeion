//! Action menus, selects and the searchable font picker through native input
//! and UI Automation (CMP-014, CMP-015, CMP-016, CMP-019, CMP-021, A11Y-010,
//! A11Y-011, INT-010, INT-015).
//!
//! A probe process composes the production `ui` controls the way their first
//! consumers will: Archive Manager rows with a context menu and a nested
//! actions button (G), the Startup behavior and Default book sort selects
//! (O), and the Interface font picker over a long catalog (O.7). The owner
//! records every action and commit it receives and passes the committed
//! value back, so the test observes what ran, never how. A distinctive focus
//! color lets captures find the keyboard focus indicator, which shows where
//! focus is without the foreground; other runs use a small window, a missing
//! saved font or a contrast palette.

use domain::theme::ResolvedTheme;
use gpui::{
    AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{
    Availability, ButtonVariant, Choice, Control, Density, FocusModality, IconRole, Menu, MenuItem,
    SearchCopy,
};
use windows::{
    Win32::{
        Foundation::HWND as AutomationWindow,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Variant::VARIANT,
        },
        UI::Accessibility::{
            CUIAutomation, ExpandCollapseState, ExpandCollapseState_Collapsed,
            ExpandCollapseState_Expanded, IUIAutomation, IUIAutomationExpandCollapsePattern,
            IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern,
            IUIAutomationValuePattern, TreeScope_Descendants, UIA_ButtonControlTypeId,
            UIA_CONTROLTYPE_ID, UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId,
            UIA_EditControlTypeId, UIA_ExpandCollapsePatternId, UIA_FullDescriptionPropertyId,
            UIA_GroupControlTypeId, UIA_InvokePatternId, UIA_ListControlTypeId,
            UIA_ListItemControlTypeId, UIA_MenuControlTypeId, UIA_MenuItemControlTypeId,
            UIA_NamePropertyId, UIA_SelectionItemPatternId, UIA_StatusBarControlTypeId,
            UIA_ValuePatternId,
        },
    },
    core::BSTR,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, WM_CHAR, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use windows_sys::Win32::{
    Foundation::POINT, Graphics::Gdi::ClientToScreen, UI::WindowsAndMessaging::WM_MOUSEWHEEL,
};

use super::{
    accessibility::{click, in_foreground},
    appearance::{Capture, capture},
    choices::{bounds, enabled, find, focusable},
    controls::probe_theme,
    selection::{SYSTEM, count, rgb},
    text::{keyboard, send},
    *,
};

const PROBE: &str = "Archeion menu probe";
const WIDTH: &str = "ARCHEION_MENU_PROBE_WIDTH";
const HEIGHT: &str = "ARCHEION_MENU_PROBE_HEIGHT";
const MISSING: &str = "ARCHEION_MENU_PROBE_MISSING";
const CONTRAST: &str = "ARCHEION_MENU_PROBE_CONTRAST";
/// Puts the font picker last and a save action first.
const EDGE: &str = "ARCHEION_MENU_PROBE_EDGE";

const ARCHIVES: [&str; 2] = ["Novels", "Essays"];
const TRIGGERS: [&str; 2] = ["Actions for Novels", "Actions for Essays"];
const MENUS: [&str; 2] = ["Novels actions", "Essays actions"];
const OPEN: &str = "Open";
const RENAME: &str = "Rename";
const REVEAL: &str = "Reveal in File Explorer";
const REVEAL_REASON: &str = "The archive folder is missing.";
const FORGET: &str = "Forget archive";

const STARTUP: &str = "Startup behavior";
const STARTUPS: [&str; 2] = ["Open last archive", "Show Archive Manager"];
const SORT: &str = "Default book sort";
const SORTS: [&str; 5] = [
    "Title",
    "Author",
    "Reading progress",
    "Recently opened",
    "Recently added",
];
/// Unavailable while the probe's reading data loads.
const UNAVAILABLE_SORT: usize = 2;
const FONT: &str = "Interface font";
const SEARCH: &str = "Search fonts";
const DEFAULT_FONT: &str = "Inter (Default)";
const LONG_FONT: &str = "Long family name with multilingual 日本語 Ελληνικά and extended unbroken characters ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const MISSING_FONT: &str = "Missing Family";
const MISSING_LABEL: &str = "Missing Family (Unavailable)";
const NO_MATCH: &str = "No fonts found.";
const RESET: &str = "Reset fonts";
/// The first control of the edge layout. F12, seen by the root before any
/// control, makes the edge layout's font picker unavailable, as saving fonts
/// would, without moving focus.
const SAVE: &str = "Save fonts";
/// The probe's stand-in window command, Ctrl+K at the window root.
const COMMAND: &str = "window command";
/// The installed catalog: 500 families, then two more.
const CATALOG: usize = 502;
/// Not a production color: only the focus indicator uses it.
const FOCUS: u32 = 0xFF00FF;

const BACK: usize = 0x08;
const TAB: usize = 0x09;
const ENTER: usize = 0x0d;
const ESCAPE: usize = 0x1b;
const SPACE: usize = 0x20;
const END: usize = 0x23;
const HOME: usize = 0x24;
const UP: usize = 0x26;
const DOWN: usize = 0x28;
const KEY_Z: usize = 0x5a;
const APPS: usize = 0x5d;
const F12: usize = 0x7b;

/// The probe's focus handles, by control. The edge layout's save action
/// takes the reset action's handle.
const H_ROWS: [usize; 2] = [0, 1];
const H_TRIGGERS: [usize; 2] = [2, 3];
const H_STARTUP: usize = 4;
const H_SORT: usize = 5;
const H_FONT: usize = 6;
const H_RESET: usize = 7;

fn catalog() -> Vec<String> {
    let mut families: Vec<String> = (0..500)
        .map(|index| format!("Catalog Family {index:03}"))
        .collect();
    families.extend([LONG_FONT.to_owned(), "Zulu".to_owned()]);
    families
}

struct Probe {
    /// Holds focus before the first Tab, so key input reaches the probe.
    root: FocusHandle,
    focus: [FocusHandle; 8],
    modality: FocusModality,
    startup: usize,
    sort: usize,
    font: String,
    catalog: Vec<String>,
    edge: bool,
    saving: bool,
}

fn archive_menu(index: usize) -> Menu {
    let archive = ARCHIVES[index];
    let item = |id, label: &'static str| {
        MenuItem::new(id, label, move |_, _| {
            record_activation(&format!("{archive} {label}"))
        })
    };
    // The first archive is open already; the second has lost its folder.
    let open = if index == 0 {
        Availability::Unavailable("This archive is already open.")
    } else {
        Availability::Available
    };
    let reveal = if index == 1 {
        Availability::Blocked(REVEAL_REASON)
    } else {
        Availability::Available
    };
    Menu {
        label: MENUS[index].into(),
        groups: vec![
            vec![
                item("open", OPEN).icon(IconRole::Read).availability(open),
                item("rename", RENAME).icon(IconRole::Edit),
                item("reveal", REVEAL)
                    .icon(IconRole::FolderOpen)
                    .availability(reveal),
            ],
            vec![item("forget", FORGET).icon(IconRole::Remove).destructive()],
        ],
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let modality = self.modality.clone();
        let entity = cx.entity();
        let mut rows = Vec::new();
        for (index, archive) in ARCHIVES.into_iter().enumerate() {
            let row = ui::list_row(
                Control {
                    id: archive,
                    label: archive.into(),
                    description: None,
                    focus: &self.focus[H_ROWS[index]],
                    availability: Availability::Available,
                },
                false,
                &theme,
                &modality,
                window,
                move |_, _| record_activation(archive),
            )
            .child(div().flex_1().child(archive))
            .child(ui::menu_button(
                Control {
                    id: TRIGGERS[index],
                    label: TRIGGERS[index].into(),
                    description: None,
                    focus: &self.focus[H_TRIGGERS[index]],
                    availability: Availability::Available,
                },
                IconRole::More,
                archive_menu(index),
                &theme,
                &modality,
                window,
                cx,
            ));
            let focus = self.focus[H_ROWS[index]].clone();
            rows.push(ui::context_menu(
                row,
                &focus,
                archive_menu(index),
                &theme,
                &modality,
                window,
                cx,
            ));
        }
        let startup = {
            let entity = entity.clone();
            ui::select(
                Control {
                    id: STARTUP,
                    label: STARTUP.into(),
                    description: None,
                    focus: &self.focus[H_STARTUP],
                    availability: Availability::Available,
                },
                STARTUPS
                    .iter()
                    .enumerate()
                    .map(|(value, &label)| Choice {
                        value,
                        label: label.into(),
                        unavailable: None,
                    })
                    .collect(),
                &self.startup,
                &theme,
                &modality,
                window,
                cx,
                move |value, _, cx| {
                    record_activation(STARTUP);
                    entity.update(cx, |probe, cx| {
                        probe.startup = value;
                        cx.notify();
                    });
                },
            )
        };
        let sort = {
            let entity = entity.clone();
            ui::select(
                Control {
                    id: SORT,
                    label: SORT.into(),
                    description: None,
                    focus: &self.focus[H_SORT],
                    availability: Availability::Available,
                },
                SORTS
                    .iter()
                    .enumerate()
                    .map(|(value, &label)| Choice {
                        value,
                        label: label.into(),
                        unavailable: (value == UNAVAILABLE_SORT)
                            .then_some("Available after reading data loads."),
                    })
                    .collect(),
                &self.sort,
                &theme,
                &modality,
                window,
                cx,
                move |value, _, cx| {
                    record_activation(SORT);
                    entity.update(cx, |probe, cx| {
                        probe.sort = value;
                        cx.notify();
                    });
                },
            )
        };
        let font = {
            let entity = entity.clone();
            let mut choices = vec![Choice {
                value: "default".to_owned(),
                label: DEFAULT_FONT.into(),
                unavailable: None,
            }];
            choices.extend(self.catalog.iter().map(|family| Choice {
                value: family.clone(),
                label: family.clone().into(),
                unavailable: None,
            }));
            // A saved family that is not installed stays the committed value
            // without becoming a choice (CMP-016, TYP-005).
            if !choices.iter().any(|choice| choice.value == self.font) {
                choices.push(Choice {
                    value: self.font.clone(),
                    label: format!("{} (Unavailable)", self.font).into(),
                    unavailable: Some("This font is not installed."),
                });
            }
            ui::search_picker(
                Control {
                    id: FONT,
                    label: FONT.into(),
                    description: None,
                    focus: &self.focus[H_FONT],
                    availability: if self.saving {
                        Availability::Unavailable("Fonts are saving.")
                    } else {
                        Availability::Available
                    },
                },
                choices,
                &self.font,
                SearchCopy {
                    field: SEARCH,
                    placeholder: "Search fonts…",
                    clear: "Clear font search",
                    no_match: NO_MATCH,
                    pending: None,
                },
                &theme,
                &modality,
                window,
                cx,
                move |value, _, cx| {
                    record_activation(FONT);
                    entity.update(cx, |probe, cx| {
                        probe.font = value;
                        cx.notify();
                    });
                },
            )
        };
        let action = if self.edge { SAVE } else { RESET };
        let reset = ui::button(
            Control {
                id: action,
                label: action.into(),
                description: None,
                focus: &self.focus[H_RESET],
                availability: Availability::Available,
            },
            ButtonVariant::Secondary,
            &theme,
            &modality,
            window,
            move |_, _| record_activation(action),
        );
        let reset = Some(div().flex().child(reset));
        let (first, last) = if self.edge {
            (reset, None)
        } else {
            (None, reset)
        };
        let row = |label: &'static str, control: gpui::AnyElement| {
            ui::preference_row(label, label, None, &theme, control)
        };
        self.modality
            .track(div().id("probe"), &self.root)
            .size_full()
            .flex()
            .flex_col()
            .gap(theme.density.control_gap())
            .p(theme.density.content_inset())
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .capture_key_down(cx.listener(|probe, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "f12" {
                    probe.saving = probe.edge;
                    cx.notify();
                }
            }))
            .on_key_down(|event, window, cx| {
                // Stands in for a window command such as a shortcut.
                if event.keystroke.key == "k" && event.keystroke.modifiers.control {
                    record_activation(COMMAND);
                }
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            })
            .children(first)
            .child(div().flex().flex_col().children(rows))
            .child(row(STARTUP, startup.into_any_element()))
            .child(row(SORT, sort.into_any_element()))
            .child(row(FONT, font.into_any_element()))
            .children(last)
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    let width: f32 = std::env::var(WIDTH).unwrap().parse().unwrap();
    let height: f32 = std::env::var(HEIGHT).unwrap().parse().unwrap();
    let missing = std::env::var_os(MISSING).is_some();
    let contrast = std::env::var_os(CONTRAST).is_some();
    let edge = std::env::var_os(EDGE).is_some();
    configure_dpi().unwrap();
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(move |cx| {
            ui::register_fonts(cx).unwrap();
            ui::bind_text_input_keys(cx);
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
                    size(px(width), px(height)),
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
                    startup: 0,
                    sort: 0,
                    font: if missing {
                        MISSING_FONT.to_owned()
                    } else {
                        "default".to_owned()
                    },
                    catalog: catalog(),
                    edge,
                    saving: false,
                })
            })
            .unwrap();
        });
}

#[derive(Clone, Copy)]
struct Options {
    width: f32,
    height: f32,
    missing: bool,
    contrast: bool,
    edge: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            width: 720.,
            height: 760.,
            missing: false,
            contrast: false,
            edge: false,
        }
    }
}

struct Shown {
    process: Process,
    window: HWND,
    root: tempfile::TempDir,
}

fn show(options: Options) -> Shown {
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
            "host::tests::menus::probe",
        ])
        .env(TEST_ROOT, root.path())
        .env(WIDTH, options.width.to_string())
        .env(HEIGHT, options.height.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if options.missing {
        command.env(MISSING, "1");
    }
    if options.contrast {
        command.env(CONTRAST, "1");
    }
    if options.edge {
        command.env(EDGE, "1");
    }
    let process = Process(command.spawn().expect("launch menu probe process"));
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    // The last control to lay out.
    if options.edge {
        find(window, FONT, UIA_ComboBoxControlTypeId, |_| Some(()));
    } else {
        find(window, RESET, UIA_ButtonControlTypeId, |_| Some(()));
    }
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

    /// Waits until each label has received exactly the given activations.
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

    /// Posts `text` as character messages, as a keyboard layout delivers it.
    fn type_text(&self, text: &str) {
        for unit in text.encode_utf16() {
            // SAFETY: Posts an ordinary character message to the probe's window.
            assert_ne!(
                unsafe { PostMessageW(self.window, WM_CHAR, usize::from(unit), 1) },
                0
            );
        }
    }

    fn capture(&self) -> Capture {
        wait_for("a capture of the probe", || capture(self.window))
    }

    /// Waits for the keyboard focus indicator inside or around `rect`.
    fn ring(&self, description: &str, rect: impl Fn() -> RECT) {
        wait_for(&format!("the focus indicator on {description}"), || {
            let capture = self.capture();
            (count(&capture, outset(rect(), 5), FOCUS) > 30).then_some(())
        });
    }

    /// Waits for keyboard focus in the open picker's search field, which
    /// heads the popup without a focus ring: its caret marks focus, so no
    /// ring shows anywhere.
    fn in_field(&self, description: &str) {
        wait_for(&format!("keyboard focus in {description}"), || {
            // SAFETY: Reads a property of an element of the probe's window.
            let focused = find(
                self.window,
                SEARCH,
                UIA_EditControlTypeId,
                |element| unsafe { element.CurrentHasKeyboardFocus().ok() },
            );
            (focused.as_bool() && !self.capture().pixels.contains(&FOCUS)).then_some(())
        });
    }

    fn no_ring(&self) {
        wait_for("no focus indicator", || {
            let capture = self.capture();
            (!capture.pixels.contains(&FOCUS)).then_some(())
        });
    }

    fn client(&self) -> RECT {
        let mut client = RECT::default();
        // SAFETY: Reads the client size of this test's own live window.
        assert_ne!(unsafe { GetClientRect(self.window, &mut client) }, 0);
        client
    }

    fn close(mut self) {
        close(self.window);
        assert!(self.process.exit().success());
    }
}

pub(super) fn outset(rect: RECT, margin: i32) -> RECT {
    RECT {
        left: rect.left - margin,
        top: rect.top - margin,
        right: rect.right + margin,
        bottom: rect.bottom + margin,
    }
}

fn post_button(window: HWND, down: u32, up: u32, flag: usize, (x, y): (i32, i32)) {
    let position = ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as isize;
    // SAFETY: Posts ordinary pointer input to this test's own window.
    unsafe {
        assert_ne!(PostMessageW(window, down, flag, position), 0);
        assert_ne!(PostMessageW(window, up, 0, position), 0);
    }
}

/// Posts one wheel notch at a point in client coordinates.
pub(super) fn wheel(window: HWND, at: (i32, i32)) {
    wheel_by(window, at, 1);
}

/// Turns the wheel `notches` away from the user, or toward the user when
/// negative, over a point of this test's window.
fn wheel_by(window: HWND, (x, y): (i32, i32), notches: i16) {
    let mut point = POINT { x, y };
    // SAFETY: Converts a point of this test's own window to the screen
    // coordinates a wheel message carries, and posts ordinary wheel input.
    unsafe {
        assert_ne!(ClientToScreen(window, &mut point), 0);
        let position = ((point.y as u32 & 0xffff) << 16 | (point.x as u32 & 0xffff)) as isize;
        assert_ne!(
            PostMessageW(
                window,
                WM_MOUSEWHEEL,
                ((120 * notches) as u16 as usize) << 16,
                position
            ),
            0
        );
    }
}

pub(super) fn left_click(window: HWND, at: (i32, i32)) {
    post_button(window, WM_LBUTTONDOWN, WM_LBUTTONUP, 0x0001, at);
}

fn right_click(window: HWND, at: (i32, i32)) {
    post_button(window, WM_RBUTTONDOWN, WM_RBUTTONUP, 0x0002, at);
}

/// The top and length of the run of pixels, other than the region's
/// background at its bottom, in the rightmost column at the right edge of
/// `region` that shows one: the scrollbar thumb, drawn over the rows'
/// right edge and past their end.
fn thumb(capture: &Capture, region: RECT) -> Option<(i32, i32)> {
    (region.right - 14..region.right).rev().find_map(|x| {
        let background = capture.pixel(x, region.bottom - 2);
        let rows: Vec<i32> = (region.top..region.bottom)
            .filter(|&y| capture.pixel(x, y) != background)
            .collect();
        let (first, last) = (*rows.first()?, *rows.last()?);
        let contiguous = rows.len() as i32 == last - first + 1;
        (contiguous && rows.len() >= 20).then_some((first, rows.len() as i32))
    })
}

pub(super) fn center(rect: RECT) -> (i32, i32) {
    ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)
}

pub(super) fn inside(outer: RECT, inner: RECT) -> bool {
    inner.left >= outer.left
        && inner.top >= outer.top
        && inner.right <= outer.right
        && inner.bottom <= outer.bottom
}

/// Runs `query` once against the probe's UI Automation tree.
pub(super) fn with_automation<T>(
    window: HWND,
    query: impl FnOnce(&IUIAutomation, IUIAutomationElementRoot) -> T,
) -> T {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: This test-owned thread initialized one COM apartment.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: The test initializes COM on its own thread and keeps the
    // apartment until the UI Automation interfaces are released.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let _apartment = Apartment;
    // SAFETY: These interfaces are created and used on this test thread.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    // SAFETY: Reads the probe's own window.
    let root = unsafe { automation.ElementFromHandle(AutomationWindow(window)) }.unwrap();
    query(&automation, root)
}

type IUIAutomationElementRoot = windows::Win32::UI::Accessibility::IUIAutomationElement;

/// How many elements of this control type, and of this name if given, the
/// probe exposes now.
pub(super) fn present(
    window: HWND,
    label: Option<&str>,
    control_type: UIA_CONTROLTYPE_ID,
) -> usize {
    with_automation(window, |automation, root| {
        // SAFETY: Builds conditions and queries the probe's window on this thread.
        unsafe {
            let of_type = automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(control_type.0))
                .unwrap();
            let condition = match label {
                Some(label) => automation
                    .CreateAndCondition(
                        &of_type,
                        &automation
                            .CreatePropertyCondition(
                                UIA_NamePropertyId,
                                &VARIANT::from(BSTR::from(label)),
                            )
                            .unwrap(),
                    )
                    .unwrap(),
                None => of_type,
            };
            root.FindAll(TreeScope_Descendants, &condition)
                .and_then(|all| all.Length())
                .map_or(0, |length| length as usize)
        }
    })
}

pub(super) fn wait_for_count(
    window: HWND,
    description: &str,
    label: Option<&str>,
    control_type: UIA_CONTROLTYPE_ID,
    expected: usize,
) {
    wait_for(description, || {
        (present(window, label, control_type) == expected).then_some(())
    });
}

/// Waits until a picker shows `expected` options. The archive rows are list
/// items too, so they are counted alongside.
fn wait_for_options(window: HWND, description: &str, expected: usize) {
    let rows = ARCHIVES.len();
    wait_for_count(
        window,
        description,
        None,
        UIA_ListItemControlTypeId,
        expected + rows,
    );
}

pub(super) fn wait_open(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) {
    wait_for_count(
        window,
        &format!("{label} open"),
        Some(label),
        control_type,
        1,
    );
}

pub(super) fn wait_closed(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) {
    wait_for_count(
        window,
        &format!("{label} closed"),
        Some(label),
        control_type,
        0,
    );
}

fn expansion(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) -> ExpandCollapseState {
    // SAFETY: Reads a pattern of an element of the probe's window.
    find(window, label, control_type, |element| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .ok()?
            .CurrentExpandCollapseState()
            .ok()
    })
}

fn expand(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) {
    // SAFETY: Expands an element of the probe's window.
    find(window, label, control_type, |element| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .ok()?
            .Expand()
            .ok()
    });
}

fn value(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) -> String {
    // SAFETY: Reads a pattern of an element of the probe's window.
    find(window, label, control_type, |element| unsafe {
        Some(
            element
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()?
                .CurrentValue()
                .ok()?
                .to_string(),
        )
    })
}

fn wait_value(window: HWND, label: &str, expected: &str) {
    wait_for(&format!("{label} showing {expected}"), || {
        (value(window, label, UIA_ComboBoxControlTypeId) == expected).then_some(())
    });
}

/// Waits until the open picker's search field holds exactly `expected`.
fn wait_query(window: HWND, expected: &str) {
    wait_for(&format!("the query {expected:?}"), || {
        (value(window, SEARCH, UIA_EditControlTypeId) == expected).then_some(())
    });
}

fn selected(window: HWND, label: &str) -> bool {
    // SAFETY: Reads a pattern of an element of the probe's window.
    find(window, label, UIA_ListItemControlTypeId, |element| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .ok()?
            .CurrentIsSelected()
            .ok()
            .map(|selected| selected.as_bool())
    })
}

pub(super) fn description(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) -> String {
    // SAFETY: Reads a property of an element of the probe's window.
    find(window, label, control_type, |element| unsafe {
        let value = element
            .GetCurrentPropertyValue(UIA_FullDescriptionPropertyId)
            .ok()?;
        Some(BSTR::try_from(&value).ok()?.to_string())
    })
}

fn item(window: HWND, label: &str) -> RECT {
    bounds(window, label, UIA_MenuItemControlTypeId)
}

fn option(window: HWND, label: &str) -> RECT {
    bounds(window, label, UIA_ListItemControlTypeId)
}

fn row(window: HWND, index: usize) -> RECT {
    bounds(window, ARCHIVES[index], UIA_ListItemControlTypeId)
}

fn trigger(window: HWND, index: usize) -> RECT {
    bounds(window, TRIGGERS[index], UIA_ButtonControlTypeId)
}

fn combo(window: HWND, label: &str) -> RECT {
    bounds(window, label, UIA_ComboBoxControlTypeId)
}

#[test]
fn action_menus_open_navigate_run_and_return_focus() {
    let shown = show(Options::default());
    let window = shown.window;
    let novels = MENUS[0];
    let essays = MENUS[1];

    // Semantics: a closed menu button, no menu and no indicator before input.
    assert_eq!(
        expansion(window, TRIGGERS[0], UIA_ButtonControlTypeId),
        ExpandCollapseState_Collapsed
    );
    assert_eq!(present(window, None, UIA_MenuControlTypeId), 0);
    shown.no_ring();

    // Keyboard from the trigger: Down opens on the first action it can reach,
    // skipping the unavailable one; arrows wrap, Home and End reach the
    // ends; Escape closes without running anything and returns focus.
    shown.keys(&[TAB, TAB, DOWN]);
    wait_open(window, novels, UIA_MenuControlTypeId);
    // Each trigger and row keeps its own menu.
    assert_eq!(present(window, None, UIA_MenuControlTypeId), 1);
    assert_eq!(
        expansion(window, TRIGGERS[0], UIA_ButtonControlTypeId),
        ExpandCollapseState_Expanded
    );
    assert!(!enabled(window, OPEN, UIA_MenuItemControlTypeId));
    assert!(!focusable(window, OPEN, UIA_MenuItemControlTypeId));
    shown.ring(RENAME, || item(window, RENAME));
    for (key, label) in [
        (DOWN, REVEAL),
        (DOWN, FORGET),
        (DOWN, RENAME),
        (UP, FORGET),
        (HOME, RENAME),
        (END, FORGET),
    ] {
        shown.keys(&[key]);
        shown.ring(label, || item(window, label));
    }
    shown.keys(&[ESCAPE]);
    wait_closed(window, novels, UIA_MenuControlTypeId);
    shown.ring("the menu button", || trigger(window, 0));
    // Enter opens on the first action and runs the focused one.
    shown.keys(&[ENTER]);
    wait_open(window, novels, UIA_MenuControlTypeId);
    shown.ring(RENAME, || item(window, RENAME));
    shown.keys(&[ENTER]);
    shown.expect("Enter on an action", &[("Novels Rename", 1)]);
    wait_closed(window, novels, UIA_MenuControlTypeId);
    shown.ring("the menu button after the action", || trigger(window, 0));
    // Up opens on the last action; Tab closes and moves on from the button.
    shown.keys(&[UP]);
    shown.ring(FORGET, || item(window, FORGET));
    shown.keys(&[TAB]);
    wait_closed(window, novels, UIA_MenuControlTypeId);
    shown.ring("the next row", || row(window, 1));

    // The Context Menu key opens the focused row's menu below it. An
    // explained unavailable action is reachable but runs nothing (A11Y-011).
    shown.keys(&[APPS]);
    wait_open(window, essays, UIA_MenuControlTypeId);
    let menu = bounds(window, essays, UIA_MenuControlTypeId);
    assert!(menu.top >= row(window, 1).bottom, "the menu covers its row");
    shown.ring(OPEN, || item(window, OPEN));
    shown.keys(&[DOWN, DOWN]);
    shown.ring(REVEAL, || item(window, REVEAL));
    assert!(!enabled(window, REVEAL, UIA_MenuItemControlTypeId));
    assert_eq!(
        description(window, REVEAL, UIA_MenuItemControlTypeId),
        REVEAL_REASON
    );
    shown.keys(&[ENTER, SPACE, UP]);
    shown.ring("Rename after the blocked action", || item(window, RENAME));
    shown.keys(&[ESCAPE]);
    wait_closed(window, essays, UIA_MenuControlTypeId);
    shown.ring("the row that opened the menu", || row(window, 1));

    // Assistive technology expands a menu and invokes an action; an
    // unavailable action refuses.
    expand(window, TRIGGERS[1], UIA_ButtonControlTypeId);
    wait_open(window, essays, UIA_MenuControlTypeId);
    // SAFETY: Invokes an action of the probe's window.
    find(window, OPEN, UIA_MenuItemControlTypeId, |element| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            .ok()?
            .Invoke()
            .ok()
    });
    shown.expect("an invoked action", &[("Essays Open", 1)]);
    wait_closed(window, essays, UIA_MenuControlTypeId);
    expand(window, TRIGGERS[0], UIA_ButtonControlTypeId);
    wait_open(window, novels, UIA_MenuControlTypeId);
    // SAFETY: As above. The unavailable action offers no invocation, or
    // refuses one.
    let refused = find(window, OPEN, UIA_MenuItemControlTypeId, |element| unsafe {
        Some(
            element
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .is_ok_and(|invoke| invoke.Invoke().is_err())
                || element
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .is_err(),
        )
    });
    assert!(refused, "the unavailable action accepted an invocation");

    // Pointer: the button toggles its menu, a press outside closes it, and a
    // click runs the action under it. Pointer opening shows no indicator.
    click(window, TRIGGERS[0]);
    wait_closed(window, novels, UIA_MenuControlTypeId);
    click(window, TRIGGERS[0]);
    wait_open(window, novels, UIA_MenuControlTypeId);
    shown.no_ring();
    let client = shown.client();
    left_click(window, (client.left + 4, client.bottom - 4));
    wait_closed(window, novels, UIA_MenuControlTypeId);
    click(window, TRIGGERS[0]);
    wait_open(window, novels, UIA_MenuControlTypeId);
    click(window, FORGET);
    shown.expect("a clicked action", &[("Novels Forget archive", 1)]);
    wait_closed(window, novels, UIA_MenuControlTypeId);

    // A secondary press opens the row's menu at the pointer; a nested
    // control's press opens its row's menu too, never its own.
    let first = row(window, 0);
    let point = (first.left + 40, (first.top + first.bottom) / 2);
    right_click(window, point);
    wait_open(window, novels, UIA_MenuControlTypeId);
    assert_eq!(present(window, None, UIA_MenuControlTypeId), 1);
    let menu = bounds(window, novels, UIA_MenuControlTypeId);
    assert!(
        (menu.left - point.0).abs() <= 1 && (menu.top - point.1).abs() <= 1,
        "the menu opened at {:?}, not at {point:?}",
        coordinates(menu)
    );
    click(window, RENAME);
    shown.expect("a clicked point-menu action", &[("Novels Rename", 2)]);
    wait_closed(window, novels, UIA_MenuControlTypeId);
    right_click(window, center(trigger(window, 0)));
    wait_open(window, novels, UIA_MenuControlTypeId);
    assert_eq!(
        expansion(window, TRIGGERS[0], UIA_ButtonControlTypeId),
        ExpandCollapseState_Collapsed
    );
    // Escape returns focus to the row the pointer opened the menu from.
    shown.keys(&[ESCAPE]);
    wait_closed(window, novels, UIA_MenuControlTypeId);
    shown.ring("the row after a point menu", || row(window, 0));
    // Near the window's edge the menu moves inside it (CMP-021).
    let point = (first.right - 4, (first.top + first.bottom) / 2);
    right_click(window, point);
    wait_open(window, novels, UIA_MenuControlTypeId);
    let menu = bounds(window, novels, UIA_MenuControlTypeId);
    assert!(
        inside(shown.client(), menu),
        "{:?} leaves the window",
        coordinates(menu)
    );
    shown.keys(&[ESCAPE]);
    wait_closed(window, novels, UIA_MenuControlTypeId);

    // No menu input reached the rows behind it.
    shown.expect(
        "no row activation and no other action",
        &[
            (ARCHIVES[0], 0),
            (ARCHIVES[1], 0),
            ("Novels Open", 0),
            ("Novels Reveal in File Explorer", 0),
            ("Essays Reveal in File Explorer", 0),
            ("Essays Rename", 0),
            ("Essays Forget archive", 0),
            ("Novels Forget archive", 1),
        ],
    );
    shown.close();
}

#[test]
fn selects_and_pickers_navigate_without_committing_filter_and_cancel() {
    let shown = show(Options::default());
    let window = shown.window;
    let list = |label: &str| bounds(window, label, UIA_ListControlTypeId);

    // A select presents its committed value and opens on it; arrows move
    // without committing; Escape cancels and Enter commits (A11Y-010).
    wait_value(window, STARTUP, STARTUPS[0]);
    shown.keys(&[TAB, TAB, TAB, TAB, TAB, DOWN]);
    wait_open(window, STARTUP, UIA_ListControlTypeId);
    shown.ring(STARTUPS[1], || option(window, STARTUPS[1]));
    assert!(selected(window, STARTUPS[0]) && !selected(window, STARTUPS[1]));
    shown.keys(&[UP]);
    shown.ring(STARTUPS[0], || option(window, STARTUPS[0]));
    shown.keys(&[DOWN, ESCAPE]);
    wait_closed(window, STARTUP, UIA_ListControlTypeId);
    shown.ring("the startup select", || combo(window, STARTUP));
    wait_value(window, STARTUP, STARTUPS[0]);
    shown.keys(&[ENTER]);
    shown.ring("the committed option", || option(window, STARTUPS[0]));
    shown.keys(&[DOWN, ENTER]);
    wait_value(window, STARTUP, STARTUPS[1]);
    wait_closed(window, STARTUP, UIA_ListControlTypeId);
    shown.ring("the startup select after a commit", || {
        combo(window, STARTUP)
    });
    // Choosing the committed value again commits nothing.
    shown.keys(&[ENTER, ENTER]);
    wait_closed(window, STARTUP, UIA_ListControlTypeId);
    shown.expect("one startup commit", &[(STARTUP, 1)]);

    // End and Home reach the ends; arrows skip the unavailable option.
    shown.keys(&[TAB, END]);
    wait_open(window, SORT, UIA_ListControlTypeId);
    shown.ring(SORTS[4], || option(window, SORTS[4]));
    let unavailable = SORTS[UNAVAILABLE_SORT];
    assert!(!enabled(window, unavailable, UIA_ListItemControlTypeId));
    assert!(!focusable(window, unavailable, UIA_ListItemControlTypeId));
    shown.keys(&[HOME, DOWN, DOWN]);
    shown.ring(SORTS[3], || option(window, SORTS[3]));
    shown.keys(&[SPACE]);
    wait_value(window, SORT, SORTS[3]);
    // Tab closes without committing and moves on.
    shown.keys(&[ENTER, UP, TAB]);
    wait_closed(window, SORT, UIA_ListControlTypeId);
    shown.ring("the font picker", || combo(window, FONT));
    wait_value(window, SORT, SORTS[3]);
    // Pointer: the unavailable option takes no input; another commits.
    left_click(window, center(combo(window, SORT)));
    wait_open(window, SORT, UIA_ListControlTypeId);
    shown.no_ring();
    left_click(window, center(option(window, unavailable)));
    left_click(window, center(option(window, SORTS[1])));
    wait_value(window, SORT, SORTS[1]);
    wait_closed(window, SORT, UIA_ListControlTypeId);
    // Assistive technology expands the list and selects an option.
    expand(window, SORT, UIA_ComboBoxControlTypeId);
    wait_open(window, SORT, UIA_ListControlTypeId);
    // SAFETY: Selects an option of the probe's window.
    find(
        window,
        SORTS[0],
        UIA_ListItemControlTypeId,
        |element| unsafe {
            element
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                )
                .ok()?
                .Select()
                .ok()
        },
    );
    wait_value(window, SORT, SORTS[0]);
    shown.expect("sort commits", &[(SORT, 3), (STARTUP, 1), (unavailable, 0)]);

    // The picker opens with focus in its search field over the whole catalog.
    wait_value(window, FONT, DEFAULT_FONT);
    left_click(window, center(combo(window, FONT)));
    wait_open(window, FONT, UIA_ListControlTypeId);
    let all = CATALOG + 1;
    wait_for_options(window, "the whole catalog", all);
    // Typing filters case-insensitively; Enter commits the first match.
    shown.type_text("fAmIlY 049");
    wait_for_options(window, "one match", 1);
    bounds(window, "Catalog Family 049", UIA_ListItemControlTypeId);
    shown.keys(&[ENTER]);
    wait_value(window, FONT, "Catalog Family 049");
    wait_closed(window, FONT, UIA_ListControlTypeId);
    shown.ring("the picker after a commit", || combo(window, FONT));
    // Reopening starts a new search, scrolled to the top.
    shown.keys(&[ENTER]);
    wait_open(window, FONT, UIA_ListControlTypeId);
    wait_for_options(window, "a new search", all);
    shown.in_field("the search field");
    // Up from the field reaches the last family, scrolled into view.
    shown.keys(&[UP]);
    shown.ring("Zulu", || option(window, "Zulu"));
    assert!(inside(list(FONT), option(window, "Zulu")));
    // Home and Down move through the list without committing; the active
    // family stays in view.
    shown.keys(&[HOME]);
    shown.ring(DEFAULT_FONT, || option(window, DEFAULT_FONT));
    shown.keys(&[DOWN; 40]);
    shown.ring("Catalog Family 038", || {
        option(window, "Catalog Family 038")
    });
    assert!(inside(list(FONT), option(window, "Catalog Family 038")));
    // Typing in the list continues the query in the field. Posted keys
    // reach the field differently from real ones, so the foreground probe
    // checks that a key typed in the list arrives exactly once.
    shown.keys(&[BACK]);
    shown.in_field("the search field after Backspace in the list");
    shown.type_text("z");
    wait_for_options(window, "families with z", 2);
    shown.type_text("ulu");
    wait_for_options(window, "Zulu alone", 1);
    // Up from the first result returns to the field.
    shown.keys(&[DOWN]);
    shown.ring("Zulu", || option(window, "Zulu"));
    shown.keys(&[UP]);
    shown.in_field("the search field after Up");
    // No match: a status says so and Enter commits nothing.
    shown.type_text("qq");
    wait_for_options(window, "no match", 0);
    find(window, NO_MATCH, UIA_StatusBarControlTypeId, |_| Some(()));
    shown.keys(&[ENTER, BACK]);
    wait_query(window, "zuluq");
    // Backspace in the list returns to the field and deletes there.
    shown.keys(&[BACK]);
    wait_for_options(window, "Zulu again", 1);
    shown.keys(&[DOWN, BACK]);
    wait_query(window, "zul");
    shown.in_field("the search field after Backspace");
    wait_for_options(window, "Zulu with a shorter query", 1);
    shown.keys(&[ESCAPE]);
    wait_closed(window, FONT, UIA_ListControlTypeId);
    shown.ring("the picker after Escape", || combo(window, FONT));
    wait_value(window, FONT, "Catalog Family 049");
    // Space on an option commits it, as in a select.
    shown.keys(&[ENTER, DOWN, DOWN, SPACE]);
    wait_value(window, FONT, "Catalog Family 050");
    wait_closed(window, FONT, UIA_ListControlTypeId);
    // Tab closes and moves on; a press outside closes and reaches its target.
    shown.keys(&[ENTER, TAB]);
    wait_closed(window, FONT, UIA_ListControlTypeId);
    shown.ring(RESET, || bounds(window, RESET, UIA_ButtonControlTypeId));
    left_click(window, center(combo(window, FONT)));
    wait_open(window, FONT, UIA_ListControlTypeId);
    left_click(
        window,
        center(bounds(window, RESET, UIA_ButtonControlTypeId)),
    );
    shown.expect("the outside press", &[(RESET, 1)]);
    wait_closed(window, FONT, UIA_ListControlTypeId);
    shown.expect("two font commits", &[(FONT, 2)]);
    shown.close();

    // A saved family that is not installed is shown, marked and kept: it is
    // the committed option but cannot be chosen (CMP-016).
    let shown = show(Options {
        missing: true,
        ..Options::default()
    });
    let window = shown.window;
    wait_value(window, FONT, MISSING_LABEL);
    left_click(window, center(combo(window, FONT)));
    wait_open(window, FONT, UIA_ListControlTypeId);
    assert!(selected(window, MISSING_LABEL));
    assert!(!enabled(window, MISSING_LABEL, UIA_ListItemControlTypeId));
    shown.type_text("missing family");
    wait_for_options(window, "the missing family", 1);
    shown.keys(&[ENTER, ESCAPE]);
    wait_closed(window, FONT, UIA_ListControlTypeId);
    wait_value(window, FONT, MISSING_LABEL);
    shown.expect("no commit of a missing family", &[(FONT, 0)]);
    shown.close();
}

#[test]
fn a_last_picker_lets_tab_leave_and_closes_when_it_becomes_unavailable() {
    let shown = show(Options {
        edge: true,
        ..Options::default()
    });
    let window = shown.window;
    let save = || bounds(window, SAVE, UIA_ButtonControlTypeId);

    // Tab from the search field of the window's last control leaves for the
    // start of the tab order, never the closed popup's own field.
    shown.keys(&[TAB; 8]);
    shown.ring("the font picker", || combo(window, FONT));
    shown.keys(&[ENTER]);
    wait_open(window, FONT, UIA_ListControlTypeId);
    shown.in_field("the search field");
    // The first Tab reaches the probe's root, which precedes every control.
    shown.keys(&[TAB, TAB]);
    wait_closed(window, FONT, UIA_ListControlTypeId);
    shown.ring("the save action", save);
    shown.keys(&[TAB; 7]);
    shown.ring("the font picker again", || combo(window, FONT));

    // The picker becoming unavailable while open closes it; focus stays on
    // the picker, whose keys and choices then do nothing (CMP-020).
    shown.keys(&[ENTER]);
    wait_open(window, FONT, UIA_ListControlTypeId);
    shown.keys(&[DOWN]);
    shown.ring(DEFAULT_FONT, || option(window, DEFAULT_FONT));
    shown.keys(&[F12]);
    wait_closed(window, FONT, UIA_ListControlTypeId);
    assert!(!enabled(window, FONT, UIA_ComboBoxControlTypeId));
    shown.ring("the unavailable picker", || combo(window, FONT));
    shown.keys(&[ENTER, DOWN, SPACE]);
    // A click after the keys is handled after them.
    left_click(window, center(save()));
    shown.expect("the keys and the click", &[(SAVE, 1)]);
    assert_eq!(present(window, Some(FONT), UIA_ListControlTypeId), 0);
    shown.expect("no font commit", &[(FONT, 0)]);
    shown.close();
}

#[test]
fn popups_stay_inside_a_small_window_and_use_system_colors_under_contrast() {
    let shown = show(Options {
        width: 480.,
        height: 440.,
        contrast: true,
        ..Options::default()
    });
    let window = shown.window;
    let client = shown.client();
    let [window_text, highlight] = [SYSTEM.window_text, SYSTEM.highlight].map(rgb);

    // The picker below the window's middle stays inside the window.
    left_click(window, center(combo(window, FONT)));
    wait_open(window, FONT, UIA_ListControlTypeId);
    let picker = bounds(window, FONT, UIA_GroupControlTypeId);
    assert!(
        inside(client, picker),
        "{:?} leaves {:?}",
        coordinates(picker),
        coordinates(client)
    );
    // The long list scrolls in its own region, with a thumb at its right
    // edge that follows a wheel turn over the list (INT-018, INT-019).
    let options = bounds(window, FONT, UIA_ListControlTypeId);
    let (top, length) = thumb(&shown.capture(), options).expect("a thumb on the font list");
    wheel_by(window, center(options), -3);
    wait_for("the font list scrolled", || {
        let (moved, moved_length) = thumb(&shown.capture(), options)?;
        (moved > top && moved_length == length).then_some(())
    });
    assert_eq!(
        coordinates(bounds(window, FONT, UIA_GroupControlTypeId)),
        coordinates(picker),
        "the picker moved while its list scrolled"
    );
    shown.keys(&[ESCAPE]);
    wait_closed(window, FONT, UIA_ListControlTypeId);

    // The select's committed option uses the highlight pair and its frame
    // a visible boundary.
    left_click(window, center(combo(window, SORT)));
    wait_open(window, SORT, UIA_ListControlTypeId);
    let list = bounds(window, SORT, UIA_ListControlTypeId);
    assert!(
        inside(client, list),
        "{:?} leaves {:?}",
        coordinates(list),
        coordinates(client)
    );
    let committed = option(window, SORTS[0]);
    let capture = shown.capture();
    let area = ((committed.right - committed.left) * (committed.bottom - committed.top)) as usize;
    assert!(count(&capture, committed, highlight) * 2 > area);
    let edge = RECT {
        left: list.left + 8,
        right: list.right - 8,
        top: list.top,
        bottom: list.top + 2,
    };
    assert!(count(&capture, edge, window_text) >= (edge.right - edge.left) as usize);
    shown.keys(&[ESCAPE]);
    wait_closed(window, SORT, UIA_ListControlTypeId);

    // A point menu at the window's right edge moves inside it.
    let last = row(window, 1);
    right_click(window, (last.right - 2, last.bottom - 2));
    wait_open(window, MENUS[1], UIA_MenuControlTypeId);
    let menu = bounds(window, MENUS[1], UIA_MenuControlTypeId);
    assert!(
        inside(client, menu),
        "{:?} leaves {:?}",
        coordinates(menu),
        coordinates(client)
    );
    shown.close();
}

/// Needs the foreground, which Windows grants only on an idle desktop.
#[test]
#[ignore = "needs an idle interactive desktop"]
fn menus_and_pickers_move_real_keyboard_focus_and_open_with_shift_f10() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        KEYEVENTF_KEYUP, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_F10, VK_K, VK_RETURN, VK_SHIFT, VK_TAB,
    };
    let shown = show(Options::default());
    let window = shown.window;
    in_foreground(window);
    let command = || {
        vec![
            keyboard(VK_CONTROL, 0, 0),
            keyboard(VK_K, 0, 0),
            keyboard(VK_K, 0, KEYEVENTF_KEYUP),
            keyboard(VK_CONTROL, 0, KEYEVENTF_KEYUP),
        ]
    };
    let tap = |key: u16| vec![keyboard(key, 0, 0), keyboard(key, 0, KEYEVENTF_KEYUP)];
    let shifted = |key: u16| {
        vec![
            keyboard(VK_SHIFT, 0, 0),
            keyboard(key, 0, 0),
            keyboard(key, 0, KEYEVENTF_KEYUP),
            keyboard(VK_SHIFT, 0, KEYEVENTF_KEYUP),
        ]
    };
    // Names alone are ambiguous: a preference row shares its control's name.
    let is_focused = |label: &str, control_type| {
        wait_for(&format!("keyboard focus on {label}"), || {
            // SAFETY: Reads a property of an element of the probe's window.
            find(window, label, control_type, |element| unsafe {
                element.CurrentHasKeyboardFocus().ok()
            })
            .as_bool()
            .then_some(())
        })
    };
    send(window, tap(VK_TAB));
    is_focused(ARCHIVES[0], UIA_ListItemControlTypeId);
    // Shift+F10 opens the focused row's menu on its first reachable action.
    send(window, shifted(VK_F10));
    is_focused(RENAME, UIA_MenuItemControlTypeId);
    send(window, tap(VK_DOWN));
    is_focused(REVEAL, UIA_MenuItemControlTypeId);
    send(window, tap(VK_ESCAPE));
    is_focused(ARCHIVES[0], UIA_ListItemControlTypeId);
    // A select's options and a picker's search field hold real focus.
    for _ in 0..4 {
        send(window, tap(VK_TAB));
    }
    is_focused(STARTUP, UIA_ComboBoxControlTypeId);
    send(window, tap(VK_RETURN));
    is_focused(STARTUPS[0], UIA_ListItemControlTypeId);
    // Shift+Tab leaves the list the way it would leave its trigger.
    send(window, shifted(VK_TAB));
    wait_closed(window, STARTUP, UIA_ListControlTypeId);
    is_focused(TRIGGERS[1], UIA_ButtonControlTypeId);
    for _ in 0..3 {
        send(window, tap(VK_TAB));
    }
    is_focused(FONT, UIA_ComboBoxControlTypeId);
    send(window, tap(VK_RETURN));
    is_focused(SEARCH, UIA_EditControlTypeId);
    send(window, tap(VK_DOWN));
    is_focused(DEFAULT_FONT, UIA_ListItemControlTypeId);
    // A chord in the open list reaches no window command (FE-016).
    send(window, command());
    // A letter typed in the list reaches the field exactly once.
    send(window, tap(KEY_Z as u16));
    is_focused(SEARCH, UIA_EditControlTypeId);
    wait_query(window, "z");
    send(window, tap(VK_ESCAPE));
    is_focused(FONT, UIA_ComboBoxControlTypeId);
    // The chord came before Escape, which has now been handled; outside the
    // list the same chord reaches the window.
    shown.expect("no window command behind the list", &[(COMMAND, 0)]);
    send(window, command());
    shown.expect("the window command outside the list", &[(COMMAND, 1)]);
    shown.close();
}

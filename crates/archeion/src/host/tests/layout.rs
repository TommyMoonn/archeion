//! Adaptive window content under resizing and text scaling (LAY-012,
//! LAY-014, LAY-015, LAY-016, TYP-015, TYP-016, TYP-017).
//!
//! A probe process shows a column of actions, reserved action and status
//! slots and long copy, composed from the shared title bar, controls and
//! window scroll owner, in a real native window at a given Windows text
//! scale. The probe is test-only: production windows offer no such
//! controls. The test resizes the window
//! between a narrow and a large size, changes the content and the text scale
//! while it is shown, and reads the content's bounds through UI Automation in
//! logical pixels. It checks only true invariants: content stays within the
//! window horizontally, actions keep their role heights and never overlap,
//! content beyond the window bottom stays reachable through the window's
//! scroll owner, and unrelated content changes do not move existing actions.

use gpui::{
    AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder, px, size,
};
use ui::{
    Availability, ButtonVariant, Control, ControlSize, Density, FocusModality, Scroll, TypeRole,
    Typography,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{GetClientRect, WM_MOUSEWHEEL},
};

use super::{controls::probe_theme, *};

const PROBE: &str = "Archeion layout probe";
pub(super) const FOCUS: u32 = 0xFF00FF;
pub(super) const THUMB: u32 = 0x208060;
pub(super) const ACTIVE_THUMB: u32 = 0x806020;
const SCALE: &str = "ARCHEION_LAYOUT_PROBE_SCALE";
const ENLARGED: f32 = 1.5;
const ACTIONS: [&str; 7] = [
    "Archive Manager",
    "Settings",
    "Theme Manager",
    "About Archeion",
    "Open EPUB",
    "Choose folder",
    "Paste folder path",
];
const FOLDER_ACTIONS: [&str; 2] = ["Copy folder path", "Open in Explorer"];
/// A failure that names a long file without spaces.
const FAILURE: &str = "Could not open C:\\Users\\Reader\\Documents\\Archives\\\
    AVeryLongArchiveFolderNameWithoutAnySpacesThatCannotBreakAtWords\\\
    AnotherLongPublicationFileNameWithoutSpaces.epub because another \
    program is using it. Close the other program and try again.";

fn folder() -> PathBuf {
    PathBuf::from(format!(
        "C:\\Users\\Reader\\{}",
        "ArchiveFolderNameWithoutSpaces".repeat(8)
    ))
}

type Activate = Box<dyn Fn(&mut Window, &mut App)>;

/// The probe's content: seven actions, two folder actions in slots that are
/// reserved until Choose folder fills them, the chosen folder and a status
/// that Copy folder path fills with [`FAILURE`]. Paste folder path toggles
/// enlarged text, as a Windows text-size change does.
pub(super) struct LayoutProbe {
    navigation: FocusHandle,
    actions: Vec<FocusHandle>,
    folder_actions: [FocusHandle; 2],
    folder: Option<PathBuf>,
    status: Option<String>,
    modality: FocusModality,
    scroll: Scroll,
}

impl LayoutProbe {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let navigation = cx.focus_handle();
        window.focus(&navigation, cx);
        Self {
            navigation,
            actions: ACTIONS
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            folder_actions: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            folder: None,
            status: None,
            modality: FocusModality::default(),
            scroll: Scroll::default(),
        }
    }
}

impl Render for LayoutProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let caption = super::super::caption(views::WindowKind::Main);
        let title_bar = ui::title_bar(&caption, None, &theme, &self.modality, window);
        let entity = cx.entity();
        let modality = &self.modality;
        let button = |label: &'static str, focus: &FocusHandle, activate: Activate| {
            ui::button(
                Control {
                    id: label,
                    label: label.into(),
                    description: None,
                    focus,
                    availability: Availability::Available,
                },
                ButtonVariant::Secondary,
                &theme,
                modality,
                window,
                activate,
            )
        };
        let act = |change: fn(&mut Self, &mut Window)| -> Activate {
            let entity = entity.clone();
            Box::new(move |window, cx| {
                entity.update(cx, |probe, cx| {
                    change(probe, window);
                    cx.notify();
                });
            })
        };
        let actions = ACTIONS.iter().zip(&self.actions).map(|(&label, focus)| {
            let activate = match label {
                "Choose folder" => act(|probe, _| probe.folder = Some(folder())),
                "Paste folder path" => act(|_, window| {
                    let enlarged = window.rem_size() > px(16.);
                    apply_text_scale(window, if enlarged { 1. } else { ENLARGED });
                }),
                _ => act(|_, _| {}),
            };
            button(label, focus, activate)
        });
        let slot = || div().min_h(ControlSize::Standard.height());
        let chosen = self.folder.is_some();
        let folder_actions =
            FOLDER_ACTIONS
                .iter()
                .zip(&self.folder_actions)
                .map(|(&label, focus)| {
                    let activate = match label {
                        "Copy folder path" => act(|probe, _| probe.status = Some(FAILURE.into())),
                        _ => act(|_, _| {}),
                    };
                    slot().when(chosen, |slot| slot.child(button(label, focus, activate)))
                });
        let body = TypeRole::Body.style();
        let content =
            div()
                .flex()
                .flex_col()
                .gap_4()
                // Long copy keeps a readable line length in a wide window
                // (TYP-016).
                .when_some(body.measure(&theme, window), |content, measure| {
                    content.max_w(measure)
                })
                // One line of copy above the actions, as a window's message.
                .child(gpui::text!(id = "window-message", "Layout probe"))
                .children(actions)
                .children(folder_actions)
                .child(div().min_h_6().children(
                    self.folder.iter().map(|path| {
                        gpui::text!(id = "selected-folder", path.display().to_string())
                    }),
                ))
                .child(ui::status(
                    "probe-feedback",
                    self.status.clone().map(Into::into),
                    &theme,
                ));
        modality
            .track(div().id("layout-probe"), &self.navigation)
            .tab_group()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .typography(body, &theme)
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            })
            .child(title_bar)
            .child(ui::scroll_area(
                div()
                    .id("window-content")
                    .flex_1()
                    .min_h_0()
                    .p(theme.density.content_inset()),
                &self.scroll,
                &theme,
                modality,
                content,
            ))
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    let scale: f32 = std::env::var(SCALE).unwrap().parse().unwrap();
    configure_dpi().unwrap();
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(move |cx| {
            ui::register_fonts(cx).unwrap();
            let mut theme = probe_theme(Density::Comfortable);
            // Colors no other content uses, so captures find the focus
            // indicator and the scrollbar thumb at rest and under the pointer.
            theme.colors.focus = gpui::rgb(FOCUS).into();
            theme.colors.line = gpui::rgb(THUMB).into();
            theme.colors.box_line = gpui::rgb(ACTIVE_THUMB).into();
            cx.set_global(theme);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    size(px(800.), px(600.)),
                    cx,
                ))),
                ..Default::default()
            };
            super::open_probe(
                options,
                move |window, cx| {
                    window.set_window_title(PROBE);
                    apply_text_scale(window, scale);
                    cx.new(|cx| LayoutProbe::new(window, cx))
                },
                cx,
            )
            .detach();
        });
}

/// Logical bounds as left, top, right and bottom.
type Bounds = [f32; 4];

pub(super) struct Shown {
    pub(super) window: HWND,
    process: Process,
    pub(super) dpi: f32,
}

impl Shown {
    pub(super) fn open(scale: f32) -> Self {
        let mut command = child_command("host::tests::layout::probe");
        command.env(SCALE, scale.to_string());
        let process = Process(command.spawn().expect("launch layout probe process"));
        let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
        // SAFETY: The probe owns this live window.
        let dpi = unsafe { GetDpiForWindow(window) } as f32;
        Self {
            window,
            process,
            dpi,
        }
    }

    /// The reference main window size, or the largest client area that
    /// fits the work area at this display scale.
    pub(super) fn large(&self) -> (f32, f32) {
        let work = work_area(self.window);
        // Leaves room for the native frame.
        let fits = |physical: i32, frame: f32| self.logical(physical) - frame;
        (
            fits(work.right - work.left, 32.).min(1280.),
            fits(work.bottom - work.top, 64.).min(800.),
        )
    }

    pub(super) fn logical(&self, physical: i32) -> f32 {
        physical as f32 * 96. / self.dpi
    }

    /// Sets the client area to the given logical size.
    pub(super) fn resize(&self, width: f32, height: f32) {
        let physical = |logical: f32| (logical * self.dpi / 96.).round() as i32;
        let mut frame = RECT {
            right: physical(width),
            bottom: physical(height),
            ..Default::default()
        };
        // SAFETY: Measure the standard frame for this DPI into writable memory.
        unsafe {
            AdjustWindowRectExForDpi(
                &mut frame,
                WS_OVERLAPPEDWINDOW,
                0,
                WS_EX_APPWINDOW,
                self.dpi as u32,
            )
        };
        let mut moved = outer_bounds(self.window);
        moved.right = moved.left + frame.right - frame.left;
        moved.bottom = moved.top + frame.bottom - frame.top;
        move_for_test(self.window, moved);
        let client = wait_for("the resized client area", || {
            let client = self.client();
            ((client[2] - client[0] - width).abs() <= 2.
                && (client[3] - client[1] - height).abs() <= 2.)
                .then_some(client)
        });
        // The content follows the new size on the next frame.
        wait_for("content laid out for the new size", || {
            let actions = self.actions();
            actions
                .iter()
                .all(|action| action[0] >= client[0] && action[2] <= client[2] + 1.5)
                .then_some(())
        });
    }

    pub(super) fn client(&self) -> Bounds {
        let mut client = RECT::default();
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: Both outputs are writable and the window is live.
        unsafe {
            assert_ne!(GetClientRect(self.window, &mut client), 0);
            assert_ne!(ClientToScreen(self.window, &mut origin), 0);
        }
        [
            self.logical(origin.x),
            self.logical(origin.y),
            self.logical(origin.x + client.right),
            self.logical(origin.y + client.bottom),
        ]
    }

    pub(super) fn bounds(&self, label: &str) -> Bounds {
        with_named_element(self.window, label, |element| {
            // SAFETY: Reads a property of an element of the probe's window.
            let rect = unsafe { element.CurrentBoundingRectangle() }.ok()?;
            Some([
                self.logical(rect.left),
                self.logical(rect.top),
                self.logical(rect.right),
                self.logical(rect.bottom),
            ])
        })
    }

    fn actions(&self) -> Vec<Bounds> {
        ACTIONS.iter().map(|label| self.bounds(label)).collect()
    }

    /// Scrolls the content under the middle of the client area.
    fn scroll_down(&self) {
        let client = self.client();
        let physical = |logical: f32| (logical * self.dpi / 96.) as i32;
        let x = physical((client[0] + client[2]) / 2.);
        let y = physical((client[1] + client[3]) / 2.);
        let lparam = ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as LPARAM;
        let wheel = (-120i16 as u16 as usize) << 16;
        // SAFETY: Posts an ordinary wheel event to the probe's own window.
        assert_ne!(
            unsafe { PostMessageW(self.window, WM_MOUSEWHEEL, wheel, lparam) },
            0
        );
    }

    pub(super) fn finish(mut self) {
        close(self.window);
        assert!(self.process.exit().success());
    }
}

// Physical pixels round each edge.
const TOLERANCE: f32 = 1.5;

fn width(bounds: Bounds) -> f32 {
    bounds[2] - bounds[0]
}

fn height(bounds: Bounds) -> f32 {
    bounds[3] - bounds[1]
}

fn overlaps(a: Bounds, b: Bounds) -> bool {
    a[0] < b[2] - TOLERANCE
        && b[0] < a[2] - TOLERANCE
        && a[1] < b[3] - TOLERANCE
        && b[1] < a[3] - TOLERANCE
}

/// Content stays within the window width, keeps role heights and does not
/// overlap. Content may extend below the window: the window scrolls it.
fn assert_contained(case: &str, client: Bounds, items: &[(&str, Bounds)], scale: f32) {
    let nominal = ControlSize::Standard.height().0 * 16. * scale;
    for (index, (name, item)) in items.iter().enumerate() {
        assert!(
            item[0] >= client[0] - TOLERANCE && item[2] <= client[2] + TOLERANCE,
            "{case}: {name} {item:?} leaves the window width {client:?}"
        );
        if ACTIONS.contains(name) || FOLDER_ACTIONS.contains(name) {
            assert!(
                height(*item) >= nominal - TOLERANCE,
                "{case}: {name} is {} high, under the {nominal} minimum",
                height(*item)
            );
        }
        for (other, bounds) in &items[index + 1..] {
            assert!(
                !overlaps(*item, *bounds),
                "{case}: {name} {item:?} overlaps {other} {bounds:?}"
            );
        }
    }
}

#[test]
fn window_content_reflows_scrolls_and_stays_stable_under_resizing_and_text_scale() {
    // SAFETY: Bounds and DPI are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    for scale in [1., 1.25, ENLARGED] {
        let shown = Shown::open(scale);
        let mut heights = Vec::new();
        for (width, height) in [shown.large(), (320., 240.)] {
            let case = format!("{scale}x at {width}x{height}");
            shown.resize(width, height);
            let client = shown.client();
            let actions = shown.actions();
            let items: Vec<_> = ACTIONS.into_iter().zip(actions.iter().copied()).collect();
            assert_contained(&case, client, &items, scale);
            heights.push(
                actions
                    .iter()
                    .map(|action| self::height(*action))
                    .collect::<Vec<_>>(),
            );
        }
        // The narrow window wraps only labels that need it; a short label
        // keeps its height regardless of the window width.
        assert!(
            (heights[0][1] - heights[1][1]).abs() <= TOLERANCE,
            "{scale}x: a short action changed height with the window width"
        );

        // Unrelated content does not move existing actions (LAY-015,
        // INT-007): a selected long folder fills the reserved action slots,
        // and a long failure fills the reserved status line.
        let before = shown.actions();
        invoke_ready_button(shown.window, "Choose folder");
        invoke_ready_button(shown.window, "Copy folder path");
        let case = format!("{scale}x with long content");
        // Invoking an action through UI Automation focuses it, and the
        // window scrolls an action below its bottom into view (A11Y-003),
        // which moves all content together, so positions are read once that
        // has settled. The first action precedes every slot the content
        // fills, so only that scrolling moves it.
        let mut last = None;
        let (after, folder_actions, status) = wait_for("the content to settle", || {
            let seen = (
                shown.actions(),
                FOLDER_ACTIONS.map(|label| shown.bounds(label)),
                shown.bounds(FAILURE),
            );
            let settled = last.as_ref() == Some(&seen);
            last = Some(seen.clone());
            thread::sleep(Duration::from_millis(40));
            settled.then_some(seen)
        });
        let shift = after[0][1] - before[0][1];
        // Revealing a lower action only scrolls content up, so content
        // inserted above the actions cannot pass as that scrolling.
        assert!(
            shift <= TOLERANCE,
            "{case}: content pushed the actions down"
        );
        let before: Vec<_> = before
            .into_iter()
            .map(|[left, top, right, bottom]| [left, top + shift, right, bottom + shift])
            .collect();
        assert_eq!(before, after, "{case}: content moved the actions");
        let client = shown.client();
        let mut items: Vec<_> = ACTIONS.into_iter().zip(before.iter().copied()).collect();
        items.extend(FOLDER_ACTIONS.into_iter().zip(folder_actions));
        items.push(("the failure", status));
        assert_contained(&case, client, &items, scale);
        // The selected folder action slots keep the action rhythm.
        let gap = before[6][1] - before[5][3];
        assert!(
            (folder_actions[0][1] - before[6][3] - gap).abs() <= TOLERANCE,
            "{case}: the folder actions do not occupy their reserved slot"
        );

        // The failure is beyond the narrow window; the window scrolls it into
        // reach without moving it horizontally (LAY-012, LAY-014).
        assert!(
            status[3] > client[3],
            "{case}: the content fits without scrolling"
        );
        let reached = wait_for("the failure scrolled into the window", || {
            let current = shown.bounds(FAILURE);
            if current[3] <= client[3] + TOLERANCE {
                return Some(current);
            }
            shown.scroll_down();
            thread::sleep(Duration::from_millis(50));
            None
        });
        assert_eq!(
            reached[0], status[0],
            "{case}: scrolling moved the failure sideways"
        );

        // In a wide window long copy keeps a readable measure of about 65
        // characters of body text instead of spanning the window (TYP-016).
        let (wide, tall) = shown.large();
        shown.resize(wide, tall);
        let body = TypeRole::Body.style().size.0 * 16. * scale;
        let measure = width(shown.bounds(FAILURE));
        assert!(
            (65. * 0.4 * body..=65. * 0.75 * body).contains(&measure),
            "{scale}x: the failure is {measure} wide for {body}-pixel text"
        );
        shown.finish();
    }
}

#[test]
fn text_scale_changes_relayout_without_losing_focus_or_content() {
    // SAFETY: Bounds and DPI are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let shown = Shown::open(1.);
    shown.resize(640., 560.);
    // Keyboard only, so focus never depends on the desktop foreground: Tab
    // from the window to Choose folder (after the four utilities and Open
    // EPUB),
    // select a folder, then Tab to the paste action. The probe answers the
    // paste action by toggling enlarged text, as a Windows text-size change
    // does.
    for _ in 0..6 {
        press(shown.window, 0x09);
    }
    press(shown.window, 0x0d);
    let folder_before = shown.bounds("Copy folder path");
    let before = shown.bounds("Paste folder path");
    press(shown.window, 0x09);
    press(shown.window, 0x0d);
    let after = wait_for("the enlarged paste action", || {
        let after = shown.bounds("Paste folder path");
        (height(after) > height(before) + TOLERANCE).then_some(after)
    });
    // TYP-017: the same view relayouts with its content: the selected folder
    // and its actions stay and enlarge.
    let folder_after = shown.bounds("Copy folder path");
    assert!(height(folder_after) > height(folder_before) + TOLERANCE);
    let nominal = ControlSize::Standard.height().0 * 16. * ENLARGED;
    assert!(height(after) >= nominal - TOLERANCE);
    assert_contained(
        "after enlarging the text",
        shown.client(),
        &[
            ("Paste folder path", after),
            ("Copy folder path", folder_after),
        ],
        ENLARGED,
    );
    // Focus stayed on the paste action: Enter there restores normal text.
    press(shown.window, 0x0d);
    wait_for("the restored paste action", || {
        let restored = shown.bounds("Paste folder path");
        ((height(restored) - height(before)).abs() <= TOLERANCE).then_some(())
    });
    shown.finish();
}

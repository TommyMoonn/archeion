//! Adaptive window content under resizing and text scaling (LAY-012,
//! LAY-014, LAY-015, LAY-016, TYP-015, TYP-016, TYP-017).
//!
//! A probe process shows the production Archive Manager content in a real
//! native window at a given Windows text scale. The test resizes the window
//! between a narrow and a large size, changes the content and the text scale
//! while it is shown, and reads the content's bounds through UI Automation in
//! logical pixels. It checks only true invariants: content stays within the
//! window horizontally, actions keep their role heights and never overlap,
//! content beyond the window bottom stays reachable through the window's
//! scroll owner, and unrelated content changes do not move existing actions.

use gpui::{App, AppContext, Window, WindowBounds, WindowOptions, px, size};
use ui::{ControlSize, Density, TypeRole};
use views::{FileInput, FileInputResult, HostWindow, WindowContent};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{GetClientRect, WM_MOUSEWHEEL},
};

use super::{controls::probe_theme, *};

const PROBE: &str = "Archeion layout probe";
const SCALE: &str = "ARCHEION_LAYOUT_PROBE_SCALE";
const ENLARGED: f32 = 1.5;
const ACTIONS: [&str; 4] = [
    "Open Archeion",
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

/// Completes each file request in place, as the host does when a request
/// settles, or toggles enlarged text for a pasted path.
fn input(request: FileInput, window: &mut Window, cx: &mut App) {
    let result = match request {
        FileInput::PickFolder => FileInputResult::Folder(folder()),
        FileInput::CopyFolder => FileInputResult::Failed(FAILURE.into()),
        FileInput::PasteFolder => {
            let enlarged = window.rem_size() > px(16.);
            apply_text_scale(window, if enlarged { 1. } else { ENLARGED });
            return;
        }
        _ => FileInputResult::Cancelled,
    };
    let Some(Some(view)) = window.root::<HostWindow>() else {
        return;
    };
    view.update(cx, |view, cx| {
        if view.begin_file_input(cx).is_some() {
            view.finish_file_input(result, cx);
        }
    });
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
            cx.set_global(probe_theme(Density::Comfortable));
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    size(px(800.), px(600.)),
                    cx,
                ))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                window.set_window_title(PROBE);
                apply_text_scale(window, scale);
                let content = WindowContent::ArchiveManager {
                    input,
                    drop_bounds: Default::default(),
                    input_busy: false,
                };
                cx.new(|cx| HostWindow::new(content, |_, _, _| false, window, cx))
            })
            .unwrap();
        });
}

/// Logical bounds as left, top, right and bottom.
type Bounds = [f32; 4];

struct Shown {
    window: HWND,
    process: Process,
    dpi: f32,
}

impl Shown {
    fn open(scale: f32) -> Self {
        let mut command = Command::new(std::env::current_exe().expect("current test executable"));
        command
            .args([
                "--ignored",
                "--exact",
                "--nocapture",
                "--",
                "host::tests::layout::probe",
            ])
            .env(SCALE, scale.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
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
    fn large(&self) -> (f32, f32) {
        let work = work_area(self.window);
        // Leaves room for the native frame and caption.
        let fits = |physical: i32, frame: f32| self.logical(physical) - frame;
        (
            fits(work.right - work.left, 32.).min(1280.),
            fits(work.bottom - work.top, 64.).min(800.),
        )
    }

    fn logical(&self, physical: i32) -> f32 {
        physical as f32 * 96. / self.dpi
    }

    /// Sets the client area to the given logical size.
    fn resize(&self, width: f32, height: f32) {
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

    fn client(&self) -> Bounds {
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

    fn bounds(&self, label: &str) -> Bounds {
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

    fn finish(mut self) {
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
        let folder_actions = FOLDER_ACTIONS.map(|label| shown.bounds(label));
        invoke_ready_button(shown.window, "Copy folder path");
        let status = shown.bounds(FAILURE);
        let case = format!("{scale}x with long content");
        assert_eq!(before, shown.actions(), "{case}: content moved the actions");
        let client = shown.client();
        let mut items: Vec<_> = ACTIONS.into_iter().zip(before.iter().copied()).collect();
        items.extend(FOLDER_ACTIONS.into_iter().zip(folder_actions));
        items.push(("the failure", status));
        assert_contained(&case, client, &items, scale);
        // The selected folder action slots keep the action rhythm.
        let gap = before[3][1] - before[2][3];
        assert!(
            (folder_actions[0][1] - before[3][3] - gap).abs() <= TOLERANCE,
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
    // from the window to Choose folder (after Open Archeion and Open EPUB),
    // select a folder, then Tab to the paste action. The probe answers the
    // paste action by toggling enlarged text, as a Windows text-size change
    // does.
    for _ in 0..3 {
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

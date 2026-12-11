//! The window's scroll region and shared scrollbar through native input and
//! UI Automation (INT-018, INT-019, INT-020, LAY-013, A11Y-003, LAY-014).
//!
//! The layout probe shows a test-only page of actions and text in a small
//! native window, where it overflows. Distinctive colors let captures find
//! the scrollbar thumb and the keyboard focus indicator without the
//! foreground. Pointer, wheel and key input are posted to the probe's own
//! window; positions come from UI Automation in logical pixels and from
//! captures in physical pixels.

use gpui::{
    AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{Availability, Choice, Control, Density, FocusModality, Scroll, TypeRole, Typography};
use windows::Win32::UI::Accessibility::{
    IUIAutomationScrollItemPattern, UIA_ComboBoxControlTypeId, UIA_ListControlTypeId,
    UIA_ListItemControlTypeId, UIA_ScrollItemPatternId,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETWHEELSCROLLLINES, SystemParametersInfoW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL,
};

use super::{
    appearance::capture,
    choices::bounds,
    controls::probe_theme,
    layout::{ACTIVE_THUMB, FOCUS, Shown, THUMB},
    menus::{center, inside, left_click, outset, wait_closed, wait_open},
    selection::count,
    *,
};

const MK_LBUTTON: usize = 0x0001;
const TAB: usize = 0x09;
const ENTER: usize = 0x0d;
const PAGE_DOWN: usize = 0x22;
const END: usize = 0x23;
const HOME: usize = 0x24;
const UP: usize = 0x26;
const DOWN: usize = 0x28;
const ESCAPE: usize = 0x1b;

/// The first action, whose position tells how far the content scrolled.
const FIRST: &str = "Archive Manager";
const ACTIONS: [&str; 7] = [
    FIRST,
    "Settings",
    "Theme Manager",
    "About Archeion",
    "Open EPUB",
    "Choose folder",
    "Paste folder path",
];
const CHOOSE: &str = "Choose folder";
/// The probe's failure for Copy folder path: long copy that wraps at the
/// content's width.
const FAILURE: &str = "Could not open C:\\Users\\Reader\\Documents\\Archives\\\
    AVeryLongArchiveFolderNameWithoutAnySpacesThatCannotBreakAtWords\\\
    AnotherLongPublicationFileNameWithoutSpaces.epub because another \
    program is using it. Close the other program and try again.";
/// Logical reference sizes at a text scale of 1, as the design defines them.
const GUTTER: f32 = 10.;
/// The comfortable content inset inside the window's scroll region.
const INSET_CONTENT: f32 = 20.;
const INSET: f32 = 3.;
const MIN_THUMB: f32 = 40.;
const BODY_LINE: f32 = 14. * 1.5;
const WHEEL_PAGESCROLL: u32 = u32::MAX;
/// Physical pixels round each edge.
const TOLERANCE: f32 = 1.5;

/// Logical bounds as left, top, right and bottom.
type Bounds = [f32; 4];

impl Shown {
    fn physical(&self, logical: f32) -> f32 {
        logical * self.dpi / 96.
    }

    /// The first action's top, which falls as the content scrolls down.
    fn top(&self) -> f32 {
        self.bounds(FIRST)[1]
    }

    /// Waits for the content to settle and returns how far it scrolled down
    /// from `start`, the first action's unscrolled top.
    fn scrolled(&self, start: f32) -> f32 {
        let mut last = f32::NAN;
        wait_for("the content to settle", || {
            let top = self.top();
            let settled = top == last;
            last = top;
            thread::sleep(Duration::from_millis(40));
            settled.then_some(start - top)
        })
    }

    /// Waits until the content has scrolled `expected` from `start`.
    fn expect_scrolled(&self, case: &str, start: f32, expected: f32) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let seen = start - self.top();
            if (seen - expected).abs() <= TOLERANCE {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{case}: scrolled {seen}, not {expected}"
            );
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// The thumb's top and bottom along the client area in physical pixels,
    /// at rest or under the pointer, or none when no thumb is drawn.
    fn thumb(&self, scale: f32) -> Option<(i32, i32)> {
        let capture = wait_for("a capture of the probe", || capture(self.window));
        let column = capture.width - self.physical(GUTTER * scale / 2.).round() as i32;
        let rows: Vec<i32> = (0..capture.height)
            .filter(|&y| matches!(capture.pixel(column, y), THUMB | ACTIVE_THUMB))
            .collect();
        Some((*rows.first()?, *rows.last()? + 1))
    }

    /// Posts a pointer event at a physical client position, which may lie
    /// outside the client area while the button is held.
    fn pointer(&self, message: u32, buttons: usize, x: i32, y: i32) {
        let position = ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as LPARAM;
        // SAFETY: Posts an ordinary pointer event to the probe's own window.
        assert_ne!(
            unsafe { PostMessageW(self.window, message, buttons, position) },
            0
        );
    }

    /// The physical x of the scrollbar's center.
    fn bar_x(&self, scale: f32) -> i32 {
        let width = self.physical(self.client()[2] - self.client()[0]);
        (width - self.physical(GUTTER * scale / 2.)).round() as i32
    }

    /// One wheel notch toward the end at the middle of the client area.
    fn wheel(&self, notches: i16) {
        let client = self.client();
        let screen = |logical: f32| self.physical(logical).round() as i32;
        let x = screen((client[0] + client[2]) / 2.);
        let y = screen((client[1] + client[3]) / 2.);
        let lparam = ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as LPARAM;
        let wheel = ((-120 * notches) as u16 as usize) << 16;
        // SAFETY: Posts an ordinary wheel event to the probe's own window.
        assert_ne!(
            unsafe { PostMessageW(self.window, WM_MOUSEWHEEL, wheel, lparam) },
            0
        );
    }

    /// Waits for the focus indicator around the action named `label`.
    fn ring(&self, label: &str) -> Bounds {
        wait_for(&format!("the focus indicator on {label}"), || {
            let bounds = self.bounds(label);
            let capture = capture(self.window)?;
            let client = self.client();
            let area = |logical: f32, origin: f32| self.physical(logical - origin).round() as i32;
            let rect = RECT {
                left: area(bounds[0], client[0]),
                top: area(bounds[1], client[1]),
                right: area(bounds[2], client[0]),
                bottom: area(bounds[3], client[1]),
            };
            (count(&capture, outset(rect, 5), FOCUS) > 30).then_some(bounds)
        })
    }

    /// Waits for the thumb at a physical client position to show `color`.
    fn thumb_color(&self, color: u32, x: i32, y: i32) {
        wait_for(&format!("the thumb in {color:06x}"), || {
            (capture(self.window)?.pixel(x, y) == color).then_some(())
        });
    }

    fn visible(&self, bounds: Bounds) -> bool {
        let client = self.client();
        bounds[1] >= client[1] - TOLERANCE && bounds[3] <= client[3] + TOLERANCE
    }
}

fn wheel_lines() -> u32 {
    let mut lines = 0u32;
    // SAFETY: Reads one documented system setting into a local integer.
    assert_ne!(
        unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                (&mut lines as *mut u32).cast(),
                0,
            )
        },
        0
    );
    lines
}

#[test]
fn the_window_scrollbar_drags_pages_and_scrolls_by_wheel_and_keys_to_the_actual_ends() {
    // SAFETY: Bounds and DPI are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let scale = 1.;
    let shown = Shown::open(scale);
    shown.resize(360., 220.);
    let start = shown.bounds(FIRST);
    // A folder chosen from the keyboard lengthens the content. Home, which
    // the focused button leaves alone, scrolls the window to the top.
    for _ in 0..6 {
        press(shown.window, TAB);
    }
    press(shown.window, ENTER);
    shown.bounds("Copy folder path");
    shown.ring("Choose folder");
    press(shown.window, HOME);
    shown.expect_scrolled("Home", start[1], 0.);

    // A proportional thumb at the top of the track (INT-019), which spans
    // the content area below the title bar.
    let client = shown.client();
    let chrome = f32::from(ui::TitleBar::Main.height());
    let visible = client[3] - client[1] - chrome;
    let track = shown.physical(visible);
    let origin = shown.physical(chrome);
    let inset = shown.physical(INSET * scale);
    let (top, bottom) = shown
        .thumb(scale)
        .expect("a thumb while the content overflows");
    assert!(
        (top as f32 - origin - inset).abs() <= TOLERANCE + 1.,
        "the thumb starts at {top}, not at the top of its track"
    );

    // Keys scroll the region holding focus by a line, a page and to the end
    // (INT-018); the end is the actual end of the content.
    let line = BODY_LINE * scale;
    let page = visible - line;
    press(shown.window, DOWN);
    shown.expect_scrolled("Down", start[1], line);
    press(shown.window, PAGE_DOWN);
    shown.expect_scrolled("Page Down", start[1], line + page);
    press(shown.window, END);
    let end = shown.scrolled(start[1]);
    assert!(end > line + page, "the content ends after {end} pixels");
    // Neither moves past the end: a line up then lands a line before it.
    press(shown.window, PAGE_DOWN);
    shown.wheel(3);
    press(shown.window, UP);
    shown.expect_scrolled("Up after the end", start[1], end - line);
    press(shown.window, END);
    shown.expect_scrolled("End", start[1], end);
    let (end_top, end_bottom) = shown.thumb(scale).unwrap();
    assert!(
        (end_bottom as f32 - origin - (track - inset)).abs() <= TOLERANCE + 1.,
        "the thumb ends at {end_bottom}, not at the end of its {track}-pixel track"
    );
    // The thumb shows the visible part of the actual extent. Its rounded
    // ends blend about a pixel each into the gutter.
    let length = (bottom - top) as f32 + inset * 2.;
    let expected = (track * track / (track + shown.physical(end))).max(shown.physical(MIN_THUMB));
    assert!(
        (length - expected).abs() <= 3.,
        "the thumb is {length} long for {expected}"
    );
    assert_eq!(
        (end_bottom - end_top),
        bottom - top,
        "the thumb changed length"
    );

    // One wheel notch moves what Windows reports, without a multiplier.
    press(shown.window, HOME);
    shown.expect_scrolled("Home", start[1], 0.);
    let lines = wheel_lines();
    let notch = if lines == WHEEL_PAGESCROLL {
        page
    } else {
        lines as f32 * line
    };
    shown.wheel(1);
    shown.expect_scrolled("one wheel notch", start[1], notch.min(end));

    // Dragging the thumb past either end of the window reaches that end of
    // the content; the press moves no focus and activates nothing.
    press(shown.window, HOME);
    shown.expect_scrolled("Home", start[1], 0.);
    let x = shown.bar_x(scale);
    let grab = (top + bottom) / 2;
    shown.pointer(WM_LBUTTONDOWN, MK_LBUTTON, x, grab);
    shown.pointer(WM_MOUSEMOVE, MK_LBUTTON, x, grab + 20);
    let dragged = shown.scrolled(start[1]);
    assert!(
        dragged > 0. && dragged < end,
        "a short drag scrolled {dragged}"
    );
    shown.pointer(WM_MOUSEMOVE, MK_LBUTTON, x, (origin + track) as i32 + 400);
    shown.expect_scrolled("dragged below the window", start[1], end);
    shown.pointer(WM_MOUSEMOVE, MK_LBUTTON, x - 200, -400);
    shown.expect_scrolled("dragged above the window", start[1], 0.);
    shown.pointer(WM_LBUTTONUP, 0, x - 200, -400);
    // Focus stayed on Choose folder: Tab moves on to the next action.
    press(shown.window, TAB);
    shown.ring("Paste folder path");
    // A press on the scrollbar keeps the keyboard focus indicator. The thumb
    // returning to rest once the pointer leaves shows the press was handled.
    let (top, bottom) = shown.thumb(scale).unwrap();
    let grab = (top + bottom) / 2;
    shown.pointer(WM_MOUSEMOVE, 0, x, grab);
    shown.thumb_color(ACTIVE_THUMB, x, grab);
    shown.pointer(WM_LBUTTONDOWN, MK_LBUTTON, x, grab);
    shown.pointer(WM_LBUTTONUP, 0, x, grab);
    shown.pointer(WM_MOUSEMOVE, 0, x - 100, grab);
    shown.thumb_color(THUMB, x, grab);
    shown.ring("Paste folder path");
    press(shown.window, HOME);
    shown.expect_scrolled("Home", start[1], 0.);

    // A press on the track pages toward it. The thumb takes presses up to
    // its inset around the drawn shape.
    let clear = (inset + 4.).round() as i32;
    let (top, bottom) = shown.thumb(scale).unwrap();
    shown.pointer(WM_LBUTTONDOWN, MK_LBUTTON, x, bottom + clear);
    shown.pointer(WM_LBUTTONUP, 0, x, bottom + clear);
    shown.expect_scrolled("a press below the thumb", start[1], page.min(end));
    let (top_after, _) = shown.thumb(scale).unwrap();
    assert!(top_after > top);
    shown.pointer(WM_LBUTTONDOWN, MK_LBUTTON, x, top_after - clear);
    shown.pointer(WM_LBUTTONUP, 0, x, top_after - clear);
    shown.expect_scrolled("a press above the thumb", start[1], 0.);

    // Resizing keeps the content within its extent: from the end, a taller
    // window shows the end without empty space, and one that fits it all
    // shows it from the top without a thumb. The gutter stays, so the
    // content never moves sideways (LAY-013, INT-020).
    press(shown.window, END);
    shown.expect_scrolled("End", start[1], end);
    shown.resize(360., 220. + end / 2.);
    shown.expect_scrolled("a taller window", start[1], end / 2.);
    shown.resize(360., 220. + end + 40.);
    shown.expect_scrolled("a window that fits", start[1], 0.);
    assert_eq!(shown.thumb(scale), None, "a thumb without overflow");
    let fits = shown.bounds(FIRST);
    assert_eq!(
        [fits[0], fits[2]],
        [start[0], start[2]],
        "scrollability moved the content sideways"
    );
    // Copy text fills the content width, which ends at the gutter.
    invoke_ready_button(shown.window, "Copy folder path");
    let failure = shown.bounds(FAILURE);
    let client = shown.client();
    assert!(
        failure[2] <= client[2] - (GUTTER + INSET_CONTENT) * scale + TOLERANCE,
        "the content {failure:?} reaches into the gutter of {client:?}"
    );
    shown.finish();
}

#[test]
fn keyboard_focus_below_the_bottom_scrolls_into_view_at_enlarged_text() {
    // SAFETY: Bounds and DPI are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let scale = 1.5;
    let shown = Shown::open(scale);
    shown.resize(320., 240.);
    let start = shown.top();
    let client = shown.client();
    assert!(
        shown.bounds(ACTIONS[6])[1] > client[3],
        "the last action fits without scrolling"
    );

    // Tab moves focus forward; each action is shown in full with its
    // indicator (A11Y-003, LAY-014).
    for label in ACTIONS {
        press(shown.window, TAB);
        let bounds = shown.ring(label);
        assert!(
            shown.visible(outset_logical(bounds, 4.)),
            "{label} {bounds:?} is not in view in {client:?}"
        );
    }
    let scrolled = shown.scrolled(start);
    assert!(scrolled > 0., "focus did not scroll the window");

    // Scrolling away from the focused action leaves it there: a line down
    // from the top moves exactly one line.
    press(shown.window, HOME);
    shown.expect_scrolled("Home", start, 0.);
    press(shown.window, DOWN);
    shown.expect_scrolled("Down from the top", start, BODY_LINE * scale);
    press(shown.window, HOME);
    shown.expect_scrolled("Home", start, 0.);

    // Assistive technology shows a control without moving focus to it.
    with_named_element(shown.window, CHOOSE, |element| unsafe {
        let item: IUIAutomationScrollItemPattern =
            element.GetCurrentPatternAs(UIA_ScrollItemPatternId).ok()?;
        item.ScrollIntoView().ok()
    });
    // Focus would move while the action is handled, before the frame that
    // shows the control, so the capture after it is drawn shows the result.
    wait_for("Choose folder shown", || {
        shown.visible(shown.bounds(CHOOSE)).then_some(())
    });
    let capture = wait_for("a capture", || capture(shown.window));
    let choose = shown.bounds(CHOOSE);
    let rect = RECT {
        left: shown.physical(choose[0] - client[0]) as i32,
        top: shown.physical(choose[1] - client[1]) as i32,
        right: shown.physical(choose[2] - client[0]) as i32,
        bottom: shown.physical(choose[3] - client[1]) as i32,
    };
    assert_eq!(
        count(&capture, outset(rect, 5), FOCUS),
        0,
        "showing Choose folder focused it"
    );
    shown.finish();
}

fn outset_logical(bounds: Bounds, margin: f32) -> Bounds {
    [
        bounds[0] - margin,
        bounds[1] - margin,
        bounds[2] + margin,
        bounds[3] + margin,
    ]
}

const NESTED: &str = "Archeion nested scroll probe";
const INNER: &str = "Inner list";
const LINES: usize = 30;
const LONG: &str = "Long select";
/// The long select's committed choice, the last of [`LINES`].
const COMMITTED: &str = "Choice 29";

/// A window whose scroll region contains a shorter one, as a panel list
/// inside a scrolling page.
struct Nested {
    root: FocusHandle,
    select: FocusHandle,
    modality: FocusModality,
    outer: Scroll,
    inner: Scroll,
}

fn line(label: String) -> impl IntoElement {
    div()
        .id(gpui::SharedString::from(label.clone()))
        .role(Role::Group)
        .aria_label(label.clone())
        .flex_none()
        .h(px(24.))
        .child(label)
}

impl Render for Nested {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let select = ui::select(
            Control {
                id: "long-select",
                label: LONG.into(),
                description: None,
                focus: &self.select,
                availability: Availability::Available,
            },
            (0..LINES)
                .map(|index| Choice {
                    value: index,
                    label: format!("Choice {index}").into(),
                    unavailable: None,
                })
                .collect(),
            &(LINES - 1),
            &theme,
            &self.modality,
            window,
            cx,
            |_, _, _| {},
        );
        let inner = ui::scroll_area(
            div()
                .id("inner")
                .role(Role::Group)
                .aria_label(INNER)
                .flex_none()
                .h(px(120.)),
            &self.inner,
            &theme,
            &self.modality,
            div()
                .flex()
                .flex_col()
                .children((0..LINES).map(|index| line(format!("Inner {index}")))),
        );
        let root = self
            .modality
            .track(div().id("root"), &self.root)
            .size_full()
            .p(px(20.))
            .bg(theme.colors.canvas)
            .text_color(theme.colors.text)
            .typography(TypeRole::Body.style(), &theme);
        ui::scroll_area(
            root,
            &self.outer,
            &theme,
            &self.modality,
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(select)
                .child(line("Outer top".into()))
                .child(inner)
                .children((0..LINES).map(|index| line(format!("Outer {index}")))),
        )
    }
}

#[test]
#[ignore = "child process entry point"]
fn nested_probe() {
    configure_dpi().unwrap();
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(|cx| {
            ui::register_fonts(cx).unwrap();
            cx.set_global(probe_theme(Density::Comfortable));
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    size(px(400.), px(320.)),
                    cx,
                ))),
                ..Default::default()
            };
            super::open_probe(
                options,
                |window, cx| {
                    window.set_window_title(NESTED);
                    cx.new(|cx| {
                        let root = cx.focus_handle();
                        window.focus(&root, cx);
                        Nested {
                            root,
                            select: cx.focus_handle(),
                            modality: FocusModality::default(),
                            outer: Scroll::default(),
                            inner: Scroll::default(),
                        }
                    })
                },
                cx,
            )
            .detach();
        });
}

#[test]
fn a_nested_region_takes_the_wheel_until_its_end_and_then_passes_it_on() {
    // SAFETY: Bounds and DPI are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut process = Process(
        child_command("host::tests::scrolling::nested_probe")
            .spawn()
            .expect("launch nested scroll probe process"),
    );
    let window = wait_for(NESTED, || process.windows(NESTED).first().copied());
    // Physical screen bounds from UI Automation.
    let top = |label: &str| {
        with_named_element(window, label, |element| unsafe {
            element.CurrentBoundingRectangle().ok()
        })
    };
    let settled = |label: &str| {
        let mut last = None;
        wait_for("the content to settle", || {
            let rect = top(label);
            let current = (rect.top, rect.bottom);
            let settled = last == Some(current);
            last = Some(current);
            thread::sleep(Duration::from_millis(40));
            settled.then_some(rect)
        })
    };
    // A select opened by the pointer on a committed choice below the
    // visible part of its list shows that choice (A11Y-003).
    left_click(
        window,
        center(bounds(window, LONG, UIA_ComboBoxControlTypeId)),
    );
    wait_open(window, LONG, UIA_ListControlTypeId);
    wait_for("the committed choice shown", || {
        let list = bounds(window, LONG, UIA_ListControlTypeId);
        inside(list, bounds(window, COMMITTED, UIA_ListItemControlTypeId)).then_some(())
    });
    press(window, ESCAPE);
    wait_closed(window, LONG, UIA_ListControlTypeId);

    let list = settled(INNER);
    let outer = settled("Outer top").top;
    let first = settled("Inner 0").top;
    let notch = |rect: windows::Win32::Foundation::RECT| {
        let x = (rect.left + rect.right) / 2;
        let y = (rect.top + rect.bottom) / 2;
        let lparam = ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as LPARAM;
        // SAFETY: Posts an ordinary wheel event to the probe's own window.
        assert_ne!(
            unsafe {
                PostMessageW(
                    window,
                    WM_MOUSEWHEEL,
                    (-120i16 as u16 as usize) << 16,
                    lparam,
                )
            },
            0
        );
    };

    // Horizontal wheel input moves neither vertical region.
    let lparam = {
        let (x, y) = ((list.left + list.right) / 2, (list.top + list.bottom) / 2);
        ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as LPARAM
    };
    // SAFETY: Posts an ordinary horizontal wheel event to the probe's window.
    assert_ne!(
        unsafe { PostMessageW(window, WM_MOUSEHWHEEL, 120 << 16, lparam) },
        0
    );

    // Over the inner list, the wheel moves only the list (INT-018).
    notch(list);
    let moved = settled("Inner 0").top;
    assert!(moved < first, "the inner list did not scroll");
    assert_eq!(
        settled("Outer top").top,
        outer,
        "the page scrolled with the list"
    );

    // At the list's end, the wheel moves the page instead.
    let mut outer_now = outer;
    for _ in 0..LINES {
        notch(settled(INNER));
        outer_now = settled("Outer top").top;
        if outer_now != outer {
            break;
        }
    }
    assert!(outer_now < outer, "the page never took the wheel");
    let last = settled(&format!("Inner {}", LINES - 1));
    let list = settled(INNER);
    assert!(
        (last.bottom - list.bottom).abs() <= 2,
        "the page scrolled before the list reached its end: {} vs {}",
        last.bottom,
        list.bottom
    );
    close(window);
    assert!(process.exit().success());
}

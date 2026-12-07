//! Segmented controls, navigation items, sliders and preference rows through
//! native input and UI Automation (CMP-009, CMP-010, CMP-017, CMP-018,
//! A11Y-008, A11Y-009, A11Y-024, INT-007).
//!
//! A probe process composes the production `ui` controls the way their first
//! consumers will: Settings section navigation (O), preference rows with the
//! Reader page width choice and the font size and line height sliders (O),
//! and the Library's icon-only view choice (H). The owner records each value
//! it receives and passes the committed value back, so the test observes
//! what was chosen through the accessibility tree, never how. A distinctive
//! focus color lets captures find the focus indicator; other runs use
//! enlarged text, a narrow window or a contrast palette.

use domain::theme::ResolvedTheme;
use gpui::{
    App, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, WindowBounds, WindowOptions, div, px, size,
};
use ui::{
    Availability, Control, ControlSize, Density, FocusModality, IconRole, Segment, SliderRange,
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
            CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationRangeValuePattern,
            IUIAutomationSelectionItemPattern, IUIAutomationValuePattern, TreeScope_Descendants,
            UIA_AriaPropertiesPropertyId, UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID,
            UIA_ControlTypePropertyId, UIA_FullDescriptionPropertyId, UIA_GroupControlTypeId,
            UIA_NamePropertyId, UIA_RadioButtonControlTypeId, UIA_RangeValuePatternId,
            UIA_SelectionItemPatternId, UIA_SliderControlTypeId, UIA_ValuePatternId,
        },
    },
    core::BSTR,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE},
};

use super::{
    accessibility::click,
    appearance::{Capture, capture},
    controls::probe_theme,
    selection::{SYSTEM, count, rgb},
    *,
};

const PROBE: &str = "Archeion choice probe";
const SCALE: &str = "ARCHEION_CHOICE_PROBE_SCALE";
const WIDTH: &str = "ARCHEION_CHOICE_PROBE_WIDTH";
const CONTRAST: &str = "ARCHEION_CHOICE_PROBE_CONTRAST";
const SECTIONS: [(&str, IconRole); 3] = [
    ("General", IconRole::Settings),
    ("Library", IconRole::Library),
    ("Reader", IconRole::Read),
];
const PAGE_WIDTH: &str = "Page width";
const PAGE_WIDTH_CHOICE: &str = "Default reader page width";
const PAGE_WIDTH_DESCRIPTION: &str = "Sets the maximum line length for reflowable books.";
const WIDTHS: [&str; 4] = ["Narrow", "Comfortable", "Wide", "Full"];
/// Unavailable while the probe's Reader layout loads.
const UNAVAILABLE_WIDTH: usize = 1;
const VIEW: &str = "Library view";
const VIEW_CHOICE: &str = "Default library view";
const VIEWS: [&str; 2] = ["Grid view", "List view"];
const FONT_SIZE: &str = "Font size";
const LINE_HEIGHT: &str = "Line height";
/// A slider that is unavailable while settings save.
const SPACING: &str = "Paragraph spacing";
const FONT_SIZES: SliderRange = SliderRange::new(14., 28., 1.);
const LINE_HEIGHTS: SliderRange = SliderRange::new(1.4, 2., 0.1);
/// Not a production color: only the focus indicator uses it.
const FOCUS: u32 = 0xFF00FF;
/// Logical client widths: room for every row side by side, and too little.
const WIDE: f32 = 1100.;
/// Room for every row side by side with text enlarged by half.
const WIDE_ENLARGED: f32 = 1500.;
const NARROW: f32 = 640.;
/// The probe's fixed section navigation column, in logical pixels.
const SIDEBAR: f32 = 200.;

const MK_LBUTTON: usize = 0x0001;
const TAB: usize = 0x09;
const ENTER: usize = 0x0d;
const PAGE_UP: usize = 0x21;
const END: usize = 0x23;
const HOME: usize = 0x24;
const LEFT: usize = 0x25;
const UP: usize = 0x26;
const RIGHT: usize = 0x27;
const DOWN: usize = 0x28;

/// The probe's focus handles, by control.
const H_SECTIONS: usize = 0;
const H_WIDTHS: usize = 3;
const H_VIEWS: usize = 7;
const H_FONT_SIZE: usize = 9;
const H_LINE_HEIGHT: usize = 10;
const H_SPACING: usize = 11;

struct Probe {
    /// Holds focus before the first Tab, so key input reaches the probe.
    root: FocusHandle,
    focus: [FocusHandle; 12],
    modality: FocusModality,
    section: usize,
    width: usize,
    view: usize,
    font_size: f64,
    line_height: f64,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ui::Theme>().clone();
        let modality = &self.modality;
        let focus = &self.focus;
        let entity = cx.entity();
        let control = |label: &'static str, handle: usize, availability| Control {
            id: label,
            label: label.into(),
            description: None,
            focus: &focus[handle],
            availability,
        };
        let segment = |label: &'static str, index: usize, handle: usize, unavailable| Segment {
            id: label,
            value: index,
            label: label.into(),
            focus: &focus[handle + index],
            unavailable,
        };
        let update = |apply: fn(&mut Probe, f64)| {
            let entity = entity.clone();
            move |value: f64, cx: &mut App| {
                entity.update(cx, |probe, cx| {
                    apply(probe, value);
                    cx.notify();
                })
            }
        };
        let sections = SECTIONS.iter().enumerate().map(|(index, &(label, icon))| {
            let update = update(|probe, index| probe.section = index as usize);
            ui::nav_item(
                control(label, H_SECTIONS + index, Availability::Available),
                icon,
                self.section == index,
                &theme,
                modality,
                window,
                move |_, cx| {
                    record_activation(label);
                    update(index as f64, cx);
                },
            )
        });
        let widths = WIDTHS
            .iter()
            .enumerate()
            .map(|(index, &label)| {
                let unavailable = (index == UNAVAILABLE_WIDTH)
                    .then_some("Unavailable until the book's layout loads.");
                segment(label, index, H_WIDTHS, unavailable)
            })
            .collect();
        let choose_width = update(|probe, index| probe.width = index as usize);
        let views = [IconRole::GridView, IconRole::ListView]
            .into_iter()
            .zip(VIEWS)
            .enumerate()
            .map(|(index, (icon, label))| (icon, segment(label, index, H_VIEWS, None)))
            .collect();
        let choose_view = update(|probe, index| probe.view = index as usize);
        let font_size = update(|probe, value| probe.font_size = value);
        let line_height = update(|probe, value| probe.line_height = value);
        let row = |label, description, control: gpui::AnyElement| {
            ui::preference_row(label, label, description, &theme, control)
        };
        self.modality
            .track(div().id("probe"))
            .track_focus(&self.root)
            .size_full()
            .flex()
            .gap(theme.density.control_gap())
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
                    .flex_col()
                    .flex_none()
                    .w(px(SIDEBAR))
                    .children(sections),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(row(
                        PAGE_WIDTH,
                        Some(PAGE_WIDTH_DESCRIPTION),
                        ui::segmented(
                            "page-width",
                            PAGE_WIDTH_CHOICE,
                            widths,
                            self.width,
                            ControlSize::Compact,
                            &theme,
                            modality,
                            window,
                            move |index, _, cx| {
                                record_activation(WIDTHS[index]);
                                choose_width(index as f64, cx);
                            },
                        )
                        .into_any_element(),
                    ))
                    .child(row(
                        VIEW,
                        None,
                        ui::icon_segmented(
                            "view",
                            VIEW_CHOICE,
                            views,
                            self.view,
                            &theme,
                            modality,
                            window,
                            move |index, _, cx| {
                                record_activation(VIEWS[index]);
                                choose_view(index as f64, cx);
                            },
                        )
                        .into_any_element(),
                    ))
                    .child(row(
                        FONT_SIZE,
                        None,
                        ui::slider(
                            control(FONT_SIZE, H_FONT_SIZE, Availability::Available),
                            self.font_size,
                            FONT_SIZES,
                            format!("{}px", self.font_size).into(),
                            &theme,
                            modality,
                            window,
                            move |value, _, cx| {
                                record_activation(FONT_SIZE);
                                font_size(value, cx);
                            },
                        )
                        .into_any_element(),
                    ))
                    .child(row(
                        LINE_HEIGHT,
                        None,
                        ui::slider(
                            control(LINE_HEIGHT, H_LINE_HEIGHT, Availability::Available),
                            self.line_height,
                            LINE_HEIGHTS,
                            format!("{:.1}", self.line_height).into(),
                            &theme,
                            modality,
                            window,
                            move |value, _, cx| {
                                record_activation(LINE_HEIGHT);
                                line_height(value, cx);
                            },
                        )
                        .into_any_element(),
                    ))
                    .child(row(
                        SPACING,
                        None,
                        ui::slider(
                            control(
                                SPACING,
                                H_SPACING,
                                Availability::Unavailable("Unavailable while settings save."),
                            ),
                            1.,
                            SliderRange::new(0., 2., 0.5),
                            "1.0".into(),
                            &theme,
                            modality,
                            window,
                            |_, _, _| record_activation(SPACING),
                        )
                        .into_any_element(),
                    )),
            )
    }
}

#[test]
#[ignore = "child process entry point"]
fn probe() {
    let scale: f32 = std::env::var(SCALE).unwrap().parse().unwrap();
    let width: f32 = std::env::var(WIDTH).unwrap().parse().unwrap();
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
                    size(px(width), px(560. * scale)),
                    cx,
                ))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                window.set_window_title(PROBE);
                window.set_rem_size(px(16. * scale));
                let root = cx.focus_handle().tab_stop(true);
                window.focus(&root, cx);
                cx.new(|cx| Probe {
                    root,
                    focus: std::array::from_fn(|_| cx.focus_handle()),
                    modality: FocusModality::default(),
                    section: 0,
                    width: 0,
                    view: 0,
                    font_size: 16.,
                    line_height: 1.6,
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

fn show(scale: f32, width: f32, contrast: bool) -> Shown {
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
            "host::tests::choices::probe",
        ])
        .env(TEST_ROOT, root.path())
        .env(SCALE, scale.to_string())
        .env(WIDTH, width.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if contrast {
        command.env(CONTRAST, "1");
    }
    let process = Process(command.spawn().expect("launch choice probe process"));
    let window = wait_for(PROBE, || process.windows(PROBE).first().copied());
    // The last row is the last control to lay out.
    find(window, SPACING, UIA_SliderControlTypeId, |_| Some(()));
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

    fn capture(&self) -> Capture {
        wait_for("a capture of the probe", || capture(self.window))
    }

    fn close(mut self) {
        close(self.window);
        assert!(self.process.exit().success());
    }
}

/// Finds the element with this name and control type: a preference row and
/// its control share their name.
pub(super) fn find<T>(
    window: HWND,
    label: &str,
    control_type: UIA_CONTROLTYPE_ID,
    mut inspect: impl FnMut(IUIAutomationElement) -> Option<T>,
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
    // SAFETY: As above.
    let condition = unsafe {
        automation.CreateAndCondition(
            &automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(label)))
                .unwrap(),
            &automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(control_type.0))
                .unwrap(),
        )
    }
    .unwrap();
    wait_for(label, || {
        // SAFETY: Queries the probe's own window on this thread.
        let element = unsafe {
            automation
                .ElementFromHandle(AutomationWindow(window))
                .ok()?
                .FindFirst(TreeScope_Descendants, &condition)
                .ok()?
        };
        inspect(element)
    })
}

/// An element's bounds in physical client coordinates.
pub(super) fn bounds(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) -> RECT {
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: Converts the client origin of this test's own live window.
    assert_ne!(unsafe { ClientToScreen(window, &mut origin) }, 0);
    find(window, label, control_type, |element| {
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

fn option(window: HWND, label: &str) -> RECT {
    bounds(window, label, UIA_RadioButtonControlTypeId)
}

fn slider(window: HWND, label: &str) -> RECT {
    bounds(window, label, UIA_SliderControlTypeId)
}

pub(super) fn enabled(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) -> bool {
    // SAFETY: Reads a property of an element of the probe's window.
    find(window, label, control_type, |element| unsafe {
        element
            .CurrentIsEnabled()
            .ok()
            .map(|enabled| enabled.as_bool())
    })
}

pub(super) fn focusable(window: HWND, label: &str, control_type: UIA_CONTROLTYPE_ID) -> bool {
    // SAFETY: As above.
    find(window, label, control_type, |element| unsafe {
        element
            .CurrentIsKeyboardFocusable()
            .ok()
            .map(|focusable| focusable.as_bool())
    })
}

fn chosen(window: HWND, labels: &[&str]) -> Vec<bool> {
    labels
        .iter()
        .map(|label| {
            // SAFETY: As above.
            find(
                window,
                label,
                UIA_RadioButtonControlTypeId,
                |element| unsafe {
                    element
                        .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                            UIA_SelectionItemPatternId,
                        )
                        .ok()?
                        .CurrentIsSelected()
                        .ok()
                        .map(|selected| selected.as_bool())
                },
            )
        })
        .collect()
}

fn wait_for_choice(window: HWND, labels: &[&str], index: usize) {
    wait_for(labels[index], || {
        let selection = chosen(window, labels);
        (selection
            .iter()
            .enumerate()
            .all(|(i, &on)| on == (i == index)))
        .then_some(())
    });
}

fn range_value(window: HWND, label: &str) -> IUIAutomationRangeValuePattern {
    find(window, label, UIA_SliderControlTypeId, |element| {
        // SAFETY: As above.
        unsafe { element.GetCurrentPatternAs(UIA_RangeValuePatternId) }.ok()
    })
}

fn value(window: HWND, label: &str) -> f64 {
    // SAFETY: Reads a property of an element of the probe's window.
    unsafe { range_value(window, label).CurrentValue() }.unwrap()
}

fn wait_for_value(window: HWND, label: &str, expected: f64) {
    wait_for(&format!("{label} at {expected}"), || {
        (value(window, label) == expected).then_some(())
    });
}

fn current_page(window: HWND, label: &str) -> bool {
    // SAFETY: Reads a property of an element of the probe's window.
    let properties = find(window, label, UIA_ButtonControlTypeId, |element| unsafe {
        let value = element
            .GetCurrentPropertyValue(UIA_AriaPropertiesPropertyId)
            .ok()?;
        Some(BSTR::try_from(&value).map_or(String::new(), |value| value.to_string()))
    });
    properties.contains("current=page")
}

/// Posts a left-button press, optional drag positions and release at client
/// coordinates, in order.
pub(super) fn pointer(window: HWND, path: &[(i32, i32)]) {
    let position = |(x, y): (i32, i32)| ((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as isize;
    let (first, rest) = path.split_first().unwrap();
    let last = *path.last().unwrap();
    // SAFETY: Posts ordinary pointer input to this test's own window.
    unsafe {
        assert_ne!(
            PostMessageW(window, WM_LBUTTONDOWN, MK_LBUTTON, position(*first)),
            0
        );
        for &point in rest {
            assert_ne!(
                PostMessageW(window, WM_MOUSEMOVE, MK_LBUTTON, position(point)),
                0
            );
        }
        assert_ne!(PostMessageW(window, WM_LBUTTONUP, 0, position(last)), 0);
    }
}

fn middle(rect: RECT) -> i32 {
    (rect.top + rect.bottom) / 2
}

pub(super) fn around(rect: RECT, margin: i32) -> RECT {
    RECT {
        left: rect.left - margin,
        top: rect.top - margin,
        right: rect.right + margin,
        bottom: rect.bottom + margin,
    }
}

fn area(rect: RECT) -> usize {
    ((rect.right - rect.left) * (rect.bottom - rect.top)) as usize
}

#[test]
fn choices_follow_keyboard_pointer_and_assistive_technology_and_keep_their_geometry() {
    let shown = show(1., WIDE, false);
    let window = shown.window;
    let stable = |window: HWND| {
        let mut all = WIDTHS
            .map(|label| coordinates(option(window, label)))
            .to_vec();
        all.extend(VIEWS.map(|label| coordinates(option(window, label))));
        all.extend([FONT_SIZE, LINE_HEIGHT, SPACING].map(|l| coordinates(slider(window, l))));
        all.extend(
            SECTIONS.map(|(label, _)| coordinates(bounds(window, label, UIA_ButtonControlTypeId))),
        );
        all
    };
    let before = stable(window);

    // Semantics: named groups with a chosen value, sliders with their value,
    // range and steps, and the current navigation item (A11Y-008, A11Y-009).
    for group in [PAGE_WIDTH_CHOICE, VIEW_CHOICE] {
        bounds(window, group, UIA_GroupControlTypeId);
    }
    assert_eq!(chosen(window, &WIDTHS), [true, false, false, false]);
    assert_eq!(chosen(window, &VIEWS), [true, false]);
    let unavailable = WIDTHS[UNAVAILABLE_WIDTH];
    assert!(!enabled(window, unavailable, UIA_RadioButtonControlTypeId));
    assert!(!focusable(
        window,
        unavailable,
        UIA_RadioButtonControlTypeId
    ));
    for (label, value_text, [now, min, max, small, large]) in [
        (FONT_SIZE, "16px", [16., 14., 28., 1., 1.]),
        (LINE_HEIGHT, "1.6", [1.6, 1.4, 2., 0.1, 0.1]),
    ] {
        let range = range_value(window, label);
        // SAFETY: Reads properties of an element of the probe's window.
        let read = unsafe {
            [
                range.CurrentValue().unwrap(),
                range.CurrentMinimum().unwrap(),
                range.CurrentMaximum().unwrap(),
                range.CurrentSmallChange().unwrap(),
                range.CurrentLargeChange().unwrap(),
            ]
        };
        assert_eq!(read, [now, min, max, small, large], "{label}");
        // SAFETY: As above.
        let text = find(window, label, UIA_SliderControlTypeId, |element| unsafe {
            element
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()?
                .CurrentValue()
                .ok()
        });
        assert_eq!(text.to_string(), value_text, "{label}");
        assert!(enabled(window, label, UIA_SliderControlTypeId));
    }
    assert!(!enabled(window, SPACING, UIA_SliderControlTypeId));
    assert!(!focusable(window, SPACING, UIA_SliderControlTypeId));
    // A preference row names its control group and carries its description.
    // SAFETY: Reads a property of an element of the probe's window.
    let description = find(
        window,
        PAGE_WIDTH,
        UIA_GroupControlTypeId,
        |element| unsafe {
            let value = element
                .GetCurrentPropertyValue(UIA_FullDescriptionPropertyId)
                .ok()?;
            Some(BSTR::try_from(&value).ok()?.to_string())
        },
    );
    assert_eq!(description, PAGE_WIDTH_DESCRIPTION);
    assert!(current_page(window, "General"));
    assert!(!current_page(window, "Library"));
    let magenta = |capture: &Capture| capture.pixels.iter().filter(|&&p| p == FOCUS).count();
    assert_eq!(magenta(&shown.capture()), 0, "focus shown before input");

    // Keyboard. Every navigation item is a tab stop; Enter opens one.
    shown.keys(&[TAB, TAB, ENTER]);
    shown.expect("Enter on a navigation item", &[("Library", 1)]);
    wait_for("the current navigation item", || {
        (current_page(window, "Library") && !current_page(window, "General")).then_some(())
    });
    // Tab enters the choice at its chosen segment; arrows choose the next
    // available segment, skipping the unavailable one and wrapping at the
    // ends; Home and End reach the first and last (A11Y-008).
    shown.keys(&[TAB, TAB, RIGHT]);
    wait_for_choice(window, &WIDTHS, 2);
    wait_for("the keyboard focus indicator on the chosen segment", || {
        let capture = shown.capture();
        (count(&capture, option(window, WIDTHS[2]), FOCUS) > 40).then_some(())
    });
    shown.keys(&[DOWN]);
    wait_for_choice(window, &WIDTHS, 3);
    shown.keys(&[RIGHT]);
    wait_for_choice(window, &WIDTHS, 0);
    shown.keys(&[LEFT]);
    wait_for_choice(window, &WIDTHS, 3);
    shown.keys(&[HOME]);
    wait_for_choice(window, &WIDTHS, 0);
    // Home on the first segment changes nothing; End then reaches the last.
    shown.keys(&[HOME, END, UP]);
    wait_for_choice(window, &WIDTHS, 2);
    shown.expect(
        "one commit per changed choice",
        &[("Narrow", 2), (unavailable, 0), ("Wide", 2), ("Full", 3)],
    );
    // Tab leaves the group in one step, to the next choice.
    shown.keys(&[TAB, RIGHT]);
    wait_for_choice(window, &VIEWS, 1);
    shown.keys(&[LEFT]);
    wait_for_choice(window, &VIEWS, 0);
    // Sliders: arrows step, Page Up takes the larger step and Home and End
    // reach the ends (A11Y-009).
    shown.keys(&[TAB, RIGHT]);
    wait_for_value(window, FONT_SIZE, 17.);
    wait_for("the keyboard focus indicator on the slider thumb", || {
        let capture = shown.capture();
        (count(&capture, around(slider(window, FONT_SIZE), 6), FOCUS) > 40).then_some(())
    });
    shown.keys(&[UP]);
    wait_for_value(window, FONT_SIZE, 18.);
    shown.keys(&[LEFT, DOWN]);
    wait_for_value(window, FONT_SIZE, 16.);
    shown.keys(&[PAGE_UP]);
    wait_for_value(window, FONT_SIZE, 17.);
    shown.keys(&[END]);
    wait_for_value(window, FONT_SIZE, 28.);
    // At the end, a further step commits nothing.
    shown.keys(&[RIGHT, HOME]);
    wait_for_value(window, FONT_SIZE, 14.);
    shown.expect("one commit per changed value", &[(FONT_SIZE, 7)]);
    // A fractional step lands exactly on the values it names.
    shown.keys(&[TAB, RIGHT]);
    wait_for_value(window, LINE_HEIGHT, 1.7);
    shown.keys(&[RIGHT, RIGHT, RIGHT]);
    wait_for_value(window, LINE_HEIGHT, 2.);
    shown.keys(&[HOME]);
    wait_for_value(window, LINE_HEIGHT, 1.4);

    // Pointer: an unavailable segment or slider takes no input, and a chosen
    // segment commits nothing again (CMP-020).
    click(window, unavailable);
    click(window, WIDTHS[2]);
    let spacing = slider(window, SPACING);
    pointer(window, &[(spacing.left + 4, middle(spacing))]);
    // Input is handled in order; the barrier proves the earlier input ran.
    click(window, WIDTHS[0]);
    wait_for_choice(window, &WIDTHS, 0);
    shown.expect(
        "pointer input on unavailable and chosen controls",
        &[(unavailable, 0), ("Wide", 2), ("Narrow", 3), (SPACING, 0)],
    );
    wait_for("the pointer to hide the focus indicator", || {
        (magenta(&shown.capture()) == 0).then_some(())
    });
    click(window, VIEWS[1]);
    wait_for_choice(window, &VIEWS, 1);
    // Pressing along the track chooses the nearest value; the thumb stays
    // inside the track, so its ends are the range's ends.
    let track = slider(window, FONT_SIZE);
    let y = middle(track);
    pointer(window, &[(track.right - 2, y)]);
    wait_for_value(window, FONT_SIZE, 28.);
    pointer(window, &[((track.left + track.right) / 2, y)]);
    wait_for_value(window, FONT_SIZE, 21.);
    pointer(window, &[(track.left + 2, y)]);
    wait_for_value(window, FONT_SIZE, 14.);
    // A drag follows the pointer beyond the slider and stops at its end.
    let commits = shown.activations(FONT_SIZE);
    pointer(
        window,
        &[
            (track.left + 2, y),
            // GPUI starts a drag once the pointer leaves the press position.
            (track.left + 6, y),
            ((track.left * 3 + track.right) / 4, y),
            (track.right + 40, y + 30),
        ],
    );
    wait_for_value(window, FONT_SIZE, 28.);
    assert!(
        shown.activations(FONT_SIZE) >= commits + 2,
        "the drag skipped"
    );
    click(window, "Reader");
    wait_for("the clicked navigation item", || {
        current_page(window, "Reader").then_some(())
    });

    // Assistive technology chooses and sets values through the same owner.
    // SAFETY: Selects a segment of the probe's window.
    find(
        window,
        WIDTHS[3],
        UIA_RadioButtonControlTypeId,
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
    wait_for_choice(window, &WIDTHS, 3);
    // SAFETY: As above; the unavailable segment refuses selection.
    let refused = find(
        window,
        unavailable,
        UIA_RadioButtonControlTypeId,
        |element| unsafe {
            Some(
                element
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                        UIA_SelectionItemPatternId,
                    )
                    .ok()?
                    .Select()
                    .is_err(),
            )
        },
    );
    assert!(refused, "the unavailable segment accepted selection");
    // SAFETY: Sets the value of a slider of the probe's window.
    unsafe { range_value(window, LINE_HEIGHT).SetValue(1.83) }.unwrap();
    wait_for_value(window, LINE_HEIGHT, 1.8);
    shown.expect("no commit for unavailable choices", &[(unavailable, 0)]);

    // No choice, value or focus change moves a control (INT-007).
    assert_eq!(before, stable(window));
    shown.close();
}

/// Logical bounds as left, top, right and bottom.
type Logical = [f32; 4];

fn logical(window: HWND, rect: RECT) -> Logical {
    // SAFETY: The probe owns this live window.
    let dpi = unsafe { GetDpiForWindow(window) } as f32;
    [rect.left, rect.top, rect.right, rect.bottom].map(|edge| edge as f32 * 96. / dpi)
}

fn width(bounds: Logical) -> f32 {
    bounds[2] - bounds[0]
}

fn height(bounds: Logical) -> f32 {
    bounds[3] - bounds[1]
}

struct Layout {
    widths: Vec<Logical>,
    views: Vec<Logical>,
    choice: Logical,
    choice_row: Logical,
    slider: Logical,
    slider_row: Logical,
}

fn layout(scale: f32, client: f32) -> Layout {
    let shown = show(scale, client, false);
    let window = shown.window;
    let at = |rect| logical(window, rect);
    let layout = Layout {
        widths: WIDTHS
            .iter()
            .map(|label| at(option(window, label)))
            .collect(),
        views: VIEWS
            .iter()
            .map(|label| at(option(window, label)))
            .collect(),
        choice: at(bounds(window, PAGE_WIDTH_CHOICE, UIA_GroupControlTypeId)),
        choice_row: at(bounds(window, PAGE_WIDTH, UIA_GroupControlTypeId)),
        slider: at(slider(window, FONT_SIZE)),
        slider_row: at(bounds(window, FONT_SIZE, UIA_GroupControlTypeId)),
    };
    shown.close();
    layout
}

#[test]
fn choices_scale_with_text_and_rows_reflow_when_narrow() {
    // SAFETY: Bounds and DPI are both physical on this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Physical pixels round each edge.
    let tolerance = 1.5;
    let normal = layout(1., WIDE);
    let enlarged = layout(1.5, WIDE_ENLARGED);
    let narrow = layout(1., NARROW);

    for (scale, shown) in [(1., &normal), (1.5, &enlarged), (1., &narrow)] {
        // Text segments keep the compact role's height and share one width.
        let nominal = ControlSize::Compact.height().0 * 16. * scale;
        for segment in &shown.widths {
            assert!(height(*segment) >= nominal - tolerance, "{scale}x segment");
            assert!(
                (width(*segment) - width(shown.widths[0])).abs() <= tolerance,
                "segments differ in width at {scale}x"
            );
        }
        // Icon segments are squares no smaller than the standard control.
        for segment in &shown.views {
            assert!(
                (width(*segment) - height(*segment)).abs() <= tolerance,
                "{scale}x"
            );
            assert!(height(*segment) >= ControlSize::Standard.height().0 * 16. * scale - tolerance);
        }
        // The slider keeps its fixed width and its value column beside the
        // track, whether or not the row reflows (CMP-017).
        let track = 240. - 36. - 12.;
        assert!(
            (width(shown.slider) - track * scale).abs() <= tolerance * 2.,
            "the slider is {} wide at {scale}x",
            width(shown.slider)
        );
        assert!(height(shown.slider) >= 26. * scale - tolerance);
    }
    // Side by side: each control ends at its row's end and sits within the
    // row's height.
    for (scale, shown) in [(1., &normal), (1.5, &enlarged)] {
        for (control, row) in [
            (shown.choice, shown.choice_row),
            (shown.slider, shown.slider_row),
        ] {
            assert!(
                (control[2] - row[2]).abs() <= tolerance * 2.,
                "a control does not end at its row's end at {scale}x"
            );
            let above = control[1] - row[1];
            let below = row[3] - control[3];
            assert!(
                (above - below).abs() <= tolerance * 2.,
                "a control is not centered in its row at {scale}x"
            );
        }
    }
    // Narrow: controls move below their labels; a choice stretches to the
    // row's width and the slider keeps its value beside its track (CMP-018).
    for (control, row) in [
        (narrow.choice, narrow.choice_row),
        (narrow.slider, narrow.slider_row),
    ] {
        assert!(
            control[1] - row[1] > 16.,
            "a control did not move below its label"
        );
    }
    assert!((width(narrow.choice) - width(narrow.choice_row)).abs() <= tolerance * 2.);
    assert!(
        ((narrow.slider[0] - narrow.slider_row[0]) - 48.).abs() <= tolerance * 2.,
        "the slider's value column is not beside its track"
    );
    // Enlarged text enlarges the controls with it.
    assert!(height(enlarged.widths[0]) > height(normal.widths[0]) + tolerance);
    assert!(width(enlarged.views[0]) > width(normal.views[0]) + tolerance);
}

#[test]
fn a_contrast_theme_shows_choices_current_items_and_sliders_in_system_colors() {
    let shown = show(1., WIDE, true);
    let window = shown.window;
    let [window_text, highlight, gray_text] =
        [SYSTEM.window_text, SYSTEM.highlight, SYSTEM.gray_text].map(rgb);
    let capture = wait_for("the contrast canvas", || {
        let capture = shown.capture();
        (capture.pixel(capture.width - 8, capture.height - 8) == rgb(SYSTEM.window))
            .then_some(capture)
    });
    // The chosen segment, the chosen icon segment and the current item use
    // the highlight pair.
    for rect in [
        option(window, WIDTHS[0]),
        option(window, VIEWS[0]),
        bounds(window, "General", UIA_ButtonControlTypeId),
    ] {
        assert!(count(&capture, rect, highlight) * 2 > area(rect));
    }
    // Every other segment shows its boundary in the text color.
    let other = option(window, WIDTHS[2]);
    let edge = RECT {
        left: other.left + 4,
        right: other.right - 4,
        top: other.top,
        bottom: other.top + 3,
    };
    assert!(
        count(&capture, edge, window_text) >= (edge.right - edge.left) as usize,
        "an unchosen segment has no visible boundary"
    );
    // The unavailable segment and slider use the disabled color.
    for rect in [
        option(window, WIDTHS[UNAVAILABLE_WIDTH]),
        slider(window, SPACING),
    ] {
        assert!(count(&capture, rect, gray_text) > 20);
    }
    // An available slider draws its track in the text color and its thumb
    // and fill in the highlight color.
    let track = slider(window, FONT_SIZE);
    assert!(count(&capture, track, highlight) > 100);
    assert!(count(&capture, track, window_text) > 100);
    // Keyboard focus on the chosen segment stays visible over its highlight.
    let chosen = option(window, WIDTHS[0]);
    let inner = |capture: &Capture| count(capture, chosen, rgb(SYSTEM.highlight_text));
    let unfocused = inner(&capture);
    shown.keys(&[TAB, TAB, TAB, TAB]);
    wait_for("the focus indicator on the chosen segment", || {
        (inner(&shown.capture()) > unfocused + 40).then_some(())
    });
    shown.close();
}

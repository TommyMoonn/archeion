//! Representative native controls through Windows UI Automation.

use domain::preferences::ThemeSelection;
use windows::{
    Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            Variant::VARIANT,
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
            IUIAutomationInvokePattern, IUIAutomationTogglePattern, LiveSetting, Polite,
            ToggleState, ToggleState_Off, ToggleState_On, TreeScope_Descendants,
            UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_FullDescriptionPropertyId,
            UIA_GroupControlTypeId, UIA_ImageControlTypeId, UIA_InvokePatternId,
            UIA_LiveSettingPropertyId, UIA_NamePropertyId, UIA_PROPERTY_ID,
            UIA_StatusBarControlTypeId, UIA_TextControlTypeId, UIA_TogglePatternId,
        },
    },
    core::BSTR,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ScreenToClient,
    UI::WindowsAndMessaging::{GetForegroundWindow, WM_LBUTTONDOWN, WM_LBUTTONUP},
};

use super::*;

const TAB: usize = 0x09;
const ENTER: usize = 0x0d;
const MK_LBUTTON: usize = 0x0001;
const SWITCH: &str = "Remember window size and position";

#[test]
fn settings_provider_exposes_the_committed_state_and_refuses_unavailable_actions() {
    let root = tempfile::tempdir().unwrap();
    let identity = format!(
        "com.archeion.native.test.a11y-settings.{}",
        std::process::id()
    );
    fs::write(root.path().join("hold-placement-write"), []).unwrap();
    let mut process = Process::spawn(root.path(), &identity);
    let main = open_library(&process, root.path());
    invoke_ready_button(main, "Settings");
    let settings = wait_for("Settings window", || {
        process
            .windows(WindowKind::Settings.title())
            .first()
            .copied()
    });

    with_named_element(settings, "Window", |group| unsafe {
        assert_eq!(group.CurrentControlType().unwrap(), UIA_GroupControlTypeId);
        let switch = group
            .FindFirst(TreeScope_Descendants, &button(SWITCH))
            .ok()?;
        let reset = group
            .FindFirst(TreeScope_Descendants, &button("Reset window"))
            .ok()?;
        assert_eq!(
            switch.CurrentControlType().unwrap(),
            UIA_ButtonControlTypeId
        );
        assert_eq!(reset.CurrentControlType().unwrap(), UIA_ButtonControlTypeId);
        assert!(reset.CurrentIsEnabled().unwrap().as_bool());
        assert!(
            reset
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .is_ok()
        );
        Some(())
    });
    let available = Switch::read(settings);
    assert_eq!(available.state, ToggleState_Off);
    assert!(available.enabled);
    // Its row carries the description; the switch has none of its own.
    assert_eq!(available.description, "");
    toggle_ready_switch(settings, SWITCH);
    wait_for("held preference write", || {
        root.path()
            .join("placement-write-started")
            .exists()
            .then_some(())
    });
    assert_eq!(activations(root.path()), 1);
    let status = with_status(settings, |name, live| {
        (!name.is_empty()).then_some((name, live))
    });
    assert_eq!(status, ("Saving settings".to_owned(), Polite));

    // While the write is pending the provider exposes the committed state
    // and refuses automation and pointer input.
    wait_for("unavailable switch", || {
        (!Switch::read(settings).enabled).then_some(())
    });
    // One read is several UIA calls and can straddle an update, so the
    // asserted state is read after the change has been observed.
    let busy = Switch::read(settings);
    assert_eq!(busy.state, ToggleState_Off);
    assert!(
        busy.description
            .contains("Available once the current change is saved.")
    );
    with_named_element(settings, SWITCH, |switch| unsafe {
        let toggle: IUIAutomationTogglePattern =
            switch.GetCurrentPatternAs(UIA_TogglePatternId).ok()?;
        assert!(toggle.Toggle().is_err());
        Some(())
    });
    with_named_element(settings, "Reset window", |reset| unsafe {
        if reset.CurrentControlType().ok()? != UIA_ButtonControlTypeId {
            return None;
        }
        assert!(!reset.CurrentIsEnabled().unwrap().as_bool());
        assert!(
            reset
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .is_err()
        );
        Some(())
    });
    click_button(settings, SWITCH);
    click_button(settings, "Reset window");
    // All windows share one UI thread with a FIFO posted-message queue. Once
    // Main handles input posted after the presses above, they were handled
    // too, while the write was still held.
    click(main, "Archive Manager");
    let manager = wait_for("Archive Manager opened after the refused input", || {
        process
            .windows(WindowKind::ArchiveManager.title())
            .first()
            .copied()
    });
    assert_eq!(
        activations(root.path()),
        1,
        "an unavailable control delivered a request to its owner"
    );

    fs::write(root.path().join("resume-placement-write"), []).unwrap();
    wait_for("settled switch", || {
        Switch::read(settings).enabled.then_some(())
    });
    let saved = Switch::read(settings);
    // Exactly the first request took effect.
    assert_eq!(saved.state, ToggleState_On);
    assert_eq!(saved.description, available.description);
    with_status(settings, |name, _| name.is_empty().then_some(()));
    close(manager);

    // A pointer activation after settlement issues a new request.
    click_button(settings, SWITCH);
    wait_for("pointer toggle saved", || {
        let switch = Switch::read(settings);
        (switch.enabled && switch.state == ToggleState_Off).then_some(())
    });
    assert_eq!(activations(root.path()), 2);
    close(settings);
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_utility_window_takes_focus_and_returns_it_to_its_invoking_control() {
    let root = tempfile::tempdir().unwrap();
    let identity = format!("com.archeion.native.test.a11y-focus.{}", std::process::id());
    let mut process = Process::spawn(root.path(), &identity);
    let main = open_library(&process, root.path());
    in_foreground(main);
    // Tab follows the visible order. Wait for the painted tree first and for
    // each step, so no key arrives before the frame registers its tab stops.
    assert!(!focused(main, "Archive Manager"));
    for label in ["Archive Manager", "Library"] {
        press(main, TAB);
        wait_for(label, || focused(main, label).then_some(()));
    }
    // Enter immediately after Tab, before another frame, still activates the
    // newly focused control.
    press(main, TAB);
    press(main, ENTER);
    let about = wait_for("About window", || {
        process.windows(WindowKind::About.title()).first().copied()
    });
    in_foreground(about);
    assert!(!focused(main, "About Archeion"));
    close(about);
    in_foreground(main);
    wait_for("focus returns to About Archeion", || {
        focused(main, "About Archeion").then_some(())
    });
    close(main);
    assert!(process.exit().success());
}

#[test]
fn about_and_archive_manager_name_the_product_in_text_beside_a_decorative_logo() {
    let fixture = appearance::Fixture::new("dark", ThemeSelection::System);
    let identity = format!(
        "com.archeion.native.test.a11y-identity.{}",
        std::process::id()
    );
    let mut process = Process::spawn(fixture.path(), &identity);
    let (manager, main) = open_main(&process, fixture.path());
    invoke_ready_button(main, "About Archeion");
    let about = wait_for("About window", || {
        process.windows(WindowKind::About.title()).first().copied()
    });
    // The dark logo is a dark tile and the light logo a light one, so the
    // artwork's mean brightness shows which variant is drawn.
    for (preview, canvas, dark) in [
        (None, appearance::DARK_CANVAS, true),
        (Some("preview light"), appearance::LIGHT_CANVAS, false),
    ] {
        if let Some(preview) = preview {
            fixture.command(preview);
        }
        for window in [manager, about] {
            let (top, columns) = product_name_span(window);
            wait_for("the logo for the base above the product name", || {
                logo_brightness(window, top, columns.clone(), canvas)
                    .filter(|&brightness| (brightness < 128) == dark)
            });
        }
    }
    close(about);
    close(manager);
    close(main);
    assert!(process.exit().success());
}

/// The product name's top edge in client pixels. The name is a heading, and
/// the logo beside it adds no image to the accessibility tree. AccessKit's
/// UI Automation adapter reports headings as text of the "heading" type but
/// does not report their level.
/// The product name's top and its columns, in client pixels.
fn product_name_span(window: HWND) -> (i32, std::ops::Range<i32>) {
    // SAFETY: Both UI Automation and the conversion below use physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut point = with_named_element(window, "Archeion", |heading| unsafe {
        assert_eq!(heading.CurrentControlType().ok()?, UIA_TextControlTypeId);
        assert_eq!(
            heading.CurrentLocalizedControlType().ok()?.to_string(),
            "heading"
        );
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = automation
            .ElementFromHandle(windows::Win32::Foundation::HWND(window))
            .ok()?;
        let images = root
            .FindAll(
                TreeScope_Descendants,
                &condition(
                    UIA_ControlTypePropertyId,
                    VARIANT::from(UIA_ImageControlTypeId.0),
                ),
            )
            .ok()?;
        assert_eq!(images.Length().ok()?, 0, "the logo is exposed");
        let bounds = heading.CurrentBoundingRectangle().ok()?;
        Some([
            POINT {
                x: bounds.left,
                y: bounds.top,
            },
            POINT {
                x: bounds.right,
                y: bounds.top,
            },
        ])
    });
    for point in &mut point {
        // SAFETY: Converts physical screen coordinates into this window's
        // client area.
        assert_ne!(unsafe { ScreenToClient(window, point) }, 0);
    }
    (point[0].y, point[0].x..point[1].x)
}

/// The mean brightness (0–255) of the artwork above the product name, within
/// its columns, where nothing else is drawn (a catalog beside it is not), once
/// the window shows `canvas` and enough artwork. A missing image paints only
/// canvas.
fn logo_brightness(
    window: HWND,
    top: i32,
    columns: std::ops::Range<i32>,
    canvas: u32,
) -> Option<u64> {
    let capture = appearance::capture(window)?;
    if capture.pixel(capture.width - 8, capture.height - 8) != canvas {
        return None;
    }
    let painted: Vec<u32> = (0..top.min(capture.height))
        .flat_map(|y| {
            let columns = columns.start.max(0)..columns.end.min(capture.width);
            columns.map(move |x| (x, y))
        })
        .map(|(x, y)| capture.pixel(x, y))
        .filter(|&pixel| pixel != canvas)
        .collect();
    // Half the logo's area at 100% scale.
    if painted.len() <= 64 * 64 / 2 {
        return None;
    }
    let sum: u64 = painted
        .iter()
        .map(|pixel| {
            pixel.to_be_bytes()[1..]
                .iter()
                .map(|&c| u64::from(c))
                .sum::<u64>()
                / 3
        })
        .sum();
    Some(sum / painted.len() as u64)
}

/// Native focus and SendInput require the test window in the foreground of
/// the isolated session.
pub(super) fn in_foreground(window: HWND) {
    wait_for(
        "the host window in the foreground of the isolated Windows session",
        // SAFETY: Reads the current foreground window handle.
        || (unsafe { GetForegroundWindow() } == window).then_some(()),
    );
}

/// Requests the window-setting controls delivered to their owner.
fn activations(root: &Path) -> usize {
    fs::read(root.join("window-setting-activations")).map_or(0, |log| log.len())
}

struct Switch {
    state: ToggleState,
    enabled: bool,
    description: String,
}

impl Switch {
    fn read(window: HWND) -> Self {
        with_named_element(window, SWITCH, |switch| unsafe {
            let toggle: IUIAutomationTogglePattern =
                switch.GetCurrentPatternAs(UIA_TogglePatternId).ok()?;
            let description = switch
                .GetCurrentPropertyValue(UIA_FullDescriptionPropertyId)
                .ok()?;
            Some(Self {
                state: toggle.CurrentToggleState().ok()?,
                enabled: switch.CurrentIsEnabled().ok()?.as_bool(),
                description: BSTR::try_from(&description).ok()?.to_string(),
            })
        })
    }
}

pub(super) fn focused(window: HWND, label: &str) -> bool {
    with_named_element(window, label, |element| unsafe {
        element
            .CurrentHasKeyboardFocus()
            .ok()
            .map(|focus| focus.as_bool())
    })
}

/// Reads the name and live setting of the Settings page's one status
/// region. The page's heading shares its name and has none.
fn with_status<T>(window: HWND, mut check: impl FnMut(String, LiveSetting) -> Option<T>) -> T {
    with_named_element(window, "Settings", |page| unsafe {
        let statuses = page
            .FindAll(TreeScope_Descendants, &status_condition())
            .ok()?;
        let count = statuses.Length().ok()?;
        assert!(count <= 1, "{count} status regions");
        if count == 0 {
            return None;
        }
        let status: IUIAutomationElement = statuses.GetElement(0).ok()?;
        let live = status
            .GetCurrentPropertyValue(UIA_LiveSettingPropertyId)
            .ok()?;
        check(
            status.CurrentName().ok()?.to_string(),
            LiveSetting(i32::try_from(&live).ok()?),
        )
    })
}

/// Posts a left click at the centre of a named control, in client coordinates.
pub(super) fn click(window: HWND, label: &str) {
    // SAFETY: Both UI Automation and the conversion below use physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let point = with_named_element(window, label, |element| centre(&element));
    click_at(window, point);
}

/// Posts a left click at the centre of the control named `label` rather than
/// its preference row, which has the same name.
fn click_button(window: HWND, label: &str) {
    // SAFETY: Both UI Automation and the conversion below use physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let point = with_named_element(window, label, |element| unsafe {
        (element.CurrentControlType().ok()? == UIA_ButtonControlTypeId).then(|| centre(&element))?
    });
    click_at(window, point);
}

fn centre(element: &IUIAutomationElement) -> Option<POINT> {
    // SAFETY: Reads a property of an element of the test's window.
    let bounds = unsafe { element.CurrentBoundingRectangle() }.ok()?;
    Some(POINT {
        x: (bounds.left + bounds.right) / 2,
        y: (bounds.top + bounds.bottom) / 2,
    })
}

fn click_at(window: HWND, mut point: POINT) {
    // SAFETY: Converts physical screen coordinates into the client area of
    // this test's own window and posts an ordinary pointer press there.
    unsafe {
        assert_ne!(ScreenToClient(window, &mut point), 0);
        let position = ((point.y as u32 & 0xffff) << 16 | (point.x as u32 & 0xffff)) as isize;
        assert_ne!(
            PostMessageW(window, WM_LBUTTONDOWN, MK_LBUTTON, position),
            0
        );
        assert_ne!(PostMessageW(window, WM_LBUTTONUP, 0, position), 0);
    }
}

fn name(label: &str) -> IUIAutomationCondition {
    condition(UIA_NamePropertyId, VARIANT::from(BSTR::from(label)))
}

/// The control named `label`, not the preference row named after it.
fn button(label: &str) -> IUIAutomationCondition {
    // SAFETY: Called inside with_named_element, which holds this thread's
    // COM apartment for the lifetime of the condition.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        automation
            .CreateAndCondition(
                &name(label),
                &condition(
                    UIA_ControlTypePropertyId,
                    VARIANT::from(UIA_ButtonControlTypeId.0),
                ),
            )
            .unwrap()
    }
}

fn status_condition() -> IUIAutomationCondition {
    condition(
        UIA_ControlTypePropertyId,
        VARIANT::from(UIA_StatusBarControlTypeId.0),
    )
}

fn condition(property: UIA_PROPERTY_ID, value: VARIANT) -> IUIAutomationCondition {
    // SAFETY: Called inside with_named_element, which holds this thread's
    // COM apartment for the lifetime of the condition.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        automation
            .CreatePropertyCondition(property, &value)
            .unwrap()
    }
}

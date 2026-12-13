use std::{cell::Cell, io, mem::size_of, ptr::null_mut, rc::Rc};

use archeion::native_window::hwnd;
use domain::preferences::WindowPlacement;
use gpui::Window;
use windows::{Foundation::TypedEventHandler, UI::ViewManagement::UISettings};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{
        GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
        MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromRect, MonitorFromWindow,
    },
    UI::{
        HiDpi::{
            AdjustWindowRectExForDpi, AreDpiAwarenessContextsEqual,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow,
            GetThreadDpiAwarenessContext, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const APPLY_GEOMETRY: u32 = WM_APP + 1;
const RECOVER_GEOMETRY: u32 = WM_APP + 2;
const SUBCLASS_ID: usize = 1;

pub(crate) fn configure_dpi() -> io::Result<()> {
    let context = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2;
    // SAFETY: Normal startup calls this before GPUI or any HWND exists.
    if unsafe { SetProcessDpiAwarenessContext(context) } != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // A manifested build may already have configured this process.
    if unsafe { AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), context) } != 0 {
        Ok(())
    } else {
        Err(error)
    }
}

pub(crate) struct Geometry {
    main: bool,
    initial: Cell<Option<WindowPlacement>>,
    fallback: Cell<Option<WindowPlacement>>,
    recover_on_restore: Cell<bool>,
    appearance_changes: async_channel::Sender<()>,
    destroyed: async_channel::Sender<()>,
}

impl Geometry {
    /// Takes over the native frame of `window`, which GPUI created without
    /// its visible caption: the shared title bar draws the caption instead.
    /// A window that is not `maximizable` loses the native capability, so
    /// double-clicking its caption, Win+Up, snapping to the top edge and the
    /// system menu cannot maximize it either.
    pub(crate) fn install(
        window: &Window,
        main: bool,
        maximizable: bool,
        saved: Option<WindowPlacement>,
        appearance_changes: async_channel::Sender<()>,
        destroyed: async_channel::Sender<()>,
    ) -> io::Result<Rc<Self>> {
        let hwnd = hwnd(window)?;
        let geometry = Rc::new(Self {
            main,
            initial: Cell::new(saved),
            fallback: Cell::new(None),
            recover_on_restore: Cell::new(false),
            appearance_changes,
            destroyed,
        });
        let reference = Rc::into_raw(Rc::clone(&geometry));
        // SAFETY: GPUI owns the HWND on this thread. The subclass owns one Rc
        // until WM_NCDESTROY and keeps a local reference across reentrant calls.
        if unsafe { SetWindowSubclass(hwnd, Some(subclass), SUBCLASS_ID, reference as usize) } == 0
        {
            // SAFETY: Registration failed, so Windows does not own this reference.
            drop(unsafe { Rc::from_raw(reference) });
            return Err(io::Error::last_os_error());
        }
        // GPUI's Normal window has a system menu and resize border but omits
        // WS_CAPTION. With it, Windows animates minimize and maximize as for
        // any captioned window; GPUI still removes the caption's non-client
        // area, so nothing native is drawn above the client area.
        // SAFETY: The HWND is live, and these calls retain the other styles.
        unsafe {
            let mut style = GetWindowLongW(hwnd, GWL_STYLE) as u32 | WS_CAPTION;
            if !maximizable {
                style &= !WS_MAXIMIZEBOX;
            }
            if SetWindowLongW(hwnd, GWL_STYLE, style as i32) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        post(hwnd, APPLY_GEOMETRY)?;
        Ok(geometry)
    }

    pub(crate) fn changed_placement(&self, window: &Window) -> io::Result<Option<WindowPlacement>> {
        let placement = capture(hwnd(window)?)?;
        Ok((Some(placement) != self.fallback.get()).then_some(placement))
    }

    pub(crate) fn reset(window: &Window) -> io::Result<()> {
        post(hwnd(window)?, APPLY_GEOMETRY)
    }

    pub(crate) fn request_close(window: &Window) -> io::Result<()> {
        post(hwnd(window)?, WM_CLOSE)
    }

    /// Runs a window-menu command, such as `SC_MINIMIZE`, as the system menu
    /// would, with the frame's own capabilities and close handling.
    pub(crate) fn system_command(window: &Window, command: u32) -> io::Result<()> {
        // SAFETY: The message takes the command by value and targets this window.
        if unsafe { PostMessageW(hwnd(window)?, WM_SYSCOMMAND, command as WPARAM, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub(crate) struct TextScale {
    settings: UISettings,
    token: i64,
}

impl TextScale {
    pub(crate) fn observe() -> windows::core::Result<(Self, async_channel::Receiver<()>)> {
        let settings = UISettings::new()?;
        let (changed, changes) = async_channel::bounded(1);
        let token = settings.TextScaleFactorChanged(&TypedEventHandler::new(move |_, _| {
            let _ = changed.try_send(());
            Ok(())
        }))?;
        Ok((Self { settings, token }, changes))
    }

    pub(crate) fn factor(&self) -> f32 {
        match self.settings.TextScaleFactor() {
            Ok(factor) if factor.is_finite() && factor > 0.0 => factor as f32,
            Ok(_) => 1.0,
            Err(error) => {
                eprintln!("Could not read Windows text size: {error}");
                1.0
            }
        }
    }
}

impl Drop for TextScale {
    fn drop(&mut self) {
        if let Err(error) = self.settings.RemoveTextScaleFactorChanged(self.token) {
            eprintln!("Could not remove Windows text-size listener: {error}");
        }
    }
}

fn post(hwnd: HWND, message: u32) -> io::Result<()> {
    // SAFETY: Message takes no borrowed data and targets this window.
    if unsafe { PostMessageW(hwnd, message, 0, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let reference = data as *const Geometry;
    // SAFETY: Successful registration holds a reference. Acquire one for this
    // dispatch since a native default handler can also destroy the window.
    let geometry = unsafe {
        Rc::increment_strong_count(reference);
        Rc::from_raw(reference)
    };
    match message {
        WM_NCDESTROY => {
            // SAFETY: Release exactly the reference installed for this callback.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(subclass), id);
                drop(Rc::from_raw(reference));
            }
            // SAFETY: Finish native teardown before waking the host's quit check.
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            geometry.destroyed.close();
            return result;
        }
        WM_GETMINMAXINFO if geometry.main => {
            if let Some(display) = window_monitor(hwnd, MONITOR_DEFAULTTONEAREST) {
                let (width, height) = display.minimum();
                // SAFETY: Let the platform populate its other limits first.
                let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
                // SAFETY: WM_GETMINMAXINFO supplies a writable MINMAXINFO.
                let limits = unsafe { &mut *(lparam as *mut MINMAXINFO) };
                limits.ptMinTrackSize.x = width;
                limits.ptMinTrackSize.y = height;
                return result;
            }
        }
        WM_DPICHANGED => {
            // SAFETY: Let GPUI and Windows process the OS-provided DPI and suggested bounds first.
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            sync_maximized_client_size(hwnd);
            log_error(post(hwnd, RECOVER_GEOMETRY));
            return result;
        }
        WM_DISPLAYCHANGE => {
            log_error(post(hwnd, RECOVER_GEOMETRY));
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            let _ = geometry.appearance_changes.try_send(());
            if message == WM_SETTINGCHANGE && wparam == SPI_SETWORKAREA as WPARAM {
                log_error(post(hwnd, RECOVER_GEOMETRY));
            }
        }
        WM_SIZE
            if wparam == SIZE_RESTORED as WPARAM && geometry.recover_on_restore.replace(false) =>
        {
            log_error(post(hwnd, RECOVER_GEOMETRY));
        }
        APPLY_GEOMETRY => {
            log_error(apply_geometry(hwnd, &geometry));
            return 0;
        }
        RECOVER_GEOMETRY => {
            log_error(recover_geometry(hwnd, &geometry));
            return 0;
        }
        _ => {}
    }
    // SAFETY: Continue processing the original native message.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn sync_maximized_client_size(hwnd: HWND) {
    let mut client = RECT::default();
    // Pinned GPUI publishes the outer work-area size after processing the
    // native WM_SIZE in its maximized DPI handler. Restore the actual client
    // size using the normal resize route before GPUI paints again.
    // SAFETY: The handle is borrowed from the DPI callback. GetClientRect
    // writes to caller-owned memory and reports an origin of (0, 0).
    if unsafe { IsZoomed(hwnd) == 0 || GetClientRect(hwnd, &mut client) == 0 } {
        return;
    }
    if let (Ok(width), Ok(height)) = (u16::try_from(client.right), u16::try_from(client.bottom)) {
        let size = (u32::from(height) << 16) | u32::from(width);
        // SAFETY: WM_SIZE carries the reported dimensions by value.
        unsafe { SendMessageW(hwnd, WM_SIZE, SIZE_MAXIMIZED as WPARAM, size as LPARAM) };
    }
}

fn log_error(result: io::Result<()>) {
    if let Err(error) = result {
        eprintln!("Archeion window geometry: {error}");
    }
}

#[derive(Clone, Copy)]
struct Monitor {
    screen: RECT,
    work: RECT,
    dpi: u32,
}

fn monitor(handle: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut dpi_y) = (96, 96);
    // SAFETY: The APIs initialize caller-owned outputs for a monitor handle.
    unsafe {
        if GetMonitorInfoW(handle, &mut info) == 0 {
            return None;
        }
        if GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) < 0 {
            dpi = 96;
        }
    }
    (info.rcWork.left < info.rcWork.right && info.rcWork.top < info.rcWork.bottom).then_some(
        Monitor {
            screen: info.rcMonitor,
            work: info.rcWork,
            dpi,
        },
    )
}

fn window_monitor(hwnd: HWND, fallback: u32) -> Option<Monitor> {
    // SAFETY: Query only. The fallback behavior is selected by the caller.
    monitor(unsafe { MonitorFromWindow(hwnd, fallback) })
}

fn rect_monitor(bounds: &RECT, fallback: u32) -> Option<Monitor> {
    // SAFETY: Windows reads the supplied rectangle for this call.
    monitor(unsafe { MonitorFromRect(bounds, fallback) })
}

const MAIN_STYLE: u32 = WS_OVERLAPPEDWINDOW;

impl Monitor {
    /// The outer size of a window whose client area is `width` by `height`
    /// logical pixels.
    fn outer_size(self, width: i32, height: i32) -> (i32, i32) {
        outer_size(width, height, self.dpi)
    }

    fn minimum(self) -> (i32, i32) {
        let (width, height) = self.outer_size(900, 600);
        (
            width.min(self.work.right - self.work.left),
            height.min(self.work.bottom - self.work.top),
        )
    }

    fn default_main(self) -> WindowPlacement {
        let (width, height) = self.outer_size(1280, 800);
        self.center(width as u32, height as u32, true)
    }

    fn center(self, width: u32, height: u32, main: bool) -> WindowPlacement {
        let mut bounds = self.fit(
            WindowPlacement {
                x: self.work.left,
                y: self.work.top,
                width,
                height,
                maximized: false,
            },
            main,
        );
        bounds.x += (self.work.right - self.work.left - bounds.width as i32) / 2;
        bounds.y += (self.work.bottom - self.work.top - bounds.height as i32) / 2;
        bounds
    }

    fn fit(self, placement: WindowPlacement, main: bool) -> WindowPlacement {
        let (min_width, min_height) = if main { self.minimum() } else { (1, 1) };
        let width = i64::from(placement.width).clamp(
            i64::from(min_width),
            i64::from(self.work.right - self.work.left),
        ) as i32;
        let height = i64::from(placement.height).clamp(
            i64::from(min_height),
            i64::from(self.work.bottom - self.work.top),
        ) as i32;
        WindowPlacement {
            x: placement.x.clamp(self.work.left, self.work.right - width),
            y: placement.y.clamp(self.work.top, self.work.bottom - height),
            width: width as u32,
            height: height as u32,
            maximized: placement.maximized,
        }
    }

    fn caption_reachable(self, bounds: RECT) -> bool {
        let width = self.work.right.min(bounds.right) - self.work.left.max(bounds.left);
        // A maximized/snapped frame can have invisible resize margins.
        let frame = (12 * self.dpi as i32) / 96;
        width >= (96 * self.dpi as i32) / 96
            && bounds.top >= self.work.top - frame
            && bounds.top + frame < self.work.bottom
    }

    fn usable(self, bounds: RECT) -> bool {
        self.caption_reachable(bounds)
            && bounds.right - bounds.left <= self.work.right - self.work.left
            && bounds.bottom - bounds.top <= self.work.bottom - self.work.top
    }
}

/// The outer size of a window with a `width` by `height` logical client
/// area at `dpi`. The client area reaches the frame's top edge, where the
/// shared title bar replaces the native caption; the other edges keep the
/// native resize border.
pub(crate) fn outer_size(width: i32, height: i32, dpi: u32) -> (i32, i32) {
    let scale = |value| (value * dpi as i32 + 48) / 96;
    let mut rect = RECT {
        right: scale(width),
        bottom: scale(height),
        ..Default::default()
    };
    // SAFETY: The rectangle is writable. The standard frame has no menu bar.
    unsafe { AdjustWindowRectExForDpi(&mut rect, MAIN_STYLE, 0, WS_EX_APPWINDOW, dpi) };
    (rect.right - rect.left, rect.bottom)
}

fn rect(bounds: WindowPlacement) -> RECT {
    RECT {
        left: bounds.x,
        top: bounds.y,
        right: bounds.x.saturating_add_unsigned(bounds.width),
        bottom: bounds.y.saturating_add_unsigned(bounds.height),
    }
}

fn capture(hwnd: HWND) -> io::Result<WindowPlacement> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: GetWindowPlacement writes through the initialized structure.
    if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let minimized = unsafe { IsIconic(hwnd) } != 0;
    let maximized = unsafe { IsZoomed(hwnd) } != 0
        || (minimized && placement.flags & WPF_RESTORETOMAXIMIZED != 0);
    if !minimized && !maximized {
        return from_rect(window_rect(hwnd)?, false);
    }
    let display = window_monitor(hwnd, MONITOR_DEFAULTTONEAREST)
        .ok_or_else(|| io::Error::other("No monitor for the window"))?;
    from_rect(
        normal_screen_rect(placement.rcNormalPosition, display),
        maximized,
    )
}

fn normal_screen_rect(mut bounds: RECT, display: Monitor) -> RECT {
    // WINDOWPLACEMENT uses workspace coordinates for ordinary top-level HWNDs.
    let x = display.work.left - display.screen.left;
    let y = display.work.top - display.screen.top;
    bounds.left += x;
    bounds.right += x;
    bounds.top += y;
    bounds.bottom += y;
    bounds
}

fn window_rect(hwnd: HWND) -> io::Result<RECT> {
    let mut bounds = RECT::default();
    // SAFETY: Windows writes the current outer rectangle to caller-owned memory.
    if unsafe { GetWindowRect(hwnd, &mut bounds) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(bounds)
}

fn from_rect(bounds: RECT, maximized: bool) -> io::Result<WindowPlacement> {
    let width = bounds.right.saturating_sub(bounds.left);
    let height = bounds.bottom.saturating_sub(bounds.top);
    if width <= 0 || height <= 0 {
        return Err(io::Error::other("Empty window bounds"));
    }
    Ok(WindowPlacement {
        x: bounds.left,
        y: bounds.top,
        width: width as u32,
        height: height as u32,
        maximized,
    })
}

fn move_window(hwnd: HWND, target: WindowPlacement, restore: bool) -> io::Result<()> {
    // SAFETY: Operate on the current thread's live HWND using physical pixels.
    unsafe {
        if restore && (IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0) {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        // Crossing DPI contexts can apply a nested WM_DPICHANGED suggested
        // rectangle. Reapply the fitted physical rectangle once at the new DPI.
        let dpi = GetDpiForWindow(hwnd);
        let position = || {
            SetWindowPos(
                hwnd,
                null_mut(),
                target.x,
                target.y,
                target.width as i32,
                target.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
        };
        if position() == 0 || (dpi != GetDpiForWindow(hwnd) && position() == 0) {
            return Err(io::Error::last_os_error());
        }
        if target.maximized {
            ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
    Ok(())
}

fn apply_geometry(hwnd: HWND, geometry: &Geometry) -> io::Result<()> {
    if !geometry.main {
        let display = window_monitor(hwnd, MONITOR_DEFAULTTONEAREST)
            .ok_or_else(|| io::Error::other("No work area for the window"))?;
        let placement = from_rect(window_rect(hwnd)?, false)?;
        return move_window(
            hwnd,
            display.center(placement.width, placement.height, false),
            false,
        );
    }
    let saved = geometry.initial.take();
    let target = saved
        .and_then(|bounds| {
            rect_monitor(&rect(bounds), MONITOR_DEFAULTTONULL)
                .map(|monitor| monitor.fit(bounds, true))
        })
        .or_else(|| window_monitor(hwnd, MONITOR_DEFAULTTOPRIMARY).map(Monitor::default_main))
        .ok_or_else(|| io::Error::other("No work area for the main window"))?;
    move_window(hwnd, target, true)?;
    geometry
        .fallback
        .set(if saved.is_some_and(|saved| saved != target) {
            Some(capture(hwnd)?)
        } else {
            None
        });
    Ok(())
}

fn recover_geometry(hwnd: HWND, geometry: &Geometry) -> io::Result<()> {
    // SAFETY: Inspect the show state of the callback's live window.
    if unsafe { IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 } {
        geometry.recover_on_restore.set(true);
        return Ok(());
    }
    let bounds = window_rect(hwnd)?;
    let intersecting = rect_monitor(&bounds, MONITOR_DEFAULTTONULL);
    if intersecting.is_some_and(|monitor| monitor.usable(bounds)) {
        return Ok(());
    }
    if let Some(display) = intersecting.or_else(|| rect_monitor(&bounds, MONITOR_DEFAULTTONEAREST))
    {
        let placement = from_rect(bounds, false)?;
        move_window(hwnd, display.fit(placement, geometry.main), false)?;
        if geometry.main {
            geometry.fallback.set(Some(capture(hwnd)?));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor_with_taskbar() -> Monitor {
        Monitor {
            screen: RECT {
                left: -1920,
                top: 0,
                right: 0,
                bottom: 1080,
            },
            work: RECT {
                left: -1860,
                top: 30,
                right: 0,
                bottom: 1080,
            },
            dpi: 144,
        }
    }

    #[test]
    fn maximized_restore_bounds_use_screen_coordinates_even_with_taskbar_offsets() {
        let normal = RECT {
            left: -1800,
            top: 40,
            right: -350,
            bottom: 980,
        };
        assert_eq!(
            from_rect(normal_screen_rect(normal, monitor_with_taskbar()), true).unwrap(),
            WindowPlacement {
                x: -1740,
                y: 70,
                width: 1450,
                height: 940,
                maximized: true
            },
        );
    }

    #[test]
    fn constrains_placement_to_negative_work_area_and_keeps_maximized_state() {
        let display = monitor_with_taskbar();
        let saved = WindowPlacement {
            x: -1950,
            y: -300,
            width: 2400,
            height: 1600,
            maximized: true,
        };
        assert_eq!(
            display.fit(saved, true),
            WindowPlacement {
                x: -1860,
                y: 30,
                width: 1860,
                height: 1050,
                maximized: true
            },
        );
        assert!(!display.caption_reachable(rect(saved)));
    }

    #[test]
    fn reference_sizes_follow_display_scaling_within_the_work_area() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work = RECT {
            bottom: 1040,
            ..screen
        };
        for dpi in [96, 120, 144] {
            let display = Monitor { screen, work, dpi };
            let physical = |logical: i32| logical * dpi as i32 / 96;
            let (width, height) = display.minimum();
            // The 900x600 logical client plus the native frame, unless the
            // work area is smaller.
            assert!(width >= physical(900).min(1920), "{dpi} DPI minimum width");
            assert!(
                height >= physical(600).min(1040),
                "{dpi} DPI minimum height"
            );
            assert!(
                width <= 1920 && height <= 1040,
                "{dpi} DPI minimum exceeds the work area"
            );
            let initial = display.default_main();
            assert!(
                display.usable(rect(initial)),
                "{dpi} DPI initial bounds {initial:?}"
            );
            assert!(initial.width >= width as u32 && initial.height >= height as u32);
            assert!(!initial.maximized);
        }
    }

    #[test]
    fn shrinking_work_area_requires_recovery_even_with_a_reachable_caption() {
        let display = monitor_with_taskbar();
        let bounds = WindowPlacement {
            x: -1840,
            y: 50,
            width: 1600,
            height: 1200,
            maximized: false,
        };
        assert!(display.caption_reachable(rect(bounds)));
        assert!(!display.usable(rect(bounds)));
        let fitted = display.fit(bounds, true);
        assert_eq!((fitted.x, fitted.y, fitted.height), (-1840, 30, 1050));
        assert!(display.usable(rect(fitted)));
    }
}

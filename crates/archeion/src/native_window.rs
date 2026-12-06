//! Native window handles shared by host services.

use std::{io, mem::size_of};

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
};

pub fn hwnd(window: &Window) -> io::Result<HWND> {
    let native = HasWindowHandle::window_handle(window)
        .map_err(|error| io::Error::other(error.to_string()))?;
    match native.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get() as HWND),
        _ => Err(io::Error::other("Expected a Windows window handle")),
    }
}

/// Draw the system caption and frame in their dark or light variant.
pub fn set_dark_frame(window: &Window, dark: bool) -> io::Result<()> {
    let hwnd = hwnd(window)?;
    let value = i32::from(dark);
    // SAFETY: `hwnd` belongs to the live window and the attribute takes a BOOL.
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&value as *const i32).cast(),
            size_of::<i32>() as u32,
        )
    };
    if result < 0 {
        return Err(io::Error::from_raw_os_error(result));
    }
    Ok(())
}

use std::{io, mem::size_of};

use domain::theme::{Color, ContrastColors, SystemTheme};
use gpui::{App, Global, Task};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_sys::Win32::{
    Graphics::Gdi::{
        COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_WINDOW,
        COLOR_WINDOWTEXT, GetSysColor,
    },
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW},
    },
};

/// Current Windows inputs for the application appearance owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemAppearance {
    pub dark: bool,
    /// The system colors while a Windows contrast theme is active.
    pub contrast: Option<ContrastColors>,
    pub reduced_motion: bool,
}

impl Global for SystemAppearance {}

/// Reads the current Windows appearance. The host supplies the reader so
/// isolated tests can substitute controlled values for the user's settings.
pub type Read = fn() -> io::Result<SystemAppearance>;

impl SystemAppearance {
    /// Keep the task for the host lifetime and forward native settings
    /// notifications from live windows through the returned bounded sender.
    /// `notified` runs after each notification, whether or not a value changed.
    pub fn observe(
        read: Read,
        notified: fn(&mut App),
        cx: &mut App,
    ) -> (Task<()>, async_channel::Sender<()>) {
        let (dirty, changes) = async_channel::bounded(1);
        let task = cx.spawn(async move |cx| {
            while changes.recv().await.is_ok() {
                cx.update(|cx| {
                    Self::refresh(read, cx);
                    notified(cx);
                });
            }
        });
        (task, dirty)
    }

    /// Sample after the native listener attaches. A process without a window
    /// does not receive the settings broadcasts.
    pub fn refresh(read: Read, cx: &mut App) {
        match read() {
            Ok(next) if cx.try_global::<Self>() != Some(&next) => cx.set_global(next),
            Ok(_) => {}
            Err(error) => eprintln!("Could not read Windows appearance: {error}"),
        }
    }

    pub fn theme(self) -> SystemTheme {
        SystemTheme {
            dark: self.dark,
            contrast: self.contrast,
        }
    }

    pub fn read() -> io::Result<Self> {
        read()
    }
}

/// The current system colors used by a Windows contrast theme.
pub fn contrast_colors() -> ContrastColors {
    let color = |index| {
        // SAFETY: GetSysColor takes a system color index and has no other inputs.
        let [red, green, blue, _] = unsafe { GetSysColor(index) }.to_le_bytes();
        Color::opaque(u32::from_be_bytes([0, red, green, blue]))
    };
    ContrastColors {
        window: color(COLOR_WINDOW),
        window_text: color(COLOR_WINDOWTEXT),
        highlight: color(COLOR_HIGHLIGHT),
        highlight_text: color(COLOR_HIGHLIGHTTEXT),
        hot_light: color(COLOR_HOTLIGHT),
        gray_text: color(COLOR_GRAYTEXT),
    }
}

fn read() -> io::Result<SystemAppearance> {
    let ui = UISettings::new()?;
    let background = ui.GetColorValue(UIColorType::Background)?;
    let [red, green, blue] = [background.R, background.G, background.B].map(u32::from);
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: SPI_GETHIGHCONTRAST expects a writable, initialized HIGHCONTRASTW.
    if unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&mut contrast as *mut HIGHCONTRASTW).cast(),
            0,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(SystemAppearance {
        dark: 2 * red + 5 * green + blue <= 8 * 128,
        contrast: (contrast.dwFlags & HCF_HIGHCONTRASTON != 0).then(contrast_colors),
        reduced_motion: !ui.AnimationsEnabled()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_exposes_all_three_native_appearance_settings() {
        read().unwrap();
    }
}

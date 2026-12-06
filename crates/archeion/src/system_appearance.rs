use std::{io, mem::size_of};

use gpui::{App, Global, Task};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_sys::Win32::UI::{
    Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
    WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW},
};

/// Current Windows inputs for the application appearance owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemAppearance {
    pub dark: bool,
    pub high_contrast: bool,
    pub reduced_motion: bool,
}

impl Global for SystemAppearance {}

impl SystemAppearance {
    /// Keep the task for the host lifetime and forward native settings
    /// notifications from live windows through the returned bounded sender.
    pub fn observe(cx: &mut App) -> (Task<()>, async_channel::Sender<()>) {
        let (dirty, changes) = async_channel::bounded(1);
        let task = cx.spawn(async move |cx| {
            while changes.recv().await.is_ok() {
                cx.update(Self::refresh);
            }
        });
        (task, dirty)
    }

    /// Sample after the native listener attaches. A process without a window
    /// does not receive the settings broadcasts.
    pub fn refresh(cx: &mut App) {
        match read() {
            Ok(next) if cx.try_global::<Self>() != Some(&next) => cx.set_global(next),
            Ok(_) => {}
            Err(error) => eprintln!("Could not read Windows appearance: {error}"),
        }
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
        high_contrast: contrast.dwFlags & HCF_HIGHCONTRASTON != 0,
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

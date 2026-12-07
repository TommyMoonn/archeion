//! Font roles across bundled and installed families (THM-002, THM-003,
//! TYP-003–TYP-006, TYP-012, TYP-018).
//!
//! A saved installed family that is not installed keeps its saved value; its
//! role shows the role default, and the shown font says that the saved family
//! is unavailable.

use domain::preferences::{DisplayFont, EffectiveAppFont, InterfaceFont, Preferences, ReaderFont};
use gpui::SharedString;
use windows::{
    Win32::{
        Globalization::GetUserDefaultLocaleName,
        Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory},
    },
    core::{HSTRING, w},
};

/// Installed-family orders from the Tauri app's font stacks for Windows. Each
/// role uses the first installed family, then its bundled last resort.
const MONOSPACE: [&str; 5] = [
    "Cascadia Mono",
    "Segoe UI Mono",
    "Consolas",
    "Liberation Mono",
    "Courier New",
];
const BOOK_SERIF: [&str; 4] = [
    "Iowan Old Style",
    "Palatino Linotype",
    "Palatino",
    "Georgia",
];
const CLEAN_SANS: [&str; 2] = ["Segoe UI", "Arial"];
/// GPUI's name for the Windows interface font.
const SYSTEM_INTERFACE: &str = ".SystemUIFont";

/// The family a role shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownFont {
    pub family: SharedString,
    /// The saved installed family is not installed in this session, so
    /// `family` is the role default.
    pub unavailable: bool,
}

/// The application font roles (TYP-002, TYP-004).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppFonts {
    pub interface: ShownFont,
    pub display: ShownFont,
    pub monospace: SharedString,
}

impl AppFonts {
    /// `installed` tells whether Windows has a family; production passes
    /// [`installed`].
    pub fn resolve(saved: &Preferences, installed: impl Fn(&str) -> bool) -> Self {
        let (interface, display) = saved.effective_app_fonts(&installed);
        let shown = |font: EffectiveAppFont, saved_installed: bool| {
            let (family, unavailable) = match font {
                EffectiveAppFont::InterVariable => (ui::INTER_VARIABLE.into(), saved_installed),
                EffectiveAppFont::SourceSerif4 => (ui::SOURCE_SERIF_4.into(), saved_installed),
                EffectiveAppFont::Installed(family) => (family.to_owned().into(), false),
            };
            ShownFont {
                family,
                unavailable,
            }
        };
        Self {
            interface: shown(
                interface,
                matches!(saved.interface_font, InterfaceFont::Installed(_)),
            ),
            display: shown(
                display,
                matches!(saved.display_font, DisplayFont::Installed(_)),
            ),
            monospace: first(&MONOSPACE, &installed)
                .unwrap_or(ui::INTER_VARIABLE)
                .into(),
        }
    }
}

/// The family for publication text, independent of the application fonts
/// (RDR-010, ARDR-014). A missing installed family shows Book serif.
pub fn reader_font(saved: &Preferences, installed: impl Fn(&str) -> bool) -> ShownFont {
    let font = saved.effective_reader_font(&installed);
    let family = match font {
        ReaderFont::BookSerif => first(&BOOK_SERIF, &installed)
            .unwrap_or(ui::LITERATA)
            .into(),
        ReaderFont::CleanSans => first(&CLEAN_SANS, &installed)
            .unwrap_or(ui::ATKINSON_HYPERLEGIBLE)
            .into(),
        ReaderFont::System => SYSTEM_INTERFACE.into(),
        ReaderFont::Literata => ui::LITERATA.into(),
        ReaderFont::AtkinsonHyperlegible => ui::ATKINSON_HYPERLEGIBLE.into(),
        ReaderFont::Installed(family) => family.clone().into(),
    };
    ShownFont {
        family,
        unavailable: matches!(saved.reader_font, ReaderFont::Installed(_))
            && !matches!(font, ReaderFont::Installed(_)),
    }
}

fn first(order: &[&'static str], installed: impl Fn(&str) -> bool) -> Option<&'static str> {
    order.iter().copied().find(|family| installed(family))
}

/// Whether Windows has `family` installed, ignoring case. Availability is
/// fixed for the session: the system collection is the one the text system
/// loaded, so a family installed later is used after a restart (THM-003).
/// Bundled fonts are not installed families.
pub fn installed(family: &str) -> bool {
    // SAFETY: The interfaces are used only within this call. HSTRING is a
    // NUL-terminated copy of `family`.
    let found = unsafe {
        DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED).and_then(|factory| {
            let mut collection = None;
            factory.GetSystemFontCollection(&mut collection, false)?;
            let collection = collection.ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
            })?;
            let (mut index, mut exists) = (0, false.into());
            collection.FindFamilyName(&HSTRING::from(family), &mut index, &mut exists)?;
            Ok(exists.as_bool())
        })
    };
    found.unwrap_or_else(|error| {
        eprintln!("Could not look up the installed font {family:?}: {error}");
        false
    })
}

/// Enumerate installed families for a font picker; call on a worker. Bundled
/// fonts use their own registration and do not enter this catalog.
pub fn families() -> windows::core::Result<Vec<String>> {
    // SAFETY: The interfaces stay on this worker. Locale and name buffers
    // include the terminating NUL required by DirectWrite.
    let names = unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut collection = None;
        factory.GetSystemFontCollection(&mut collection, true)?;
        let collection = collection.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        let mut locale = [0u16; 85];
        let has_locale = GetUserDefaultLocaleName(&mut locale) > 0;
        let mut names = Vec::with_capacity(collection.GetFontFamilyCount() as usize);
        for index in 0..collection.GetFontFamilyCount() {
            let family = collection.GetFontFamily(index)?;
            if family.GetFontCount() == 0 {
                continue;
            }
            let localized = family.GetFamilyNames()?;
            if localized.GetCount() == 0 {
                continue;
            }
            let mut name_index = 0;
            let mut found = false.into();
            if has_locale {
                localized.FindLocaleName(
                    windows::core::PCWSTR(locale.as_ptr()),
                    &mut name_index,
                    &mut found,
                )?;
            }
            if !found.as_bool() {
                localized.FindLocaleName(w!("en-US"), &mut name_index, &mut found)?;
            }
            if !found.as_bool() {
                name_index = 0;
            }
            let length = localized.GetStringLength(name_index)? as usize;
            let mut buffer = vec![0; length + 1];
            localized.GetString(name_index, &mut buffer)?;
            names.push(String::from_utf16_lossy(&buffer[..length]));
        }
        names
    };
    Ok(normalize(names))
}

fn normalize(names: Vec<String>) -> Vec<String> {
    let mut names: Vec<_> = names
        .iter()
        .filter(|name| !name.chars().any(char::is_control))
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .map(|name| {
            let mixed_case =
                name.chars().any(char::is_uppercase) && name.chars().any(char::is_lowercase);
            (name.to_lowercase(), !mixed_case, name)
        })
        .collect();
    names.sort_unstable();
    names.dedup_by(|next, previous| next.0 == previous.0);
    names.into_iter().map(|(_, _, name)| name.into()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_and_malformed_labels_do_not_reach_the_picker() {
        let names = [
            "SEGOE UI",
            "segoe ui",
            " Segoe UI ",
            "Arial",
            " ",
            "Bad\0Name",
        ];
        assert_eq!(
            normalize(names.map(String::from).to_vec()),
            ["Arial", "Segoe UI"]
        );
    }

    /// A deterministic set of installed families.
    fn catalog(names: &'static [&'static str]) -> impl Fn(&str) -> bool + Copy {
        move |family| names.iter().any(|name| name.eq_ignore_ascii_case(family))
    }

    fn shown(family: &str, unavailable: bool) -> ShownFont {
        ShownFont {
            family: family.to_owned().into(),
            unavailable,
        }
    }

    #[test]
    fn without_installed_fonts_every_role_uses_a_bundled_family() {
        let none = catalog(&[]);
        let saved = Preferences::default();
        assert_eq!(
            AppFonts::resolve(&saved, none),
            AppFonts {
                interface: shown("Inter Variable Text", false),
                display: shown("Source Serif 4 Variable", false),
                monospace: "Inter Variable Text".into(),
            }
        );
        assert_eq!(reader_font(&saved, none), shown("Literata 12pt", false));
        let clean_sans = Preferences {
            reader_font: ReaderFont::CleanSans,
            ..Preferences::default()
        };
        assert_eq!(
            reader_font(&clean_sans, none),
            shown("Atkinson Hyperlegible", false)
        );
    }

    #[test]
    fn missing_saved_families_show_the_role_default_and_are_identifiable() {
        let installed = catalog(&["Georgia", "Consolas"]);
        let saved = Preferences {
            interface_font: InterfaceFont::Installed("Removed Sans".into()),
            display_font: DisplayFont::Installed("Removed Serif".into()),
            reader_font: ReaderFont::Installed("Removed Book".into()),
            ..Preferences::default()
        };
        let fonts = AppFonts::resolve(&saved, installed);
        assert_eq!(fonts.interface, shown("Inter Variable Text", true));
        assert_eq!(fonts.display, shown("Source Serif 4 Variable", true));
        assert_eq!(fonts.monospace, "Consolas");
        assert_eq!(reader_font(&saved, installed), shown("Georgia", true));

        // Display follows the shown Interface family; its own choice is
        // available.
        let follow = Preferences {
            display_font: DisplayFont::FollowInterface,
            ..saved
        };
        let fonts = AppFonts::resolve(&follow, installed);
        assert_eq!(fonts.display, shown("Inter Variable Text", false));
    }

    #[test]
    fn installed_families_match_without_case_and_roles_stay_independent() {
        let installed = catalog(&[
            "Arial",
            "Cascadia Mono",
            "Consolas",
            "Georgia",
            "Palatino Linotype",
            "Segoe UI",
            "Fira Sans",
        ]);
        let saved = Preferences {
            interface_font: InterfaceFont::Installed("fira sans".into()),
            display_font: DisplayFont::FollowInterface,
            ..Preferences::default()
        };
        assert_eq!(
            AppFonts::resolve(&saved, installed),
            AppFonts {
                interface: shown("fira sans", false),
                display: shown("fira sans", false),
                monospace: "Cascadia Mono".into(),
            }
        );
        // The application fonts do not change publication text (TYP-003).
        let reader = |font| {
            reader_font(
                &Preferences {
                    reader_font: font,
                    ..saved.clone()
                },
                installed,
            )
        };
        assert_eq!(
            reader(ReaderFont::BookSerif),
            shown("Palatino Linotype", false)
        );
        assert_eq!(reader(ReaderFont::CleanSans), shown("Segoe UI", false));
        assert_eq!(reader(ReaderFont::System), shown(".SystemUIFont", false));
        assert_eq!(reader(ReaderFont::Literata), shown("Literata 12pt", false));
        assert_eq!(
            reader(ReaderFont::AtkinsonHyperlegible),
            shown("Atkinson Hyperlegible", false)
        );
        assert_eq!(
            reader(ReaderFont::Installed("Fira Sans".into())),
            shown("Fira Sans", false)
        );
    }

    #[test]
    fn windows_reports_installed_families_without_case() {
        assert!(installed("georgia"));
        assert!(!installed("Archeion Removed Sans"));
    }

    #[test]
    fn windows_enumerates_the_installed_system_family() {
        let names = families().unwrap();
        assert!(
            names
                .iter()
                .any(|family| family.eq_ignore_ascii_case("Segoe UI"))
        );
    }
}

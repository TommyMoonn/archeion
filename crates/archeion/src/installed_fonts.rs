use windows::{
    Win32::{
        Globalization::GetUserDefaultLocaleName,
        Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory},
    },
    core::w,
};

/// Enumerate installed families on a worker. Bundled application fonts use
/// their own registration and do not enter this catalog.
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

use std::{ffi::OsString, io, os::windows::ffi::OsStringExt, path::PathBuf, ptr};

use windows_sys::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_RoamingAppData, KF_FLAG_DONT_VERIFY,
            SHGetKnownFolderPath,
        },
    },
    core::GUID,
};

pub use domain::archive_storage::{LEGACY_APPLICATION_ID, NATIVE_APPLICATION_ID};
pub use domain::preferences::Installation;
use domain::preferences::PreferencesStore;

/// Describes paths without opening or validating the filesystem destinations.
/// A storage opener must validate the actual targets before it writes.
#[derive(Debug)]
pub struct AppStoragePaths {
    pub durable: PathBuf,
    pub cache: PathBuf,
    pub logs: PathBuf,
    pub temporary: PathBuf,
}

impl AppStoragePaths {
    pub fn resolve(installation: Installation) -> io::Result<Self> {
        let native = known_folder(&FOLDERID_LocalAppData)?.join(installation.identity());
        Ok(Self {
            durable: native.join("data"),
            cache: native.join("cache"),
            logs: native.join("logs"),
            temporary: native.join("temp"),
        })
    }
}

/// Open preferences from the platform anchor, keeping path descriptions out of
/// the write authorization path.
pub fn open_preferences(installation: Installation) -> io::Result<PreferencesStore> {
    PreferencesStore::open(&known_folder(&FOLDERID_LocalAppData)?, installation)
}

/// Resolve the independent Tauri recovery source without opening it.
pub fn legacy_app_data() -> io::Result<PathBuf> {
    Ok(known_folder(&FOLDERID_RoamingAppData)?.join(LEGACY_APPLICATION_ID))
}

fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    let mut buffer = ptr::null_mut();
    // SAFETY: The API accepts a valid folder ID, a null current-user token
    // and a writable output pointer. It returns a CoTaskMem allocation.
    let status = unsafe {
        SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, ptr::null_mut(), &mut buffer)
    };
    let path = if status >= 0 && !buffer.is_null() {
        // SAFETY: On success the allocation contains a NUL-terminated UTF-16 path.
        let units = unsafe {
            std::slice::from_raw_parts(
                buffer,
                windows_sys::Win32::Globalization::lstrlenW(buffer) as usize,
            )
        };
        Some(PathBuf::from(OsString::from_wide(units)))
    } else {
        None
    };
    // SAFETY: The API permits freeing a null pointer and requires freeing its returned buffer.
    unsafe { CoTaskMemFree(buffer.cast()) };
    path.filter(|path| path.is_absolute()).ok_or_else(|| {
        io::Error::other(format!("Windows known folder unavailable ({status:#010x})"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn resolves_native_installation_paths_separately_from_tauri() {
        let installed = AppStoragePaths::resolve(Installation::Installed).unwrap();
        let development = AppStoragePaths::resolve(Installation::Development).unwrap();
        let local = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap());
        let roaming = PathBuf::from(env::var_os("APPDATA").unwrap());
        assert_eq!(installed.durable, local.join("com.archeion.native/data"));
        assert_eq!(installed.cache, local.join("com.archeion.native/cache"));
        assert_eq!(installed.logs, local.join("com.archeion.native/logs"));
        assert_eq!(installed.temporary, local.join("com.archeion.native/temp"));
        assert_eq!(
            legacy_app_data().unwrap(),
            roaming.join("com.archeion.desktop")
        );
        assert_eq!(
            development.durable,
            local.join("com.archeion.native.dev/data")
        );
        assert_eq!(
            development.temporary,
            local.join("com.archeion.native.dev/temp")
        );
    }
}

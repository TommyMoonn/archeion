//! The built executable carries the approved application icon (DSN-007,
//! AST-005). GPUI loads icon resource 1 from the running executable for every
//! window, so this inspects the real `archeion.exe`, not a test binary.
#![cfg(windows)]

use std::{fs, os::windows::ffi::OsStrExt, path::Path};

use windows_sys::Win32::{
    Foundation::FreeLibrary,
    System::LibraryLoader::{
        FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW,
        SizeofResource,
    },
    UI::WindowsAndMessaging::{DestroyIcon, IMAGE_ICON, LR_DEFAULTSIZE, LoadImageW, RT_GROUP_ICON},
};

#[test]
fn the_executable_embeds_every_size_of_the_approved_icon_as_resource_one() {
    let executable: Vec<u16> = Path::new(env!("CARGO_BIN_EXE_archeion"))
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let icon = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ui/assets/brand/archeion.ico"
    ))
    .unwrap();
    let sizes = u32::from(u16::from_le_bytes([icon[4], icon[5]]));
    // SAFETY: The path is NUL-terminated. A data-file module runs no code, and
    // every handle is released before the module.
    unsafe {
        let module = LoadLibraryExW(
            executable.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        );
        assert!(!module.is_null(), "the executable could not be inspected");
        // Resource identifiers are integers passed in place of names.
        let one = std::ptr::without_provenance::<u16>(1);
        let group = FindResourceW(module, one, RT_GROUP_ICON);
        assert!(!group.is_null(), "no icon resource 1");
        // An icon group is a 6-byte header and a 14-byte entry per image.
        assert_eq!(SizeofResource(module, group), 6 + 14 * sizes);
        let loaded = LoadImageW(module, one, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE);
        assert!(!loaded.is_null(), "Windows cannot load the window icon");
        DestroyIcon(loaded);
        FreeLibrary(module);
    }
}

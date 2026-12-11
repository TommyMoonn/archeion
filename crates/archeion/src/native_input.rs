use std::{
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        },
        UI::Shell::{
            FOLDERID_Documents, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
            FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
            FileOpenDialog, IFileOpenDialog, IShellItem, KF_FLAG_DEFAULT,
            SHCreateItemFromParsingName, SHGetKnownFolderItem, SIGDN_FILESYSPATH,
        },
    },
    core::{HRESULT, PCWSTR, w},
};

/// Shows the Windows folder picker for `owner` on its own thread. `None` is a
/// cancelled picker.
pub(super) async fn pick_folder(
    owner: isize,
    initial: Option<PathBuf>,
) -> io::Result<Option<PathBuf>> {
    let (sender, receiver) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("archeion-file-picker".into())
        .spawn(move || {
            let result = show_picker(HWND(owner as _), initial.as_deref());
            let _ = sender.try_send(result);
        })?;
    receiver
        .recv()
        .await
        .map_err(|_| io::Error::other("Windows picker stopped before returning a result"))?
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: The picker created one COM apartment on this same thread.
        unsafe { CoUninitialize() };
    }
}

fn show_picker(owner: HWND, initial: Option<&Path>) -> io::Result<Option<PathBuf>> {
    // SAFETY: The dedicated thread has no prior COM initialization.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let _apartment = Apartment;
    // SAFETY: The COM interfaces stay in this apartment. The host prevents
    // the exact owner HWND from closing until Show has returned.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(w!("Choose folder"))?;
        dialog.SetOptions(
            FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_FILEMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_NODEREFERENCELINKS
                | FOS_DONTADDTORECENT
                | FOS_PICKFOLDERS,
        )?;
        if let Ok(documents) =
            SHGetKnownFolderItem::<IShellItem>(&FOLDERID_Documents, KF_FLAG_DEFAULT, None)
        {
            dialog.SetDefaultFolder(&documents)?;
        }
        if let Some(initial) = initial {
            let name: Vec<_> = initial.as_os_str().encode_wide().chain([0]).collect();
            // A previously selected folder may have moved between requests.
            if let Ok(folder) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(name.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&folder);
            }
        }
        match dialog.Show(Some(owner)) {
            Ok(()) => {}
            Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        }
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let selected = PathBuf::from(OsString::from_wide(PCWSTR(path.0).as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(selected))
    }
}

use std::{
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
};

use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HANDLE, HGLOBAL, HWND},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize,
            },
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
                OpenClipboard, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::CF_UNICODETEXT,
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOLDERID_Documents, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST,
            FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS, FOS_PATHMUSTEXIST,
            FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, KF_FLAG_DEFAULT,
            SHCreateItemFromParsingName, SHGetKnownFolderItem, SIGDN_FILESYSPATH,
        },
    },
    core::{HRESULT, PCWSTR, w},
};

#[derive(Clone, Copy)]
pub(super) enum Picker {
    Epub,
    Folder,
}

pub(super) async fn pick(
    owner: isize,
    kind: Picker,
    initial: Option<PathBuf>,
) -> io::Result<Option<PathBuf>> {
    let (sender, receiver) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("archeion-file-picker".into())
        .spawn(move || {
            let result = show_picker(HWND(owner as _), kind, initial.as_deref());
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

fn show_picker(owner: HWND, kind: Picker, initial: Option<&Path>) -> io::Result<Option<PathBuf>> {
    // SAFETY: The dedicated thread has no prior COM initialization.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let _apartment = Apartment;
    // SAFETY: The COM interfaces stay in this apartment. The host prevents
    // the exact owner HWND from closing until Show has returned.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut options = FOS_FORCEFILESYSTEM
            | FOS_PATHMUSTEXIST
            | FOS_FILEMUSTEXIST
            | FOS_NOCHANGEDIR
            | FOS_NODEREFERENCELINKS
            | FOS_DONTADDTORECENT;
        match kind {
            Picker::Epub => {
                dialog.SetTitle(w!("Open EPUB"))?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("EPUB books"),
                    pszSpec: w!("*.epub"),
                }])?;
            }
            Picker::Folder => {
                dialog.SetTitle(w!("Choose folder"))?;
                options |= FOS_PICKFOLDERS;
            }
        }
        dialog.SetOptions(options)?;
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

const TEXT: u32 = CF_UNICODETEXT.0 as u32;

struct Clipboard;

impl Clipboard {
    fn open(owner: Option<HWND>) -> io::Result<Self> {
        // SAFETY: The optional owner is a live window for writes. Reads need no owner.
        unsafe { OpenClipboard(owner)? };
        Ok(Self)
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: The guard owns the clipboard on the current thread.
        let _ = unsafe { CloseClipboard() };
    }
}

pub(super) fn copy_text(owner: windows_sys::Win32::Foundation::HWND, text: &str) -> io::Result<()> {
    if text.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Text contains a NUL",
        ));
    }
    let units: Vec<_> = text.encode_utf16().chain([0]).collect();
    // SAFETY: The buffer is movable and allocated for the complete UTF-16 string.
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, units.len() * size_of::<u16>())? };
    let result = (|| {
        // SAFETY: The process still owns the allocated block.
        let data = unsafe { GlobalLock(memory) }.cast::<u16>();
        if data.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: The allocation is locked and sized for units; ranges are disjoint.
        unsafe {
            ptr::copy_nonoverlapping(units.as_ptr(), data, units.len());
            let _ = GlobalUnlock(memory);
        }
        let _clipboard = Clipboard::open(Some(HWND(owner)))?;
        // SAFETY: The clipboard is open with a live owner. On success Windows
        // takes ownership of the unlocked movable block.
        unsafe {
            EmptyClipboard()?;
            SetClipboardData(TEXT, Some(HANDLE(memory.0)))?;
        }
        Ok(())
    })();
    if result.is_err() {
        // SAFETY: Ownership transfers only if SetClipboardData succeeds.
        unsafe { windows_sys::Win32::Foundation::GlobalFree(memory.0) };
    }
    result
}

pub(super) fn read_text() -> io::Result<Option<String>> {
    let _clipboard = Clipboard::open(None)?;
    // SAFETY: The clipboard is open through data retrieval and unlocking.
    unsafe {
        if IsClipboardFormatAvailable(TEXT).is_err() {
            return Ok(None);
        }
        let memory = HGLOBAL(GetClipboardData(TEXT)?.0);
        let len = GlobalSize(memory) / size_of::<u16>();
        let data = GlobalLock(memory).cast::<u16>();
        if data.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Only a path is expected at this boundary. Bound reading even if the
        // external clipboard text is malformed or unreasonably large.
        let units = std::slice::from_raw_parts(data, len.min(32_768));
        let result = units
            .iter()
            .position(|unit| *unit == 0)
            .and_then(|end| String::from_utf16(&units[..end]).ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid clipboard text"));
        let _ = GlobalUnlock(memory);
        result.map(Some)
    }
}

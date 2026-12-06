use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, Prefix},
    ptr,
};

use url::Url;
use windows::{
    Win32::{
        System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
        },
        UI::{
            Shell::{
                Common::ITEMIDLIST, ILFree, SEE_MASK_FLAG_NO_UI, SEE_MASK_IDLIST, SEE_MASK_NOASYNC,
                SHELLEXECUTEINFOW, SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HRESULT, PCWSTR, w},
};

/// Call from a worker thread after the user explicitly authorizes this URL.
pub fn open_confirmed_http(raw_url: &str) -> io::Result<()> {
    let url = validate_http(raw_url)?;
    let wide: Vec<_> = url.as_str().encode_utf16().chain([0]).collect();
    let _apartment = ShellApartment::enter()?;
    execute(PCWSTR(wide.as_ptr()), ptr::null_mut())
}

fn validate_http(raw_url: &str) -> io::Result<Url> {
    let malformed = || io::Error::new(io::ErrorKind::InvalidInput, "Invalid external URL");
    if raw_url
        .bytes()
        .any(|byte| byte.is_ascii_control() || byte == b'\\')
    {
        return Err(malformed());
    }
    let raw_url = raw_url.trim();
    let (_, rest) = raw_url.split_once(':').ok_or_else(malformed)?;
    let rest = rest.strip_prefix("//").ok_or_else(malformed)?;
    let authority = rest.split(['/', '?', '#']).next().ok_or_else(malformed)?;
    if authority.is_empty() || authority.contains('@') {
        return Err(malformed());
    }
    let url = Url::parse(raw_url).map_err(|_| malformed())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(malformed());
    }
    Ok(url)
}

/// Call from a worker thread for the file selected and authorized by the workflow.
pub fn reveal_file(path: &Path) -> io::Result<()> {
    check_target(path, false)?;
    let _apartment = ShellApartment::enter()?;
    let item = ShellItem::parse(path, false)?;
    // SAFETY: The absolute item ID is live. With no child list the shell
    // selects this item in its parent folder.
    unsafe { SHOpenFolderAndSelectItems(item.0, None, 0) }.map_err(shell_error)
}

/// Call from a worker thread for the folder selected and authorized by the workflow.
pub fn open_folder(path: &Path) -> io::Result<()> {
    check_target(path, true)?;
    let _apartment = ShellApartment::enter()?;
    let item = ShellItem::parse(path, true)?;
    execute(PCWSTR::null(), item.0)
}

fn check_target(path: &Path, directory: bool) -> io::Result<()> {
    let prefix = match path.components().next() {
        Some(Component::Prefix(prefix)) => Some(prefix.kind()),
        _ => None,
    };
    if !path.is_absolute()
        || !matches!(
            prefix,
            Some(
                Prefix::Disk(_)
                    | Prefix::VerbatimDisk(_)
                    | Prefix::UNC(..)
                    | Prefix::VerbatimUNC(..)
            )
        )
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected an absolute filesystem path",
        ));
    }
    let metadata = path.metadata()?;
    if (directory && metadata.is_dir()) || (!directory && metadata.is_file()) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The target does not have the requested file or folder type",
        ))
    }
}

fn execute(target: PCWSTR, folder: *mut ITEMIDLIST) -> io::Result<()> {
    let mut request = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI
            | SEE_MASK_NOASYNC
            | if folder.is_null() { 0 } else { SEE_MASK_IDLIST },
        lpVerb: if folder.is_null() {
            w!("open")
        } else {
            w!("explore")
        },
        lpFile: target,
        lpIDList: folder.cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: The URL buffer or PIDL lives through this synchronous shell call.
    // No arguments, process handle or elevated verb are requested.
    unsafe { ShellExecuteExW(&mut request) }.map_err(shell_error)
}

fn shell_error(error: windows::core::Error) -> io::Error {
    let code = error.code();
    let win32 = code.0 as u32 & 0xffff;
    if win32 != 0 && code == HRESULT::from_win32(win32) {
        io::Error::from_raw_os_error(win32 as i32)
    } else {
        io::Error::other(error)
    }
}

struct ShellItem(*mut ITEMIDLIST);

impl ShellItem {
    fn parse(path: &Path, directory: bool) -> io::Result<Self> {
        use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER};

        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut item = Self(ptr::null_mut());
        let flags = (SFGAO_FILESYSTEM | SFGAO_FOLDER).0;
        let mut actual = 0;
        // SAFETY: The path is UTF-16 and NUL-terminated. The shell initializes
        // the out pointers and transfers ownership of the PIDL allocation.
        unsafe {
            SHParseDisplayName(
                PCWSTR(wide.as_ptr()),
                None,
                &mut item.0,
                flags,
                Some(&mut actual),
            )
        }
        .map_err(shell_error)?;
        if item.0.is_null() {
            return Err(io::Error::other("Windows returned no shell item"));
        }
        if actual & SFGAO_FILESYSTEM.0 == 0 || (directory && actual & SFGAO_FOLDER.0 == 0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Explorer resolved a different kind of item",
            ));
        }
        Ok(item)
    }
}

impl Drop for ShellItem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: The shell transferred ownership of this PIDL.
            unsafe { ILFree(Some(self.0)) };
        }
    }
}

struct ShellApartment;

impl ShellApartment {
    fn enter() -> io::Result<Self> {
        // SAFETY: The caller runs on a worker. Each successful initialization
        // is balanced on that same thread, including S_FALSE.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok() }
            .map_err(shell_error)?;
        Ok(Self)
    }
}

impl Drop for ShellApartment {
    fn drop(&mut self) {
        // SAFETY: This guard runs on the thread that entered the apartment.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_urls_keep_the_authorized_target() {
        assert_eq!(
            validate_http(" HTTPS://Example.com/notes?chapter=2#source ")
                .unwrap()
                .as_str(),
            "https://example.com/notes?chapter=2#source"
        );
        assert!(validate_http("http://[2001:db8::1]:8443/資料").is_ok());
    }

    #[test]
    fn invalid_urls_are_rejected_before_the_shell_call() {
        for raw in [
            "file:///C:/book.epub",
            "javascript:alert(1)",
            "mailto:reader@example.com",
            "https:///missing-host",
            "https:example.com",
            "https:user:secret@example.com/path/https://other.example",
            "https://example.com\\wrong",
            "http://user:secret@example.com",
            "http://@example.com",
            "https://exa\nmple.com",
        ] {
            assert_eq!(
                open_confirmed_http(raw).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }

    #[test]
    fn missing_and_wrong_kind_targets_are_rejected() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("book.epub");
        assert_eq!(
            reveal_file(&file).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        std::fs::write(&file, b"fixture").unwrap();
        assert_eq!(
            reveal_file(folder.path()).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            open_folder(&file).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn shell_returns_an_actual_launch_failure() {
        let _apartment = ShellApartment::enter().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing-handler.exe");
        let target: Vec<_> = missing.as_os_str().encode_wide().chain([0]).collect();
        let error = execute(PCWSTR(target.as_ptr()), ptr::null_mut()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn shell_errors_preserve_permission_and_cancellation_codes() {
        use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_CANCELLED};

        assert_eq!(
            shell_error(windows::core::Error::from_hresult(E_ACCESSDENIED)).kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            shell_error(windows::core::Error::from_hresult(HRESULT::from_win32(
                ERROR_CANCELLED.0
            )))
            .raw_os_error(),
            Some(ERROR_CANCELLED.0 as i32)
        );
    }
}

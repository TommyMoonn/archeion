//! Explicit standalone publication activation on Windows.

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    mem::size_of,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
    ptr::null_mut,
};

use epub::{MAX_LOCAL_EPUB_BYTES, Publication, open_local_file};
use url::Url;
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    },
    System::Console::GetConsoleProcessList,
    UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
};

pub(crate) const MAX_PATH_UNITS: usize = 32_767;

pub(crate) enum Request {
    Normal,
    External(PathBuf),
}

impl Request {
    pub(crate) fn from_args(mut args: impl Iterator<Item = OsString>) -> io::Result<Self> {
        let Some(first) = args.next() else {
            return Ok(Self::Normal);
        };
        let input = if first == "--open-epub" {
            args.next().ok_or(Failure::InvalidPath)?
        } else {
            first
        };
        if args.next().is_some() || input.is_empty() {
            return Err(Failure::InvalidPath.into());
        }
        let input = input.as_os_str();
        let path = match input.to_str() {
            Some(input) => {
                let input = input
                    .strip_prefix('"')
                    .and_then(|value| value.strip_suffix('"'))
                    .unwrap_or(input);
                if input.is_empty() || input.starts_with('-') {
                    return Err(Failure::InvalidPath.into());
                }
                if let Some((scheme, _)) = input.split_once(':')
                    && scheme.eq_ignore_ascii_case("file")
                {
                    file_url(input)?
                } else {
                    PathBuf::from(input)
                }
            }
            None => PathBuf::from(input),
        };
        let path = if path.is_absolute() {
            path
        } else {
            match path.components().next() {
                Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)) => {
                    // Windows resolves drive-relative names in the launcher's drive context.
                    std::path::absolute(path)?
                }
                Some(Component::Prefix(_)) => return Err(Failure::InvalidPath.into()),
                _ => std::env::current_dir()?.join(path),
            }
        };
        check_path(&path)?;
        Ok(Self::External(path))
    }
}

fn file_url(input: &str) -> Result<PathBuf, Failure> {
    if input
        .bytes()
        .any(|byte| byte.is_ascii_control() || byte == b'\\')
    {
        return Err(Failure::InvalidPath);
    }
    // The URL parser accepts stray percent signs. Reject them and encoded
    // separators before decoding so they cannot change the path structure.
    for (index, byte) in input.bytes().enumerate() {
        if byte == b'%'
            && !input
                .as_bytes()
                .get(index + 1..index + 3)
                .is_some_and(|pair| {
                    pair.iter().all(u8::is_ascii_hexdigit)
                        && !pair.eq_ignore_ascii_case(b"2f")
                        && !pair.eq_ignore_ascii_case(b"5c")
                })
        {
            return Err(Failure::InvalidPath);
        }
    }
    let url = Url::parse(input).map_err(|_| Failure::InvalidPath)?;
    if url.query().is_some()
        || url.fragment().is_some()
        || url.host_str().is_some_and(|host| host != "localhost")
    {
        return Err(Failure::InvalidPath);
    }
    url.to_file_path().map_err(|()| Failure::InvalidPath)
}

pub(crate) fn check_path(path: &Path) -> Result<(), Failure> {
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
        || path.as_os_str().encode_wide().any(|unit| unit == 0)
        || path
            .as_os_str()
            .encode_wide()
            .take(MAX_PATH_UNITS + 1)
            .count()
            > MAX_PATH_UNITS
    {
        return Err(Failure::InvalidPath);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum Failure {
    Unavailable = 2,
    InvalidPath,
    Inaccessible,
    Missing,
    PermissionDenied,
    Oversized,
    InvalidPublication,
    Window,
}

impl Failure {
    pub(crate) fn from_code(code: u8) -> Option<Self> {
        [
            Self::Unavailable,
            Self::InvalidPath,
            Self::Inaccessible,
            Self::Missing,
            Self::PermissionDenied,
            Self::Oversized,
            Self::InvalidPublication,
            Self::Window,
        ]
        .into_iter()
        .find(|failure| *failure as u8 == code)
    }
}

impl From<Failure> for io::Error {
    fn from(failure: Failure) -> Self {
        let (kind, message) = match failure {
            Failure::Unavailable => (
                io::ErrorKind::Interrupted,
                "Archeion is starting or closing. Try opening the file again.",
            ),
            Failure::InvalidPath => (
                io::ErrorKind::InvalidInput,
                "Choose one .epub file on a local drive. Network drives, device paths, and paths through Windows links are unsupported.",
            ),
            Failure::Inaccessible => (
                io::ErrorKind::Other,
                "Archeion could not read the EPUB. Close any app editing it, or try opening another copy.",
            ),
            Failure::Missing => (
                io::ErrorKind::NotFound,
                "Archeion could not find the EPUB. Select the file at its current location.",
            ),
            Failure::PermissionDenied => (
                io::ErrorKind::PermissionDenied,
                "Archeion could not read the EPUB. Check that you have permission to read the file.",
            ),
            Failure::Oversized => (
                io::ErrorKind::InvalidData,
                "Choose an EPUB no larger than 256 MiB.",
            ),
            Failure::InvalidPublication => (
                io::ErrorKind::InvalidData,
                "Archeion could not read the EPUB format. Try opening a valid copy of the book.",
            ),
            Failure::Window => (
                io::ErrorKind::Other,
                "Archeion could not open the Reader window. Try opening the file again.",
            ),
        };
        Self::new(kind, message)
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) enum FileIdentity {
    Extended(u64, [u8; 16]),
    Legacy(u32, u32, u32),
}

impl FileIdentity {
    fn read(file: &File) -> io::Result<Self> {
        let mut info = FILE_ID_INFO::default();
        // SAFETY: The pinned file is live and the output is writable for its stated size.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                (&mut info as *mut FILE_ID_INFO).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } != 0
        {
            return Ok(Self::Extended(
                info.VolumeSerialNumber,
                info.FileId.Identifier,
            ));
        }
        let error = io::Error::last_os_error();
        if !matches!(
            error.raw_os_error().map(|code| code as u32),
            Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED | ERROR_INVALID_PARAMETER)
        ) {
            return Err(error);
        }
        // Some local filesystems only provide the older file index.
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: The same live file and an initialized output are passed to Windows.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self::Legacy(
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    }
}

pub(crate) struct ExternalFile {
    pub(crate) identity: FileIdentity,
    pub(crate) path: PathBuf,
    file: File,
}

impl ExternalFile {
    pub(crate) fn open(path: PathBuf) -> Result<Self, Failure> {
        check_path(&path)?;
        let file = open_local_file(&path).map_err(|error| {
            match error.downcast_ref::<io::Error>().map(io::Error::kind) {
                Some(io::ErrorKind::NotFound) => Failure::Missing,
                Some(io::ErrorKind::PermissionDenied) => Failure::PermissionDenied,
                Some(_) => Failure::Inaccessible,
                None => Failure::InvalidPath,
            }
        })?;
        if file.metadata().map_err(|_| Failure::Inaccessible)?.len() > MAX_LOCAL_EPUB_BYTES {
            return Err(Failure::Oversized);
        }
        let identity = FileIdentity::read(&file).map_err(|_| Failure::Inaccessible)?;
        Ok(Self {
            identity,
            path,
            file,
        })
    }

    pub(crate) fn into_publication(self) -> Result<Publication, Failure> {
        Publication::open_authorized(self.file).map_err(|_| Failure::InvalidPublication)
    }
}

pub(crate) fn report_file_error(error: &io::Error) {
    let message = format!("Could not open the EPUB. {error}");
    eprintln!("{message}");
    let mut processes = [0; 2];
    // SAFETY: The output has room for both process IDs declared to Windows.
    if unsafe { GetConsoleProcessList(processes.as_mut_ptr(), 2) } <= 1 {
        // Explorer launches have no caller's console to retain the error.
        let message: Vec<_> = OsStr::new(&message).encode_wide().chain([0]).collect();
        let title: Vec<_> = "Archeion".encode_utf16().chain([0]).collect();
        // SAFETY: Both UTF-16 inputs are NUL-terminated and live through the call.
        unsafe {
            MessageBoxW(
                null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            )
        };
    }
}

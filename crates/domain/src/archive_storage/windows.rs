use std::{
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr,
};

use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NAMES_INFORMATION, FILE_NON_DIRECTORY_FILE,
            FILE_OPEN, FILE_OPEN_IF, FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT,
            FileNamesInformation, FileRenameInformation, NtCreateFile, NtQueryDirectoryFile,
            NtSetInformationFile,
        },
    },
    Win32::{
        Foundation::{
            ERROR_NO_MORE_FILES, HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
            RtlNtStatusToDosError, STATUS_NO_MORE_FILES, STATUS_REPARSE_POINT_ENCOUNTERED,
            UNICODE_STRING,
        },
        Storage::FileSystem::{
            DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO,
            FILE_LIST_DIRECTORY, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, FILE_WRITE_DATA,
            FileDispositionInfo, FileFullDirectoryInfo, GetDriveTypeW,
            GetFileInformationByHandleEx, GetFinalPathNameByHandleW, SYNCHRONIZE,
            SetFileInformationByHandle, VOLUME_NAME_DOS,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

use super::{is_archive_storage_name, same_name};

pub(crate) fn open_archive(path: &Path) -> io::Result<File> {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(invalid_root());
    };
    if parts.next() != Some(Component::RootDir) || !valid_prefix(prefix.kind()) {
        return Err(invalid_root());
    }

    let volume = open_volume(prefix.as_os_str(), 0)?;
    let mut relative = OsString::new();
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(invalid_root());
        };
        if is_archive_storage_name(name)
            || name
                .encode_wide()
                .any(|unit| unit < 32 || matches!(unit, 47 | 58 | 92))
        {
            return Err(invalid_root());
        }
        if !relative.is_empty() {
            relative.push(r"\");
        }
        relative.push(name);
    }
    if relative.is_empty() {
        Ok(volume)
    } else {
        open_relative(&volume, &relative, OpenMode::Directory)
    }
}

pub(crate) fn open_volume(prefix: &OsStr, extra_access: u32) -> io::Result<File> {
    let mut path = PathBuf::from(prefix);
    path.push(r"\");
    let volume = OpenOptions::new()
        .access_mode(FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE | extra_access)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = volume.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid_root());
    }
    Ok(volume)
}

pub(crate) fn local_drive(letter: u8) -> bool {
    matches!(drive_kind(letter), 2 | 3 | 5 | 6)
}

/// The path names a drive letter with no mounted volume, such as removed storage.
pub(crate) fn drive_absent(path: &Path) -> bool {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            // DRIVE_UNKNOWN and DRIVE_NO_ROOT_DIR.
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                matches!(drive_kind(letter), 0 | 1)
            }
            _ => false,
        },
        _ => false,
    }
}

fn drive_kind(letter: u8) -> u32 {
    let drive = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: The drive is a null-terminated UTF-16 root.
    unsafe { GetDriveTypeW(drive.as_ptr()) }
}

pub(crate) fn valid_prefix(prefix: Prefix<'_>) -> bool {
    match prefix {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            // DRIVE_REMOVABLE, DRIVE_FIXED and DRIVE_REMOTE are filesystem drives.
            matches!(drive_kind(letter), 2..=4)
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            valid_share(server, share)
        }
        _ => false,
    }
}

/// A UNC server and share that can hold a filesystem directory.
pub(crate) fn valid_share(server: &OsStr, share: &OsStr) -> bool {
    !server.is_empty()
        && server != "."
        && !share.is_empty()
        && !share.eq_ignore_ascii_case("pipe")
        && !share.eq_ignore_ascii_case("mailslot")
        && !is_archive_storage_name(share)
}

pub(crate) fn resolved_path(archive: &File) -> io::Result<PathBuf> {
    let path = final_path(archive)?;
    if !path.is_absolute()
        || path.components().any(|part| match part {
            Component::Prefix(prefix) => !valid_prefix(prefix.kind()),
            Component::Normal(name) => is_archive_storage_name(name),
            _ => false,
        })
    {
        return Err(invalid_root());
    }
    Ok(path)
}

pub(crate) fn verify_leaf(file: &File, expected: &OsStr) -> io::Result<()> {
    if !final_path(file)?
        .file_name()
        .is_some_and(|name| same_name(name, expected))
    {
        return Err(invalid_root());
    }
    Ok(())
}

pub(crate) fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut local = [0; 512];
    let length = read_final_path(file, &mut local)?;
    if length < local.len() {
        return Ok(PathBuf::from(OsString::from_wide(&local[..length])));
    }
    if length > 32_768 {
        return Err(invalid_root());
    }
    let mut buffer = vec![0; length];
    let length = read_final_path(file, &mut buffer)?;
    if length >= buffer.len() {
        return Err(invalid_root());
    }
    Ok(PathBuf::from(OsString::from_wide(&buffer[..length])))
}

fn read_final_path(file: &File, buffer: &mut [u16]) -> io::Result<usize> {
    // SAFETY: The file owns a live handle and the buffer is writable for its stated length.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(length)
}

pub(crate) enum OpenMode {
    Directory,
    CreateDirectory,
    File,
    CreateFile,
    LockFile,
    StageFile,
    OpenStageFile,
    StageDirectory,
    /// A new directory that this operation can remove again if it fails.
    CreateOwnedDirectory,
    /// An existing directory opened exclusively to remove it.
    RemoveDirectory,
    /// Any existing entry, only to learn that the name is taken.
    Existing,
}

pub(crate) fn open_relative(parent: &File, name: &OsStr, mode: OpenMode) -> io::Result<File> {
    let (access, share, kind) = match mode {
        OpenMode::Directory | OpenMode::CreateDirectory => (
            FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_DIRECTORY_FILE,
        ),
        OpenMode::File => (FILE_READ_DATA, FILE_SHARE_READ, FILE_NON_DIRECTORY_FILE),
        OpenMode::CreateFile => (FILE_WRITE_DATA, 0, FILE_NON_DIRECTORY_FILE),
        OpenMode::LockFile => (FILE_READ_DATA, 0, FILE_NON_DIRECTORY_FILE),
        OpenMode::StageFile => (
            FILE_READ_ATTRIBUTES | FILE_READ_DATA | FILE_WRITE_DATA | DELETE,
            0,
            FILE_NON_DIRECTORY_FILE,
        ),
        OpenMode::OpenStageFile => (
            FILE_READ_ATTRIBUTES | FILE_READ_DATA | DELETE,
            0,
            FILE_NON_DIRECTORY_FILE,
        ),
        OpenMode::StageDirectory | OpenMode::RemoveDirectory => (
            FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | DELETE,
            0,
            FILE_DIRECTORY_FILE,
        ),
        OpenMode::CreateOwnedDirectory => (
            FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | DELETE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_DIRECTORY_FILE,
        ),
        OpenMode::Existing => (
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            0,
        ),
    };
    let disposition = match mode {
        OpenMode::Directory
        | OpenMode::File
        | OpenMode::OpenStageFile
        | OpenMode::RemoveDirectory
        | OpenMode::Existing => FILE_OPEN,
        OpenMode::CreateDirectory
        | OpenMode::CreateFile
        | OpenMode::StageFile
        | OpenMode::CreateOwnedDirectory => FILE_CREATE,
        OpenMode::LockFile | OpenMode::StageDirectory => FILE_OPEN_IF,
    };
    open_at(parent, name, access, share, disposition, kind)
}

pub(crate) fn open_at(
    parent: &File,
    name: &OsStr,
    access: u32,
    share: u32,
    disposition: u32,
    kind: u32,
) -> io::Result<File> {
    create_at(
        parent,
        name,
        access,
        share,
        disposition,
        kind | FILE_SYNCHRONOUS_IO_NONALERT,
    )
}

/// Opens `directory` again for overlapped I/O, such as change notification.
pub(crate) fn reopen_overlapped(directory: &File, access: u32, share: u32) -> io::Result<File> {
    create_at(
        directory,
        OsStr::new(""),
        access,
        share,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
    )
}

fn create_at(
    parent: &File,
    name: &OsStr,
    access: u32,
    share: u32,
    disposition: u32,
    options: u32,
) -> io::Result<File> {
    let mut name: Vec<u16> = name.encode_wide().collect();
    let length = u16::try_from(name.len() * size_of::<u16>()).map_err(|_| invalid_root())?;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: name.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut handle = ptr::null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: All pointers remain valid for this synchronous call. The lookup is
    // relative to the live parent handle and the kernel refuses reparse traversal.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attributes,
            &mut status_block,
            ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            options,
            ptr::null(),
            0,
        )
    };
    check_status(status)?;
    if handle.is_null() {
        return Err(invalid_root());
    }
    // SAFETY: The successful call transferred ownership of a live file handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

pub(crate) fn validate_stage_contents(directory: &File, marker: &str) -> io::Result<()> {
    #[repr(C)]
    struct Entry {
        next: u32,
        index: u32,
        bytes: u32,
        name: [u16; 256],
    }
    const _: () = assert!(
        std::mem::offset_of!(Entry, name) == std::mem::offset_of!(FILE_NAMES_INFORMATION, FileName)
    );
    const DOT: u16 = b'.' as u16;
    let mut entry: Entry = Entry {
        next: 0,
        index: 0,
        bytes: 0,
        name: [0; 256],
    };
    let mut status_block = IO_STATUS_BLOCK::default();
    let marker: Vec<u16> = OsStr::new(marker).encode_wide().collect();
    // At most the two dot entries, the marker and the end-of-directory result.
    for _ in 0..4 {
        // SAFETY: The synchronous call writes at most the aligned, live Entry
        // buffer. Request one name at a time on this exclusively opened handle.
        let status = unsafe {
            NtQueryDirectoryFile(
                directory.as_raw_handle(),
                ptr::null_mut(),
                None,
                ptr::null(),
                &mut status_block,
                std::ptr::from_mut(&mut entry).cast(),
                size_of::<Entry>() as u32,
                FileNamesInformation,
                true,
                ptr::null(),
                false,
            )
        };
        if status == STATUS_NO_MORE_FILES {
            return Ok(());
        }
        check_status(status)?;
        let bytes = entry.bytes as usize;
        let units = bytes / size_of::<u16>();
        if !bytes.is_multiple_of(size_of::<u16>())
            || bytes + std::mem::offset_of!(Entry, name) > status_block.Information
            || !matches!(entry.name.get(..units), Some([DOT] | [DOT, DOT]))
                && entry.name.get(..units) != Some(marker.as_slice())
        {
            break;
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "unrecognized files in the native initialization stage",
    ))
}

/// One name from a directory listing, with the attributes the listing reports.
pub(crate) struct DirectoryEntry {
    pub(crate) name: OsString,
    pub(crate) attributes: u32,
    /// The reparse tag when `attributes` has `FILE_ATTRIBUTE_REPARSE_POINT`.
    pub(crate) reparse_tag: u32,
    pub(crate) bytes: u64,
    pub(crate) modified: i64,
    /// Last change time, which also moves when attributes or names change.
    pub(crate) changed: i64,
}

/// List an open directory once, without the `.` and `..` entries. `each`
/// returns false to stop early. Requires `FILE_LIST_DIRECTORY` access.
pub(crate) fn read_directory(
    directory: &File,
    mut each: impl FnMut(DirectoryEntry) -> bool,
) -> io::Result<()> {
    const HEADER: usize = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
    // u64 storage gives the eight-byte alignment the listing entries use.
    let mut storage = vec![0u64; 8 * 1024];
    let capacity = storage.len() * size_of::<u64>();
    loop {
        // SAFETY: The buffer is writable for `capacity` bytes and the live
        // handle was opened for listing. The call is synchronous.
        let listed = unsafe {
            GetFileInformationByHandleEx(
                directory.as_raw_handle(),
                FileFullDirectoryInfo,
                storage.as_mut_ptr().cast(),
                capacity as u32,
            )
        };
        if listed == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                return Ok(());
            }
            return Err(error);
        }
        // SAFETY: Reinterpreting initialized u64 storage as bytes is valid for
        // the same length, and `storage` is not otherwise borrowed meanwhile.
        let buffer = unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), capacity) };
        let mut offset = 0;
        loop {
            let Some(header) = buffer.get(offset..offset + HEADER) else {
                return Err(malformed_listing());
            };
            let mut info = FILE_FULL_DIR_INFO::default();
            // SAFETY: `header` holds HEADER initialized bytes and `info` is
            // writable for at least HEADER bytes. Byte copies need no alignment.
            unsafe {
                ptr::copy_nonoverlapping(
                    header.as_ptr(),
                    ptr::from_mut(&mut info).cast::<u8>(),
                    HEADER,
                );
            }
            let start = offset + HEADER;
            let (units, []) = buffer
                .get(start..start + info.FileNameLength as usize)
                .ok_or_else(malformed_listing)?
                .as_chunks::<2>()
            else {
                return Err(malformed_listing());
            };
            let units: Vec<u16> = units.iter().copied().map(u16::from_le_bytes).collect();
            const DOT: u16 = b'.' as u16;
            if !matches!(units.as_slice(), [DOT] | [DOT, DOT]) {
                let entry = DirectoryEntry {
                    name: OsString::from_wide(&units),
                    attributes: info.FileAttributes,
                    // The listing stores a reparse point's tag in the EA size field.
                    reparse_tag: if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        info.EaSize
                    } else {
                        0
                    },
                    bytes: u64::try_from(info.EndOfFile).unwrap_or_default(),
                    modified: info.LastWriteTime,
                    changed: info.ChangeTime,
                };
                if !each(entry) {
                    return Ok(());
                }
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            offset += info.NextEntryOffset as usize;
        }
    }
}

fn malformed_listing() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "malformed directory listing")
}

fn check_status(status: i32) -> io::Result<()> {
    if status == STATUS_REPARSE_POINT_ENCOUNTERED {
        return Err(invalid_root());
    }
    if status < 0 {
        // SAFETY: This maps the returned NTSTATUS value to a Win32 error code.
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    Ok(())
}

pub(crate) fn rename_staged(
    staged: &File,
    directory: &File,
    name: &str,
    replace: bool,
) -> io::Result<()> {
    rename_relative(staged, directory, OsStr::new(name), replace)
}

pub(crate) fn rename_relative(
    staged: &File,
    directory: &File,
    name: &OsStr,
    replace: bool,
) -> io::Result<()> {
    #[repr(C)]
    struct Rename {
        replace: u32,
        root: HANDLE,
        length: u32,
        name: [u16; 255],
    }
    const _: () = assert!(
        std::mem::offset_of!(Rename, name)
            == std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName)
    );

    let mut info = Rename {
        replace: u32::from(replace),
        root: directory.as_raw_handle(),
        length: 0,
        name: [0; 255],
    };
    for (index, unit) in name.encode_wide().enumerate() {
        if matches!(unit, 0..=31 | 47 | 58 | 92) {
            return Err(invalid_root());
        }
        *info.name.get_mut(index).ok_or_else(invalid_root)? = unit;
        info.length += size_of::<u16>() as u32;
    }
    if name.is_empty() || name == "." || name == ".." {
        return Err(invalid_root());
    }
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: The source and target directory handles remain live. Rename has
    // the native layout and supplies a single name relative to the directory.
    check_status(unsafe {
        NtSetInformationFile(
            staged.as_raw_handle(),
            &mut status_block,
            std::ptr::from_ref(&info).cast(),
            size_of::<Rename>() as u32,
            FileRenameInformation,
        )
    })
}

pub(crate) fn discard_staged(staged: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: The live file is the stage we exclusively created with DELETE.
    let result = unsafe {
        SetFileInformationByHandle(
            staged.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn invalid_root() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "unsupported archive root")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn relative_creation_follows_the_validated_directory_handle() {
        let fixture = tempfile::tempdir().unwrap();
        let selected = fixture.path().join("selected");
        let moved = fixture.path().join("moved");
        fs::create_dir(&selected).unwrap();
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&selected)
            .unwrap();
        fs::rename(&selected, &moved).unwrap();
        fs::create_dir(&selected).unwrap();

        open_relative(&handle, OsStr::new("sidecar"), OpenMode::CreateDirectory).unwrap();
        assert!(moved.join("sidecar").is_dir());
        assert!(!selected.join("sidecar").exists());
    }
}

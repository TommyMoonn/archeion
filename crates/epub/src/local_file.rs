use anyhow::{Context, Result, ensure};
use std::{fs::File, path::Path};

/// Open a regular EPUB on a local drive without following Windows reparse points.
/// Keep this handle through publication validation and use.
pub fn open(path: &Path) -> Result<File> {
    ensure!(path.is_absolute(), "Expected an absolute local EPUB path");
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub")),
        "Expected an .epub file"
    );
    let file = open_platform(path).context("Opening local EPUB file")?;
    ensure!(
        file.metadata()?.is_file(),
        "The EPUB path is not a regular file"
    );
    Ok(file)
}

#[cfg(windows)]
fn open_platform(path: &Path) -> Result<File> {
    use std::{
        ffi::OsString,
        fs::OpenOptions,
        io,
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            fs::OpenOptionsExt,
            io::{AsRawHandle, FromRawHandle},
        },
        path::{Component, Prefix},
        ptr::null_mut,
    };
    use windows_sys::{
        Wdk::{
            Foundation::OBJECT_ATTRIBUTES,
            Storage::FileSystem::{
                FILE_NON_DIRECTORY_FILE, FILE_SYNCHRONOUS_IO_NONALERT, NtOpenFile,
            },
        },
        Win32::{
            Foundation::{
                OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError,
                STATUS_REPARSE_POINT_ENCOUNTERED, UNICODE_STRING,
            },
            Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
                FILE_NAME_OPENED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
                FILE_SHARE_WRITE, FILE_TRAVERSE, GetDriveTypeW, GetFinalPathNameByHandleW,
                GetVolumeNameForVolumeMountPointW, SYNCHRONIZE, VOLUME_NAME_GUID,
            },
            System::IO::IO_STATUS_BLOCK,
        },
    };

    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        anyhow::bail!("Expected a local drive for the EPUB path");
    };
    let drive = match prefix.kind() {
        Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
        _ => anyhow::bail!("Unsupported network or device EPUB path"),
    };
    ensure!(
        components.next() == Some(Component::RootDir),
        "EPUB path is not rooted"
    );
    let root = [u16::from(drive), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: root is a null-terminated UTF-16 drive root.
    ensure!(
        matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6),
        "Unsupported network or device EPUB path"
    );

    let mut parts = Vec::new();
    for component in components {
        match component {
            Component::Normal(name) => {
                validate_component(name)?;
                parts.push(name);
            }
            Component::CurDir => {}
            Component::ParentDir => {
                ensure!(parts.pop().is_some(), "EPUB path crosses the drive root");
            }
            _ => anyhow::bail!("Invalid component in EPUB path"),
        }
    }
    ensure!(!parts.is_empty(), "Missing filename in EPUB path");

    // Pin the local volume before the file lookup so a change to the drive-letter
    // mapping cannot redirect the open to another volume or a remote share.
    let mut volume = [0_u16; 50];
    // SAFETY: root is NUL-terminated and volume has room for its stated length.
    let has_volume = unsafe {
        GetVolumeNameForVolumeMountPointW(root.as_ptr(), volume.as_mut_ptr(), volume.len() as u32)
    };
    ensure!(
        has_volume != 0,
        "EPUB path is not on a recognized local volume"
    );
    let volume_end = volume
        .iter()
        .position(|&unit| unit == 0)
        .context("Invalid local EPUB volume name")?;
    let volume = &volume[..volume_end];
    let prefix: Vec<u16> = r"\\?\Volume{".encode_utf16().collect();
    ensure!(
        volume.starts_with(&prefix) && volume.ends_with(&[u16::from(b'}'), u16::from(b'\\')]),
        "Invalid local EPUB volume name"
    );
    // The volume GUID is a system-owned object-manager link. Open the volume root
    // itself, then prohibit reparses in the path relative to that directory handle.
    let root = OpenOptions::new()
        .access_mode(FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(OsString::from_wide(volume))
        .context("Opening local EPUB volume root")?;
    let mut nt_path = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            nt_path.push(u16::from(b'\\'));
        }
        nt_path.extend(part.encode_wide());
    }
    let length =
        u16::try_from(nt_path.len() * size_of::<u16>()).context("EPUB path is too long")?;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: nt_path.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: root.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut handle = null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: all pointers refer to initialized values alive for this synchronous call.
    // The kernel rejects reparse points in the entire lookup before following a target.
    let status = unsafe {
        NtOpenFile(
            &mut handle,
            FILE_GENERIC_READ,
            &attributes,
            &mut status_block,
            FILE_SHARE_READ,
            FILE_NON_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
        )
    };
    ensure!(
        status != STATUS_REPARSE_POINT_ENCOUNTERED,
        "The EPUB path crosses a Windows reparse point"
    );
    if status < 0 {
        // SAFETY: this call maps the returned integer NTSTATUS to a Win32 error code.
        return Err(
            io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32).into(),
        );
    }
    ensure!(
        !handle.is_null(),
        "The EPUB path did not return a file handle"
    );
    // SAFETY: successful NtOpenFile transfers ownership of this file handle.
    let file = unsafe { File::from_raw_handle(handle) };
    let mut opened = vec![0_u16; 32_768];
    // SAFETY: the file owns this live handle, and opened is writable for its stated length.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            opened.as_mut_ptr(),
            opened.len() as u32,
            FILE_NAME_OPENED | VOLUME_NAME_GUID,
        )
    } as usize;
    ensure!(
        length > 0 && length < opened.len() && opened[..length].starts_with(volume),
        "The opened EPUB path is outside the requested local volume"
    );
    Ok(file)
}

#[cfg(windows)]
fn validate_component(name: &std::ffi::OsStr) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;

    ensure!(
        !name.encode_wide().any(|unit| unit < 32
            || b":\\/<>|?*\""
                .iter()
                .any(|&invalid| u16::from(invalid) == unit)),
        "Invalid EPUB path component"
    );
    let name = name.to_string_lossy();
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    ensure!(
        !matches!(
            device.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) && !["COM", "LPT"].iter().any(|prefix| {
            device.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1"
                        | "2"
                        | "3"
                        | "4"
                        | "5"
                        | "6"
                        | "7"
                        | "8"
                        | "9"
                        | "\u{b9}"
                        | "\u{b2}"
                        | "\u{b3}"
                )
            })
        }),
        "Unsupported device EPUB path"
    );
    Ok(())
}

#[cfg(not(windows))]
fn open_platform(path: &Path) -> Result<File> {
    ensure!(
        path.metadata()?.is_file(),
        "The EPUB path is not a regular file"
    );
    Ok(File::open(path)?)
}

//! Native Recycle Bin removal of an authorized archive EPUB or folder.

use std::{
    cell::RefCell,
    fs::OpenOptions,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::Rc,
};

use windows::{
    Win32::{
        Foundation::E_ABORT,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
        UI::Shell::{
            FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation,
            IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
            SHCreateItemFromParsingName, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
    core::{HRESULT, PCWSTR, Ref, implement},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
};

use super::*;

/// What actually happened to an authorized target after a recycle request.
#[derive(Debug)]
pub enum RecycleOutcome {
    /// The authorized item left its path and is confirmed at this Recycle Bin path.
    Recycled(PathBuf),
    /// The authorized item is still at its path and the shell reported no
    /// other removal. Nothing was removed.
    Kept(NotRecycled),
    /// The effect is partial or could not be confirmed: the item left its path
    /// without a matching Recycle Bin item, or part of a folder's contents was
    /// recycled. Something at this path may be in the Recycle Bin. Reconcile
    /// against the filesystem before changing records.
    Unconfirmed(io::Error),
}

#[derive(Debug)]
pub enum NotRecycled {
    Cancelled,
    /// Windows could only remove the item permanently, so it was refused.
    PermanentOnly,
    Failed(io::Error),
}

impl ExistingTarget {
    /// Move this archive EPUB or folder from `change_epub` or `change_folder`
    /// to the Windows Recycle Bin. Refuses every item the shell reports it
    /// cannot recycle instead of letting it be deleted permanently.
    ///
    /// Call on a worker that has not entered a multithreaded COM apartment.
    /// `Err` means the target was refused before any removal was attempted.
    /// Cancellation is honored until the shell operation starts.
    pub fn recycle(&self, cancelled: impl Fn() -> bool) -> io::Result<RecycleOutcome> {
        if self.location.archive.is_none()
            || self.access != Access::Change
            || self.location.kind == Kind::CacheFile
        {
            return Err(invalid_path());
        }
        if cancelled() {
            return Ok(RecycleOutcome::Kept(NotRecycled::Cancelled));
        }
        // These handles deny rename and deletion of every ancestor until the
        // outcome is settled. The target itself stays closed for the shell.
        let directories = self.location.open_parents(0)?;
        if directories.identities()? != self.parents {
            return Err(changed_target());
        }
        let path = {
            let file = self.open_shared(&directories.current)?;
            if self.revision != revision(&file, self.location.kind, self.access)? {
                return Err(changed_target());
            }
            shell_path(&final_path(&file)?)?
        };
        if cancelled() {
            return Ok(RecycleOutcome::Kept(NotRecycled::Cancelled));
        }
        let report = Rc::new(RefCell::new(Report::default()));
        let result = recycle_with_shell(&path, &report);
        let report = report.take();
        let (removed, others): (Vec<_>, Vec<_>) = report.removed.into_iter().partition(|removed| {
            removed
                .item
                .as_deref()
                .is_some_and(|item| same_path(item, &path))
        });
        let removed = removed.into_iter().next();
        // From here on the shell may have acted, so every error is unconfirmed.
        let unconfirmed = |error: &str| RecycleOutcome::Unconfirmed(io::Error::other(error));
        // A folder the shell cannot move whole may be recycled item by item, so a
        // failure can leave part of its contents in the Recycle Bin.
        if others.iter().any(|other| other.result.is_ok()) {
            return Ok(unconfirmed("part of the folder's contents was recycled"));
        }
        if let Some(removed) = removed.as_ref().filter(|removed| removed.result.is_ok()) {
            return Ok(match &removed.created {
                Some(created) => match self.is_identity_at(created) {
                    Ok(true) => RecycleOutcome::Recycled(created.clone()),
                    Ok(false) => unconfirmed("the Recycle Bin item is not the authorized target"),
                    Err(error) => RecycleOutcome::Unconfirmed(error),
                },
                None => unconfirmed("Windows removed the target without a Recycle Bin item"),
            });
        }
        let reason = if report.permanent_only {
            NotRecycled::PermanentOnly
        } else {
            NotRecycled::Failed(match (result, removed) {
                (Err(error), _) => error,
                (Ok(()), Some(removed)) => shell_error(removed.result),
                (Ok(()), None) => io::Error::other("Windows did not recycle the target"),
            })
        };
        Ok(match self.is_present(&directories.current) {
            Ok(true) => RecycleOutcome::Kept(reason),
            Ok(false) => unconfirmed("the target left its path although recycling was refused"),
            Err(error) => RecycleOutcome::Unconfirmed(error),
        })
    }

    fn open_shared(&self, directory: &File) -> io::Result<File> {
        let (data, kind) = match self.location.kind {
            Kind::Folder => (FILE_LIST_DIRECTORY, FILE_DIRECTORY_FILE),
            Kind::Epub | Kind::CacheFile => (FILE_READ_DATA, FILE_NON_DIRECTORY_FILE),
        };
        let file = open_at(
            directory,
            &self.location.name,
            FILE_READ_ATTRIBUTES | data,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            kind,
        )?;
        let resolved = resolved_leaf(&file)?;
        validate_name(&resolved)?;
        validate_kind(&resolved, self.location.kind)?;
        Ok(file)
    }

    fn is_present(&self, directory: &File) -> io::Result<bool> {
        match self.open_shared(directory) {
            Ok(file) => Ok(self.same_file(&file)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn is_identity_at(&self, path: &Path) -> io::Result<bool> {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        self.same_file(&file)
    }

    fn same_file(&self, file: &File) -> io::Result<bool> {
        // A rename keeps the file ID. Creation time is not compared because
        // NTFS tunneling can give a new occupant of the name the old value.
        let actual = file_identity(file, 0)?;
        let expected = self.revision.identity;
        Ok(actual.volume == expected.volume && actual.file == expected.file)
    }
}

/// The shell does not parse every `\\?\` form. Return the equivalent Win32 path.
fn shell_path(path: &Path) -> io::Result<PathBuf> {
    let units = wide(path.as_os_str());
    let verbatim = wide(OsStr::new(r"\\?\"));
    let unc = wide(OsStr::new(r"\\?\UNC\"));
    let converted = if units.starts_with(&unc) {
        [&wide(OsStr::new(r"\\"))[..], &units[unc.len()..]].concat()
    } else if units.starts_with(&verbatim) {
        units[verbatim.len()..].to_vec()
    } else {
        units
    };
    let path = PathBuf::from(OsString::from_wide(&converted));
    if !matches!(
        path.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(..))
    ) {
        return Err(invalid_path());
    }
    Ok(path)
}

fn same_path(left: &Path, right: &Path) -> bool {
    crate::archive_storage::same_name(left.as_os_str(), right.as_os_str())
}

fn recycle_with_shell(path: &Path, report: &Rc<RefCell<Report>>) -> io::Result<()> {
    let _apartment = Apartment::enter()?;
    perform(path, report).map_err(|error| shell_error(error.code()))
}

fn perform(path: &Path, report: &Rc<RefCell<Report>>) -> windows::core::Result<()> {
    let target: Vec<u16> = wide(path.as_os_str()).into_iter().chain([0]).collect();
    let sink: IFileOperationProgressSink = Progress {
        report: Rc::clone(report),
    }
    .into();
    // SAFETY: COM is initialized on this thread for the lifetime of these
    // interfaces, and the path buffer outlives the synchronous parse. The sink
    // is not agile, so COM delivers its callbacks on this STA only.
    unsafe {
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        // FOF_NO_UI would otherwise allow a silent permanent delete when the
        // item cannot be recycled. The progress sink refuses that case.
        operation.SetOperationFlags(FOF_NO_UI | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE)?;
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(target.as_ptr()), None)?;
        operation.DeleteItem(&item, None)?;
        operation.Advise(&sink)?;
        operation.PerformOperations()?;
    }
    Ok(())
}

#[derive(Default)]
struct Report {
    permanent_only: bool,
    removed: Vec<Removed>,
}

struct Removed {
    item: Option<PathBuf>,
    result: HRESULT,
    created: Option<PathBuf>,
}

#[implement(IFileOperationProgressSink, Agile = false)]
struct Progress {
    report: Rc<RefCell<Report>>,
}

impl IFileOperationProgressSink_Impl for Progress_Impl {
    fn PreDeleteItem(&self, flags: u32, _item: Ref<IShellItem>) -> windows::core::Result<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.report.borrow_mut().permanent_only = true;
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _flags: u32,
        item: Ref<IShellItem>,
        result: HRESULT,
        created: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        self.report.borrow_mut().removed.push(Removed {
            item: item.ok().ok().and_then(item_path),
            result,
            created: created.ok().ok().and_then(item_path),
        });
        Ok(())
    }

    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _result: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

fn item_path(item: &IShellItem) -> Option<PathBuf> {
    // SAFETY: The shell returns a CoTaskMem string owned by the caller.
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_hstring().to_os_string();
        CoTaskMemFree(Some(name.0.cast()));
        Some(PathBuf::from(path))
    }
}

fn shell_error(code: HRESULT) -> io::Error {
    let win32 = code.0 as u32 & 0xffff;
    if win32 != 0 && code == HRESULT::from_win32(win32) {
        io::Error::from_raw_os_error(win32 as i32)
    } else {
        io::Error::other(windows::core::Error::from_hresult(code))
    }
}

struct Apartment;

impl Apartment {
    fn enter() -> io::Result<Self> {
        // SAFETY: Each successful initialization, including S_FALSE, is
        // balanced on this same thread when the guard drops.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok() }
            .map_err(|error| shell_error(error.code()))?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: The guard drops on the thread that entered the apartment.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests;

//! Live notice of external changes inside an archive folder (ARC-013).
//!
//! A watch reads the archive's change notifications on one thread and
//! reports only whether its books or folders may have changed, never which:
//! the owner of the archive's Library reconciles the whole archive, so
//! identity decisions always see every file (BE-009). Changes inside
//! Archeion's own storage are ignored, as discovery ignores them. A lost
//! notification batch counts as a change, and a watch that stops reports
//! why instead of falling silent.

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf},
    ptr,
    sync::{Arc, Mutex, PoisonError},
    thread,
};

use windows_sys::{
    Wdk::Storage::FileSystem::FILE_OPEN,
    Win32::{
        Foundation::{ERROR_NOTIFY_ENUM_DIR, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM,
            FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            ReadDirectoryChangesW,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
        },
    },
};

use crate::{
    archive_storage::{
        is_archive_storage_name,
        windows::{open_at, reopen_overlapped},
    },
    operation_targets::ArchiveTargets,
};

/// The largest notification buffer a network share accepts. The kernel
/// keeps changes of this size between reads before it reports an overflow.
const BUFFER_BYTES: usize = 64 * 1024;
/// Names, attributes, sizes and writes. Reading a book changes none of
/// these, so a reconciliation never reports itself. Attributes matter
/// because discovery skips hidden system folders at the top level.
const FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_DIR_NAME
    | FILE_NOTIFY_CHANGE_ATTRIBUTES
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE;
/// `FILE_NOTIFY_INFORMATION` up to its name.
const RECORD_HEADER: usize = 12;

/// What a watch saw since it was last asked.
#[derive(Debug, Default)]
pub struct Observed {
    /// The archive's books or folders may have changed.
    pub changed: bool,
    /// Notifications were lost; `changed` is also set.
    pub overflowed: bool,
    /// The watch stopped and reports nothing more.
    pub interrupted: Option<io::Error>,
}

/// Watches an archive folder and everything below it until dropped.
pub struct ArchiveWatch {
    observed: Arc<Mutex<Observed>>,
    stop: OwnedHandle,
    thread: Option<thread::JoinHandle<()>>,
}

impl ArchiveWatch {
    /// Starts watching `archive`. Every change made after this returns is
    /// observed. `wake` runs on the watch's thread whenever there is news to
    /// [`take`](Self::take); it must not block.
    pub fn start(archive: &ArchiveTargets, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let listed = archive.open_root()?;
        // Delete sharing lets the user rename or remove the folder while it
        // is watched; the watch then reports the interruption.
        let directory = reopen_overlapped(
            &listed,
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )?;
        drop(listed);
        let mut reader = Reader {
            directory,
            buffer: vec![0; BUFFER_BYTES / size_of::<u32>()].into_boxed_slice(),
            overlapped: Box::default(),
            completion: event()?,
            pending: false,
        };
        reader.issue()?;
        let stop = event()?;
        let stopped = stop.try_clone()?;
        let observed = Arc::new(Mutex::new(Observed::default()));
        let shared = Arc::clone(&observed);
        let thread = thread::Builder::new()
            .name("archive-watch".into())
            .spawn(move || watch(reader, &stopped, &shared, &wake))?;
        Ok(Self {
            observed,
            stop,
            thread: Some(thread),
        })
    }

    /// Returns what was seen since the last call and starts afresh.
    pub fn take(&self) -> Observed {
        std::mem::take(&mut self.observed.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Drop for ArchiveWatch {
    fn drop(&mut self) {
        // SAFETY: The event handle is live until this watch is dropped.
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(mut reader: Reader, stop: &OwnedHandle, observed: &Mutex<Observed>, wake: &dyn Fn()) {
    loop {
        let mut seen = Observed::default();
        match reader.wait(stop) {
            None => return,
            Some(Ok(0)) => seen.overflowed = true,
            Some(Ok(bytes)) => seen.changed = reader.affects_archive(bytes),
            Some(Err(error)) if error.raw_os_error() == Some(ERROR_NOTIFY_ENUM_DIR as i32) => {
                seen.overflowed = true;
            }
            Some(Err(error)) => seen.interrupted = Some(error),
        }
        if seen.interrupted.is_none()
            && let Err(error) = reader.issue()
        {
            seen.interrupted = Some(error);
        }
        let stopped = seen.interrupted.is_some();
        if seen.changed || seen.overflowed || stopped {
            let mut current = observed.lock().unwrap_or_else(PoisonError::into_inner);
            current.changed |= seen.changed || seen.overflowed;
            current.overflowed |= seen.overflowed;
            if seen.interrupted.is_some() {
                current.interrupted = seen.interrupted;
            }
            drop(current);
            wake();
        }
        if stopped {
            return;
        }
    }
}

/// One outstanding notification read. The kernel writes into the buffer
/// and the `OVERLAPPED` until the read completes, so both live on the heap
/// and a pending read is cancelled and awaited before they are freed.
struct Reader {
    directory: File,
    /// `u32` keeps the buffer aligned as the records require.
    buffer: Box<[u32]>,
    overlapped: Box<OVERLAPPED>,
    completion: OwnedHandle,
    pending: bool,
}

// SAFETY: The only raw pointer in a `Reader` is the event handle in its
// `OVERLAPPED`, which copies the `completion` handle the reader owns. Moving
// the reader to another thread moves that ownership with it, and Windows
// handles may be used from any thread.
unsafe impl Send for Reader {}

impl Reader {
    fn issue(&mut self) -> io::Result<()> {
        *self.overlapped = OVERLAPPED {
            hEvent: self.completion.as_raw_handle(),
            ..Default::default()
        };
        // SAFETY: The handle, buffer and OVERLAPPED stay alive and unmoved
        // until the read completes; `Drop` cancels and awaits it.
        let issued = unsafe {
            ReadDirectoryChangesW(
                self.directory.as_raw_handle(),
                self.buffer.as_mut_ptr().cast(),
                BUFFER_BYTES as u32,
                1,
                FILTER,
                ptr::null_mut(),
                &mut *self.overlapped,
                None,
            )
        };
        if issued == 0 {
            return Err(io::Error::last_os_error());
        }
        self.pending = true;
        Ok(())
    }

    /// Waits for the outstanding read. `None` when `stop` is set first.
    fn wait(&mut self, stop: &OwnedHandle) -> Option<io::Result<usize>> {
        // The wait reports the first signalled handle, so `stop` comes first:
        // a stream of changes must not keep the watch from stopping.
        let events = [stop.as_raw_handle(), self.completion.as_raw_handle()];
        // SAFETY: Both event handles are live for this wait.
        let signalled = unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, INFINITE) };
        if signalled != WAIT_OBJECT_0 + 1 {
            return if signalled == WAIT_OBJECT_0 {
                None
            } else {
                Some(Err(io::Error::last_os_error()))
            };
        }
        let mut bytes = 0;
        // SAFETY: The completion event is set, so the read has finished.
        let finished = unsafe {
            GetOverlappedResult(
                self.directory.as_raw_handle(),
                &*self.overlapped,
                &mut bytes,
                0,
            )
        };
        self.pending = false;
        Some(if finished == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(bytes as usize)
        })
    }

    /// Whether any record in the completed batch can change what discovery
    /// finds. A malformed batch counts as a change.
    fn affects_archive(&self, bytes: usize) -> bool {
        // SAFETY: Viewing initialized `u32`s as bytes is always valid.
        let buffer = unsafe {
            std::slice::from_raw_parts(
                self.buffer.as_ptr().cast::<u8>(),
                self.buffer.len() * size_of::<u32>(),
            )
        };
        let Some(batch) = buffer.get(..bytes) else {
            return true;
        };
        records(batch).any(|record| record.is_none_or(|name| affects(&self.directory, &name)))
    }
}

/// Whether a change to `name` below the archive `directory` can change what
/// discovery finds.
fn affects(directory: &File, name: &Path) -> bool {
    let mut names = Vec::new();
    for component in name.components() {
        let Component::Normal(name) = component else {
            return true;
        };
        names.push(name);
    }
    let (Some(&first), Some(&last)) = (names.first(), names.last()) else {
        return true;
    };
    if names.iter().any(|&name| is_archive_storage_name(name)) {
        return false;
    }
    // Discovery skips protected system folders at the archive's top level,
    // such as a volume's Recycle Bin.
    let protected = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
    if attributes(directory, Path::new(first)).is_some_and(|attributes| {
        attributes & FILE_ATTRIBUTE_DIRECTORY != 0 && attributes & protected == protected
    }) {
        return false;
    }
    if may_be_epub(last) {
        return true;
    }
    // Other files are not books. A folder, or a name that is gone and may
    // have been one, changes the archive's topology.
    attributes(directory, name).is_none_or(|attributes| attributes & FILE_ATTRIBUTE_DIRECTORY != 0)
}

/// Attributes of `name` below `directory`, without following links.
fn attributes(directory: &File, name: &Path) -> Option<u32> {
    let file = open_at(
        directory,
        name.as_os_str(),
        FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN,
        0,
    )
    .ok()?;
    file.metadata()
        .ok()
        .map(|metadata| metadata.file_attributes())
}

impl Drop for Reader {
    fn drop(&mut self) {
        if !self.pending {
            return;
        }
        let mut bytes = 0;
        // SAFETY: The read is pending on this handle. Waiting for its result
        // guarantees the kernel no longer uses the buffer or OVERLAPPED.
        unsafe {
            CancelIoEx(self.directory.as_raw_handle(), &*self.overlapped);
            GetOverlappedResult(
                self.directory.as_raw_handle(),
                &*self.overlapped,
                &mut bytes,
                1,
            );
        }
    }
}

/// The names in a batch of `FILE_NOTIFY_INFORMATION` records, relative to
/// the watched folder. `None` for a record that does not fit the batch.
fn records(batch: &[u8]) -> impl Iterator<Item = Option<PathBuf>> + '_ {
    let mut offset = Some(0usize);
    std::iter::from_fn(move || {
        let start = offset.take()?;
        let field = |at: usize| {
            let bytes = batch.get(start + at..start + at + 4)?;
            Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
        };
        let (Some(next), Some(length)) = (field(0), field(8)) else {
            return Some(None);
        };
        let Some(name) = batch
            .get(start + RECORD_HEADER..start + RECORD_HEADER + length)
            .filter(|name| name.len() % 2 == 0)
        else {
            return Some(None);
        };
        // A later record starts past this one's header; the batch ends at 0.
        if next != 0 {
            if next < RECORD_HEADER {
                return Some(None);
            }
            offset = start.checked_add(next);
        }
        let wide: Vec<u16> = name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&unit| u16::from_le_bytes(unit))
            .collect();
        Some(Some(PathBuf::from(OsString::from_wide(&wide))))
    })
}

/// An EPUB name, or a short 8.3 alias that may stand for one.
fn may_be_epub(name: &OsStr) -> bool {
    Path::new(name).extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("epub") || extension.eq_ignore_ascii_case("epu")
    })
}

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: Null name and attributes request a private, unnamed,
    // manual-reset event.
    owned(unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) })
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Callers pass a newly created handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

#[cfg(test)]
mod tests;

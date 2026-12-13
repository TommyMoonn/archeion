//! Recursive discovery of an archive's folders and EPUB files.
//!
//! Every folder and file is opened relative to its already open parent, and
//! the kernel refuses to follow reparse points, so discovery stays inside the
//! selected directory tree and cannot loop. A scan reports what it could not
//! examine instead of treating it as empty. Facts from earlier scans are
//! reused for EPUBs whose revision is unchanged.

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::File,
    io,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use epub::SourceMetadata;
use serde::{Deserialize, Serialize};
use windows_sys::{
    Wdk::Storage::FileSystem::{FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN},
    Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_ATTRIBUTE_SYSTEM, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
        GetVolumeInformationByHandleW,
    },
};

use crate::{
    archive_scan::source_cache::{Revision, SourceCache},
    archive_storage::{
        is_archive_storage_name, same_name,
        windows::{DirectoryEntry, open_at, read_directory},
    },
    derived_cache,
    operation_targets::{ArchiveTargets, Identity, file_id, validate_name},
};

pub(crate) mod snapshot;
mod source_cache;

pub use source_cache::CacheWarning;

/// Hard limit on folder nesting below the archive root. Discovery holds one
/// open directory handle per level.
pub const MAX_FOLDER_DEPTH: usize = 64;
/// Hard limit on EPUB inspections that run at once. Each holds the only open
/// handle to its EPUB and that EPUB's parsed package.
pub const MAX_INSPECTIONS: usize = 4;
/// EPUBs waiting for an inspector. A queued EPUB keeps its folder open.
const QUEUED_EPUBS: usize = 64;
/// Diagnostics are kept short so that damaged EPUBs cannot grow results or the cache.
const MAX_DIAGNOSTIC_BYTES: usize = 512;
const NAME_SURROGATE: u32 = 0x2000_0000;
// The volume keeps a file's ID for its lifetime, across renames and moves
// (FILE_SUPPORTS_OPEN_BY_FILE_ID). FAT volumes derive IDs from the directory
// entry instead, so a moved file changes ID and a new file can reuse one.
const STABLE_FILE_IDS: u32 = 0x0100_0000;

/// The folders and EPUB files found under an archive root. Paths are relative
/// to the root and sorted.
#[derive(Debug)]
pub struct ArchiveScan {
    pub folders: Vec<PathBuf>,
    pub books: Vec<ScannedBook>,
    /// Entries this scan found but did not examine or follow, sorted by path.
    pub issues: Vec<ScanIssue>,
    pub work: ScanWork,
    /// Problems with the cache of source facts. The result is complete anyway.
    pub cache_warnings: Vec<CacheWarning>,
    pub(crate) archive: Identity,
    /// Digest of the source facts belonging to this scan, not the current disk file.
    pub(crate) source_digest: Option<[u8; 32]>,
}

impl ArchiveScan {
    /// Whether this scan examined everything at `path`, so that a book absent
    /// from the result is absent from the archive. False under a folder that
    /// could not be listed and at an entry that was not examined.
    pub fn examined(&self, path: &Path) -> bool {
        !self
            .issues
            .iter()
            .any(|issue| !matches!(issue.kind, IssueKind::Link) && within(path, &issue.path))
    }
}

#[derive(Debug)]
pub struct ScannedBook {
    pub path: PathBuf,
    pub bytes: u64,
    /// Last write time as a Windows FILETIME.
    pub modified: i64,
    /// Last change time as a Windows FILETIME.
    pub(crate) changed: i64,
    /// Present when the volume keeps file IDs stable and the file could be opened.
    pub file: Option<FileKey>,
    pub inspection: Inspection,
}

impl ScannedBook {
    fn revision(&self) -> Revision {
        Revision {
            bytes: self.bytes,
            modified: self.modified,
            changed: self.changed,
        }
    }
}

/// A file's identity on its volume. It survives renames and moves within the
/// volume but not a copy. An overwrite in place keeps it, so it identifies the
/// file, not the publication.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FileKey {
    pub volume: u64,
    pub id: [u8; 16],
}

/// What inspecting an EPUB found. Every outcome except `Unreadable` is cached
/// with the file's revision.
#[derive(Debug)]
pub enum Inspection {
    Metadata(Box<SourceMetadata>),
    /// Not a usable EPUB package. The message is for diagnostics only and is
    /// at most 512 bytes.
    Invalid(String),
    /// The file could not be read, for example because another program holds it.
    Unreadable(io::ErrorKind),
}

#[derive(Debug)]
pub struct ScanIssue {
    pub path: PathBuf,
    pub kind: IssueKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IssueKind {
    /// A folder that could not be listed, or was only partly listed.
    Unreadable(io::ErrorKind),
    /// A symbolic link or junction. Its target is outside the archive tree.
    Link,
    /// A folder or EPUB with a name Archeion cannot safely address, or one
    /// that is a placeholder or other non-link reparse point.
    Unsupported,
    /// A folder nested deeper than [`MAX_FOLDER_DEPTH`].
    TooDeep,
}

/// Work counters for measurement and resource review.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScanWork {
    /// EPUBs opened and inspected.
    pub inspected: usize,
    /// EPUBs whose cached facts were reused without opening them.
    pub reused: usize,
    /// The most EPUBs open and inspected at once.
    pub peak_inspections: usize,
}

#[derive(Debug)]
pub enum ScanError {
    /// The archive folder could not be opened or fully listed, or it is no
    /// longer the selected folder.
    Unavailable(io::Error),
    Cancelled,
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(error) => write!(f, "archive folder unavailable: {error}"),
            Self::Cancelled => f.write_str("archive scan cancelled"),
        }
    }
}

impl std::error::Error for ScanError {}

/// Discover the archive's folders and EPUB files and inspect each EPUB's
/// metadata. Setting `cancel` stops the scan with [`ScanError::Cancelled`]. A
/// scan never changes the archive's folders or EPUBs. It refreshes the
/// derived source cache after a complete scan.
pub fn scan(archive: &ArchiveTargets, cancel: &AtomicBool) -> Result<ArchiveScan, ScanError> {
    let root = Arc::new(archive.open_root().map_err(ScanError::Unavailable)?);
    let (cache, mut cache_warnings) = match derived_cache::open(&root, false) {
        Ok(directory) => {
            let (cache, warning) = SourceCache::load(directory.as_ref());
            (cache, warning.into_iter().collect())
        }
        Err(error) => (SourceCache::empty(), vec![CacheWarning::Discarded(error)]),
    };
    // A scan never leaves the root's volume: mount points are links.
    let stable_ids = stable_file_ids(&root);
    let workers = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_INSPECTIONS);
    let counters = Counters::default();
    let (jobs, queue) = mpsc::sync_channel::<Job>(QUEUED_EPUBS);
    let queue = Mutex::new(queue);
    let (finished, results) = mpsc::channel();

    let discovery = thread::scope(|scope| {
        for _ in 0..workers {
            let finished = finished.clone();
            let (queue, counters) = (&queue, &counters);
            scope.spawn(move || inspect_queued(queue, &finished, cancel, counters, stable_ids));
        }
        drop(finished);
        let mut discovery = Discovery {
            jobs,
            cancel,
            cache,
            folders: Vec::new(),
            books: Vec::new(),
            reused: Vec::new(),
            issues: Vec::new(),
        };
        let outcome = discovery.run(Arc::clone(&root));
        let Discovery {
            jobs,
            cache,
            folders,
            books,
            reused,
            issues,
            ..
        } = discovery;
        // The scope joins the inspectors, which finish once the queue closes.
        drop(jobs);
        outcome.map(|()| (cache, folders, books, reused, issues))
    });
    if cancel.load(Ordering::Acquire) {
        return Err(ScanError::Cancelled);
    }
    let (cache, mut folders, found, reused, mut issues) = discovery?;
    let mut outcomes: Vec<Option<Outcome>> =
        std::iter::repeat_with(|| None).take(found.len()).collect();
    for (index, outcome) in results.into_iter().chain(reused) {
        outcomes[index] = Some(outcome);
    }
    let mut books = Vec::with_capacity(found.len());
    for ((path, revision), outcome) in found.into_iter().zip(outcomes) {
        // Every queued EPUB yields an outcome unless the scan was cancelled.
        match outcome {
            Some(Outcome::Inspected { file, inspection }) => books.push(ScannedBook {
                path,
                bytes: revision.bytes,
                modified: revision.modified,
                changed: revision.changed,
                file,
                inspection,
            }),
            Some(Outcome::Removed) => {}
            None => {
                return Err(ScanError::Unavailable(io::Error::other(
                    "an EPUB inspection did not finish",
                )));
            }
        }
    }
    folders.sort();
    books.sort_by(|left, right| left.path.cmp(&right.path));
    issues.sort_by(|left, right| left.path.cmp(&right.path));
    let reused = cache.reused();
    let mut source_digest = cache.digest();
    if !cache.unchanged(&books) {
        let saved = derived_cache::open(&root, true).and_then(|directory| {
            let directory = directory.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            source_cache::save(&directory, &books)
        });
        match saved {
            Ok(digest) => source_digest = Some(digest),
            Err(error) => {
                source_digest = None;
                cache_warnings.push(CacheWarning::NotSaved(error));
            }
        }
    }
    Ok(ArchiveScan {
        folders,
        books,
        issues,
        work: ScanWork {
            inspected: counters.inspected.load(Ordering::Acquire),
            reused,
            peak_inspections: counters.peak_inspections.load(Ordering::Acquire),
        },
        cache_warnings,
        archive: archive.identity(),
        source_digest,
    })
}

fn stable_file_ids(root: &File) -> bool {
    let mut flags = 0;
    // SAFETY: The handle is open for the call, and every optional buffer is
    // null with a zero size.
    let queried = unsafe {
        GetVolumeInformationByHandleW(
            root.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut flags,
            std::ptr::null_mut(),
            0,
        )
    };
    queried != 0 && flags & STABLE_FILE_IDS != 0
}

/// An EPUB to open relative to its folder and inspect.
struct Job {
    index: usize,
    folder: Arc<File>,
    name: OsString,
}

enum Outcome {
    Inspected {
        file: Option<FileKey>,
        inspection: Inspection,
    },
    /// Removed after it was listed.
    Removed,
}

#[derive(Default)]
struct Counters {
    inspected: AtomicUsize,
    inspections: AtomicUsize,
    peak_inspections: AtomicUsize,
}

struct Discovery<'a> {
    jobs: mpsc::SyncSender<Job>,
    cancel: &'a AtomicBool,
    cache: SourceCache,
    folders: Vec<PathBuf>,
    books: Vec<(PathBuf, Revision)>,
    /// Outcomes taken from the cache, by index into `books`.
    reused: Vec<(usize, Outcome)>,
    issues: Vec<ScanIssue>,
}

/// An open folder and the subfolders it still has to visit.
struct Pending {
    directory: Arc<File>,
    path: PathBuf,
    folders: Vec<DirectoryEntry>,
}

impl Discovery<'_> {
    fn run(&mut self, root: Arc<File>) -> Result<(), ScanError> {
        let folders = self
            .list(&root, Path::new(""))
            .map_err(ScanError::Unavailable)?;
        // Depth-first, so open handles stay bounded by the folder depth and the queue.
        let mut stack = vec![Pending {
            directory: root,
            path: PathBuf::new(),
            folders,
        }];
        while let Some(depth) = stack.len().checked_sub(1) {
            self.check_cancel()?;
            let top = &mut stack[depth];
            let Some(entry) = top.folders.pop() else {
                stack.pop();
                continue;
            };
            let path = top.path.join(&entry.name);
            self.folders.push(path.clone());
            // `depth` is the parent's depth below the root.
            if depth >= MAX_FOLDER_DEPTH {
                self.issue(path, IssueKind::TooDeep);
                continue;
            }
            let opened = open_at(
                &top.directory,
                &entry.name,
                FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE,
            );
            let directory = match opened {
                Ok(directory) => Arc::new(directory),
                // Removed since it was listed: nothing remains to examine.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    self.folders.pop();
                    continue;
                }
                Err(error) => {
                    self.issue(path, IssueKind::Unreadable(error.kind()));
                    continue;
                }
            };
            match self.list(&directory, &path) {
                Ok(folders) => stack.push(Pending {
                    directory,
                    path,
                    folders,
                }),
                Err(error) => self.issue(path, IssueKind::Unreadable(error.kind())),
            }
        }
        self.check_cancel()
    }

    /// Queue this directory's EPUBs, record its issues and return its
    /// subfolders. On a listing error, entries already recorded stay; the
    /// caller marks the folder.
    fn list(&mut self, directory: &Arc<File>, path: &Path) -> io::Result<Vec<DirectoryEntry>> {
        let mut folders = Vec::new();
        let mut stopped = false;
        read_directory(directory, |entry| {
            if self.cancel.load(Ordering::Acquire) {
                stopped = true;
                return false;
            }
            self.classify(directory, path, entry, &mut folders);
            true
        })?;
        if stopped {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        Ok(folders)
    }

    fn classify(
        &mut self,
        directory: &Arc<File>,
        parent: &Path,
        entry: DirectoryEntry,
        folders: &mut Vec<DirectoryEntry>,
    ) {
        if is_archive_storage_name(&entry.name) {
            return;
        }
        let folder = entry.attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        // Protected operating system folders, such as a volume's Recycle Bin,
        // exist only at a volume root. Deeper folders belong to the user.
        let protected = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
        if folder && parent.as_os_str().is_empty() && entry.attributes & protected == protected {
            return;
        }
        if !folder && !is_epub_name(&entry.name) {
            return;
        }
        let path = parent.join(&entry.name);
        if entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            let kind = if entry.reparse_tag & NAME_SURROGATE != 0 {
                IssueKind::Link
            } else {
                IssueKind::Unsupported
            };
            if folder {
                self.folders.push(path.clone());
            }
            self.issue(path, kind);
            return;
        }
        if validate_name(&entry.name).is_err() {
            if folder {
                self.folders.push(path.clone());
            }
            self.issue(path, IssueKind::Unsupported);
            return;
        }
        if folder {
            folders.push(entry);
            return;
        }
        let index = self.books.len();
        let revision = Revision {
            bytes: entry.bytes,
            modified: entry.modified,
            changed: entry.changed,
        };
        if let Some(cached) = self.cache.take(&path, revision) {
            self.books.push((path, revision));
            self.reused.push((
                index,
                Outcome::Inspected {
                    file: cached.file,
                    inspection: cached.inspection,
                },
            ));
            return;
        }
        self.books.push((path, revision));
        // Blocks while the queue is full. A send fails only if every inspector
        // has stopped, which leaves this book without an outcome.
        let _ = self.jobs.send(Job {
            index,
            folder: Arc::clone(directory),
            name: entry.name,
        });
    }

    fn issue(&mut self, path: PathBuf, kind: IssueKind) {
        self.issues.push(ScanIssue { path, kind });
    }

    fn check_cancel(&self) -> Result<(), ScanError> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(ScanError::Cancelled);
        }
        Ok(())
    }
}

/// `path` is `ancestor` or below it, comparing names as Windows does.
pub(crate) fn within(path: &Path, ancestor: &Path) -> bool {
    let mut names = path.components();
    ancestor.components().all(|expected| {
        names
            .next()
            .is_some_and(|name| same_name(name.as_os_str(), expected.as_os_str()))
    })
}

fn is_epub_name(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
}

/// The operating system read failure behind an EPUB error, if any. Such a
/// failure is not evidence that the EPUB is malformed. Decoders also report
/// damaged content as `io::Error`, but without an OS error code.
pub(crate) fn read_failure(error: &(dyn std::error::Error + 'static)) -> Option<io::Error> {
    std::iter::successors(Some(error), |cause| cause.source())
        .filter_map(|cause| cause.downcast_ref::<io::Error>())
        .find_map(io::Error::raw_os_error)
        .map(io::Error::from_raw_os_error)
}

fn inspect_queued(
    queue: &Mutex<mpsc::Receiver<Job>>,
    finished: &mpsc::Sender<(usize, Outcome)>,
    cancel: &AtomicBool,
    counters: &Counters,
    stable_ids: bool,
) {
    loop {
        let job = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else {
            return;
        };
        if cancel.load(Ordering::Acquire) {
            continue;
        }
        let now = counters.inspections.fetch_add(1, Ordering::AcqRel) + 1;
        counters.peak_inspections.fetch_max(now, Ordering::AcqRel);
        let outcome = open_and_inspect(&job, stable_ids);
        counters.inspections.fetch_sub(1, Ordering::AcqRel);
        counters.inspected.fetch_add(1, Ordering::AcqRel);
        if finished.send((job.index, outcome)).is_err() {
            return;
        }
    }
}

fn open_and_inspect(job: &Job, stable_ids: bool) -> Outcome {
    // Writers are excluded while the package is read; renames and deletions are not.
    let opened = open_at(
        &job.folder,
        &job.name,
        FILE_READ_DATA | FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_DELETE,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE,
    );
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Outcome::Removed,
        Err(error) => {
            return Outcome::Inspected {
                file: None,
                inspection: Inspection::Unreadable(error.kind()),
            };
        }
    };
    let key = stable_ids
        .then(|| file_id(&file).ok())
        .flatten()
        .map(|(volume, id)| FileKey { volume, id });
    // The inspection consumes the file, so its handle closes before the outcome is reported.
    let inspection = match epub::inspect_open_metadata(file) {
        Ok(metadata) => Inspection::Metadata(Box::new(metadata)),
        Err(error) => match read_failure(error.as_ref()) {
            Some(failure) => Inspection::Unreadable(failure.kind()),
            None => {
                let mut message = format!("{error:#}");
                let mut end = message.len().min(MAX_DIAGNOSTIC_BYTES);
                while !message.is_char_boundary(end) {
                    end -= 1;
                }
                message.truncate(end);
                Inspection::Invalid(message)
            }
        },
    };
    Outcome::Inspected {
        file: key,
        inspection,
    }
}

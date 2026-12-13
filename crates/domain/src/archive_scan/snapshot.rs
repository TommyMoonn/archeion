//! The accepted scan's topology and source references. Source metadata stays
//! in the existing source cache; this manifest never authorizes file effects.

use std::{fs::File, io, path::PathBuf};

use serde::{Deserialize, Serialize};

use super::source_cache::{Revision, SourceCache};
use super::{ArchiveScan, FileKey, Inspection, IssueKind, ScanIssue, ScanWork, ScannedBook};
use crate::{book_catalog::stored_path, operation_targets::Identity};
use std::os::windows::ffi::{OsStrExt, OsStringExt};

#[derive(Deserialize, Serialize)]
#[serde(transparent)]
struct StoredPath(#[serde(with = "stored_path")] Vec<u16>);

impl StoredPath {
    fn from_path(path: &std::path::Path) -> Self {
        Self(path.as_os_str().encode_wide().collect())
    }

    fn into_path(self) -> io::Result<PathBuf> {
        // Paths are descriptive only. Actual effects must still go through
        // ArchiveTargets, including its Windows name and identity checks.
        let path = PathBuf::from(std::ffi::OsString::from_wide(&self.0));
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
            || self.0.contains(&0)
        {
            return Err(invalid("invalid snapshot path"));
        }
        Ok(path)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    path: StoredPath,
    revision: Revision,
    file: Option<FileKey>,
    unreadable: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Issue {
    path: StoredPath,
    kind: StoredIssue,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum StoredIssue {
    Unreadable,
    Link,
    Unsupported,
    TooDeep,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScanSnapshot {
    source_digest: Option<[u8; 32]>,
    folders: Vec<StoredPath>,
    sources: Vec<Source>,
    issues: Vec<Issue>,
}

impl ScanSnapshot {
    pub(crate) fn capture(scan: &ArchiveScan) -> io::Result<Self> {
        if scan.source_digest.is_none()
            && scan
                .books
                .iter()
                .any(|book| !matches!(book.inspection, Inspection::Unreadable(_)))
        {
            return Err(invalid("accepted source facts were not saved"));
        }
        Ok(Self {
            source_digest: scan.source_digest,
            folders: scan
                .folders
                .iter()
                .map(|path| StoredPath::from_path(path))
                .collect(),
            sources: scan
                .books
                .iter()
                .map(|book| Source {
                    path: StoredPath::from_path(&book.path),
                    revision: book.revision(),
                    file: book.file,
                    unreadable: matches!(book.inspection, Inspection::Unreadable(_)),
                })
                .collect(),
            issues: scan
                .issues
                .iter()
                .map(|issue| Issue {
                    path: StoredPath::from_path(&issue.path),
                    kind: match issue.kind {
                        IssueKind::Unreadable(_) => StoredIssue::Unreadable,
                        IssueKind::Link => StoredIssue::Link,
                        IssueKind::Unsupported => StoredIssue::Unsupported,
                        IssueKind::TooDeep => StoredIssue::TooDeep,
                    },
                })
                .collect(),
        })
    }

    pub(crate) fn restore(self, directory: &File, archive: Identity) -> io::Result<ArchiveScan> {
        let mut cache = if let Some(digest) = self.source_digest {
            let (cache, warning) = SourceCache::load(Some(directory));
            if warning.is_some() || cache.digest() != Some(digest) {
                return Err(invalid("snapshot source cache changed or is unavailable"));
            }
            cache
        } else {
            SourceCache::empty()
        };
        let folders = self
            .folders
            .into_iter()
            .map(StoredPath::into_path)
            .collect::<io::Result<Vec<_>>>()?;
        let issues = self
            .issues
            .into_iter()
            .map(|issue| {
                Ok(ScanIssue {
                    path: issue.path.into_path()?,
                    // The cached state records availability, not a live OS error.
                    kind: match issue.kind {
                        StoredIssue::Unreadable => IssueKind::Unreadable(io::ErrorKind::Other),
                        StoredIssue::Link => IssueKind::Link,
                        StoredIssue::Unsupported => IssueKind::Unsupported,
                        StoredIssue::TooDeep => IssueKind::TooDeep,
                    },
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        let mut books = Vec::with_capacity(self.sources.len());
        for source in self.sources {
            let path = source.path.into_path()?;
            let inspection = if source.unreadable {
                Inspection::Unreadable(io::ErrorKind::Other)
            } else {
                let cached = cache
                    .take(&path, source.revision)
                    .ok_or_else(|| invalid("snapshot source facts are missing"))?;
                if cached.file != source.file {
                    return Err(invalid("snapshot file identity differs from source facts"));
                }
                cached.inspection
            };
            books.push(ScannedBook {
                path,
                bytes: source.revision.bytes,
                modified: source.revision.modified,
                changed: source.revision.changed,
                file: source.file,
                inspection,
            });
        }
        if !cache.unchanged(&books)
            || folders.windows(2).any(|pair| pair[0] >= pair[1])
            || books.windows(2).any(|pair| pair[0].path >= pair[1].path)
        {
            return Err(invalid(
                "snapshot topology or source facts are inconsistent",
            ));
        }
        Ok(ArchiveScan {
            folders,
            books,
            issues,
            work: ScanWork::default(),
            cache_warnings: Vec::new(),
            archive,
            source_digest: self.source_digest,
        })
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

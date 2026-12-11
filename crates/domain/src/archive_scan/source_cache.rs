//! Source facts from earlier scans, reused while a file's revision is
//! unchanged so that an unchanged EPUB is not opened again.
//!
//! An entry matches only the same path with the same size, last write time
//! and change time. Windows moves the change time on any write, rename or
//! attribute change, including a copy that keeps the original write time, so
//! a cached file key cannot be carried to a different file.

use std::{
    borrow::Cow,
    collections::{HashMap, hash_map::Entry},
    ffi::OsString,
    fs::File,
    io::{self, Write},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
};

use epub::SourceMetadata;
use serde::{Deserialize, Serialize};

use super::{FileKey, Inspection, ScannedBook};
use crate::{book_catalog::stored_path, derived_cache};

const NAME: &str = "sources.json";
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// The stored format. Change it when the format changes. Facts from another
/// `epub::INSPECTION_VERSION` are also inspected again.
const VERSION: u64 = 1;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Revision {
    pub(super) bytes: u64,
    pub(super) modified: i64,
    pub(super) changed: i64,
}

/// A problem with the cache. The scan result is complete either way.
#[derive(Debug)]
pub enum CacheWarning {
    /// The stored facts could not be read or were damaged or from another
    /// version, so every EPUB was inspected and the cache was rebuilt.
    Discarded(io::Error),
    /// The refreshed facts could not be saved. The next scan inspects again.
    NotSaved(io::Error),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Stored<'a> {
    version: u64,
    inspection: u32,
    sources: Vec<Source<'a>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source<'a> {
    /// Only compared with listed paths, never opened.
    #[serde(with = "stored_path")]
    path: Vec<u16>,
    revision: Revision,
    file: Option<FileKey>,
    facts: Facts<'a>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Facts<'a> {
    Metadata(Cow<'a, Box<SourceMetadata>>),
    Invalid(Cow<'a, str>),
}

pub(super) struct Cached {
    pub(super) file: Option<FileKey>,
    pub(super) inspection: Inspection,
}

/// The facts loaded for one scan. Each matching entry is taken once.
pub(super) struct SourceCache {
    sources: HashMap<PathBuf, (Revision, Cached)>,
    loaded: usize,
    taken: usize,
}

impl SourceCache {
    pub(super) fn empty() -> Self {
        Self {
            sources: HashMap::new(),
            loaded: 0,
            taken: 0,
        }
    }

    /// Load the saved facts. Any problem leaves an empty cache, so every EPUB
    /// is inspected and the cache is rebuilt.
    pub(super) fn load(directory: Option<&File>) -> (Self, Option<CacheWarning>) {
        let Some(directory) = directory else {
            return (Self::empty(), None);
        };
        let stored = match derived_cache::read(directory, NAME, MAX_BYTES) {
            Ok(None) => return (Self::empty(), None),
            Ok(Some(bytes)) => decode(&bytes),
            Err(error) => Err(error),
        };
        match stored {
            Ok(sources) => {
                let loaded = sources.len();
                let cache = Self {
                    sources,
                    loaded,
                    taken: 0,
                };
                (cache, None)
            }
            Err(error) => (Self::empty(), Some(CacheWarning::Discarded(error))),
        }
    }

    /// The cached facts for `path` if its revision is unchanged.
    pub(super) fn take(&mut self, path: &PathBuf, revision: Revision) -> Option<Cached> {
        if self.sources.get(path)?.0 != revision {
            return None;
        }
        self.taken += 1;
        self.sources.remove(path).map(|(_, cached)| cached)
    }

    pub(super) fn reused(&self) -> usize {
        self.taken
    }

    /// Whether the books' cacheable facts are exactly the loaded ones, all reused.
    pub(super) fn unchanged(&self, books: &[ScannedBook]) -> bool {
        let cacheable = books
            .iter()
            .filter(|book| !matches!(book.inspection, Inspection::Unreadable(_)))
            .count();
        self.taken == self.loaded && cacheable == self.loaded
    }
}

fn decode(bytes: &[u8]) -> io::Result<HashMap<PathBuf, (Revision, Cached)>> {
    let stored: Stored = serde_json::from_slice(bytes).map_err(invalid)?;
    if stored.version != VERSION || stored.inspection != epub::INSPECTION_VERSION {
        return Err(invalid(format!(
            "unsupported source cache version {}.{}",
            stored.version, stored.inspection
        )));
    }
    let mut sources = HashMap::with_capacity(stored.sources.len());
    for source in stored.sources {
        let inspection = match source.facts {
            Facts::Metadata(metadata) => Inspection::Metadata(metadata.into_owned()),
            Facts::Invalid(message) => Inspection::Invalid(message.into_owned()),
        };
        let cached = Cached {
            file: source.file,
            inspection,
        };
        match sources.entry(PathBuf::from(OsString::from_wide(&source.path))) {
            Entry::Vacant(entry) => {
                entry.insert((source.revision, cached));
            }
            // A scan saves each path once.
            Entry::Occupied(_) => return Err(invalid("duplicate source cache path")),
        }
    }
    Ok(sources)
}

/// Save the facts of every inspected book. Unreadable books are left out, so
/// they are inspected again.
pub(super) fn save(directory: &File, books: &[ScannedBook]) -> io::Result<()> {
    let sources = books
        .iter()
        .filter_map(|book| {
            let facts = match &book.inspection {
                Inspection::Metadata(metadata) => Facts::Metadata(Cow::Borrowed(metadata)),
                Inspection::Invalid(message) => Facts::Invalid(Cow::Borrowed(message)),
                Inspection::Unreadable(_) => return None,
            };
            Some(Source {
                path: book.path.as_os_str().encode_wide().collect(),
                revision: book.revision(),
                file: book.file,
                facts,
            })
        })
        .collect();
    let mut bytes = Limited(Vec::new());
    let stored = Stored {
        version: VERSION,
        inspection: epub::INSPECTION_VERSION,
        sources,
    };
    serde_json::to_writer(&mut bytes, &stored).map_err(io::Error::from)?;
    derived_cache::write(directory, NAME, &bytes.0)
}

/// Stops serializing at [`MAX_BYTES`], so the stored form is never built in full.
struct Limited(Vec<u8>);

impl Write for Limited {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.0.len() + buf.len() > MAX_BYTES {
            return Err(invalid("source cache exceeds its size limit"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

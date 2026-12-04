use anyhow::{Context, Result, ensure};
use percent_encoding::percent_decode_str;
use std::{
    collections::{HashMap, hash_map::Entry},
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};
use zip::{
    ZipReadOptions,
    read::{ArchiveOffset, Config, HasZipMetadata, OwnedZipFileEntry},
    unstable::read::ZipIterable,
};

use crate::{local_file, xml};

pub const MAX_LOCAL_EPUB_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 32_768;
const MAX_INDEX_BYTES_READ: u64 = 32 * 1024 * 1024;
const MAX_RESOURCE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_RESOURCE_WORK: u64 = 1024 * 1024 * 1024;
const CONTAINER_PATH: &str = "META-INF/container.xml";

/// A bounded EPUB ZIP index and the open source file. Entry names never become host paths.
pub struct Container {
    file: File,
    entries: HashMap<String, OwnedZipFileEntry>,
    remaining_work: u64,
}

impl Container {
    /// Open an explicitly selected local EPUB. Archive membership is authorized by the caller.
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = local_file::open(path)?;
        ensure!(
            file.metadata()?.len() <= MAX_LOCAL_EPUB_BYTES,
            "This EPUB exceeds the 256 MiB local input limit"
        );
        let entries = index(&mut file, MAX_INDEX_BYTES_READ).context("Invalid EPUB container")?;
        ensure!(
            entries.contains_key(CONTAINER_PATH),
            "Missing EPUB container.xml"
        );
        Ok(Self {
            file,
            entries,
            remaining_work: MAX_RESOURCE_WORK,
        })
    }

    pub fn container_xml(&mut self) -> Result<String> {
        self.read_xml(CONTAINER_PATH)
    }

    /// Read the original decompressed member bytes under the container's shared work ceiling.
    pub fn read_resource(&mut self, path: &str) -> Result<Vec<u8>> {
        self.read(path, MAX_RESOURCE_BYTES)
    }

    pub(crate) fn read_xml(&mut self, path: &str) -> Result<String> {
        xml::decode(self.read(path, xml::MAX_XML_BYTES)?)
            .with_context(|| format!("Invalid XML encoding in EPUB entry: {path}"))
    }

    fn read(&mut self, path: &str, limit: u64) -> Result<Vec<u8>> {
        ensure!(valid_entry_path(path), "Unsafe EPUB entry path: {path}");
        let entry = self
            .entries
            .get(path)
            .with_context(|| format!("Missing EPUB entry: {path}"))?;
        let declared = entry.size();
        ensure!(
            declared <= limit,
            "EPUB entry exceeds its decoded byte limit: {path}"
        );
        ensure!(
            !entry.encrypted(),
            "Encrypted EPUB entry is unsupported: {path}"
        );
        let compressed = entry.compressed_size();
        ensure!(
            compressed.saturating_add(declared) <= self.remaining_work,
            "EPUB resource work limit reached: {path}"
        );
        self.remaining_work -= compressed;
        let limit = limit.min(self.remaining_work);
        let result = (|| {
            let mut member = entry
                .as_ref()
                .with_reader(&mut self.file, ZipReadOptions::default())?;
            let mut bytes = Vec::new();
            let read = member.by_ref().take(limit + 1).read_to_end(&mut bytes);
            self.remaining_work = self.remaining_work.saturating_sub(bytes.len() as u64);
            read?;
            ensure!(
                bytes.len() as u64 <= limit,
                "EPUB entry exceeds its read limit"
            );
            ensure!(
                bytes.len() as u64 == declared,
                "EPUB entry size does not match its header"
            );
            Ok(bytes)
        })();
        result.with_context(|| format!("Reading EPUB entry: {path}"))
    }
}

fn index(file: &mut File, read_limit: u64) -> Result<HashMap<String, OwnedZipFileEntry>> {
    let mut reader = IndexReader {
        file,
        remaining: read_limit,
    };
    let mut magic = [0; 4];
    reader.read_exact(&mut magic)?;
    ensure!(
        &magic == b"PK\x03\x04",
        "Expected an EPUB ZIP local file header"
    );

    // Iterate before retaining any directory metadata. The indexed ZIP API allocates from
    // the archive's declared entry count and drops duplicate names.
    let mut zip = ZipIterable::try_new(
        reader,
        Config {
            archive_offset: ArchiveOffset::Known(0),
        },
    )?
    .enforce_header_consistency(true);
    ensure!(
        zip.len() <= MAX_ENTRIES,
        "EPUB container has too many entries"
    );
    let mut entries = HashMap::<String, OwnedZipFileEntry>::new();
    let mut ranges = Vec::with_capacity(zip.len());
    let mut directory_start = None;
    let files = zip.files()?;
    while let Some(item) = files.next() {
        let item = item?;
        let directory_start = *directory_start.get_or_insert_with(|| item.central_header_start());
        let data_start = item.get_metadata().data_start(files.reader_mut())?;
        let data_end = data_start
            .checked_add(item.compressed_size())
            .context("EPUB member extent overflows")?;
        ensure!(
            data_end <= directory_start,
            "EPUB member overlaps its ZIP directory"
        );
        ranges.push((item.header_start(), data_end));
        let name = item.name()?;
        let key = if item.is_dir() {
            name.strip_suffix('/').unwrap_or(&name)
        } else {
            &name
        };
        ensure!(valid_entry_path(key), "Unsafe EPUB entry path: {name}");
        ensure!(!item.is_symlink(), "EPUB entry is a symbolic link: {name}");
        match entries.entry(name.into_owned()) {
            Entry::Vacant(slot) => {
                slot.insert(item.into());
            }
            Entry::Occupied(slot) => anyhow::bail!("Duplicate EPUB entry: {}", slot.key()),
        }
    }
    ranges.sort_unstable();
    ensure!(
        ranges.windows(2).all(|pair| pair[0].1 <= pair[1].0),
        "Overlapping EPUB ZIP members"
    );
    entries.retain(|_, entry| !entry.is_dir());
    Ok(entries)
}

struct IndexReader<'a> {
    file: &'a mut File,
    remaining: u64,
}

impl Read for IndexReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 && !buffer.is_empty() {
            return Err(io::Error::other("EPUB ZIP index work limit reached"));
        }
        let max = buffer.len().min(self.remaining as usize);
        let count = self.file.read(&mut buffer[..max])?;
        self.remaining -= count as u64;
        Ok(count)
    }
}

impl Seek for IndexReader<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

fn valid_entry_path(path: &str) -> bool {
    path.split('/').all(|segment| {
        !matches!(segment, "" | "." | "..")
            && !segment.contains([':', '\\'])
            && !segment.chars().any(char::is_control)
    })
}

/// Resolve an EPUB href against its owning member. The returned key is case-sensitive.
pub fn resolve(base: &str, href: &str) -> Option<String> {
    if !valid_entry_path(base) {
        return None;
    }
    let raw = href.split(['#', '?']).next()?;
    if raw.is_empty() {
        return Some(base.to_owned());
    }
    let mut escapes = raw.split('%').skip(1);
    if escapes.any(|part| {
        !part.as_bytes().get(..2).is_some_and(|hex| {
            hex.iter().all(u8::is_ascii_hexdigit) && !hex.eq_ignore_ascii_case(b"2f")
        })
    }) {
        return None;
    }
    let raw = percent_decode_str(raw).decode_utf8().ok()?;
    let mut parts: Vec<&str> = base
        .rsplit_once('/')
        .map(|(parent, _)| parent.split('/').collect())
        .unwrap_or_default();
    for part in raw.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop()?;
            }
            part if valid_entry_path(part) => parts.push(part),
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    #[test]
    fn bounds_index_reads_and_repeated_member_work_independently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("budget.epub");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file(
            CONTAINER_PATH,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(b"<container/>").unwrap();
        drop(zip.finish().unwrap());

        let mut file = local_file::open(&path).unwrap();
        let error = index(&mut file, 5).unwrap_err();
        assert!(format!("{error:#}").contains("limit"));
        drop(file);

        let mut book = Container::open(&path).unwrap();
        // The 12-byte stored member costs 12 compressed and 12 decoded bytes.
        book.remaining_work = 47;
        assert_eq!(book.read_resource(CONTAINER_PATH).unwrap(), b"<container/>");
        let error = book.read_resource(CONTAINER_PATH).unwrap_err();
        assert!(format!("{error:#}").contains("resource work limit"));
    }
}

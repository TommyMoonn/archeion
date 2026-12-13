//! Archive-scoped readiness manifest, referencing the durable catalog and
//! derived source cache rather than duplicating either store.

use std::{
    collections::{HashMap, HashSet},
    io,
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    Absence, AbsentBook, BookCatalog, BookId, CATALOG, CatalogData, Generation, MAX_CATALOG_BYTES,
    Reconciliation, invalid, path_buf, wide,
};
use crate::{
    archive_scan::snapshot::ScanSnapshot, derived_cache, durable_commit::Revision,
    operation_targets::Identity,
};

const NAME: &str = "library.snapshot";
const VERSION: u32 = 1;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const DIGEST_BYTES: usize = 32;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u32,
    inspection: u32,
    archive: Identity,
    revision: Revision,
    scan: ScanSnapshot,
    present: Vec<BookId>,
    absent: Vec<(BookId, Absence)>,
}

pub(super) fn save(
    catalog: &BookCatalog,
    accepted: &Reconciliation,
    cancel: &AtomicBool,
) -> io::Result<()> {
    if accepted.restored || catalog.archive.identity() != accepted.generation.archive {
        return Err(invalid("snapshot does not describe this archive"));
    }
    let snapshot = Snapshot {
        version: VERSION,
        inspection: epub::INSPECTION_VERSION,
        archive: accepted.generation.archive,
        revision: accepted.generation.revision,
        scan: ScanSnapshot::capture(&accepted.scan)?,
        present: accepted
            .present
            .iter()
            .map(|book| book.id.clone())
            .collect(),
        absent: accepted
            .absent
            .iter()
            .map(|book| (book.book.id.clone(), book.absence))
            .collect(),
    };
    // Prepare the bytes before acquiring the catalog lock.
    let mut bytes = derived_cache::Limited::new(MAX_BYTES);
    use std::io::Write;
    bytes.write_all(&[0; DIGEST_BYTES])?;
    serde_json::to_writer(&mut bytes, &snapshot).map_err(io::Error::from)?;
    let mut bytes = bytes.into_bytes();
    let digest = Sha256::digest(&bytes[DIGEST_BYTES..]);
    bytes[..DIGEST_BYTES].copy_from_slice(&digest);
    catalog
        .directory
        .with_current::<CatalogData, _>(CATALOG, MAX_CATALOG_BYTES, |current| {
            let revision =
                current.map_or_else(Revision::default, |record| record.revisions.generation);
            if revision != accepted.generation.revision {
                return Err(invalid(
                    "snapshot does not describe the current accepted catalog",
                ));
            }
            if cancel.load(Ordering::Acquire) {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            // Serialize publication with catalog changes and other snapshot
            // writers, including work retired and restarted for this archive.
            let root = catalog.archive.open_root()?;
            let directory = derived_cache::open(&root, true)?
                .ok_or_else(|| invalid("snapshot cache directory is missing"))?;
            // Preserve the existing file when the accepted facts are identical.
            if derived_cache::read(&directory, NAME, MAX_BYTES)
                .is_ok_and(|previous| previous.as_deref() == Some(bytes.as_slice()))
            {
                return Ok(());
            }
            derived_cache::write(&directory, NAME, &bytes)
        })
}

pub(super) fn restore(catalog: &BookCatalog) -> io::Result<Option<Reconciliation>> {
    let root = catalog.archive.open_root()?;
    let Some(directory) = derived_cache::open(&root, false)? else {
        return Ok(None);
    };
    let Some(bytes) = derived_cache::read(&directory, NAME, MAX_BYTES)? else {
        return Ok(None);
    };
    let Some((digest, payload)) = bytes.split_at_checked(DIGEST_BYTES) else {
        return Err(invalid("snapshot is truncated"));
    };
    if digest != &Sha256::digest(payload)[..] {
        return Err(invalid("snapshot checksum differs"));
    }
    let snapshot: Snapshot = serde_json::from_slice(payload).map_err(io::Error::from)?;
    let archive = catalog.archive.identity();
    if snapshot.version != VERSION
        || snapshot.inspection != epub::INSPECTION_VERSION
        || snapshot.archive != archive
    {
        return Err(invalid("snapshot schema or archive does not match"));
    }
    let scan = snapshot.scan.restore(&directory, archive)?;
    let current = catalog
        .directory
        .read::<CatalogData>(CATALOG, MAX_CATALOG_BYTES)?;
    let (data, revisions) = current.map_or_else(Default::default, |current| {
        (current.data, current.revisions)
    });
    if snapshot.revision != revisions.generation {
        return Err(invalid("snapshot catalog generation changed"));
    }
    if snapshot.present.len() != scan.books.len()
        || snapshot.present.len() + snapshot.absent.len() != data.books.len()
    {
        return Err(invalid("snapshot membership is incomplete"));
    }
    let entries: HashMap<_, _> = data.books.iter().map(|entry| (&entry.id, entry)).collect();
    let mut seen = HashSet::with_capacity(entries.len());
    let mut present = Vec::with_capacity(snapshot.present.len());
    for (id, source) in snapshot.present.iter().zip(&scan.books) {
        let entry = entries
            .get(id)
            .ok_or_else(|| invalid("snapshot book is unknown"))?;
        if !seen.insert(id)
            || entry.detached
            || entry.path != wide(&source.path)
            || entry.bytes != source.bytes
            || entry.modified != source.modified
        {
            return Err(invalid("snapshot book identity or revision changed"));
        }
        present.push(entry.book());
    }
    let mut absent = Vec::with_capacity(snapshot.absent.len());
    for (id, absence) in &snapshot.absent {
        let entry = entries
            .get(id)
            .ok_or_else(|| invalid("snapshot absent book is unknown"))?;
        if !seen.insert(id) {
            return Err(invalid("snapshot repeats a book identity"));
        }
        absent.push(AbsentBook {
            book: entry.book(),
            path: path_buf(&entry.path),
            title: entry.title.clone(),
            author: entry.author.clone(),
            absence: *absence,
        });
    }
    let generation = Generation {
        archive,
        revision: revisions.generation,
    };
    Ok(Some(Reconciliation {
        generation,
        scan,
        present,
        absent,
        restored: true,
    }))
}

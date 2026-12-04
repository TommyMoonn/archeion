//! Durable receipts for an authorized EPUB copy or replacement.

use std::io::Seek;

use crate::{
    archive_storage::{
        open_owned_directory,
        windows::{OpenMode, discard_staged, open_relative, rename_relative},
    },
    record_file::{open_abandoned_stage, publish, read_bounded},
};

use super::*;

const LAYOUT: &[u8] = b"archeion-native-epub-operations:1\n";
const ACTIVE: &str = "active.json";
const INTENT: &str = "intent.json";
const RECEIPT: &str = "receipt.json";
const ROLLBACK: &str = "rollback.json";
const ORIGINAL: &str = "original.epub";
const CANDIDATE: &str = "candidate.epub";
// Allow the UTF-16 path and one identity per component of an extended Windows path.
const MAX_RECORD: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct FileEvidence {
    identity: Identity,
    revision: SourceRevision,
}

impl FileEvidence {
    fn matches(self, file: &File) -> io::Result<bool> {
        let actual = identity(file)?;
        // NTFS can inherit a previous occupant's creation time after rename.
        Ok(actual.volume == self.identity.volume
            && actual.file == self.identity.file
            && SourceRevision::from_open_file(file)? == self.revision)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    attempt: Active,
    path: Vec<u16>,
    parents: Vec<Identity>,
    original: Option<FileEvidence>,
    candidate: FileEvidence,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Rollback {
    attempt: Active,
    candidate: FileEvidence,
}

/// Filesystem effects known to have happened before recovery stopped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EpubEffect {
    Unconfirmed,
    None,
    OriginalSecured,
    OriginalRestored,
    Installed,
}

/// The durable historical outcome for an attempt. A later edit can change the file.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, tag = "outcome", rename_all = "snake_case")]
pub enum EpubSettlement {
    Cancelled,
    Interrupted,
    Restored,
    Applied {
        revision: SourceRevision,
        // Unknown if the process exited before publishing the receipt.
        cancellation_requested: Option<bool>,
    },
}

#[derive(Debug)]
pub enum EpubOutcome {
    Settled {
        attempt: u64,
        result: EpubSettlement,
    },
    RecoveryRequired {
        attempt: u64,
        effect: EpubEffect,
        error: io::Error,
    },
}

/// Archive-scoped representative Copy import and revision-bound EPUB replacement.
/// Call on a worker. Each attempt ID identifies one request within this archive.
#[derive(Debug)]
pub struct EpubOperations {
    archive: ArchiveTargets,
}

enum Destination<'a> {
    Import(&'a NewTarget),
    Replace(&'a ExistingTarget),
}

impl EpubOperations {
    pub fn open(root: &Path) -> io::Result<Self> {
        Ok(Self {
            archive: ArchiveTargets::open(root)?,
        })
    }

    pub fn copy_import(
        &self,
        attempt: u64,
        source: &ExistingTarget,
        destination: &NewTarget,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<EpubOutcome> {
        self.execute(attempt, source, Destination::Import(destination), cancelled)
    }

    /// Install a separately authorized, already constructed EPUB. The proposal
    /// remains bound to the target revision captured by change_epub.
    pub fn replace(
        &self,
        attempt: u64,
        destination: &ExistingTarget,
        replacement: &ExistingTarget,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<EpubOutcome> {
        self.execute(
            attempt,
            replacement,
            Destination::Replace(destination),
            cancelled,
        )
    }

    /// Reconcile the sole pending attempt before a new attempt may begin.
    pub fn recover(&self) -> io::Result<Option<EpubOutcome>> {
        let journal = self.journal()?;
        let Some(active) = journal.active()? else {
            return Ok(None);
        };
        let result = match journal.open_active_attempt(active) {
            Ok(attempt) => self.reconcile(&journal, &attempt, active),
            Err(error) => outcome(active.id, EpubEffect::Unconfirmed, Err(error)),
        };
        Ok(Some(result))
    }

    /// Read the historical settlement for an existing attempt ID.
    pub fn receipt(&self, id: u64) -> io::Result<Option<EpubSettlement>> {
        let journal = self.journal()?;
        match journal.open_attempt(id) {
            Ok(attempt) => {
                let Some(receipt) = read_receipt(&attempt, id)? else {
                    return Ok(None);
                };
                if let Some(active) = journal.active()?.filter(|active| active.id == id) {
                    receipt.check_active_directory(active)?;
                }
                Ok(Some(receipt.result))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn journal(&self) -> io::Result<Journal> {
        let root = self.archive.path.open(0)?;
        if identity(&root.current)? != self.archive.identity {
            return Err(changed_target());
        }
        let metadata = open_owned_directory(&root.current, NATIVE_METADATA, LAYOUT_V1)?;
        let directory = open_owned_directory(&metadata, "epub-operations", LAYOUT)?;
        let lock = open_relative(&directory, OsStr::new("writer.lock"), OpenMode::LockFile)?;
        verify_leaf(&lock, OsStr::new("writer.lock"))?;
        Ok(Journal {
            directory,
            _metadata: metadata,
            _root: root,
            _lock: lock,
        })
    }

    fn execute(
        &self,
        id: u64,
        source: &ExistingTarget,
        destination: Destination<'_>,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<EpubOutcome> {
        let location = match destination {
            Destination::Import(target) => &target.location,
            Destination::Replace(target) if target.access == Access::Change => &target.location,
            Destination::Replace(_) => return Err(invalid_path()),
        };
        if source.location.archive.is_some()
            || source.location.kind != Kind::Epub
            || source.access != Access::Read
            || location.archive != Some(self.archive.identity)
            || location.kind != Kind::Epub
        {
            return Err(invalid_path());
        }
        let journal = self.journal()?;
        if journal.active()?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "reconcile the pending EPUB operation before starting another",
            ));
        }

        let attempt = journal.attempt(id)?;
        if read_receipt(&attempt, id)?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "EPUB operation ID already has a receipt",
            ));
        }
        // A receipt or the active marker must account for any published intent.
        if read_json::<Intent>(&attempt, INTENT)?.is_some() {
            return Err(invalid(
                "EPUB operation has an intent without an active marker",
            ));
        }

        let source_handle = source.authorize()?;
        let (parents, original, name) = match destination {
            Destination::Import(target) => {
                let target = target.authorize()?;
                (target.directories, None, target.name)
            }
            Destination::Replace(target) => {
                let parents = location.open_parents(FILE_ADD_FILE)?;
                if parents.identities()? != target.parents {
                    return Err(changed_target());
                }
                let original = target.open_checked(&parents.current)?;
                let name = resolved_leaf(&original)?;
                (parents, Some((original, evidence(&target.revision)?)), name)
            }
        };
        // Record and use the canonical leaf for replacement, including a selection via 8.3.
        let ancestry = parents.identities()?;
        let path = location
            .parents
            .iter()
            .chain([&name])
            .map(OsString::as_os_str)
            .collect::<Vec<_>>()
            .join(OsStr::new(r"\"));
        let active = Active {
            id,
            archive: self.archive.identity,
            directory: identity(&attempt)?,
        };
        write_json(&journal.directory, ACTIVE, &active)?;
        stop("claimed");
        let mut effect = EpubEffect::None;
        let result = (|| {
            if cancelled() {
                return journal.settle(&attempt, active, EpubSettlement::Cancelled);
            }
            let mut candidate = open_relative(&attempt, OsStr::new(CANDIDATE), OpenMode::StageFile)
                .map_err(|error| context("create staged EPUB", error))?;
            let expected = evidence(&source.revision)?;
            let mut source_file = source_handle.file();
            let length = source_file.metadata()?.len();
            source_file.rewind()?;
            let copied = io::copy(&mut io::Read::take(source_file, length + 1), &mut candidate)
                .map_err(|error| context("copy EPUB into staging", error))?;
            if copied != length
                || SourceRevision::from_open_file(&candidate)
                    .map_err(|error| context("verify staged EPUB", error))?
                    != expected.revision
            {
                return Err(changed_target());
            }
            if original.is_some() {
                epub::inspect_open_metadata(candidate.try_clone()?).map_err(invalid)?;
            }
            candidate
                .sync_all()
                .map_err(|error| context("flush staged EPUB", error))?;
            stop("staged");
            let intent = Intent {
                attempt: active,
                path: wide(&path),
                parents: ancestry,
                original: original.as_ref().map(|(_, evidence)| *evidence),
                candidate: FileEvidence {
                    identity: identity(&candidate)
                        .map_err(|error| context("identify staged EPUB", error))?,
                    revision: expected.revision,
                },
            };
            write_json(&attempt, INTENT, &intent)?;
            stop("prepared");
            if cancelled() {
                return journal.settle(&attempt, active, EpubSettlement::Cancelled);
            }
            if let Some((original, _)) = &original {
                // Moving the validated handle is the only destructive step. A
                // collision at either name cannot replace someone else's file.
                rename_relative(original, &attempt, OsStr::new(ORIGINAL), false)
                    .map_err(|error| context("secure the authorized original EPUB", error))?;
                effect = EpubEffect::OriginalSecured;
                stop("original-secured");
            }
            rename_relative(&candidate, &parents.current, &name, false)
                .map_err(|error| context("install the staged EPUB", error))?;
            effect = EpubEffect::Installed;
            stop("installed");
            journal.settle(
                &attempt,
                active,
                EpubSettlement::Applied {
                    revision: intent.candidate.revision,
                    cancellation_requested: Some(cancelled()),
                },
            )
        })();
        Ok(outcome(id, effect, result))
    }

    fn reconcile(&self, journal: &Journal, attempt: &File, active: Active) -> EpubOutcome {
        let mut effect = EpubEffect::Unconfirmed;
        let result = (|| {
            if active.archive != self.archive.identity {
                return Err(changed_target());
            }
            if let Some(receipt) = read_receipt(attempt, active.id)? {
                receipt.check_active_directory(active)?;
                effect = match receipt.result {
                    EpubSettlement::Applied { .. } => EpubEffect::Installed,
                    EpubSettlement::Restored => EpubEffect::OriginalRestored,
                    _ => EpubEffect::None,
                };
                journal.clear_active()?;
                return Ok(receipt.result);
            }
            let Some(intent) = read_json::<Intent>(attempt, INTENT)? else {
                if open_abandoned_stage(attempt, ORIGINAL)?.is_some() {
                    return Err(invalid("EPUB recovery original has no published intent"));
                }
                effect = EpubEffect::None;
                return journal.settle(attempt, active, EpubSettlement::Interrupted);
            };
            if intent.attempt != active {
                return Err(invalid("EPUB intent belongs to another attempt"));
            }
            let location = self
                .archive
                .location(Path::new(&OsString::from_wide(&intent.path)), Kind::Epub)?;
            validate_kind(&location.name, Kind::Epub)?;
            let parents = location.open_parents(FILE_ADD_FILE)?;
            if parents.identities()? != intent.parents {
                return Err(changed_target());
            }
            let archived = open_abandoned_stage(attempt, ORIGINAL)?;
            let decision = Rollback {
                attempt: active,
                candidate: intent.candidate,
            };
            let rollback = read_json::<Rollback>(attempt, ROLLBACK)?;
            if rollback.is_some_and(|rollback| rollback != decision || intent.original.is_none()) {
                return Err(invalid(
                    "EPUB rollback does not match the pending replacement",
                ));
            }
            if let Some(original) = &archived {
                let Some(expected) = intent.original else {
                    return Err(invalid("unexpected original in EPUB recovery storage"));
                };
                if !expected.matches(original)? {
                    return Err(changed_target());
                }
                effect = EpubEffect::OriginalSecured;
            }
            let current = match location.open_existing(&parents.current, Access::Read) {
                Ok(file) => Some(file),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error),
            };
            let applied = EpubSettlement::Applied {
                revision: intent.candidate.revision,
                cancellation_requested: None,
            };
            if let Some(current) = current {
                if intent.candidate.matches(&current)? {
                    effect = EpubEffect::Installed;
                    if intent.original.is_some() && archived.is_none() {
                        return Err(invalid("original EPUB recovery bytes are missing"));
                    }
                    return journal.settle(attempt, active, applied);
                }
                if archived.is_none()
                    && let Some(original) = intent.original
                    && original.matches(&current)?
                {
                    let settlement = if rollback.is_some() {
                        effect = EpubEffect::OriginalRestored;
                        EpubSettlement::Restored
                    } else {
                        require_staged_candidate(attempt, intent.candidate)?;
                        effect = EpubEffect::None;
                        EpubSettlement::Interrupted
                    };
                    return journal.settle(attempt, active, settlement);
                }
                return Err(changed_target());
            }
            let Some(original) = archived else {
                if intent.original.is_some() {
                    return Err(changed_target());
                }
                require_staged_candidate(attempt, intent.candidate)?;
                effect = EpubEffect::None;
                return journal.settle(attempt, active, EpubSettlement::Interrupted);
            };
            // Record rollback before moving the original so another restart
            // can distinguish a completed restoration from an untouched target.
            if rollback.is_none() {
                require_staged_candidate(attempt, intent.candidate)?;
                write_json(attempt, ROLLBACK, &decision)?;
            }
            let mut standard = FILE_STANDARD_INFO::default();
            query(&original, FileStandardInfo, &mut standard)?;
            check_changeable(&basic_info(&original)?, &standard)?;
            rename_relative(&original, &parents.current, &location.name, false)?;
            effect = EpubEffect::OriginalRestored;
            stop("restored");
            journal.settle(attempt, active, EpubSettlement::Restored)
        })();
        outcome(active.id, effect, result)
    }
}

struct Journal {
    directory: File,
    _metadata: File,
    _root: Directories,
    _lock: File,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Active {
    id: u64,
    archive: Identity,
    directory: Identity,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    attempt: u64,
    directory: Identity,
    result: EpubSettlement,
}

impl Receipt {
    fn check_active_directory(&self, active: Active) -> io::Result<()> {
        if self.directory != active.directory {
            return Err(invalid("EPUB receipt belongs to another attempt directory"));
        }
        Ok(())
    }
}

impl Journal {
    fn active(&self) -> io::Result<Option<Active>> {
        read_json(&self.directory, ACTIVE)
    }

    fn attempt(&self, id: u64) -> io::Result<File> {
        open_owned_directory(&self.directory, &format!("{id:016x}"), LAYOUT)
    }

    fn open_active_attempt(&self, active: Active) -> io::Result<File> {
        let directory = self.open_attempt(active.id)?;
        if identity(&directory)? != active.directory {
            return Err(changed_target());
        }
        Ok(directory)
    }

    fn open_attempt(&self, id: u64) -> io::Result<File> {
        let name = format!("{id:016x}");
        let directory = open_relative(&self.directory, OsStr::new(&name), OpenMode::Directory)?;
        verify_leaf(&directory, OsStr::new(&name))?;
        open_layout(&directory, LAYOUT)?;
        Ok(directory)
    }

    fn clear_active(&self) -> io::Result<()> {
        let active = open_abandoned_stage(&self.directory, ACTIVE)?
            .ok_or_else(|| invalid("active EPUB operation marker is missing"))?;
        discard_staged(&active)
    }

    fn settle(
        &self,
        attempt: &File,
        active: Active,
        result: EpubSettlement,
    ) -> io::Result<EpubSettlement> {
        write_json(
            attempt,
            RECEIPT,
            &Receipt {
                attempt: active.id,
                directory: active.directory,
                result,
            },
        )?;
        stop("published");
        self.clear_active()?;
        Ok(result)
    }
}

fn read_receipt(directory: &File, id: u64) -> io::Result<Option<Receipt>> {
    let receipt = read_json::<Receipt>(directory, RECEIPT)?;
    if receipt
        .as_ref()
        .is_some_and(|receipt| receipt.attempt != id)
    {
        return Err(invalid("EPUB receipt belongs to another attempt ID"));
    }
    Ok(receipt)
}

fn evidence(revision: &Revision) -> io::Result<FileEvidence> {
    Ok(FileEvidence {
        identity: revision.identity,
        revision: revision.epub.ok_or_else(invalid_path)?,
    })
}

fn require_staged_candidate(attempt: &File, expected: FileEvidence) -> io::Result<()> {
    let candidate = open_abandoned_stage(attempt, CANDIDATE)?
        .ok_or_else(|| invalid("the prepared EPUB is neither staged nor at its destination"))?;
    if !expected.matches(&candidate)? {
        return Err(changed_target());
    }
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(
    directory: &File,
    name: &str,
) -> io::Result<Option<T>> {
    read_bounded(directory, name, MAX_RECORD)?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(invalid))
        .transpose()
}

fn write_json(directory: &File, name: &str, value: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(invalid)?;
    if bytes.len() > MAX_RECORD {
        return Err(invalid("EPUB operation record exceeds its size limit"));
    }
    let stage = format!("{name}.pending");
    if let Some(abandoned) = open_abandoned_stage(directory, &stage)? {
        // Until the atomic rename, a flushed record draft authorizes no effects.
        discard_staged(&abandoned)?;
    }
    publish(directory, &stage, name, &bytes, false)
}

fn outcome(id: u64, effect: EpubEffect, result: io::Result<EpubSettlement>) -> EpubOutcome {
    match result {
        Ok(result) => EpubOutcome::Settled {
            attempt: id,
            result,
        },
        Err(error) => EpubOutcome::RecoveryRequired {
            attempt: id,
            effect,
            error,
        },
    }
}

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

fn context(action: &str, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{action}: {error}"))
}

#[inline]
fn stop(_boundary: &str) {
    #[cfg(test)]
    crate::storage_fault::stop_at("epub-operation", _boundary);
}

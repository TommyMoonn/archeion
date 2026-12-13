//! Application-wide durable preferences scoped to a native installation.

use std::{ffi::OsStr, fs::File, io, path::Path};

use serde::Deserialize;

use crate::{
    archive_storage::{
        DEVELOPMENT_APPLICATION_ID, NATIVE_APPLICATION_ID, open_owned_directory,
        windows::{OpenMode, open_archive, open_relative, resolved_path, verify_leaf},
    },
    durable_commit::{Commit, Revision},
    record_file::{
        Record, RecordData, RecordDirectory, StoreKind, decode_record, read_record, version,
    },
};

mod model;
mod shortcuts;
pub use model::*;
use model::{Revisions, V3Preferences, V3Revisions, V4Preferences, V4Revisions};
pub use shortcuts::{
    ShortcutBinding, ShortcutChange, ShortcutCommand, ShortcutContext, ShortcutOverride,
    ShortcutOverrides, ShortcutScope, ShortcutValidationError,
};

const LAYOUT: &[u8] = b"archeion-native-app-data:1\n";
const PREFERENCES: &str = "preferences.json";
const MAX_PREFERENCES_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub enum Installation {
    Installed,
    Development,
}

impl Installation {
    pub fn identity(self) -> &'static str {
        match self {
            Self::Installed => NATIVE_APPLICATION_ID,
            Self::Development => DEVELOPMENT_APPLICATION_ID,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorPreferences {
    automatic_update_checks: bool,
    confirm_destructive_actions: bool,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorRevisions {
    automatic_update_checks: Revision,
    confirm_destructive_actions: Revision,
}

impl RecordData for Preferences {
    type Revisions = Revisions;
    const VERSION: u64 = 5;

    fn decode(bytes: &[u8]) -> io::Result<Record<Self, Revisions>> {
        let record: Record<Self, Revisions> = match version(bytes)? {
            1 | 2 => {
                let prior: Record<PriorPreferences, PriorRevisions> = decode_record(bytes, 2)?;
                Record {
                    version: prior.version,
                    data: Self {
                        automatic_update_checks: prior.data.automatic_update_checks,
                        confirm_destructive_actions: prior.data.confirm_destructive_actions,
                        ..Self::default()
                    },
                    revisions: Revisions {
                        automatic_update_checks: prior.revisions.automatic_update_checks,
                        confirm_destructive_actions: prior.revisions.confirm_destructive_actions,
                        ..Revisions::default()
                    },
                }
            }
            3 => {
                let prior: Record<V3Preferences, V3Revisions> = decode_record(bytes, 3)?;
                Record {
                    version: prior.version,
                    data: prior.data.into(),
                    revisions: prior.revisions.into(),
                }
            }
            4 => {
                let prior: Record<V4Preferences, V4Revisions> = decode_record(bytes, 4)?;
                Record {
                    version: prior.version,
                    data: prior.data.into(),
                    revisions: prior.revisions.into(),
                }
            }
            _ => decode_record(bytes, Self::VERSION)?,
        };
        record
            .data
            .validate()
            .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;
        record.data.shortcut_overrides.validate_saved()?;
        Ok(record)
    }
}

/// Values and preconditions from one read of the owning installation.
pub struct PreferenceSnapshot<'a> {
    store: &'a PreferencesStore,
    values: Preferences,
    revisions: Revisions,
}

impl PreferenceSnapshot<'_> {
    pub fn values(&self) -> &Preferences {
        &self.values
    }

    pub fn update(&self, change: PreferenceChange) -> io::Result<Commit> {
        self.store.edit(change, Some(&self.revisions))
    }
}

#[derive(Debug)]
pub struct PreferencesStore {
    directory: RecordDirectory,
}

#[cfg(test)]
mod tests;

impl PreferencesStore {
    /// Open relative to the platform's trusted LocalAppData anchor. Never
    /// supply a resource path, a user-selected archive, or a legacy store.
    pub fn open(local_app_data: &Path, installation: Installation) -> io::Result<Self> {
        let data = open_app_data(local_app_data, installation)?;
        Ok(Self {
            directory: RecordDirectory::open(&data, StoreKind::Preferences, |directory| {
                read_record::<Preferences>(directory, PREFERENCES, MAX_PREFERENCES_BYTES)
                    .map(|_| ())
            })?,
        })
    }

    pub fn read(&self) -> io::Result<Preferences> {
        Ok(self.snapshot()?.values)
    }

    pub fn snapshot(&self) -> io::Result<PreferenceSnapshot<'_>> {
        let current = self.directory.read(PREFERENCES, MAX_PREFERENCES_BYTES)?;
        let (values, revisions) = preferences_and_revisions(current);
        Ok(PreferenceSnapshot {
            store: self,
            values,
            revisions,
        })
    }

    /// Set an explicit value against the latest record. Use a snapshot for
    /// decisions based on previously displayed values or queued work.
    pub fn update(&self, change: PreferenceChange) -> io::Result<Commit> {
        self.edit(change, None)
    }

    fn edit(&self, change: PreferenceChange, expected: Option<&Revisions>) -> io::Result<Commit> {
        self.directory
            .edit(PREFERENCES, MAX_PREFERENCES_BYTES, |current| {
                let (mut preferences, mut revisions) = preferences_and_revisions(current);
                let revision = preferences.apply(change, &mut revisions, expected)?;
                preferences
                    .validate()
                    .map_err(|message| io::Error::new(io::ErrorKind::InvalidInput, message))?;
                Ok((preferences, revisions, revision))
            })
    }
}

/// Open the installation's durable data directory from the trusted
/// LocalAppData anchor, creating it on first use.
pub(crate) fn open_app_data(local_app_data: &Path, installation: Installation) -> io::Result<File> {
    let local = open_archive(local_app_data)?;
    resolved_path(&local)?;
    let identity = OsStr::new(installation.identity());
    let app = match open_relative(&local, identity, OpenMode::Directory) {
        Ok(app) => {
            verify_leaf(&app, identity)?;
            app
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            open_relative(&local, identity, OpenMode::CreateDirectory)?
        }
        Err(error) => return Err(error),
    };
    open_owned_directory(&app, "data", LAYOUT)
}

fn preferences_and_revisions(
    current: Option<Record<Preferences, Revisions>>,
) -> (Preferences, Revisions) {
    current.map_or_else(Default::default, |record| (record.data, record.revisions))
}

//! Application-wide durable preferences scoped to a native installation.

use std::{ffi::OsStr, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    archive_storage::{
        DEVELOPMENT_APPLICATION_ID, NATIVE_APPLICATION_ID, open_owned_directory,
        windows::{OpenMode, open_archive, open_relative, resolved_path, verify_leaf},
    },
    durable_commit::{Commit, Revision},
    record_file::{Record, RecordDirectory, StoreKind, read_record},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub automatic_update_checks: bool,
    pub confirm_destructive_actions: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            automatic_update_checks: true,
            confirm_destructive_actions: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum PreferenceChange {
    AutomaticUpdateChecks(bool),
    ConfirmDestructiveActions(bool),
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Revisions {
    automatic_update_checks: Revision,
    confirm_destructive_actions: Revision,
}

impl Revisions {
    fn field(&mut self, change: PreferenceChange) -> &mut Revision {
        match change {
            PreferenceChange::AutomaticUpdateChecks(_) => &mut self.automatic_update_checks,
            PreferenceChange::ConfirmDestructiveActions(_) => &mut self.confirm_destructive_actions,
        }
    }
}

/// Values and preconditions from one read of the owning installation.
pub struct PreferenceSnapshot<'a> {
    store: &'a PreferencesStore,
    values: Preferences,
    revisions: Revisions,
}

impl PreferenceSnapshot<'_> {
    pub fn values(&self) -> Preferences {
        self.values
    }

    pub fn update(&self, change: PreferenceChange) -> io::Result<Commit> {
        let mut revisions = self.revisions;
        self.store.edit(change, Some(*revisions.field(change)))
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
        let data = open_owned_directory(&app, "data", LAYOUT)?;
        Ok(Self {
            directory: RecordDirectory::open(&data, StoreKind::Preferences, |directory| {
                read_record::<Preferences, Revisions>(directory, PREFERENCES, MAX_PREFERENCES_BYTES)
                    .map(|_| ())
            })?,
        })
    }

    pub fn read(&self) -> io::Result<Preferences> {
        Ok(self.snapshot()?.values())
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

    fn edit(&self, change: PreferenceChange, expected: Option<Revision>) -> io::Result<Commit> {
        self.directory
            .edit(PREFERENCES, MAX_PREFERENCES_BYTES, |current| {
                let (mut preferences, mut revisions) = preferences_and_revisions(current);
                let field = revisions.field(change);
                *field = field.advance(expected)?;
                let revision = *field;
                match change {
                    PreferenceChange::AutomaticUpdateChecks(value) => {
                        preferences.automatic_update_checks = value;
                    }
                    PreferenceChange::ConfirmDestructiveActions(value) => {
                        preferences.confirm_destructive_actions = value;
                    }
                }
                Ok((preferences, revisions, revision))
            })
    }
}

fn preferences_and_revisions(
    current: Option<Record<Preferences, Revisions>>,
) -> (Preferences, Revisions) {
    current.map_or_else(Default::default, |record| (record.data, record.revisions))
}

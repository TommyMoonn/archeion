//! Application-wide durable preferences scoped to a native installation.

use std::{ffi::OsStr, fs::File, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    archive_storage::{
        DEVELOPMENT_APPLICATION_ID, NATIVE_APPLICATION_ID, open_owned_directory,
        windows::{OpenMode, open_archive, open_relative, resolved_path, verify_leaf},
    },
    record_file,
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

pub enum PreferenceChange {
    AutomaticUpdateChecks(bool),
    ConfirmDestructiveActions(bool),
}

#[derive(Debug)]
pub struct PreferencesStore {
    directory: File,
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
        let data = open_owned_directory(&app, OsStr::new("data"), LAYOUT)?;
        Ok(Self {
            directory: record_file::open(&data)?,
        })
    }

    pub fn read(&self) -> io::Result<Preferences> {
        Ok(
            record_file::read(&self.directory, PREFERENCES, MAX_PREFERENCES_BYTES)?
                .unwrap_or_default(),
        )
    }

    pub fn update(&self, change: PreferenceChange) -> io::Result<()> {
        record_file::edit(
            &self.directory,
            PREFERENCES,
            MAX_PREFERENCES_BYTES,
            |current| {
                let mut preferences: Preferences = current.unwrap_or_default();
                match change {
                    PreferenceChange::AutomaticUpdateChecks(value) => {
                        preferences.automatic_update_checks = value;
                    }
                    PreferenceChange::ConfirmDestructiveActions(value) => {
                        preferences.confirm_destructive_actions = value;
                    }
                }
                Ok(preferences)
            },
        )
    }
}

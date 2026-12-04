//! Outcomes shared by the domain owners of durable records.

use std::{fmt, io};

/// The order of successful mutations within one field of one record.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Deserialize,
    serde::Serialize,
)]
#[serde(transparent)]
pub struct Revision(u64);

impl Revision {
    pub(crate) fn advance(self, expected: Option<Self>) -> io::Result<Self> {
        if let Some(expected) = expected
            && expected != self
        {
            return Err(io::Error::other(StaleRevision {
                expected,
                current: self,
            }));
        }
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or_else(|| io::Error::other("durable field revision exhausted"))
    }
}

/// A guarded mutation was prepared against an earlier value of its own field.
#[derive(Debug)]
pub struct StaleRevision {
    pub expected: Revision,
    pub current: Revision,
}

impl fmt::Display for StaleRevision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "durable field changed from revision {} to {}",
            self.expected.0, self.current.0
        )
    }
}

impl std::error::Error for StaleRevision {}

/// Returned once a checked, flushed record has atomically replaced its target.
#[derive(Debug)]
pub struct Commit {
    revision: Revision,
}

impl Commit {
    pub(crate) fn new(revision: Revision) -> Self {
        Self { revision }
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// Keep the commit acknowledgment even if the caller's follow-up read fails.
    pub fn refresh<T>(self, read: impl FnOnce() -> io::Result<T>) -> CommitRefresh<T> {
        CommitRefresh {
            commit: self,
            refreshed: read(),
        }
    }
}

#[derive(Debug)]
pub struct CommitRefresh<T> {
    pub commit: Commit,
    pub refreshed: io::Result<T>,
}

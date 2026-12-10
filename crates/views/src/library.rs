//! The Library's readiness for the archive it presents (STATE-008,
//! STATE-050). The host owns reconciliation and publishes one of these
//! states with the archive, so a count or an empty result is never shown
//! before the archive's accepted snapshot exists.

use std::sync::Arc;

use domain::book_catalog::Reconciliation;

#[derive(Clone, Debug)]
pub enum Library {
    /// No accepted snapshot of this archive yet.
    Pending,
    /// The accepted snapshot. It stays presented while the same archive is
    /// reconciled again.
    Ready(Arc<Reconciliation>),
    /// Reconciliation failed and there is no snapshot of this archive to keep.
    Failed(LibraryProblem),
}

/// Why an archive's Library could not be prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryProblem {
    /// The archive folder could not be opened or listed.
    Folder,
    /// The archive's book catalog could not be read or saved.
    Data,
}

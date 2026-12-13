//! Archive operations and durable application data.

#[cfg(windows)]
pub mod archive_registry;
#[cfg(windows)]
pub mod archive_scan;
#[cfg(windows)]
pub mod archive_storage;
#[cfg(windows)]
pub mod archive_watch;
#[cfg(windows)]
pub mod book_catalog;
#[cfg(windows)]
pub mod book_covers;
#[cfg(windows)]
pub mod book_query;
#[cfg(any(windows, test))]
mod cover_thumbnail;
#[cfg(windows)]
mod derived_cache;
#[cfg(windows)]
pub mod durable_commit;
#[cfg(windows)]
pub mod operation_targets;
#[cfg(windows)]
pub mod preferences;
#[cfg(windows)]
pub mod reading_records;
#[cfg(windows)]
mod record_file;
#[cfg(windows)]
pub mod theme;
#[cfg(windows)]
pub use record_file::UnsupportedSchemaVersion;
#[cfg(all(test, windows))]
mod storage_fault;

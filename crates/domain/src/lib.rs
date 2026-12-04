//! Archive operations and durable application data.

#[cfg(windows)]
pub mod archive_storage;
#[cfg(windows)]
pub mod preferences;
#[cfg(windows)]
pub mod reading_records;
#[cfg(windows)]
mod record_file;

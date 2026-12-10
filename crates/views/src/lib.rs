//! Native feature views and window roots.

pub mod archive_manager;
mod commands;
mod host_window;
pub mod library;
#[cfg(test)]
mod tests;

pub use commands::Shortcuts;
pub use host_window::{
    EpubDropBounds, FileInput, FileInputResult, HostWindow, StandaloneSource, WindowContent,
    WindowKind, WindowSetting,
};

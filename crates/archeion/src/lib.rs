//! Native host services.

#[cfg(windows)]
pub mod appearance;
#[cfg(windows)]
pub mod installed_fonts;
#[cfg(windows)]
pub mod native_window;
#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
pub mod storage_paths;
#[cfg(windows)]
pub mod system_appearance;

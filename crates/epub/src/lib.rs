//! EPUB format parsing and validated publication resources.

mod container;
mod local_file;
pub mod location;
mod metadata;
mod navigation;
mod package;
mod protection;
mod xml;

pub use container::{Container, MAX_LOCAL_EPUB_BYTES, ResourceReadError, resolve};
#[cfg(windows)]
pub use local_file::open as open_local_file;
pub use metadata::{INSPECTION_VERSION, SourceMetadata};
pub use navigation::{
    Navigation, NavigationEntry, NavigationIssue, NavigationTarget, ReferenceProblem,
};
pub use package::{
    MAX_COVER_BYTES, ManifestItem, Publication, SpineItem, inspect_metadata, inspect_open_metadata,
    read_open_cover,
};
pub use xml::parse_xml;

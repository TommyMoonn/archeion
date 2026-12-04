//! EPUB format parsing and validated publication resources.

mod container;
mod local_file;
mod navigation;
mod package;
mod protection;
mod xml;

pub use container::{Container, MAX_LOCAL_EPUB_BYTES, resolve};
pub use navigation::{
    Navigation, NavigationEntry, NavigationIssue, NavigationTarget, ReferenceProblem,
};
pub use package::{ManifestItem, Publication, SpineItem};
pub use xml::parse_xml;

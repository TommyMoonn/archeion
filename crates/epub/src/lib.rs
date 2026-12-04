//! EPUB format parsing and validated publication resources.

mod container;
mod local_file;
mod xml;

pub use container::{Container, MAX_LOCAL_EPUB_BYTES, resolve};
pub use xml::parse_xml;

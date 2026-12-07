//! Publication layout, painting and its accessible text.

mod publication_text;
mod text;

pub use publication_text::{
    BlockKind, PublicationStyle, TextBlock, TextLocation, TextRange, publication_text,
};

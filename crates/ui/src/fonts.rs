//! Bundled fonts (AST-007, AST-008, AST-009). The files are embedded so they
//! never load from disk or the network at runtime; `assets/fonts/README.md`
//! records their provenance.

use std::borrow::Cow;

use gpui::App;

// Families as the Windows text system names them. DirectWrite appends the
// default value of a variable font's optical-size axis unless the font marks
// it elidable, so Inter Variable is `Inter Variable Text` and Literata is
// `Literata 12pt`. Installed variable fonts are named the same way.

/// The Interface default (TYP-001).
pub const INTER_VARIABLE: &str = "Inter Variable Text";
/// The Display default (TYP-001).
pub const SOURCE_SERIF_4: &str = "Source Serif 4 Variable";
/// Bundled Reader typefaces, separate from the application defaults (TYP-012).
pub const LITERATA: &str = "Literata 12pt";
pub const ATKINSON_HYPERLEGIBLE: &str = "Atkinson Hyperlegible";

macro_rules! font {
    ($path:literal) => {
        ($path, include_bytes!(concat!("../assets/fonts/", $path)))
    };
}

/// Every bundled font file by its path under `assets/fonts`.
const FILES: [(&str, &[u8]); 8] = [
    font!("inter/InterVariable.ttf"),
    font!("source-serif-4/SourceSerif4Variable-Roman.ttf"),
    font!("literata/Literata[opsz,wght].ttf"),
    font!("literata/Literata-Italic[opsz,wght].ttf"),
    font!("atkinson-hyperlegible/AtkinsonHyperlegible-Regular.ttf"),
    font!("atkinson-hyperlegible/AtkinsonHyperlegible-Italic.ttf"),
    font!("atkinson-hyperlegible/AtkinsonHyperlegible-Bold.ttf"),
    font!("atkinson-hyperlegible/AtkinsonHyperlegible-BoldItalic.ttf"),
];

/// Make the bundled families available to every window. Call before the
/// first window opens.
pub fn register_fonts(cx: &App) -> gpui::Result<()> {
    cx.text_system()
        .add_fonts(FILES.iter().map(|(_, data)| Cow::Borrowed(*data)).collect())
}

#[cfg(test)]
mod tests;

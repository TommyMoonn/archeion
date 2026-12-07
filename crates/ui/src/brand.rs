//! The approved Archeion logo (DSN-007, AST-005). The artwork is embedded so
//! it never loads from disk or the network at runtime; `assets/brand/README.md`
//! records its provenance. It is outside the icon-family preference.

use gpui::{Img, ObjectFit, Rems, Styled, StyledImage, img};

use crate::Theme;

const DARK: &str = "brand/archeion-logo-dark.png";
const LIGHT: &str = "brand/archeion-logo-light.png";

/// Every embedded brand file by its asset path.
pub(crate) const FILES: [(&str, &[u8]); 2] = [
    (
        DARK,
        include_bytes!("../assets/brand/archeion-logo-dark.png"),
    ),
    (
        LIGHT,
        include_bytes!("../assets/brand/archeion-logo-light.png"),
    ),
];

/// The logo for the shown palette's base, `size` square. It is decorative:
/// it sits beside the visible product name, which is text in the Display
/// role, so it adds nothing to the accessibility tree.
pub fn logo(size: Rems, theme: &Theme) -> Img {
    img(variant(theme.dark))
        .size(size)
        .flex_none()
        // The artwork is square; contain keeps its proportions in any box.
        .object_fit(ObjectFit::Contain)
}

/// The light logo on a light base, otherwise the dark logo.
fn variant(dark: bool) -> &'static str {
    if dark { DARK } else { LIGHT }
}

#[cfg(test)]
mod tests;

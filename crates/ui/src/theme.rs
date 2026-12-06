use gpui::{Global, Hsla};

use crate::IconFamily;

/// The resolved application appearance in presentation types. The host
/// publishes it before any window opens and replaces it for every window at
/// once (STR-008).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub canvas: Hsla,
    pub text: Hsla,
    /// Focus indicators and other essential highlights.
    pub focus: Hsla,
    pub icons: IconFamily,
}

impl Global for Theme {}

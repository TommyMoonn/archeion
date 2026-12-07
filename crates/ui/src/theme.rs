use gpui::{Global, Hsla, SharedString};

use crate::{Density, IconFamily};

/// The resolved application appearance in presentation types. The host
/// publishes it before any window opens and replaces it for every window at
/// once (STR-008).
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// Whether the palette has a dark base. Artwork with dark and light
    /// variants, such as the logo, follows it (DSN-007).
    pub dark: bool,
    pub canvas: Hsla,
    pub text: Hsla,
    /// Focus indicators and other essential highlights.
    pub focus: Hsla,
    /// Whether nonessential motion may play: the Animations preference is on
    /// and Windows does not ask for reduced motion (THM-004, A11Y-026). When
    /// false, transitions resolve immediately and busy feedback uses its
    /// static form (INT-024, STATE-046).
    pub animate: bool,
    pub icons: IconFamily,
    /// Spacing density (LAY-009); it never changes type or hit areas.
    pub density: Density,
    /// Font families by role (TYP-002, TYP-004). Each names a bundled or
    /// installed family that is available in this session.
    pub interface: SharedString,
    pub display: SharedString,
    pub monospace: SharedString,
}

impl Global for Theme {}

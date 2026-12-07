//! The one effective application appearance (CLR-002, CLR-003, CLR-016,
//! ST-004, STR-008).
//!
//! Precedence, highest first:
//!
//! 1. An active Windows contrast theme replaces every color with the system
//!    contrast treatment (CLR-020, A11Y-024). It applies during preview too and
//!    never changes the committed selection.
//! 2. A temporary preview candidate.
//! 3. The committed selection: a built-in, System (resolved against the current
//!    operating-system appearance) or an installed custom theme. An unavailable
//!    custom theme keeps its saved identity and resolves to Archeion Dark
//!    (THM-008).

use super::{BuiltinTheme, Color, ResolvedTheme};
use crate::preferences::ThemeSelection;

/// Windows system colors of an active contrast theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContrastColors {
    pub window: Color,
    pub window_text: Color,
    pub highlight: Color,
    pub highlight_text: Color,
    pub hot_light: Color,
    pub gray_text: Color,
}

/// The operating-system inputs to appearance resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemTheme {
    pub dark: bool,
    pub contrast: Option<ContrastColors>,
}

impl SystemTheme {
    /// The built-in that System mode resolves to.
    pub fn builtin(self) -> BuiltinTheme {
        if self.dark {
            BuiltinTheme::Dark
        } else {
            BuiltinTheme::Light
        }
    }
}

/// A theme shown temporarily without being saved. A custom candidate carries
/// its validated, resolved theme because it may not be installed yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeCandidate {
    System,
    Builtin(BuiltinTheme),
    Custom {
        id: String,
        theme: Box<ResolvedTheme>,
    },
}

impl ThemeCandidate {
    /// The selection saved if this candidate is kept.
    pub fn selection(&self) -> ThemeSelection {
        match self {
            Self::System => ThemeSelection::System,
            Self::Builtin(theme) => ThemeSelection::Builtin(*theme),
            Self::Custom { id, .. } => ThemeSelection::Custom(id.clone()),
        }
    }
}

/// What the displayed appearance was resolved from. The committed selection
/// itself stays with its owner; this only distinguishes the shown result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceSource {
    /// `fallback` is set when the saved custom theme is unavailable and
    /// Archeion Dark is shown in its place.
    Committed {
        fallback: bool,
    },
    Preview,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveAppearance {
    pub theme: ResolvedTheme,
    pub source: AppearanceSource,
}

impl EffectiveAppearance {
    pub fn contrast_override(&self) -> bool {
        self.theme.system_contrast_colors().is_some()
    }
}

/// Resolve the displayed application appearance. `installed` returns the
/// resolved theme of an installed, valid custom package.
pub fn resolve_appearance(
    committed: &ThemeSelection,
    preview: Option<&ThemeCandidate>,
    system: SystemTheme,
    installed: impl FnOnce(&str) -> Option<ResolvedTheme>,
) -> EffectiveAppearance {
    let (theme, source) = match preview {
        Some(ThemeCandidate::System) => (
            ResolvedTheme::builtin(system.builtin()),
            AppearanceSource::Preview,
        ),
        Some(ThemeCandidate::Builtin(theme)) => {
            (ResolvedTheme::builtin(*theme), AppearanceSource::Preview)
        }
        Some(ThemeCandidate::Custom { theme, .. }) => {
            ((**theme).clone(), AppearanceSource::Preview)
        }
        None => {
            let (theme, fallback) = match committed {
                ThemeSelection::Builtin(theme) => (ResolvedTheme::builtin(*theme), false),
                ThemeSelection::System => (ResolvedTheme::builtin(system.builtin()), false),
                ThemeSelection::Custom(id) => match installed(id) {
                    Some(theme) => (theme, false),
                    None => (ResolvedTheme::builtin(BuiltinTheme::Dark), true),
                },
            };
            (theme, AppearanceSource::Committed { fallback })
        }
    };
    let theme = match system.contrast {
        Some(colors) => ResolvedTheme::system_contrast(colors),
        None => theme,
    };
    EffectiveAppearance { theme, source }
}

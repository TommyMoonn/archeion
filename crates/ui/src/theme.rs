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
    pub colors: Palette,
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

impl Theme {
    /// Ordinary outlined controls use the quiet structural line in dark
    /// themes. Keep the stronger line for identifying marks and contrast mode.
    pub(crate) fn control_line(&self) -> Hsla {
        if self.dark && !self.colors.contrast {
            self.colors.divider
        } else {
            self.colors.line
        }
    }
}

/// The interface color roles that shared controls paint (CLR-005, CLR-011).
///
/// Under a Windows contrast theme the host fills every role from the system
/// colors (CLR-020, A11Y-024): fills that only tint become the canvas, so
/// state is carried by the highlight color, boundaries and text instead.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub canvas: Hsla,
    /// The navigation plane beside a workspace, such as a sidebar or a
    /// catalog, set apart from the canvas by its fill and one divider.
    pub sidebar: Hsla,
    /// A panel of grouped rows on the canvas, such as a task's entry actions
    /// or a short form, raised just off the canvas behind one divider.
    pub panel: Hsla,
    /// The title bar of the main and Reader windows, and its boundary is
    /// [`Self::divider`].
    pub chrome: Hsla,
    /// The deeper title bar of a utility window, above the content plane.
    pub utility_chrome: Hsla,
    /// The quiet boundary under a utility title bar.
    pub quiet_divider: Hsla,
    /// A caption button under the pointer.
    pub chrome_hover: Hsla,
    pub text: Hsla,
    /// Text and glyphs under the pointer.
    pub text_strong: Hsla,
    /// Glyphs of icon actions at rest.
    pub muted: Hsla,
    /// Focus indicators and other essential highlights.
    pub focus: Hsla,
    /// The boundary of outlined controls and switch tracks, and the
    /// separators inside a menu or picker, whose raised surface can match
    /// [`Self::divider`].
    pub line: Hsla,
    /// The boundary of ghost controls: invisible, except under a contrast
    /// theme, where every control shows its boundary.
    pub quiet_line: Hsla,
    /// Neutral fills while the pointer is over or pressing a control.
    pub hover: Hsla,
    pub pressed: Hsla,
    /// A toggle that is on or selected text, and the text and glyphs on it.
    pub selected: Hsla,
    pub selected_text: Hsla,
    /// The primary action fill by state, and an on switch's track and thumb.
    pub accent: Hsla,
    pub accent_strong: Hsla,
    pub accent_pressed: Hsla,
    pub accent_soft: Hsla,
    pub accent_border: Hsla,
    /// Text and glyphs on an accent fill, such as a checked box.
    pub on_accent: Hsla,
    /// The destructive action fill by state, and the text on it.
    pub danger: Hsla,
    pub danger_strong: Hsla,
    pub danger_pressed: Hsla,
    pub on_danger: Hsla,
    /// Shared surface for controls, book covers and collection toolbars.
    pub surface: Hsla,
    /// Validation messages and the boundary of a field holding invalid text.
    pub error: Hsla,
    /// A recessed well: a switch track that is off and the inside of a
    /// segmented control's frame.
    pub track: Hsla,
    /// The neutral raised fill of a chosen segment, the current navigation
    /// item, a selected list row or a committed picker option, and the text
    /// and glyphs on it.
    pub raised: Hsla,
    pub raised_text: Hsla,
    /// Subtle dividers between rows and groups on the canvas and panels, and
    /// a segmented control's frame.
    pub divider: Hsla,
    /// The surface of a menu or picker, which stays a plain surface under a
    /// contrast theme where [`Self::raised`] becomes the highlight.
    pub popup: Hsla,
    /// The surface of a blocking dialog: the main surface, plain under a
    /// contrast theme.
    pub dialog: Hsla,
    /// The identifying boundary of an unchecked box (A11Y-024), and its fill.
    /// Contrast-mode text fields also use this boundary.
    pub box_line: Hsla,
    pub box_fill: Hsla,
    /// Text and boundaries of unavailable controls under a contrast theme.
    pub disabled: Hsla,
    /// The status tones of notices, outcomes and badges (CLR-009).
    pub info: ToneColors,
    pub success: ToneColors,
    pub warning: ToneColors,
    /// Its text is [`Self::error`], the validation message color.
    pub failure: ToneColors,
    /// Whether a Windows contrast theme supplies these colors. Unavailable
    /// controls then use [`Self::disabled`] instead of reduced opacity, which
    /// would lower the contrast the user chose.
    pub contrast: bool,
}

/// The colors of one status tone: its emphasis text and glyph, a soft fill
/// and the fill's boundary. The fill may be translucent over its surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToneColors {
    pub text: Hsla,
    pub fill: Hsla,
    pub line: Hsla,
}

impl Palette {
    /// Keep the system window opaque when Windows supplies the contrast colors.
    pub fn tinted_surface(&self, opacity: f32) -> Hsla {
        if self.contrast {
            self.surface
        } else {
            self.surface.opacity(opacity)
        }
    }
}

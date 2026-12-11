//! Shared type roles (TYP-002, TYP-007–TYP-011).
//!
//! Sizes are the design's reference logical pixels at the 16-pixel reference
//! root, held as rems so the host's text scale enlarges them. Density never
//! changes them (TYP-009). Line heights are multiples of the font size.
//!
//! The design's tracking values are not applied: GPUI's text style has no
//! letter spacing, and an approximation would distort shaping. Reader
//! publication text has its own size, line height and family under the
//! Reader preferences (TYP-013) and never uses these roles.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{
    FontFeatures, FontWeight, ParentElement, Pixels, Rems, SharedString, Styled, TextRun, Window,
    canvas, px, relative, rems,
};

use crate::Theme;

/// Which of the theme's families a role uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontRole {
    Interface,
    Display,
    Monospace,
}

impl FontRole {
    pub fn family(self, theme: &Theme) -> SharedString {
        match self {
            Self::Interface => theme.interface.clone(),
            Self::Display => theme.display.clone(),
            Self::Monospace => theme.monospace.clone(),
        }
    }
}

/// A role's resolved metrics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeStyle {
    pub font: FontRole,
    pub size: Rems,
    /// A multiple of `size`.
    pub line_height: f32,
    pub weight: FontWeight,
}

/// The reference measure of long application copy, in characters (TYP-016).
const MEASURE: f32 = 65.;

impl TypeStyle {
    /// The width of the reference measure in this role's face at the
    /// window's current text size, as CSS `ch` defines it: the advance of
    /// `0`. Measuring the face keeps the measure right after a font, size or
    /// scale change (TYP-017). `None` when the face has no metrics.
    pub fn measure(self, theme: &Theme, window: &Window) -> Option<Pixels> {
        let mut font = gpui::font(self.font.family(theme));
        font.weight = self.weight;
        let text = window.text_system();
        let size = self.size.to_pixels(window.rem_size());
        let ch = text.ch_advance(text.resolve_font(&font), size).ok()?;
        Some(ch * MEASURE)
    }
}

/// The width a single line of text had when last laid out, so its owner can
/// tell whether text it truncates is clipped and offer the full value only
/// then (CMP-023, LAY-016). Keep one per line for as long as it is drawn.
#[derive(Clone, Default)]
pub struct Extent(Rc<ExtentState>);

#[derive(Default)]
struct ExtentState {
    width: Cell<Pixels>,
    measurement: RefCell<Option<Clipping>>,
}

#[derive(PartialEq)]
struct Metrics {
    family: SharedString,
    size: Pixels,
    weight: FontWeight,
    available: Pixels,
    lines: Option<usize>,
    scale: f32,
}

struct Clipping {
    text: SharedString,
    metrics: Metrics,
    clipped: bool,
}

impl Extent {
    /// Whether `text` in `style` is wider than the line was last laid out.
    /// Before the first layout nothing counts as clipped.
    pub fn clips(&self, text: &str, style: TypeStyle, theme: &Theme, window: &Window) -> bool {
        self.clipped(text, None, style, theme, window)
    }

    /// Whether `text` in `style`, wrapped to the width the text was last laid
    /// out at, needs more than `lines` lines, as for a title clamped to two.
    /// Before the first layout nothing counts as clipped.
    pub fn clips_lines(
        &self,
        text: &str,
        lines: usize,
        style: TypeStyle,
        theme: &Theme,
        window: &Window,
    ) -> bool {
        self.clipped(text, Some(lines), style, theme, window)
    }

    fn clipped(
        &self,
        text: &str,
        lines: Option<usize>,
        style: TypeStyle,
        theme: &Theme,
        window: &Window,
    ) -> bool {
        let available = self.0.width.get();
        if available <= Pixels::ZERO {
            return false;
        }
        let metrics = Metrics {
            family: style.font.family(theme),
            size: style.size.to_pixels(window.rem_size()),
            weight: style.weight,
            available,
            lines,
            scale: window.scale_factor(),
        };
        // Scrolling changes neither the text nor its width. Reuse the last
        // measurement instead of allocating and shaping on every frame.
        if let Some(previous) = self.0.measurement.borrow().as_ref()
            && previous.metrics == metrics
            && previous.text.as_ref() == text
        {
            return previous.clipped;
        }
        let mut font = gpui::font(metrics.family.clone());
        font.weight = metrics.weight;
        let text = SharedString::from(text.to_owned());
        let run = TextRun {
            len: text.len(),
            font,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text_system = window.text_system();
        let clipped = if let Some(lines) = lines {
            let Ok(shaped) =
                text_system.shape_text(text.clone(), metrics.size, &[run], Some(available), None)
            else {
                return false;
            };
            shaped
                .iter()
                .map(|line| line.wrap_boundaries().len() + 1)
                .sum::<usize>()
                > lines
        } else {
            // Half a pixel absorbs rounding between shaping and layout.
            text_system
                .shape_line(text.clone(), metrics.size, &[run], None)
                .width
                > available + px(0.5)
        };
        self.0.measurement.replace(Some(Clipping {
            text,
            metrics,
            clipped,
        }));
        clipped
    }

    /// Records the width `line` is laid out at, and draws the window again
    /// when it changes, so [`Self::clips`] follows resizing and text scaling.
    pub fn track<E: ParentElement + Styled>(&self, line: E) -> E {
        let state = Rc::clone(&self.0);
        line.relative().child(
            canvas(
                move |bounds, window, _| {
                    if state.width.replace(bounds.size.width) != bounds.size.width {
                        state.measurement.replace(None);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }
}

const fn style(font: FontRole, size: f32, line_height: f32, weight: FontWeight) -> TypeStyle {
    TypeStyle {
        font,
        size: rems(size / 16.),
        line_height,
        weight,
    }
}

/// Application type roles. Caption is the smallest ordinary role (TYP-008).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeRole {
    /// Compact metadata and secondary labels.
    Caption,
    /// Supporting text and compact controls.
    Meta,
    /// Ordinary application text.
    Body,
    BodyLarge,
    /// Local titles and compact headings.
    SmallTitle,
    /// A window or region title.
    Title,
    /// A section heading.
    Heading,
    DialogTitle,
    /// A large local heading.
    SectionTitle,
    PageTitle,
    /// The in-app product name (DSN-007).
    ApplicationTitle,
    /// A routine control label.
    ControlLabel,
    SupportingBody,
    /// Code, keyboard-like identifiers and technical values (TYP-004).
    Code,
}

impl TypeRole {
    pub const ALL: [Self; 14] = [
        Self::Caption,
        Self::Meta,
        Self::Body,
        Self::BodyLarge,
        Self::SmallTitle,
        Self::Title,
        Self::Heading,
        Self::DialogTitle,
        Self::SectionTitle,
        Self::PageTitle,
        Self::ApplicationTitle,
        Self::ControlLabel,
        Self::SupportingBody,
        Self::Code,
    ];

    pub const fn style(self) -> TypeStyle {
        use FontRole::{Display, Interface, Monospace};
        const REGULAR: FontWeight = FontWeight::NORMAL;
        const SEMIBOLD: FontWeight = FontWeight::SEMIBOLD;
        match self {
            Self::Caption => style(Interface, 12., 1.4, REGULAR),
            Self::Meta => style(Interface, 13., 1.4, REGULAR),
            Self::Body => style(Interface, 14., 1.5, REGULAR),
            Self::BodyLarge => style(Interface, 15., 1.55, REGULAR),
            Self::SmallTitle => style(Interface, 16., 1.3, SEMIBOLD),
            Self::Title => style(Interface, 17., 1.2, REGULAR),
            Self::Heading => style(Interface, 20., 1.25, SEMIBOLD),
            // Prominent titles and the product name use Display (TYP-002).
            Self::DialogTitle => style(Display, 25., 1.15, REGULAR),
            Self::SectionTitle => style(Display, 28., 1.15, REGULAR),
            Self::PageTitle => style(Display, 30., 1.1, REGULAR),
            Self::ApplicationTitle => style(Display, 17., 1.2, REGULAR),
            Self::ControlLabel => style(Interface, 14., 1.25, FontWeight::MEDIUM),
            Self::SupportingBody => style(Interface, 13., 1.5, REGULAR),
            Self::Code => style(Monospace, 13., 1.45, REGULAR),
        }
    }
}

/// Editorial headings sized to the space they occupy (TYP-002, TYP-010).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisplayRole {
    Compact,
    Medium,
    Large,
}

impl DisplayRole {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Medium, Self::Large];

    /// Reference logical pixel bounds.
    const fn bounds(self) -> (f32, f32) {
        match self {
            Self::Compact => (30., 38.),
            Self::Medium => (34., 48.),
            Self::Large => (38., 56.),
        }
    }

    /// The style for a heading whose own region is `available` wide: 5% of
    /// that width within the role's bounds. A width that is not a positive
    /// finite length gives the smallest size.
    pub fn style(self, available: Pixels) -> TypeStyle {
        let (smallest, largest) = self.bounds();
        // `max` discards NaN, so an invalid width yields `smallest`.
        let size = (f32::from(available) * 0.05).max(smallest).min(largest);
        style(FontRole::Display, size, 1.05, FontWeight::NORMAL)
    }
}

/// Reader chrome's compact roles (TYP-011). They are independent of the
/// publication text size; Reader dialogs use the application roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReaderChromeRole {
    /// A limited secondary role, never for essential controls or critical
    /// status text.
    Caption,
    Meta,
    Body,
    BodyLarge,
    SmallTitle,
}

impl ReaderChromeRole {
    pub const ALL: [Self; 5] = [
        Self::Caption,
        Self::Meta,
        Self::Body,
        Self::BodyLarge,
        Self::SmallTitle,
    ];

    /// The application role this one condenses.
    pub const fn application(self) -> TypeRole {
        match self {
            Self::Caption => TypeRole::Caption,
            Self::Meta => TypeRole::Meta,
            Self::Body => TypeRole::Body,
            Self::BodyLarge => TypeRole::BodyLarge,
            Self::SmallTitle => TypeRole::SmallTitle,
        }
    }

    /// The application role's style, one reference pixel smaller.
    pub const fn style(self) -> TypeStyle {
        let application = self.application().style();
        TypeStyle {
            size: rems(application.size.0 - 1. / 16.),
            ..application
        }
    }
}

/// Applies type roles to any styled element.
pub trait Typography: Styled + Sized {
    /// Sets the family, size, line height and weight of `style`.
    fn typography(self, style: TypeStyle, theme: &Theme) -> Self {
        self.font_family(style.font.family(theme))
            .text_size(style.size)
            .line_height(relative(style.line_height))
            .font_weight(style.weight)
    }

    /// Equal-width figures, so changing counts and percentages do not move
    /// neighboring content (TYP-010). Faces without them keep their figures.
    fn tabular_figures(self) -> Self {
        self.font_features(FontFeatures(vec![("tnum".into(), 1)].into()))
    }
}

impl<E: Styled> Typography for E {}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(style: TypeStyle) -> f32 {
        style.size.0
    }

    #[test]
    fn caption_is_the_smallest_application_role() {
        let caption = size(TypeRole::Caption.style());
        for role in TypeRole::ALL {
            assert!(size(role.style()) >= caption, "{role:?}");
        }
    }

    #[test]
    fn the_scale_rises_from_caption_to_page_title() {
        let scale = [
            TypeRole::Caption,
            TypeRole::Meta,
            TypeRole::Body,
            TypeRole::BodyLarge,
            TypeRole::SmallTitle,
            TypeRole::Title,
            TypeRole::Heading,
            TypeRole::DialogTitle,
            TypeRole::SectionTitle,
            TypeRole::PageTitle,
        ];
        for pair in scale.windows(2) {
            assert!(
                size(pair[0].style()) < size(pair[1].style()),
                "{:?} < {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn roles_use_only_the_approved_weights() {
        // TYP-007: regular text, medium control labels, semibold headings.
        let approved = [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD];
        for role in TypeRole::ALL {
            assert!(approved.contains(&role.style().weight), "{role:?}");
        }
        assert_eq!(TypeRole::ControlLabel.style().weight, FontWeight::MEDIUM);
        assert_eq!(TypeRole::Body.style().weight, FontWeight::NORMAL);
    }

    #[test]
    fn display_is_reserved_for_prominent_titles_and_code_is_monospace() {
        let display = [
            TypeRole::DialogTitle,
            TypeRole::SectionTitle,
            TypeRole::PageTitle,
            TypeRole::ApplicationTitle,
        ];
        for role in TypeRole::ALL {
            let expected = if display.contains(&role) {
                FontRole::Display
            } else if role == TypeRole::Code {
                FontRole::Monospace
            } else {
                FontRole::Interface
            };
            assert_eq!(role.style().font, expected, "{role:?}");
        }
        for role in DisplayRole::ALL {
            assert_eq!(role.style(gpui::px(800.)).font, FontRole::Display);
        }
    }

    #[test]
    fn display_headings_follow_their_region_within_bounds() {
        for role in DisplayRole::ALL {
            let narrow = size(role.style(gpui::px(0.)));
            let wide = size(role.style(gpui::px(10_000.)));
            assert!(narrow < wide, "{role:?}");
            let between = size(role.style(gpui::px(800.)));
            assert!((narrow..=wide).contains(&between), "{role:?}");
            // A width that is not a usable length never produces an
            // unbounded or undefined size.
            for invalid in [f32::NAN, f32::NEG_INFINITY, -1.] {
                assert_eq!(size(role.style(gpui::px(invalid))), narrow, "{role:?}");
            }
            assert_eq!(size(role.style(gpui::px(f32::INFINITY))), wide, "{role:?}");
        }
        for pair in DisplayRole::ALL.windows(2) {
            let width = gpui::px(800.);
            assert!(size(pair[0].style(width)) <= size(pair[1].style(width)));
        }
    }

    #[test]
    fn reader_chrome_condenses_its_application_role() {
        for role in ReaderChromeRole::ALL {
            let chrome = role.style();
            let application = role.application().style();
            assert!(size(chrome) < size(application), "{role:?}");
            assert_eq!(
                (chrome.font, chrome.weight, chrome.line_height),
                (
                    application.font,
                    application.weight,
                    application.line_height
                ),
                "{role:?}"
            );
        }
    }
}

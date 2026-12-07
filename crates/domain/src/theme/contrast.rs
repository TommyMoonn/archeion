//! Contrast diagnostics over known role pairs (CLR-019, CLR-021).
//!
//! Results are warnings: a custom theme that fails a check stays valid. Each
//! pair is measured on its actual composited colors: translucent layers are
//! painted bottom-up over the theme canvas, which itself sits on black for a
//! dark base and white for a light one.

use super::{BuiltinTheme, Color, DerivedRole, PublicationRole, ResolvedTheme, Role};

/// WCAG 2.2 AA ratio for ordinary text.
const TEXT: f64 = 4.5;
/// WCAG 2.2 AA ratio for focus indicators, status graphics and accents.
const NON_TEXT: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContrastSubject {
    Role(Role),
    Publication(PublicationRole),
    Derived(DerivedRole),
}

impl ContrastSubject {
    fn color(self, theme: &ResolvedTheme) -> Color {
        match self {
            Self::Role(role) => theme.role(role),
            Self::Publication(role) => theme.publication(role),
            Self::Derived(role) => theme.derived(role),
        }
    }
}

/// One measured pair. `background` lists the layers under the foreground,
/// bottom first.
#[derive(Clone, Debug, PartialEq)]
pub struct ContrastCheck {
    pub foreground: ContrastSubject,
    pub background: Vec<ContrastSubject>,
    pub minimum_ratio: f64,
    pub ratio: f64,
}

impl ContrastCheck {
    pub fn passes(&self) -> bool {
        self.ratio >= self.minimum_ratio
    }
}

const SURFACES: [Role; 9] = [
    Role::Canvas,
    Role::CanvasDeep,
    Role::Surface,
    Role::SurfaceRaised,
    Role::SurfaceHover,
    Role::Frame,
    Role::Sidebar,
    Role::Main,
    Role::MainRaised,
];

/// Measures every known foreground/background pair of `theme`.
pub fn contrast_checks(theme: &ResolvedTheme) -> Vec<ContrastCheck> {
    use ContrastSubject::{Derived as D, Publication as P, Role as R};

    let mut pairs: Vec<(ContrastSubject, Vec<ContrastSubject>, f64)> = Vec::new();
    for surface in SURFACES {
        pairs.push((R(Role::Text), vec![R(surface)], TEXT));
        pairs.push((R(Role::TextStrong), vec![R(surface)], TEXT));
        pairs.push((R(Role::Muted), vec![R(surface)], TEXT));
        pairs.push((R(Role::Focus), vec![R(surface)], NON_TEXT));
    }
    for plane in [Role::Main, Role::Sidebar] {
        pairs.push((R(Role::Accent), vec![R(plane)], NON_TEXT));
        pairs.push((R(Role::AccentStrong), vec![R(plane)], TEXT));
        // Selected and pressed rows carry their secondary copy in `text`:
        // `muted` is not guaranteed readable over the accent tint.
        for state in [DerivedRole::Selected, DerivedRole::Active] {
            pairs.push((R(Role::Text), vec![R(plane), D(state)], TEXT));
            pairs.push((R(Role::Focus), vec![R(plane), D(state)], NON_TEXT));
        }
    }
    for chrome in [Role::Frame, Role::Sidebar] {
        for state in [DerivedRole::ShellHover, DerivedRole::ShellActive] {
            pairs.push((R(Role::Text), vec![R(chrome), D(state)], TEXT));
        }
    }
    for (status, soft) in [
        (Role::Success, DerivedRole::SuccessSoft),
        (Role::Warning, DerivedRole::WarningSoft),
        (Role::Error, DerivedRole::ErrorSoft),
        (Role::Info, DerivedRole::InfoSoft),
    ] {
        pairs.push((R(status), vec![R(Role::Surface)], NON_TEXT));
        pairs.push((R(status), vec![R(Role::Surface), D(soft)], NON_TEXT));
        pairs.push((R(Role::Text), vec![R(Role::Surface), D(soft)], TEXT));
    }

    let page = PublicationRole::Background;
    for foreground in [
        PublicationRole::Text,
        PublicationRole::Strong,
        PublicationRole::Muted,
        PublicationRole::Link,
    ] {
        pairs.push((P(foreground), vec![P(page)], TEXT));
    }
    pairs.push((D(DerivedRole::VisitedLink), vec![P(page)], TEXT));
    pairs.push((
        P(PublicationRole::Muted),
        vec![P(page), P(PublicationRole::Surface)],
        TEXT,
    ));
    pairs.push((
        P(PublicationRole::Text),
        vec![P(page), P(PublicationRole::CodeBackground)],
        TEXT,
    ));
    pairs.push((
        P(PublicationRole::Text),
        vec![P(page), P(PublicationRole::Selection)],
        TEXT,
    ));
    pairs.push((P(PublicationRole::Danger), vec![P(page)], NON_TEXT));
    pairs.push((P(PublicationRole::Focus), vec![P(page)], NON_TEXT));
    for surface in [PublicationRole::Surface, PublicationRole::CodeBackground] {
        pairs.push((
            P(PublicationRole::Focus),
            vec![P(page), P(surface)],
            NON_TEXT,
        ));
    }

    let ground = match theme.base() {
        BuiltinTheme::Dark => Color::BLACK,
        BuiltinTheme::Light => Color::WHITE,
    };
    let canvas = theme.role(Role::Canvas).over(ground);
    pairs
        .into_iter()
        .map(|(foreground, background, minimum_ratio)| {
            let backdrop = background
                .iter()
                .fold(canvas, |below, layer| layer.color(theme).over(below));
            let ratio = foreground
                .color(theme)
                .over(backdrop)
                .contrast_ratio(backdrop);
            ContrastCheck {
                foreground,
                background,
                minimum_ratio,
                ratio,
            }
        })
        .collect()
}

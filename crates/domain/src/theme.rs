//! Canonical application themes: semantic color roles, the two built-ins and
//! resolution of custom theme packages against one built-in base.
//!
//! One resolved theme supplies every application and Reader window, including
//! publication presentation (CLR-002). Public roles are the keys a package may
//! override; derived roles are computed from the resolved public roles and are
//! never supplied by a package (CLR-004, CLR-007).
//!
//! Resolution of a custom theme (CLR-014):
//!
//! 1. Start from the declared built-in base's shared roles and apply the
//!    package's shared overrides.
//! 2. Publication roles: an explicit publication override wins. Otherwise an
//!    aliased role takes the resolved shared role (`line` ← `line`, `strong` ←
//!    `textStrong`, `muted` ← `muted`, `focus` ← `focus`), `codeBackground`
//!    takes the resolved publication `surface`, and every other role keeps the
//!    built-in base's publication value.
//! 3. Derived roles are computed from the resolved public roles.
//!
//! The same resolution serves inspection, preview and committed use. The
//! built-ins are defined through the same rules, so their aliased publication
//! values come from their shared roles.

mod appearance;
mod color;
mod contrast;
mod manifest;

pub use appearance::{
    AppearanceSource, ContrastColors, EffectiveAppearance, SystemTheme, ThemeCandidate,
    resolve_appearance,
};
pub use color::Color;
pub use contrast::{ContrastCheck, ContrastSubject, contrast_checks};
pub use manifest::{
    ImportNotice, LEGACY_SCHEMA_VERSION, MAX_MANIFEST_BYTES, SCHEMA_VERSION, ThemeDiagnostic,
    ThemeDiagnosticCode, ThemeImport, ThemeManifest, import_manifest, parse_manifest,
    valid_theme_id,
};

use serde::{Deserialize, Serialize};

/// The built-in themes, which also serve as the bases of custom themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinTheme {
    Dark,
    Light,
}

impl BuiltinTheme {
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    /// The reserved package identity of the built-in.
    pub fn id(self) -> &'static str {
        match self {
            Self::Dark => "archeion-dark",
            Self::Light => "archeion-light",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "Archeion Dark",
            Self::Light => "Archeion Light",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.key() == key)
    }
}

macro_rules! roles {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $key:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
            pub const COUNT: usize = Self::ALL.len();

            /// The role's public key (reference version 1 name).
            pub fn key(self) -> &'static str {
                match self { $(Self::$variant => $key),+ }
            }

            pub fn from_key(key: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|role| role.key() == key)
            }
        }
    };
}

roles! {
    /// Public shared roles, overridable by a theme package.
    Role {
        Canvas = "canvas",
        CanvasDeep = "canvasDeep",
        Surface = "surface",
        SurfaceRaised = "surfaceRaised",
        SurfaceHover = "surfaceHover",
        Frame = "frame",
        Sidebar = "sidebar",
        Main = "main",
        MainRaised = "mainRaised",
        Line = "line",
        LineStrong = "lineStrong",
        Text = "text",
        TextStrong = "textStrong",
        Muted = "muted",
        MutedSoft = "mutedSoft",
        Accent = "accent",
        AccentStrong = "accentStrong",
        Focus = "focus",
        Success = "success",
        Warning = "warning",
        Error = "error",
        Info = "info",
    }
}

roles! {
    /// Public publication roles of the same theme, overridable by a package.
    PublicationRole {
        Background = "background",
        Surface = "surface",
        Line = "line",
        Text = "text",
        Strong = "strong",
        Muted = "muted",
        Focus = "focus",
        Danger = "danger",
        Link = "link",
        CodeBackground = "codeBackground",
        Selection = "selection",
    }
}

roles! {
    /// Internal roles derived from the resolved public roles. Translucent
    /// values are composited over the surface they are painted on.
    DerivedRole {
        LineSubtle = "lineSubtle",
        Darkening = "darkening",
        AccentSoft = "accentSoft",
        AccentBorder = "accentBorder",
        Selected = "selected",
        Active = "active",
        Disabled = "disabled",
        DisabledText = "disabledText",
        ShellHover = "shellHover",
        ShellActive = "shellActive",
        SuccessSoft = "successSoft",
        SuccessBorder = "successBorder",
        WarningSoft = "warningSoft",
        WarningBorder = "warningBorder",
        ErrorStrong = "errorStrong",
        ErrorSoft = "errorSoft",
        ErrorBorder = "errorBorder",
        InfoSoft = "infoSoft",
        InfoBorder = "infoBorder",
        Danger = "danger",
        DangerStrong = "dangerStrong",
        DangerSoft = "dangerSoft",
        DangerBorder = "dangerBorder",
        CardShadow = "cardShadow",
        TooltipShadow = "tooltipShadow",
        PopoverShadow = "popoverShadow",
        DialogShadow = "dialogShadow",
        DrawerShadow = "drawerShadow",
        PublicationLineSubtle = "publicationLineSubtle",
        Quotation = "quotation",
        VisitedLink = "visitedLink",
    }
}

/// Explicit overrides of a role set, in role order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overrides<R, const N: usize>([Option<Color>; N], std::marker::PhantomData<R>);

pub type RoleOverrides = Overrides<Role, { Role::COUNT }>;
pub type PublicationOverrides = Overrides<PublicationRole, { PublicationRole::COUNT }>;

impl<R, const N: usize> Default for Overrides<R, N> {
    fn default() -> Self {
        Self([None; N], std::marker::PhantomData)
    }
}

impl<R: Copy + Into<usize>, const N: usize> Overrides<R, N> {
    pub fn get(&self, role: R) -> Option<Color> {
        self.0[role.into()]
    }

    pub fn set(&mut self, role: R, color: Color) {
        self.0[role.into()] = Some(color);
    }

    pub fn len(&self) -> usize {
        self.0.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

macro_rules! role_index {
    ($($name:ident),+) => {$(
        impl From<$name> for usize {
            fn from(role: $name) -> usize { role as usize }
        }
    )+};
}

role_index!(Role, PublicationRole, DerivedRole);

trait MapRoles<R> {
    fn map_roles<const N: usize>(&self, color: impl Fn(R) -> Color) -> [Color; N];
}

impl<R: Copy> MapRoles<R> for [R] {
    fn map_roles<const N: usize>(&self, color: impl Fn(R) -> Color) -> [Color; N] {
        debug_assert_eq!(self.len(), N);
        std::array::from_fn(|index| color(self[index]))
    }
}

/// Built-in public values that are not aliases (CLR-005 reference tables).
struct BuiltinPalette {
    shared: [Color; Role::COUNT],
    background: Color,
    surface: Color,
    text: Color,
    danger: Color,
    link: Color,
    selection: Color,
}

const fn c(rgb: u32) -> Color {
    Color::opaque(rgb)
}

const DARK: BuiltinPalette = BuiltinPalette {
    // In `Role` order.
    shared: [
        c(0x0B0B0C), // canvas
        c(0x080808), // canvasDeep
        c(0x1A1A1B), // surface
        c(0x252526), // surfaceRaised
        c(0x323233), // surfaceHover
        c(0x090909), // frame
        c(0x0A0A0B), // sidebar
        c(0x0B0B0C), // main
        c(0x1F1F1F), // mainRaised
        c(0x262627), // line
        c(0x39393A), // lineStrong
        c(0xD6D9DC), // text
        c(0xF0F2F4), // textStrong
        c(0xBDC3C8), // muted
        c(0x858D93), // mutedSoft
        c(0x8BBDE0), // accent
        c(0x9EC8E5), // accentStrong
        c(0x97C4E3), // focus
        c(0x8FBF9D), // success
        c(0xD8B46D), // warning
        c(0xE07D9D), // error
        c(0x82A9E0), // info
    ],
    background: c(0x0B0B0C),
    surface: c(0x1A1A1B),
    text: c(0xD6D9DC),
    danger: c(0xE58A96),
    link: c(0xADD0E9),
    selection: c(0x1B2E3E),
};

const LIGHT: BuiltinPalette = BuiltinPalette {
    shared: [
        c(0xF7F8F7), // canvas
        c(0xE4E5E4), // canvasDeep
        c(0xFFFFFF), // surface
        c(0xFCFCFC), // surfaceRaised
        c(0xEEEFEE), // surfaceHover
        c(0xF1F2F1), // frame
        c(0xECEDEC), // sidebar
        c(0xF9FAF9), // main
        c(0xFBFBFB), // mainRaised
        c(0xDDDEDD), // line
        c(0xC8C9C8), // lineStrong
        c(0x42484D), // text
        c(0x20262B), // textStrong
        c(0x5B636A), // muted
        c(0x858C91), // mutedSoft
        c(0x4A7796), // accent
        c(0x2E5B7D), // accentStrong
        c(0x4A7796), // focus
        c(0x477B58), // success
        c(0x8A641F), // warning
        c(0xA64B68), // error
        c(0x3C67A6), // info
    ],
    background: c(0xF8F9F8),
    surface: c(0xECEDEC),
    text: c(0x30373C),
    danger: c(0x963E49),
    link: c(0x2E5B7D),
    selection: c(0xDDE8EF),
};

impl BuiltinTheme {
    fn palette(self) -> &'static BuiltinPalette {
        match self {
            Self::Dark => &DARK,
            Self::Light => &LIGHT,
        }
    }
}

/// A complete theme: every public and derived role has a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTheme {
    base: BuiltinTheme,
    shared: [Color; Role::COUNT],
    publication: [Color; PublicationRole::COUNT],
    derived: [Color; DerivedRole::COUNT],
    contrast: Option<ContrastColors>,
}

impl ResolvedTheme {
    pub fn builtin(theme: BuiltinTheme) -> Self {
        Self::resolve(
            theme,
            &RoleOverrides::default(),
            &PublicationOverrides::default(),
        )
    }

    pub fn resolve(
        base: BuiltinTheme,
        shared_overrides: &RoleOverrides,
        publication_overrides: &PublicationOverrides,
    ) -> Self {
        let palette = base.palette();
        let mut shared = palette.shared;
        for &role in Role::ALL {
            if let Some(color) = shared_overrides.get(role) {
                shared[usize::from(role)] = color;
            }
        }
        let shared_role = |role: Role| shared[usize::from(role)];

        let mut publication = [Color::BLACK; PublicationRole::COUNT];
        // `CodeBackground` follows `Surface`, so `Surface` resolves first.
        for &role in PublicationRole::ALL {
            let inherited = match role {
                PublicationRole::Background => palette.background,
                PublicationRole::Surface => palette.surface,
                PublicationRole::Text => palette.text,
                PublicationRole::Danger => palette.danger,
                PublicationRole::Link => palette.link,
                PublicationRole::Selection => palette.selection,
                PublicationRole::CodeBackground => {
                    publication[usize::from(PublicationRole::Surface)]
                }
                PublicationRole::Line => shared_role(Role::Line),
                PublicationRole::Strong => shared_role(Role::TextStrong),
                PublicationRole::Muted => shared_role(Role::Muted),
                PublicationRole::Focus => shared_role(Role::Focus),
            };
            publication[usize::from(role)] = publication_overrides.get(role).unwrap_or(inherited);
        }

        let derived = derive(base, &shared, &publication);
        Self {
            base,
            shared,
            publication,
            derived,
            contrast: None,
        }
    }

    /// The accessibility treatment for an active Windows contrast theme
    /// (A11Y-024, CLR-020): every role takes a system color, so no application
    /// or custom palette can lower the contrast the user chose. Tints, soft
    /// fills and shadows are transparent; selection and state are carried by
    /// the highlight color and borders instead of subtle fills. Consumers that
    /// paint text on the highlight pair it with `highlight_text`.
    pub fn system_contrast(colors: ContrastColors) -> Self {
        let ContrastColors {
            window,
            window_text,
            highlight,
            gray_text,
            hot_light,
            ..
        } = colors;
        // Equal WCAG contrast against black and white.
        let base = if window.relative_luminance() < 0.179 {
            BuiltinTheme::Dark
        } else {
            BuiltinTheme::Light
        };
        let shared = Role::ALL.map_roles(|role| match role {
            Role::Accent | Role::AccentStrong | Role::Focus => highlight,
            Role::Line
            | Role::LineStrong
            | Role::Text
            | Role::TextStrong
            | Role::Muted
            | Role::MutedSoft
            | Role::Success
            | Role::Warning
            | Role::Error
            | Role::Info => window_text,
            _ => window,
        });
        let publication = PublicationRole::ALL.map_roles(|role| match role {
            PublicationRole::Background
            | PublicationRole::Surface
            | PublicationRole::CodeBackground => window,
            PublicationRole::Focus | PublicationRole::Selection => highlight,
            PublicationRole::Link => hot_light,
            _ => window_text,
        });
        let transparent = window.with_opacity(0.0);
        let derived = DerivedRole::ALL.map_roles(|role| match role {
            DerivedRole::Darkening => window,
            DerivedRole::AccentBorder => highlight,
            DerivedRole::DisabledText => gray_text,
            DerivedRole::VisitedLink => hot_light,
            DerivedRole::LineSubtle
            | DerivedRole::SuccessBorder
            | DerivedRole::WarningBorder
            | DerivedRole::ErrorStrong
            | DerivedRole::ErrorBorder
            | DerivedRole::InfoBorder
            | DerivedRole::Danger
            | DerivedRole::DangerStrong
            | DerivedRole::DangerBorder
            | DerivedRole::PublicationLineSubtle
            | DerivedRole::Quotation => window_text,
            _ => transparent,
        });
        Self {
            base,
            shared,
            publication,
            derived,
            contrast: Some(colors),
        }
    }

    /// The Windows contrast colors when this is the contrast treatment.
    pub fn system_contrast_colors(&self) -> Option<ContrastColors> {
        self.contrast
    }

    pub fn base(&self) -> BuiltinTheme {
        self.base
    }

    pub fn role(&self, role: Role) -> Color {
        self.shared[usize::from(role)]
    }

    pub fn publication(&self, role: PublicationRole) -> Color {
        self.publication[usize::from(role)]
    }

    pub fn derived(&self, role: DerivedRole) -> Color {
        self.derived[usize::from(role)]
    }
}

/// Derived roles. Alpha-based variants keep the hue of their source role and
/// adapt to whatever surface they are painted on; opaque derivations mix
/// towards the base's emphasis direction.
fn derive(
    base: BuiltinTheme,
    shared: &[Color; Role::COUNT],
    publication: &[Color; PublicationRole::COUNT],
) -> [Color; DerivedRole::COUNT] {
    let role = |role: Role| shared[usize::from(role)];
    let publication_role = |role: PublicationRole| publication[usize::from(role)];
    let dark = base == BuiltinTheme::Dark;
    let by_base = |dark_value: f32, light_value: f32| if dark { dark_value } else { light_value };

    // A neutral that lightens on dark bases and darkens on light ones.
    let overlay = if dark {
        Color::WHITE
    } else {
        role(Role::TextStrong)
    };
    let darkening = if dark {
        role(Role::CanvasDeep).mix(Color::BLACK, 0.5)
    } else {
        role(Role::TextStrong).mix(Color::BLACK, 0.3)
    };
    let shadow = if dark {
        darkening
    } else {
        role(Role::TextStrong)
    };
    let error = role(Role::Error);
    let error_strong = error.mix(role(Role::TextStrong), 0.2);
    let error_soft = error.with_opacity(by_base(0.07, 0.08));
    let error_border = error.with_opacity(by_base(0.28, 0.24));

    let mut derived = [Color::BLACK; DerivedRole::COUNT];
    for &derived_role in DerivedRole::ALL {
        derived[usize::from(derived_role)] = match derived_role {
            DerivedRole::LineSubtle => overlay.with_opacity(by_base(0.06, 0.07)),
            DerivedRole::Darkening => darkening,
            DerivedRole::AccentSoft => role(Role::Accent).with_opacity(by_base(0.12, 0.10)),
            DerivedRole::AccentBorder => role(Role::Accent).with_opacity(by_base(0.24, 0.22)),
            DerivedRole::Selected => role(Role::Accent).with_opacity(0.18),
            DerivedRole::Active => role(Role::Accent).with_opacity(0.24),
            DerivedRole::Disabled => role(Role::Muted).with_opacity(0.10),
            DerivedRole::DisabledText => role(Role::Muted).with_opacity(0.72),
            DerivedRole::ShellHover => overlay.with_opacity(0.055),
            DerivedRole::ShellActive => overlay.with_opacity(0.08),
            DerivedRole::SuccessSoft => role(Role::Success).with_opacity(by_base(0.08, 0.09)),
            DerivedRole::SuccessBorder => role(Role::Success).with_opacity(0.24),
            DerivedRole::WarningSoft => role(Role::Warning).with_opacity(0.09),
            DerivedRole::WarningBorder => role(Role::Warning).with_opacity(0.24),
            DerivedRole::ErrorStrong | DerivedRole::DangerStrong => error_strong,
            DerivedRole::ErrorSoft | DerivedRole::DangerSoft => error_soft,
            DerivedRole::ErrorBorder | DerivedRole::DangerBorder => error_border,
            DerivedRole::Danger => error,
            DerivedRole::InfoSoft => role(Role::Info).with_opacity(0.09),
            DerivedRole::InfoBorder => role(Role::Info).with_opacity(0.24),
            DerivedRole::CardShadow => shadow.with_opacity(by_base(0.11, 0.10)),
            DerivedRole::TooltipShadow => shadow.with_opacity(by_base(0.28, 0.14)),
            DerivedRole::PopoverShadow => shadow.with_opacity(by_base(0.38, 0.18)),
            DerivedRole::DialogShadow => shadow.with_opacity(by_base(0.52, 0.24)),
            DerivedRole::DrawerShadow => shadow.with_opacity(by_base(0.32, 0.18)),
            DerivedRole::PublicationLineSubtle => {
                publication_role(PublicationRole::Line).with_opacity(0.64)
            }
            DerivedRole::Quotation => publication_role(PublicationRole::Muted)
                .mix(publication_role(PublicationRole::Line), 0.25),
            DerivedRole::VisitedLink => publication_role(PublicationRole::Link)
                .mix(publication_role(PublicationRole::Text), 0.34),
        };
    }
    derived
}

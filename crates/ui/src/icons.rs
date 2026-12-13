//! Semantic application icons resolved through the selected family
//! (AST-001–AST-006, THM-010).
//!
//! Feature code names a role, never an upstream file. Each family is bundled
//! from a pinned upstream revision recorded in `assets/icons/icons.json`, which
//! also records the role mapping and every reviewed gap. A role a family lacks
//! uses the Lucide glyph. The application mark, window icon, routine loading
//! indicator and publication content are not icons in this sense (AST-005).

use std::borrow::Cow;

use gpui::{AssetSource, SharedString, Styled, Svg, prelude::FluentBuilder, svg};

use crate::{ControlSize, Theme, brand, chrome};

/// The bundled icon families. Lucide is the default (THM-010).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum IconFamily {
    #[default]
    Lucide,
    Tabler,
    Phosphor,
    Iconoir,
}

impl IconFamily {
    pub const ALL: [Self; 4] = [Self::Lucide, Self::Tabler, Self::Phosphor, Self::Iconoir];

    /// The family's name as people know it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lucide => "Lucide",
            Self::Tabler => "Tabler Icons",
            Self::Phosphor => "Phosphor",
            Self::Iconoir => "Iconoir",
        }
    }

    fn directory(self) -> &'static str {
        match self {
            Self::Lucide => "lucide",
            Self::Tabler => "tabler",
            Self::Phosphor => "phosphor",
            Self::Iconoir => "iconoir",
        }
    }
}

macro_rules! icon_roles {
    ($($role:ident = $name:literal,)*) => {
        /// What an icon means. Every bundled family covers every role.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum IconRole {
            $($role,)*
        }

        impl IconRole {
            pub const ALL: &[Self] = &[$(Self::$role,)*];

            /// The role's asset name in every family directory.
            fn name(self) -> &'static str {
                match self {
                    $(Self::$role => $name,)*
                }
            }
        }
    };
}

icon_roles! {
    Back = "back",
    Forward = "forward",
    MoveUp = "move-up",
    MoveDown = "move-down",
    Sort = "sort",
    MoveTo = "move-to",
    Expand = "expand",
    Collapse = "collapse",
    Previous = "previous",
    Next = "next",
    First = "first",
    Last = "last",
    Choose = "choose",
    TextSettings = "text-settings",
    Archive = "archive",
    Bookmark = "bookmark",
    Bookmarks = "bookmarks",
    Book = "book",
    Read = "read",
    Maintenance = "maintenance",
    Check = "check",
    Close = "close",
    Error = "error",
    Success = "success",
    Help = "help",
    Time = "time",
    Copy = "copy",
    Storage = "storage",
    Download = "download",
    More = "more",
    Clear = "clear",
    ExternalLink = "external-link",
    File = "file",
    FileValid = "file-valid",
    AddFile = "add-file",
    FileWarning = "file-warning",
    Files = "files",
    Filter = "filter",
    Flag = "flag",
    Folder = "folder",
    FolderOpen = "folder-open",
    AddFolder = "add-folder",
    Folders = "folders",
    Fork = "fork",
    Website = "website",
    GridView = "grid-view",
    Heading = "heading",
    Favorite = "favorite",
    FavoriteFilled = "favorite-filled",
    Highlight = "highlight",
    History = "history",
    Image = "image",
    NoImage = "no-image",
    Info = "info",
    Keyboard = "keyboard",
    Language = "language",
    Series = "series",
    Library = "library",
    ListView = "list-view",
    SelectItems = "select-items",
    Maximize = "maximize",
    Remove = "remove",
    Notes = "notes",
    Theme = "theme",
    Sidebar = "sidebar",
    HideToolbar = "hide-toolbar",
    ShowToolbar = "show-toolbar",
    Edit = "edit",
    Pin = "pin",
    Unpin = "unpin",
    Play = "play",
    Add = "add",
    Redo = "redo",
    Undo = "undo",
    Refresh = "refresh",
    Reset = "reset",
    Save = "save",
    Search = "search",
    Settings = "settings",
    Adjust = "adjust",
    Selected = "selected",
    Delete = "delete",
    Warning = "warning",
    Upload = "upload",
    ZoomIn = "zoom-in",
    ZoomOut = "zoom-out",
}

/// Family directory, role name, asset path and SVG, sorted by family and role.
type Glyph = (&'static str, &'static str, &'static str, &'static [u8]);

static GLYPHS: &[Glyph] = include!(concat!(env!("OUT_DIR"), "/glyphs.rs"));

fn bundled(family: IconFamily, role: IconRole) -> Option<&'static Glyph> {
    let key = (family.directory(), role.name());
    GLYPHS
        .binary_search_by(|glyph| (glyph.0, glyph.1).cmp(&key))
        .ok()
        .map(|index| &GLYPHS[index])
}

/// The asset path that draws `role` in `family`: the family's own glyph, or
/// Lucide's for a reviewed gap. The asset tests prove Lucide covers every role.
fn resolve(family: IconFamily, role: IconRole) -> Option<&'static str> {
    bundled(family, role)
        .or_else(|| bundled(IconFamily::Lucide, role))
        .map(|glyph| glyph.2)
}

/// Serves the embedded glyphs, caption glyphs and brand artwork to GPUI. Install it on the
/// application before any window renders an icon or the logo.
pub struct Assets;

impl Assets {
    fn files() -> impl Iterator<Item = (&'static str, &'static [u8])> {
        GLYPHS
            .iter()
            .map(|glyph| (glyph.2, glyph.3))
            .chain(brand::FILES)
            .chain(chrome::FILES)
    }
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::files()
            .find(|(file, _)| *file == path)
            .map(|(_, data)| Cow::Borrowed(data)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Self::files()
            .filter(|(file, _)| file.starts_with(path))
            .map(|(file, _)| file.into())
            .collect())
    }
}

/// A standard-size glyph for `role` in the theme's family, drawn in the
/// theme's text color (CLR-011). Callers apply other foreground roles for
/// state with `text_color`. The glyph is decorative; its control carries the
/// name.
pub fn icon(role: IconRole, theme: &Theme) -> Svg {
    svg()
        .when_some(resolve(theme.icons, role), Svg::path)
        .size(ControlSize::Standard.glyph())
        .flex_none()
        .text_color(theme.colors.text)
}

#[cfg(test)]
mod tests;

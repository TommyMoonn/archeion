use std::{collections::HashSet, ffi::OsStr, io};

use serde::{Deserialize, Serialize};

use crate::durable_commit::Revision;

use super::shortcuts::{ShortcutChange, ShortcutOverrides, ShortcutRevisions};

macro_rules! choices {
    ($($name:ident { $($variant:ident),+ }),+ $(,)?) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
    )+};
}

choices! {
    StartupBehavior { OpenLastArchive, ShowArchiveManager },
    BuiltinTheme { Dark, Light },
    IconFamily { Lucide, Tabler, Phosphor, Iconoir, Reicon },
    Density { Comfortable, Compact },
    BookView { Grid, List },
    FolderView { Cards, List },
    BookSort { Title, Author, RecentlyOpened, RecentlyAdded },
    FolderSort { Name, Path, MostBooks },
    SeriesSort { Title, RecentlyOpened, MostVolumes },
    CardSize { Small, Medium, Large },
    ReadingStatus { Unread, InProgress, Completed },
    ImportMode { Copy, Move },
    FilenameConflict { KeepBoth, Skip, Replace },
    ReaderWidth { Narrow, Comfortable, Wide, Full },
    ReaderMode { Paged, Continuous },
    ProgressPlacement { Top, Side },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ThemeSelection {
    Builtin(BuiltinTheme),
    System,
    Custom(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum InterfaceFont {
    InterVariable,
    Installed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DisplayFont {
    SourceSerif4,
    FollowInterface,
    Installed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ReaderFont {
    BookSerif,
    CleanSans,
    System,
    Literata,
    AtkinsonHyperlegible,
    Installed(String),
}

/// Physical Windows window bounds. The host checks monitor availability on restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WindowPlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

// Generate the saved fields, their revision counters and reset membership together.
// This prevents a new writable field from accidentally sharing another field's counter.
macro_rules! preference_fields {
    ($($group:ident { $($variant:ident => $field:ident: $ty:ty = $default:expr;)+ })+) => {
        #[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
        #[serde(deny_unknown_fields)]
        pub struct Preferences {
            $($(pub $field: $ty,)+)+
            pub shortcut_overrides: ShortcutOverrides,
        }

        impl Default for Preferences {
            fn default() -> Self {
                Self {
                    $($($field: $default,)+)+
                    shortcut_overrides: ShortcutOverrides::default(),
                }
            }
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(super) struct V3Preferences {
            $($($field: $ty,)+)+
        }

        impl From<V3Preferences> for Preferences {
            fn from(prior: V3Preferences) -> Self {
                Self {
                    $($($field: prior.$field,)+)+
                    shortcut_overrides: ShortcutOverrides::default(),
                }
            }
        }

        #[derive(Clone, Debug)]
        pub enum PreferenceChange {
            $($($variant($ty),)+)+
            Shortcut(ShortcutChange),
            Reset(PreferenceGroup),
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum PreferenceGroup {
            $($group,)+
        }

        #[derive(Clone, Copy, Default, Deserialize, Serialize)]
        #[serde(deny_unknown_fields)]
        pub(crate) struct Revisions {
            $($(pub(super) $field: Revision,)+)+
            pub(super) shortcut_overrides: ShortcutRevisions,
        }

        #[derive(Default, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(super) struct V3Revisions {
            $($($field: Revision,)+)+
        }

        impl From<V3Revisions> for Revisions {
            fn from(prior: V3Revisions) -> Self {
                Self {
                    $($($field: prior.$field,)+)+
                    shortcut_overrides: ShortcutRevisions::default(),
                }
            }
        }

        impl Preferences {
            pub(super) fn apply(
                &mut self,
                change: PreferenceChange,
                revisions: &mut Revisions,
                expected: Option<&Revisions>,
            ) -> io::Result<Revision> {
                // Turning off placement also discards the saved bounds in the same commit.
                let change = match change {
                    PreferenceChange::RememberWindowPlacement(false) =>
                        PreferenceChange::Reset(PreferenceGroup::Window),
                    change => change,
                };
                match change {
                    $($(PreferenceChange::$variant(value) => {
                        let revision = revisions.$field.advance(expected.map(|old| old.$field))?;
                        self.$field = value;
                        revisions.$field = revision;
                        Ok(revision)
                    },)+)+
                    PreferenceChange::Shortcut(change) => self.shortcut_overrides.apply(
                        change,
                        &mut revisions.shortcut_overrides,
                        expected.map(|old| old.shortcut_overrides),
                    ),
                    PreferenceChange::Reset(group) => match group {
                        $(PreferenceGroup::$group => {
                            let revision = [$(
                                revisions.$field.advance(expected.map(|old| old.$field))?,
                            )+].into_iter().fold(Revision::default(), Revision::max);
                            $(
                                self.$field = $default;
                                revisions.$field = revision;
                            )+
                            Ok(revision)
                        },)+
                    },
                }
            }
        }
    };
}

preference_fields! {
    General {
        AutomaticUpdateChecks => automatic_update_checks: bool = true;
        StartupBehavior => startup_behavior: StartupBehavior = StartupBehavior::OpenLastArchive;
        ConfirmDestructiveActions => confirm_destructive_actions: bool = true;
        RestoreLastReader => restore_last_reader: bool = false;
    }
    Window {
        RememberWindowPlacement => remember_window_placement: bool = false;
        WindowPlacement => window_placement: Option<WindowPlacement> = None;
    }
    Appearance {
        Theme => theme: ThemeSelection = ThemeSelection::Builtin(BuiltinTheme::Dark);
        InterfaceFont => interface_font: InterfaceFont = InterfaceFont::InterVariable;
        DisplayFont => display_font: DisplayFont = DisplayFont::SourceSerif4;
        IconFamily => icon_family: IconFamily = IconFamily::Lucide;
        Density => density: Density = Density::Comfortable;
        Animations => animations: bool = false;
    }
    Library {
        BooksView => books_view: BookView = BookView::Grid;
        BooksSort => books_sort: BookSort = BookSort::Title;
        BooksCardSize => books_card_size: CardSize = CardSize::Medium;
        FoldersView => folders_view: FolderView = FolderView::List;
        FoldersSort => folders_sort: FolderSort = FolderSort::Name;
        FoldersCardSize => folders_card_size: CardSize = CardSize::Medium;
        SeriesView => series_view: BookView = BookView::Grid;
        SeriesSort => series_sort: SeriesSort = SeriesSort::Title;
        SeriesCardSize => series_card_size: CardSize = CardSize::Medium;
        BookDetailsPinned => book_details_pinned: bool = false;
        BookDetailsWidth => book_details_width: u16 = 336;
        FilterSeries => filter_series: Vec<String> = Vec::new();
        FilterSubjects => filter_subjects: Vec<String> = Vec::new();
        FilterLanguages => filter_languages: Vec<String> = Vec::new();
        FilterPublishers => filter_publishers: Vec<String> = Vec::new();
        FilterReadingStatuses => filter_reading_statuses: Vec<ReadingStatus> = Vec::new();
        FilterFavoritesOnly => filter_favorites_only: bool = false;
        FilterMissingMetadata => filter_missing_metadata: bool = false;
        FilterMissingCover => filter_missing_cover: bool = false;
        ShowContinueReading => show_continue_reading: bool = true;
    }
    Import {
        ImportMode => import_mode: ImportMode = ImportMode::Copy;
        FilenameConflict => filename_conflict: FilenameConflict = FilenameConflict::KeepBoth;
    }
    Storage {
        ScanOnStartup => scan_on_startup: bool = true;
        LiveWatcher => live_watcher: bool = true;
        KeepEpubWritebackBackup => keep_epub_writeback_backup: bool = false;
    }
    Reader {
        ReaderFont => reader_font: ReaderFont = ReaderFont::BookSerif;
        ReaderFontSize => reader_font_size: u8 = 18;
        ReaderLineHeightTenths => reader_line_height_tenths: u8 = 16;
        ReaderWidth => reader_width: ReaderWidth = ReaderWidth::Comfortable;
        ReaderMode => reader_mode: ReaderMode = ReaderMode::Paged;
        ProgressPlacement => progress_placement: ProgressPlacement = ProgressPlacement::Top;
    }
}

impl Preferences {
    pub fn reader_line_height(&self) -> f64 {
        f64::from(self.reader_line_height_tenths) / 10.0
    }

    pub fn effective_theme(
        &self,
        system: BuiltinTheme,
        available: impl FnOnce(&str) -> bool,
    ) -> EffectiveTheme<'_> {
        match &self.theme {
            ThemeSelection::Builtin(theme) => EffectiveTheme::Builtin(*theme),
            ThemeSelection::System => EffectiveTheme::Builtin(system),
            ThemeSelection::Custom(id) if available(id) => EffectiveTheme::Custom(id),
            ThemeSelection::Custom(_) => EffectiveTheme::Builtin(BuiltinTheme::Dark),
        }
    }

    pub fn effective_app_fonts(
        &self,
        installed: impl Fn(&str) -> bool,
    ) -> (EffectiveAppFont<'_>, EffectiveAppFont<'_>) {
        let interface = match &self.interface_font {
            InterfaceFont::Installed(family) if installed(family) => {
                EffectiveAppFont::Installed(family)
            }
            _ => EffectiveAppFont::InterVariable,
        };
        let display = match &self.display_font {
            DisplayFont::FollowInterface => interface,
            DisplayFont::Installed(family) if installed(family) => {
                EffectiveAppFont::Installed(family)
            }
            _ => EffectiveAppFont::SourceSerif4,
        };
        (interface, display)
    }

    pub fn effective_reader_font(&self, installed: impl FnOnce(&str) -> bool) -> &ReaderFont {
        match &self.reader_font {
            ReaderFont::Installed(family) if !installed(family) => &ReaderFont::BookSerif,
            font => font,
        }
    }

    pub fn effective_icon_family(&self, available: impl FnOnce(IconFamily) -> bool) -> IconFamily {
        if available(self.icon_family) {
            self.icon_family
        } else {
            IconFamily::Lucide
        }
    }

    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if !(14..=28).contains(&self.reader_font_size) {
            return Err("Reader font size is outside 14 to 28");
        }
        if !(14..=20).contains(&self.reader_line_height_tenths) {
            return Err("Reader line height is outside 1.4 to 2.0");
        }
        if !(280..=480).contains(&self.book_details_width) {
            return Err("book details width is outside 280 to 480");
        }
        if let Some(bounds) = self.window_placement {
            if !self.remember_window_placement {
                return Err("window placement is disabled");
            }
            if !(1..=100_000).contains(&bounds.width)
                || !(1..=100_000).contains(&bounds.height)
                || bounds.x.unsigned_abs() > 1_000_000
                || bounds.y.unsigned_abs() > 1_000_000
            {
                return Err("invalid saved window bounds");
            }
        }
        if let ThemeSelection::Custom(id) = &self.theme
            && !valid_theme_id(id)
        {
            return Err("invalid custom theme identifier");
        }
        let fonts = [
            match &self.interface_font {
                InterfaceFont::Installed(family) => Some(family),
                _ => None,
            },
            match &self.display_font {
                DisplayFont::Installed(family) => Some(family),
                _ => None,
            },
            match &self.reader_font {
                ReaderFont::Installed(family) => Some(family),
                _ => None,
            },
        ];
        if fonts
            .into_iter()
            .flatten()
            .any(|family| !normalized_label(family) || family.chars().count() > 256)
        {
            return Err("invalid installed font family");
        }
        for values in [
            &self.filter_series,
            &self.filter_subjects,
            &self.filter_languages,
            &self.filter_publishers,
        ] {
            let mut seen = HashSet::new();
            if values
                .iter()
                .any(|value| !normalized_label(value) || !seen.insert(value.to_lowercase()))
            {
                return Err("invalid or duplicate Library filter value");
            }
        }
        let mut seen_statuses = Vec::new();
        for status in &self.filter_reading_statuses {
            if seen_statuses.contains(status) {
                return Err("duplicate Library reading status filter");
            }
            seen_statuses.push(*status);
        }
        Ok(())
    }
}

fn normalized_label(label: &str) -> bool {
    !label.is_empty() && label.trim() == label && !label.chars().any(char::is_control)
}

fn valid_theme_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (3..=64).contains(&bytes.len())
        && bytes
            .first()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.iter().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
        && crate::operation_targets::validate_name(OsStr::new(id)).is_ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectiveTheme<'a> {
    Builtin(BuiltinTheme),
    Custom(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectiveAppFont<'a> {
    InterVariable,
    SourceSerif4,
    Installed(&'a str),
}

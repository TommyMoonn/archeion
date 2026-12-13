use std::{fs, io::ErrorKind, os::windows::fs::OpenOptionsExt, path::Path};

use domain::{
    durable_commit::StaleRevision,
    preferences::*,
    reading_records::BookLayout,
    theme::{
        AppearanceSource, EffectiveAppearance, ResolvedTheme, SystemTheme, resolve_appearance,
    },
};
use serde_json::{Value, json};

fn open(root: &Path) -> PreferencesStore {
    PreferencesStore::open(root, Installation::Installed).unwrap()
}

fn record_path(root: &Path) -> std::path::PathBuf {
    root.join(Installation::Installed.identity())
        .join("data/records/preferences.json")
}

// Independently transcribed from the Native defaults table, LIB-012/LAY-021 and
// the unset window bounds and absence of shortcut overrides.
fn native_defaults() -> Value {
    serde_json::from_str(
        r#"{
        "automatic_update_checks": true, "startup_behavior": "open_last_archive",
        "confirm_destructive_actions": true, "restore_last_reader": false,
        "remember_window_placement": false, "window_placement": null,
        "theme": {"builtin": "dark"}, "interface_font": "inter_variable",
        "display_font": "source_serif4", "icon_family": "lucide",
        "density": "comfortable", "animations": false,
        "books_view": "grid", "books_sort": "title", "books_card_size": "medium",
        "folders_view": "list", "folders_sort": "name", "folders_card_size": "medium",
        "series_view": "grid", "series_sort": "title", "series_card_size": "medium",
        "sidebar_width": null, "book_details_pinned": false, "book_details_width": 336,
        "filter_series": [], "filter_subjects": [], "filter_languages": [],
        "filter_publishers": [], "filter_reading_statuses": [],
        "filter_favorites_only": false, "filter_missing_metadata": false,
        "filter_missing_cover": false, "show_continue_reading": true,
        "import_mode": "copy", "filename_conflict": "keep_both",
        "scan_on_startup": true, "live_watcher": true, "keep_epub_writeback_backup": false,
        "reader_font": "book_serif", "reader_font_size": 18, "reader_line_height_tenths": 16,
        "reader_width": "comfortable", "reader_mode": "paged", "progress_placement": "top",
        "shortcut_overrides": {}
    }"#,
    )
    .unwrap()
}

fn placement() -> WindowPlacement {
    WindowPlacement {
        x: -1920,
        y: 60,
        width: 1200,
        height: 800,
        maximized: true,
    }
}

fn saved(root: &Path) -> Value {
    serde_json::to_value(open(root).read().unwrap()).unwrap()
}

#[test]
fn version_two_reads_losslessly_and_upgrades_only_after_a_successful_edit() {
    use PreferenceChange as Change;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    open(root);
    let path = record_path(root);
    let prior = br#"{
        "version": 2,
        "data": {"automatic_update_checks": false, "confirm_destructive_actions": false},
        "revisions": {"automatic_update_checks": 12, "confirm_destructive_actions": 17}
    }"#;
    fs::write(&path, prior).unwrap();
    let store = open(root);
    let mut expected = native_defaults();
    expected["automatic_update_checks"] = json!(false);
    expected["confirm_destructive_actions"] = json!(false);
    assert_eq!(saved(root), expected);
    assert_eq!(fs::read(&path).unwrap(), prior);

    let old = store.snapshot().unwrap();
    let block = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    old.update(Change::ReaderMode(ReaderMode::Continuous))
        .unwrap_err();
    assert_eq!(fs::read(&path).unwrap(), prior);
    let draft = fs::read(path.with_file_name("records.pending")).unwrap();
    drop(block);
    assert_eq!(saved(root), expected);

    open(root)
        .update(Change::ReaderMode(ReaderMode::Continuous))
        .unwrap();
    let update = old.update(Change::AutomaticUpdateChecks(true)).unwrap();
    assert_eq!(serde_json::to_value(update.revision()).unwrap(), 13);
    let confirm = open(root)
        .update(Change::ConfirmDestructiveActions(true))
        .unwrap();
    assert_eq!(serde_json::to_value(confirm.revision()).unwrap(), 18);
    assert!(
        old.update(Change::ConfirmDestructiveActions(false))
            .unwrap_err()
            .get_ref()
            .unwrap()
            .is::<StaleRevision>()
    );
    expected["reader_mode"] = json!("continuous");
    expected["automatic_update_checks"] = json!(true);
    expected["confirm_destructive_actions"] = json!(true);
    assert_eq!(saved(root), expected);
    assert_eq!(
        fs::read(path.with_file_name("records.interrupted")).unwrap(),
        draft
    );
}

#[test]
fn active_schema_never_substitutes_defaults_for_unknown_or_invalid_data() {
    use PreferenceChange as Change;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    store.update(Change::RestoreLastReader(true)).unwrap();
    let path = record_path(root);
    let valid: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (key, value) in [
        ("books_view", json!("future_view")),
        ("reader_line_height_tenths", json!(13)),
        ("reader_font_size", json!(18.5)),
        ("theme", json!({"builtin": "sepia"})),
        ("reader_theme", json!("dark")),
        ("shortcut_overrides", json!(null)),
    ] {
        let mut corrupt = valid.clone();
        corrupt["data"][key] = value;
        let bytes = serde_json::to_vec(&corrupt).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            PreferencesStore::open(root, Installation::Installed)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(
            store
                .update(Change::Reset(PreferenceGroup::General))
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    let mut missing = valid;
    missing["revisions"]
        .as_object_mut()
        .unwrap()
        .remove("reader_font_size");
    let bytes = serde_json::to_vec(&missing).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(store.read().unwrap_err().kind(), ErrorKind::InvalidData);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(!path.with_file_name("records.pending").exists());
}

#[test]
fn normative_defaults_and_each_scoped_reset_survive_reopening() {
    use PreferenceChange as Change;
    use PreferenceGroup as Group;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let defaults = native_defaults();
    let store = open(root);
    assert_eq!(saved(root), defaults);
    assert_eq!(store.read().unwrap().reader_line_height(), 1.6);
    assert_eq!(BookLayout::default(), BookLayout::Archeion);
    assert!(!record_path(root).exists());

    let groups = [
        (
            Group::General,
            vec![
                Change::AutomaticUpdateChecks(false),
                Change::StartupBehavior(StartupBehavior::ShowArchiveManager),
                Change::ConfirmDestructiveActions(false),
                Change::RestoreLastReader(true),
            ],
            json!({
                "automatic_update_checks": false, "startup_behavior": "show_archive_manager",
                "confirm_destructive_actions": false, "restore_last_reader": true
            }),
        ),
        (
            Group::Window,
            vec![
                Change::RememberWindowPlacement(true),
                Change::WindowPlacement(Some(placement())),
            ],
            json!({
                "remember_window_placement": true,
                "window_placement": {"x": -1920, "y": 60, "width": 1200, "height": 800, "maximized": true}
            }),
        ),
        (
            Group::Appearance,
            vec![
                Change::Theme(ThemeSelection::System),
                Change::InterfaceFont(InterfaceFont::Installed("Interface Face".into())),
                Change::DisplayFont(DisplayFont::FollowInterface),
                Change::IconFamily(IconFamily::Iconoir),
                Change::Density(Density::Compact),
                Change::Animations(true),
            ],
            json!({
                "theme": "system", "interface_font": {"installed": "Interface Face"}, "display_font": "follow_interface",
                "icon_family": "iconoir", "density": "compact", "animations": true
            }),
        ),
        (
            Group::Library,
            vec![
                Change::BooksView(BookView::List),
                Change::BooksSort(BookSort::Author),
                Change::BooksCardSize(CardSize::Small),
                Change::FoldersView(FolderView::Cards),
                Change::FoldersSort(FolderSort::Path),
                Change::FoldersCardSize(CardSize::Large),
                Change::SeriesView(BookView::List),
                Change::SeriesSort(SeriesSort::MostVolumes),
                Change::SeriesCardSize(CardSize::Small),
                Change::BookDetailsPinned(true),
                Change::SidebarWidth(Some(360)),
                Change::BookDetailsWidth(480),
                Change::FilterSeries(vec!["Series".into()]),
                Change::FilterSubjects(vec!["Subject".into()]),
                Change::FilterLanguages(vec!["vi".into()]),
                Change::FilterPublishers(vec!["Publisher".into()]),
                Change::FilterReadingStatuses(vec![
                    ReadingStatus::InProgress,
                    ReadingStatus::Completed,
                ]),
                Change::FilterFavoritesOnly(true),
                Change::FilterMissingMetadata(true),
                Change::FilterMissingCover(true),
                Change::ShowContinueReading(false),
            ],
            json!({
                "books_view": "list", "books_sort": "author", "books_card_size": "small",
                "folders_view": "cards", "folders_sort": "path", "folders_card_size": "large",
                "series_view": "list", "series_sort": "most_volumes", "series_card_size": "small",
                "sidebar_width": 360, "book_details_pinned": true, "book_details_width": 480,
                "filter_series": ["Series"], "filter_subjects": ["Subject"], "filter_languages": ["vi"],
                "filter_publishers": ["Publisher"], "filter_reading_statuses": ["in_progress", "completed"],
                "filter_favorites_only": true, "filter_missing_metadata": true, "filter_missing_cover": true,
                "show_continue_reading": false
            }),
        ),
        (
            Group::Import,
            vec![
                Change::ImportMode(ImportMode::Move),
                Change::FilenameConflict(FilenameConflict::Replace),
            ],
            json!({"import_mode": "move", "filename_conflict": "replace"}),
        ),
        (
            Group::Storage,
            vec![
                Change::ScanOnStartup(false),
                Change::LiveWatcher(false),
                Change::KeepEpubWritebackBackup(true),
            ],
            json!({"scan_on_startup": false, "live_watcher": false, "keep_epub_writeback_backup": true}),
        ),
        (
            Group::Reader,
            vec![
                Change::ReaderFont(ReaderFont::Literata),
                Change::ReaderFontSize(28),
                Change::ReaderLineHeightTenths(20),
                Change::ReaderWidth(ReaderWidth::Full),
                Change::ReaderMode(ReaderMode::Continuous),
                Change::ProgressPlacement(ProgressPlacement::Side),
            ],
            json!({
                "reader_font": "literata", "reader_font_size": 28, "reader_line_height_tenths": 20,
                "reader_width": "full", "reader_mode": "continuous", "progress_placement": "side"
            }),
        ),
    ];

    let mut expected = defaults.clone();
    for (_, changes, fields) in &groups {
        for change in changes {
            store.update(change.clone()).unwrap();
        }
        for (field, value) in fields.as_object().unwrap() {
            expected[field] = value.clone();
        }
        assert_eq!(saved(root), expected);
    }

    for (group, _, fields) in groups {
        store
            .snapshot()
            .unwrap()
            .update(Change::Reset(group))
            .unwrap();
        for field in fields.as_object().unwrap().keys() {
            expected[field] = defaults[field].clone();
        }
        assert_eq!(saved(root), expected);
    }

    let envelope: Value = serde_json::from_slice(&fs::read(record_path(root)).unwrap()).unwrap();
    assert_eq!(envelope["version"], 5);
    assert_eq!(envelope["data"], defaults);
}

#[test]
fn remaining_supported_options_and_numeric_steps_round_trip() {
    use PreferenceChange as Change;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    let mut examples = vec![
        (
            Change::Theme(ThemeSelection::Builtin(BuiltinTheme::Light)),
            "theme",
            json!({"builtin": "light"}),
        ),
        (
            Change::BooksSort(BookSort::RecentlyAdded),
            "books_sort",
            json!("recently_added"),
        ),
        (
            Change::BooksSort(BookSort::RecentlyOpened),
            "books_sort",
            json!("recently_opened"),
        ),
        (
            Change::FoldersSort(FolderSort::MostBooks),
            "folders_sort",
            json!("most_books"),
        ),
        (
            Change::SeriesSort(SeriesSort::RecentlyOpened),
            "series_sort",
            json!("recently_opened"),
        ),
        (
            Change::BooksCardSize(CardSize::Large),
            "books_card_size",
            json!("large"),
        ),
        (
            Change::FoldersCardSize(CardSize::Small),
            "folders_card_size",
            json!("small"),
        ),
        (
            Change::SeriesCardSize(CardSize::Large),
            "series_card_size",
            json!("large"),
        ),
        (
            Change::BookDetailsWidth(280),
            "book_details_width",
            json!(280),
        ),
        (
            Change::FilterReadingStatuses(vec![ReadingStatus::Unread]),
            "filter_reading_statuses",
            json!(["unread"]),
        ),
        (
            Change::FilenameConflict(FilenameConflict::Skip),
            "filename_conflict",
            json!("skip"),
        ),
        (
            Change::IconFamily(IconFamily::Tabler),
            "icon_family",
            json!("tabler"),
        ),
        (
            Change::IconFamily(IconFamily::Phosphor),
            "icon_family",
            json!("phosphor"),
        ),
        (
            Change::IconFamily(IconFamily::Reicon),
            "icon_family",
            json!("reicon"),
        ),
        (
            Change::ReaderFont(ReaderFont::CleanSans),
            "reader_font",
            json!("clean_sans"),
        ),
        (
            Change::ReaderFont(ReaderFont::System),
            "reader_font",
            json!("system"),
        ),
        (
            Change::ReaderFont(ReaderFont::AtkinsonHyperlegible),
            "reader_font",
            json!("atkinson_hyperlegible"),
        ),
        (
            Change::ReaderWidth(ReaderWidth::Narrow),
            "reader_width",
            json!("narrow"),
        ),
        (
            Change::ReaderWidth(ReaderWidth::Wide),
            "reader_width",
            json!("wide"),
        ),
    ];
    examples.extend((14..=28).map(|size| {
        (
            Change::ReaderFontSize(size),
            "reader_font_size",
            json!(size),
        )
    }));
    examples.extend((14..=20).map(|height| {
        (
            Change::ReaderLineHeightTenths(height),
            "reader_line_height_tenths",
            json!(height),
        )
    }));

    let mut expected = native_defaults();
    for (change, field, value) in examples {
        store.update(change).unwrap();
        expected[field] = value;
        assert_eq!(saved(root), expected, "{field}");
    }
}

#[test]
fn saved_selections_survive_missing_and_returning_resources() {
    use PreferenceChange as Change;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    for change in [
        Change::Theme(ThemeSelection::Custom("moon-ink".into())),
        Change::InterfaceFont(InterfaceFont::Installed("Interface Face".into())),
        Change::DisplayFont(DisplayFont::Installed("Display Face".into())),
        Change::ReaderFont(ReaderFont::Installed("Reader Face".into())),
        Change::IconFamily(IconFamily::Phosphor),
    ] {
        store.update(change).unwrap();
    }

    let path = record_path(root);
    let before = fs::read(&path).unwrap();
    let saved = open(root).read().unwrap();
    let light = SystemTheme {
        dark: false,
        contrast: None,
    };
    assert_eq!(
        resolve_appearance(&saved.theme, None, light, |_| None),
        EffectiveAppearance {
            theme: ResolvedTheme::builtin(BuiltinTheme::Dark),
            source: AppearanceSource::Committed { fallback: true },
        }
    );
    assert_eq!(
        saved.effective_app_fonts(|_| false),
        (
            EffectiveAppFont::InterVariable,
            EffectiveAppFont::SourceSerif4
        )
    );
    assert_eq!(
        saved.effective_reader_font(|_| false),
        &ReaderFont::BookSerif
    );
    assert_eq!(saved.effective_icon_family(|_| false), IconFamily::Lucide);
    assert_eq!(fs::read(&path).unwrap(), before);

    let restored = open(root).read().unwrap();
    let moon_ink = ResolvedTheme::resolve(
        BuiltinTheme::Light,
        &Default::default(),
        &Default::default(),
    );
    assert_eq!(
        resolve_appearance(&restored.theme, None, light, |id| (id == "moon-ink")
            .then(|| moon_ink.clone())),
        EffectiveAppearance {
            theme: moon_ink.clone(),
            source: AppearanceSource::Committed { fallback: false },
        }
    );
    assert_eq!(
        restored.effective_app_fonts(|name| ["Interface Face", "Display Face"].contains(&name)),
        (
            EffectiveAppFont::Installed("Interface Face"),
            EffectiveAppFont::Installed("Display Face")
        )
    );
    assert_eq!(
        restored.effective_reader_font(|name| name == "Reader Face"),
        &ReaderFont::Installed("Reader Face".into())
    );
    assert_eq!(
        restored.effective_icon_family(|family| family == IconFamily::Phosphor),
        IconFamily::Phosphor
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    store.update(Change::Theme(ThemeSelection::System)).unwrap();
    store
        .update(Change::DisplayFont(DisplayFont::FollowInterface))
        .unwrap();
    let follow = open(root).read().unwrap();
    for dark in [true, false] {
        let system = SystemTheme {
            dark,
            contrast: None,
        };
        assert_eq!(
            resolve_appearance(&follow.theme, None, system, |_| None).theme,
            ResolvedTheme::builtin(system.builtin())
        );
    }
    assert_eq!(
        follow.effective_app_fonts(|_| true),
        (
            EffectiveAppFont::Installed("Interface Face"),
            EffectiveAppFont::Installed("Interface Face")
        )
    );
    assert_eq!(
        follow.effective_app_fonts(|_| false),
        (
            EffectiveAppFont::InterVariable,
            EffectiveAppFont::InterVariable
        )
    );
    assert_eq!(follow.theme, ThemeSelection::System);
    assert_eq!(follow.display_font, DisplayFont::FollowInterface);
}

#[test]
fn overlapping_snapshots_merge_independent_fields_and_guard_group_resets() {
    use PreferenceChange as Change;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let first = open(root);
    let second = open(root);
    let older = first.snapshot().unwrap();
    let newer = second.snapshot().unwrap();
    newer.update(Change::ReaderFontSize(24)).unwrap();
    newer
        .update(Change::FoldersSort(FolderSort::MostBooks))
        .unwrap();
    older.update(Change::ReaderLineHeightTenths(19)).unwrap();
    older.update(Change::BooksSort(BookSort::Author)).unwrap();
    older
        .update(Change::SeriesSort(SeriesSort::MostVolumes))
        .unwrap();

    let merged = open(root).read().unwrap();
    assert_eq!(merged.reader_font_size, 24);
    assert_eq!(merged.reader_line_height(), 1.9);
    assert_eq!(merged.books_sort, BookSort::Author);
    assert_eq!(merged.folders_sort, FolderSort::MostBooks);
    assert_eq!(merged.series_sort, SeriesSort::MostVolumes);
    let reset = Change::Reset(PreferenceGroup::Reader);
    let error = older.update(reset.clone()).unwrap_err();
    assert!(error.get_ref().unwrap().is::<StaleRevision>());
    assert_eq!(open(root).read().unwrap(), merged);

    let current = first.snapshot().unwrap();
    second.update(Change::Animations(true)).unwrap();
    let revision = current.update(reset).unwrap().revision();
    let stale = current
        .update(Change::ReaderMode(ReaderMode::Continuous))
        .unwrap_err();
    assert_eq!(
        stale
            .get_ref()
            .unwrap()
            .downcast_ref::<StaleRevision>()
            .unwrap()
            .current,
        revision
    );
    let mut expected = merged;
    expected.animations = true;
    expected.reader_font_size = 18;
    expected.reader_line_height_tenths = 16;
    assert_eq!(open(root).read().unwrap(), expected);
}

#[test]
fn failed_reset_leaves_committed_values_and_keeps_draft_for_retry() {
    use PreferenceChange as Change;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    store.update(Change::ReaderFontSize(27)).unwrap();
    store
        .update(Change::ReaderMode(ReaderMode::Continuous))
        .unwrap();
    let snapshot = store.snapshot().unwrap();
    let path = record_path(root);
    let before = fs::read(&path).unwrap();
    let block = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let reset = Change::Reset(PreferenceGroup::Reader);
    let error = snapshot.update(reset.clone()).unwrap_err();
    assert!(matches!(error.raw_os_error(), Some(5 | 32)), "{error}");
    assert_eq!(fs::read(&path).unwrap(), before);
    let pending = path.with_file_name("records.pending");
    let draft = fs::read(&pending).unwrap();
    let decoded: Value = serde_json::from_slice(&draft).unwrap();
    assert_eq!(decoded["data"]["reader_font_size"], 18);
    assert_eq!(decoded["data"]["reader_mode"], "paged");
    drop(block);
    assert_eq!(open(root).read().unwrap().reader_font_size, 27);

    open(root)
        .update(Change::Theme(ThemeSelection::System))
        .unwrap();
    snapshot.update(reset).unwrap();
    assert_eq!(
        fs::read(path.with_file_name("records.interrupted")).unwrap(),
        draft
    );
    assert!(!pending.exists());
    let accepted = open(root).read().unwrap();
    assert_eq!(accepted.reader_font_size, 18);
    assert_eq!(accepted.reader_mode, ReaderMode::Paged);
    assert_eq!(accepted.theme, ThemeSelection::System);
}

#[test]
fn invalid_input_and_stale_window_work_cannot_replace_accepted_data() {
    use PreferenceChange as Change;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    store.update(Change::RememberWindowPlacement(true)).unwrap();
    store
        .update(Change::WindowPlacement(Some(placement())))
        .unwrap();
    let snapshot = store.snapshot().unwrap();
    let path = record_path(root);
    let before = fs::read(&path).unwrap();
    for invalid in [
        Change::ReaderFontSize(13),
        Change::ReaderFontSize(29),
        Change::ReaderLineHeightTenths(13),
        Change::ReaderLineHeightTenths(21),
        Change::SidebarWidth(Some(199)),
        Change::SidebarWidth(Some(361)),
        Change::BookDetailsWidth(279),
        Change::BookDetailsWidth(481),
        Change::WindowPlacement(Some(WindowPlacement {
            width: 0,
            ..placement()
        })),
        Change::WindowPlacement(Some(WindowPlacement {
            x: i32::MIN,
            ..placement()
        })),
        Change::Theme(ThemeSelection::Custom("../outside".into())),
        Change::Theme(ThemeSelection::Custom("con.local".into())),
        Change::InterfaceFont(InterfaceFont::Installed(" ".into())),
        Change::DisplayFont(DisplayFont::Installed("Display\nFace".into())),
        Change::ReaderFont(ReaderFont::Installed("a".repeat(257))),
        Change::FilterLanguages(vec!["VI".into(), "vi".into()]),
        Change::FilterReadingStatuses(vec![ReadingStatus::Unread, ReadingStatus::Unread]),
    ] {
        assert_eq!(
            store.update(invalid).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!path.with_file_name("records.pending").exists());
    }

    snapshot
        .update(Change::RememberWindowPlacement(false))
        .unwrap();
    let disabled = open(root).read().unwrap();
    assert!(!disabled.remember_window_placement);
    assert_eq!(disabled.window_placement, None);
    assert_eq!(
        store
            .update(Change::WindowPlacement(Some(placement())))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
    store.update(Change::RememberWindowPlacement(true)).unwrap();
    let stale = snapshot
        .update(Change::WindowPlacement(Some(placement())))
        .unwrap_err();
    assert!(stale.get_ref().unwrap().is::<StaleRevision>());
    assert_eq!(open(root).read().unwrap().window_placement, None);
}

fn chord(key: &str, ctrl: bool, shift: bool) -> ShortcutBinding {
    ShortcutBinding {
        key: key.into(),
        ctrl,
        shift,
        alt: false,
        windows: false,
    }
}

#[test]
fn all_eight_commands_follow_cmd_005_and_round_trip_each_state() {
    use PreferenceChange::Shortcut;
    use ShortcutCommand::*;
    use ShortcutContext::*;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    // The Reader column denotes a temporary Reader. Managed sessions add the
    // annotation and bookmark commands while retaining ordinary Reader commands.
    let table = [
        (
            OpenQuickActions,
            "system.quick-actions",
            chord("p", true, true),
            [true; 5],
        ),
        (
            OpenSettings,
            "system.open-settings",
            chord(",", true, false),
            [true; 5],
        ),
        (
            FocusSearch,
            "surface.focus-search",
            chord("f", true, false),
            [true; 5],
        ),
        (
            ToggleSidebar,
            "library.toggle-sidebar",
            chord("b", true, false),
            [true, true, false, false, false],
        ),
        (
            ToggleBookNavigation,
            "reader.open-toc",
            chord("t", false, false),
            [false, false, true, true, false],
        ),
        (
            ToggleAnnotations,
            "reader.open-annotations",
            chord("a", false, false),
            [false, false, false, true, false],
        ),
        (
            ToggleBookmark,
            "reader.toggle-bookmark",
            chord("b", false, false),
            [false, false, false, true, false],
        ),
        (
            ToggleReaderSettings,
            "reader.open-reading-settings",
            chord("s", false, false),
            [false, false, true, true, false],
        ),
    ];
    assert_eq!(ShortcutCommand::ALL, table.each_ref().map(|row| row.0));
    assert_eq!(OpenQuickActions.scope(), ShortcutScope::SupportedWindows);
    assert_eq!(OpenSettings.scope(), ShortcutScope::SupportedWindows);
    assert_ne!(FocusSearch.scope(), ShortcutScope::SupportedWindows);

    for (index, (command, id, binding, allowed)) in table.iter().enumerate() {
        assert_eq!(serde_json::to_value(command).unwrap(), *id);
        assert_eq!(command.default_binding(), *binding);
        assert_eq!(
            [Library, Folders, Reader, ManagedReader, Settings]
                .map(|context| command.scope().allows(context)),
            *allowed
        );
        assert_eq!(
            store
                .read()
                .unwrap()
                .shortcut_overrides
                .effective_binding(*command),
            Some(binding.clone())
        );
        let replacement = chord(&index.to_string(), true, false);
        store
            .update(Shortcut(ShortcutChange::Bind(
                *command,
                replacement.clone(),
            )))
            .unwrap();
        let reopened = open(root).read().unwrap();
        assert_eq!(
            reopened.shortcut_overrides.state(*command),
            &ShortcutOverride::Binding(replacement.clone())
        );
        assert_eq!(
            reopened.shortcut_overrides.effective_binding(*command),
            Some(replacement)
        );
    }
    for (command, id, default, _) in table {
        store
            .update(Shortcut(ShortcutChange::Clear(command)))
            .unwrap();
        let reopened = open(root).read().unwrap();
        assert_eq!(
            reopened.shortcut_overrides.state(command),
            &ShortcutOverride::Cleared
        );
        assert_eq!(reopened.shortcut_overrides.effective_binding(command), None);
        assert_eq!(saved(root)["shortcut_overrides"][id], "cleared");
        store
            .update(Shortcut(ShortcutChange::Reset(command)))
            .unwrap();
        let reopened = open(root).read().unwrap();
        assert_eq!(
            reopened.shortcut_overrides.effective_binding(command),
            Some(default)
        );
        assert!(saved(root)["shortcut_overrides"].get(id).is_none());
    }
    let default = OpenSettings.default_binding();
    store
        .update(Shortcut(ShortcutChange::Bind(OpenSettings, default)))
        .unwrap();
    assert_eq!(saved(root)["shortcut_overrides"], json!({}));
}

#[test]
fn a_key_press_runs_only_the_effective_command_of_its_context() {
    use PreferenceChange::Shortcut;
    use ShortcutCommand::*;
    use ShortcutContext::*;

    let fixture = tempfile::tempdir().unwrap();
    let store = open(fixture.path());
    let pressed = |key: &str, ctrl, shift, context| {
        store
            .read()
            .unwrap()
            .shortcut_overrides
            .command_for(chord(key, ctrl, shift), context)
    };
    // The same key means different commands, or none, by context.
    assert_eq!(
        pressed("b", false, false, ManagedReader),
        Some(ToggleBookmark)
    );
    assert_eq!(pressed("b", false, false, Reader), None);
    assert_eq!(pressed("b", false, false, Library), None);
    assert_eq!(pressed("b", true, false, Folders), Some(ToggleSidebar));
    assert_eq!(pressed("b", true, false, Reader), None);
    assert_eq!(pressed(",", true, false, Settings), Some(OpenSettings));
    // Modifiers must match exactly; letter case is not a modifier.
    assert_eq!(pressed(",", true, true, Settings), None);
    assert_eq!(pressed(",", false, false, Settings), None);
    assert_eq!(pressed("P", true, true, Library), Some(OpenQuickActions));

    // A saved shifted symbol matches the key that produces it, and the
    // replaced and cleared bindings no longer run anything.
    store
        .update(Shortcut(ShortcutChange::Bind(
            OpenSettings,
            chord("1", true, true),
        )))
        .unwrap();
    assert_eq!(pressed("!", true, false, Library), Some(OpenSettings));
    assert_eq!(pressed(",", true, false, Library), None);
    store
        .update(Shortcut(ShortcutChange::Clear(ToggleBookmark)))
        .unwrap();
    assert_eq!(pressed("b", false, false, ManagedReader), None);
}

#[test]
fn reserved_invalid_and_conflicting_mutations_preserve_active_bytes() {
    use PreferenceChange::Shortcut;
    use ShortcutCommand::*;
    use ShortcutValidationError::*;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    store.update(PreferenceChange::ReaderFontSize(25)).unwrap();
    let path = record_path(root);
    let before = fs::read(&path).unwrap();
    let candidates = [
        (OpenQuickActions, chord("k", false, false), ControlRequired),
        (
            ToggleBookNavigation,
            chord(";", false, false),
            ReaderLetterOrDigitRequired,
        ),
        (OpenQuickActions, chord("dead", true, false), InvalidKey),
        (OpenQuickActions, chord("é", true, false), InvalidKey),
        (OpenQuickActions, chord("k\n", true, false), InvalidKey),
        (
            OpenQuickActions,
            chord("TAB", true, false),
            FixedInteraction,
        ),
        (
            ToggleBookNavigation,
            chord("space", false, true),
            FixedInteraction,
        ),
        (
            OpenQuickActions,
            chord("delete", true, false),
            FixedInteraction,
        ),
        (
            OpenQuickActions,
            chord("ESC", false, false),
            FixedInteraction,
        ),
        (
            OpenQuickActions,
            chord("f2", false, false),
            FixedInteraction,
        ),
        (
            OpenQuickActions,
            chord("f10", false, true),
            FixedInteraction,
        ),
        (
            OpenQuickActions,
            chord("arrowleft", false, false),
            FixedInteraction,
        ),
        (
            ToggleSidebar,
            chord("arrowright", false, false),
            FixedInteraction,
        ),
        (
            ToggleSidebar,
            chord("pageup", false, false),
            FixedInteraction,
        ),
        (
            ToggleSidebar,
            chord("pagedown", false, false),
            FixedInteraction,
        ),
        (
            ToggleSidebar,
            chord("enter", false, false),
            FixedInteraction,
        ),
        (ToggleSidebar, chord("home", false, false), FixedInteraction),
        (ToggleSidebar, chord("end", false, false), FixedInteraction),
        (
            ToggleSidebar,
            chord("contextmenu", false, false),
            FixedInteraction,
        ),
        (
            ToggleSidebar,
            ShortcutBinding {
                alt: true,
                ..chord("left", false, false)
            },
            FixedInteraction,
        ),
        (
            OpenQuickActions,
            chord("f4", false, false),
            ReservedSystemOrAssistive,
        ),
        (
            OpenQuickActions,
            chord("t", true, false),
            ReservedSystemOrAssistive,
        ),
        (
            OpenQuickActions,
            ShortcutBinding {
                alt: true,
                ..chord("k", true, false)
            },
            ReservedSystemOrAssistive,
        ),
        (
            OpenQuickActions,
            ShortcutBinding {
                windows: true,
                ..chord("u", false, false)
            },
            ReservedSystemOrAssistive,
        ),
        (OpenQuickActions, chord("c", true, false), ReservedEditing),
        (OpenQuickActions, chord("z", true, true), ReservedEditing),
        (OpenQuickActions, chord("v", true, true), ReservedEditing),
        (
            OpenQuickActions,
            chord("insert", false, true),
            ReservedEditing,
        ),
        (
            OpenQuickActions,
            chord("backspace", true, false),
            ReservedEditing,
        ),
        (
            OpenQuickActions,
            chord("F", true, false),
            Conflict {
                command: OpenQuickActions,
                other: FocusSearch,
            },
        ),
        (
            ToggleBookNavigation,
            chord("A", false, false),
            Conflict {
                command: ToggleBookNavigation,
                other: ToggleAnnotations,
            },
        ),
    ];
    let snapshot = store.snapshot().unwrap();
    for (command, binding, expected) in candidates {
        assert_eq!(
            snapshot
                .values()
                .shortcut_overrides
                .validate_binding(command, binding.clone()),
            Err(expected)
        );
        let error = snapshot
            .update(Shortcut(ShortcutChange::Bind(command, binding)))
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(error.get_ref().unwrap().downcast_ref(), Some(&expected));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!path.with_file_name("records.pending").exists());
    }
}

#[test]
fn shared_chords_are_contextual_and_revalidated_under_the_lock() {
    use PreferenceChange::Shortcut;
    use ShortcutChange::{Bind, Clear, Reset, ResetAll};
    use ShortcutCommand::*;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let first = open(root);
    let second = open(root);
    let old = first.snapshot().unwrap();
    let ctrl_k = chord("k", true, false);
    old.update(Shortcut(Bind(ToggleSidebar, chord("K", true, false))))
        .unwrap();
    old.update(Shortcut(Bind(ToggleBookNavigation, ctrl_k.clone())))
        .unwrap();
    let restored = second.read().unwrap();
    for command in [ToggleSidebar, ToggleBookNavigation] {
        assert_eq!(
            restored.shortcut_overrides.effective_binding(command),
            Some(ctrl_k.clone())
        );
    }
    assert_eq!(
        old.values()
            .shortcut_overrides
            .validate_binding(OpenSettings, ctrl_k.clone()),
        Ok(ctrl_k.clone())
    );
    let error = old
        .update(Shortcut(Bind(OpenSettings, ctrl_k)))
        .unwrap_err();
    assert_eq!(
        error.get_ref().unwrap().downcast_ref(),
        Some(&ShortcutValidationError::Conflict {
            command: OpenSettings,
            other: ToggleSidebar
        })
    );
    assert!(
        error
            .to_string()
            .contains("Open Settings conflicts with Toggle sidebar")
    );
    assert!(
        old.update(Shortcut(Clear(ToggleSidebar)))
            .unwrap_err()
            .get_ref()
            .unwrap()
            .is::<StaleRevision>()
    );
    assert!(
        old.update(Shortcut(ResetAll))
            .unwrap_err()
            .get_ref()
            .unwrap()
            .is::<StaleRevision>()
    );

    second.update(Shortcut(Clear(ToggleAnnotations))).unwrap();
    second
        .update(Shortcut(Bind(
            ToggleBookNavigation,
            chord("a", false, false),
        )))
        .unwrap();
    let reset = second
        .update(Shortcut(Reset(ToggleAnnotations)))
        .unwrap_err();
    assert_eq!(
        reset.get_ref().unwrap().downcast_ref(),
        Some(&ShortcutValidationError::Conflict {
            command: ToggleAnnotations,
            other: ToggleBookNavigation,
        })
    );
    assert_eq!(
        second
            .read()
            .unwrap()
            .shortcut_overrides
            .state(ToggleAnnotations),
        &ShortcutOverride::Cleared
    );

    let pending = first.snapshot().unwrap();
    second.update(PreferenceChange::ReaderFontSize(25)).unwrap();
    pending.update(Shortcut(ResetAll)).unwrap();
    assert!(
        pending
            .update(Shortcut(Clear(OpenQuickActions)))
            .unwrap_err()
            .get_ref()
            .unwrap()
            .is::<StaleRevision>()
    );
    let committed = open(root).read().unwrap();
    assert_eq!(committed.reader_font_size, 25);
    assert_eq!(committed.shortcut_overrides, ShortcutOverrides::default());
    assert_eq!(saved(root)["shortcut_overrides"], json!({}));
}

#[test]
fn shifted_windows_key_aliases_cannot_create_overlapping_bindings() {
    use PreferenceChange::Shortcut;
    use ShortcutChange::Bind;
    use ShortcutCommand::{OpenQuickActions, OpenSettings};

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    for (base, shifted) in [("2", "@"), ("=", "+"), ("\\", "|"), ("'", "\""), (",", "<")] {
        let canonical = chord(base, true, true);
        store
            .update(Shortcut(Bind(
                OpenQuickActions,
                chord(shifted, true, false),
            )))
            .unwrap();
        let reopened = open(root);
        assert_eq!(
            reopened
                .read()
                .unwrap()
                .shortcut_overrides
                .effective_binding(OpenQuickActions),
            Some(canonical.clone())
        );
        for candidate in [
            canonical,
            chord(shifted, true, false),
            chord(shifted, true, true),
        ] {
            let error = reopened
                .update(Shortcut(Bind(OpenSettings, candidate)))
                .unwrap_err();
            assert_eq!(
                error.get_ref().unwrap().downcast_ref(),
                Some(&ShortcutValidationError::Conflict {
                    command: OpenSettings,
                    other: OpenQuickActions,
                })
            );
        }
    }
}

#[test]
fn version_four_retains_shortcuts_and_defaults_to_automatic_sidebar_width() {
    let root = tempfile::tempdir().unwrap();
    let store = open(root.path());
    store
        .update(PreferenceChange::Shortcut(ShortcutChange::Clear(
            ShortcutCommand::ToggleSidebar,
        )))
        .unwrap();
    let path = record_path(root.path());
    let mut prior: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    prior["version"] = json!(4);
    for part in ["data", "revisions"] {
        prior[part].as_object_mut().unwrap().remove("sidebar_width");
    }
    let bytes = serde_json::to_vec(&prior).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(store.read().unwrap().sidebar_width, None);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    store
        .update(PreferenceChange::SidebarWidth(Some(200)))
        .unwrap();
    let saved = open(root.path()).read().unwrap();
    assert_eq!(saved.sidebar_width, Some(200));
    assert_eq!(
        saved
            .shortcut_overrides
            .effective_binding(ShortcutCommand::ToggleSidebar),
        None
    );
}

#[test]
fn version_three_defaults_to_no_overrides_and_keeps_its_existing_revisions() {
    use PreferenceChange::{ReaderFontSize, Shortcut};
    use ShortcutCommand::FocusSearch;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    open(root);
    let path = record_path(root);
    let mut data = native_defaults();
    data.as_object_mut().unwrap().remove("sidebar_width");
    data.as_object_mut().unwrap().remove("shortcut_overrides");
    data["reader_font_size"] = json!(23);
    let revisions: serde_json::Map<String, Value> = data
        .as_object()
        .unwrap()
        .keys()
        .map(|key| {
            (
                key.clone(),
                json!(if key == "reader_font_size" { 19 } else { 0 }),
            )
        })
        .collect();
    let prior = json!({ "version": 3, "data": data, "revisions": revisions });
    let bytes = serde_json::to_vec_pretty(&prior).unwrap();
    for part in ["data", "revisions"] {
        let mut invalid = prior.clone();
        invalid[part]["shortcut_overrides"] = json!({});
        fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert_eq!(
            PreferencesStore::open(root, Installation::Installed)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
    }
    fs::write(&path, &bytes).unwrap();
    let store = open(root);
    let old = store.snapshot().unwrap();
    assert_eq!(old.values().reader_font_size, 23);
    assert_eq!(
        old.values().shortcut_overrides,
        ShortcutOverrides::default()
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);

    store
        .update(Shortcut(ShortcutChange::Clear(FocusSearch)))
        .unwrap();
    let commit = old.update(ReaderFontSize(26)).unwrap();
    assert_eq!(serde_json::to_value(commit.revision()).unwrap(), 20);
    assert_eq!(open(root).read().unwrap().reader_font_size, 26);
    assert_eq!(
        open(root)
            .read()
            .unwrap()
            .shortcut_overrides
            .effective_binding(FocusSearch),
        None
    );
    let active: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(active["version"], 5);
}

#[test]
fn invalid_shortcut_payloads_and_revisions_are_preserved_as_invalid_data() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    store
        .update(PreferenceChange::RestoreLastReader(true))
        .unwrap();
    let path = record_path(root);
    let valid = fs::read_to_string(&path).unwrap();
    let empty = r#""shortcut_overrides":{}"#;
    assert!(valid.contains(empty));
    for payload in [
        r#"{"reader.next-page":"cleared"}"#,
        r#"{"reader.open-toc":"default"}"#,
        r#"{"reader.open-toc":null}"#,
        r#"{"reader.open-toc":"cleared","reader.open-toc":"cleared"}"#,
        r#"{"reader.open-toc":{"binding":{"key":"a","ctrl":false,"shift":false,"alt":false,"windows":false}}}"#,
        r#"{"reader.open-toc":{"binding":{"key":"Q","ctrl":false,"shift":false,"alt":false,"windows":false}}}"#,
        r#"{"reader.open-toc":{"binding":{"key":"q","ctrl":false,"shift":false,"alt":false,"windows":true}}}"#,
        r#"{"reader.open-toc":{"binding":{"key":"q","ctrl":false,"shift":false,"alt":false,"windows":false,"extra":true}}}"#,
        r#"{"system.quick-actions":{"binding":{"key":"2","ctrl":true,"shift":true,"alt":false,"windows":false}},"system.open-settings":{"binding":{"key":"@","ctrl":true,"shift":false,"alt":false,"windows":false}}}"#,
        r#"{"system.open-settings":{"binding":{"key":"é","ctrl":true,"shift":false,"alt":false,"windows":false}}}"#,
    ] {
        let bytes = valid.replacen(empty, &format!(r#""shortcut_overrides":{payload}"#), 1);
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            PreferencesStore::open(root, Installation::Installed)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData,
            "{payload}"
        );
        assert_eq!(
            store
                .update(PreferenceChange::Shortcut(ShortcutChange::ResetAll))
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    }

    let mut invalid: Value = serde_json::from_str(&valid).unwrap();
    invalid["revisions"]["shortcut_overrides"]
        .as_object_mut()
        .unwrap()
        .remove("reader.open-toc");
    let bytes = serde_json::to_vec(&invalid).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(store.read().unwrap_err().kind(), ErrorKind::InvalidData);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(!path.with_file_name("records.pending").exists());
}

#[test]
fn failed_shortcut_reset_preserves_the_committed_record_and_recovery_draft() {
    use PreferenceChange::Shortcut;
    use ShortcutChange::{Bind, Clear, ResetAll};
    use ShortcutCommand::{OpenSettings, ToggleSidebar};

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    store.update(Shortcut(Clear(OpenSettings))).unwrap();
    let sidebar = chord("k", true, true);
    store
        .update(Shortcut(Bind(ToggleSidebar, sidebar.clone())))
        .unwrap();
    let preferences = store.snapshot().unwrap();
    let path = record_path(root);
    let before = fs::read(&path).unwrap();
    let block = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let error = preferences.update(Shortcut(ResetAll)).unwrap_err();
    assert!(matches!(error.raw_os_error(), Some(5 | 32)), "{error}");
    assert_eq!(fs::read(&path).unwrap(), before);
    let pending = path.with_file_name("records.pending");
    let draft = fs::read(&pending).unwrap();
    let decoded: Value = serde_json::from_slice(&draft).unwrap();
    assert_eq!(decoded["data"]["shortcut_overrides"], json!({}));
    drop(block);
    let reopened = open(root);
    let current = reopened.read().unwrap();
    assert_eq!(
        current.shortcut_overrides.effective_binding(OpenSettings),
        None
    );
    assert_eq!(
        current.shortcut_overrides.effective_binding(ToggleSidebar),
        Some(sidebar)
    );

    reopened
        .update(PreferenceChange::Reset(PreferenceGroup::General))
        .unwrap();
    assert_eq!(
        reopened.read().unwrap().shortcut_overrides,
        current.shortcut_overrides
    );
    preferences.update(Shortcut(ResetAll)).unwrap();
    assert_eq!(
        fs::read(path.with_file_name("records.interrupted")).unwrap(),
        draft
    );
    assert!(!pending.exists());
    assert_eq!(
        open(root).read().unwrap().shortcut_overrides,
        ShortcutOverrides::default()
    );
}

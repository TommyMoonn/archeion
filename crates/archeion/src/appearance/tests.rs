use domain::theme::{AppearanceSource, BuiltinTheme, Color, ContrastColors, ResolvedTheme};

use super::*;

const DARK: ThemeSelection = ThemeSelection::Builtin(BuiltinTheme::Dark);
const LIGHT: ThemeSelection = ThemeSelection::Builtin(BuiltinTheme::Light);

fn system(dark: bool) -> SystemTheme {
    SystemTheme {
        dark,
        contrast: None,
    }
}

fn shows(owner: &AppearanceOwner, theme: BuiltinTheme, source: AppearanceSource) {
    let effective = owner.effective();
    assert_eq!(effective.theme, ResolvedTheme::builtin(theme));
    assert_eq!(effective.source, source);
}

const COMMITTED: AppearanceSource = AppearanceSource::Committed { fallback: false };

#[test]
fn cancelling_or_closing_a_preview_resolves_the_selection_against_the_current_system() {
    let mut owner = AppearanceOwner::new(ThemeSelection::System, system(true));
    let window = WindowId::from(7);
    let id = owner
        .preview(ThemeCandidate::Builtin(BuiltinTheme::Light), Some(window))
        .unwrap();
    shows(&owner, BuiltinTheme::Light, AppearanceSource::Preview);
    // The system changes during the preview; reverting must not restore the
    // palette that was shown when the preview began.
    owner.set_system(system(false));
    owner.set_system(system(true));
    owner.set_system(system(false));
    assert!(!owner.window_closed(WindowId::from(8)));
    assert!(owner.window_closed(window));
    shows(&owner, BuiltinTheme::Light, COMMITTED);
    assert_eq!(owner.committed(), &ThemeSelection::System);

    let id2 = owner
        .preview(ThemeCandidate::Builtin(BuiltinTheme::Dark), None)
        .unwrap();
    assert!(
        !owner.cancel(id),
        "an ended preview cannot cancel its successor"
    );
    shows(&owner, BuiltinTheme::Dark, AppearanceSource::Preview);
    owner.set_system(system(true));
    assert!(owner.cancel(id2));
    shows(&owner, BuiltinTheme::Dark, COMMITTED);
    assert_eq!(owner.previewing(), None);
}

#[test]
fn a_replaced_or_outdated_preview_cannot_be_kept() {
    let mut owner = AppearanceOwner::new(DARK, system(true));
    let first = owner
        .preview(ThemeCandidate::Builtin(BuiltinTheme::Light), None)
        .unwrap();
    let second = owner.preview(ThemeCandidate::System, None).unwrap();
    assert_eq!(owner.begin_keep(first), Err(KeepError::Stale));
    assert_eq!(owner.finish_keep(first, Ok(())), KeepOutcome::Stale);
    assert_eq!(owner.committed(), &DARK);

    // The committed selection changed after the preview began.
    owner.adopt(LIGHT);
    shows(&owner, BuiltinTheme::Dark, AppearanceSource::Preview);
    assert_eq!(owner.begin_keep(second), Err(KeepError::Stale));
    assert!(owner.cancel(second));
    shows(&owner, BuiltinTheme::Light, COMMITTED);
}

#[test]
fn keeping_saves_only_against_the_replaced_selection_and_survives_failure() {
    let mut owner = AppearanceOwner::new(DARK, system(false));
    let id = owner.preview(ThemeCandidate::System, None).unwrap();
    assert_eq!(owner.begin_keep(id), Ok((DARK, ThemeSelection::System)));
    assert_eq!(owner.begin_keep(id), Err(KeepError::Saving));
    assert_eq!(
        owner.preview(ThemeCandidate::Builtin(BuiltinTheme::Dark), None),
        Err(PreviewError::Saving)
    );

    // A failed save keeps the preview so it can be kept again or reverted.
    assert_eq!(
        owner.finish_keep(id, Err(KeepFailure::Failed)),
        KeepOutcome::Failed
    );
    shows(&owner, BuiltinTheme::Light, AppearanceSource::Preview);
    assert_eq!(owner.committed(), &DARK);

    // The store held another selection: it becomes committed, the preview stays.
    owner.begin_keep(id).unwrap();
    assert_eq!(
        owner.finish_keep(id, Err(KeepFailure::Stale(LIGHT))),
        KeepOutcome::Stale
    );
    assert_eq!(owner.committed(), &LIGHT);
    assert_eq!(owner.begin_keep(id), Err(KeepError::Stale));

    let id = owner.preview(ThemeCandidate::System, None).unwrap();
    owner.begin_keep(id).unwrap();
    assert_eq!(owner.finish_keep(id, Ok(())), KeepOutcome::Kept);
    assert_eq!(owner.committed(), &ThemeSelection::System);
    shows(&owner, BuiltinTheme::Light, COMMITTED);
    owner.set_system(system(true));
    shows(&owner, BuiltinTheme::Dark, COMMITTED);
}

#[test]
fn cancelling_while_saving_reverts_only_if_the_save_fails() {
    let mut owner = AppearanceOwner::new(DARK, system(true));
    let window = WindowId::from(3);
    let id = owner
        .preview(ThemeCandidate::Builtin(BuiltinTheme::Light), Some(window))
        .unwrap();
    owner.begin_keep(id).unwrap();
    assert!(!owner.window_closed(window));
    shows(&owner, BuiltinTheme::Light, AppearanceSource::Preview);
    assert_eq!(
        owner.finish_keep(id, Err(KeepFailure::Failed)),
        KeepOutcome::Reverted
    );
    shows(&owner, BuiltinTheme::Dark, COMMITTED);

    let id = owner
        .preview(ThemeCandidate::Builtin(BuiltinTheme::Light), None)
        .unwrap();
    owner.begin_keep(id).unwrap();
    assert!(!owner.cancel(id));
    assert_eq!(owner.finish_keep(id, Ok(())), KeepOutcome::Kept);
    shows(&owner, BuiltinTheme::Light, COMMITTED);
}

#[test]
fn every_bundled_family_shows_itself_and_an_unbundled_choice_shows_lucide() {
    let shown = |icon_family| {
        shown_icons(&Preferences {
            icon_family,
            ..Preferences::default()
        })
    };
    let bundled = [
        IconFamily::Lucide,
        IconFamily::Tabler,
        IconFamily::Phosphor,
        IconFamily::Iconoir,
    ]
    .map(shown);
    assert_eq!(bundled, ui::IconFamily::ALL);
    assert_eq!(shown(IconFamily::Reicon), ui::IconFamily::Lucide);
}

#[test]
fn the_saved_density_is_published_with_the_theme() {
    let effective = AppearanceOwner::new(DARK, system(true)).effective();
    let published = |density| {
        let saved = Preferences {
            density,
            ..Preferences::default()
        };
        ui_theme(&effective, &Presentation::resolve(&saved), false).density
    };
    assert_eq!(published(Density::Comfortable), ui::Density::Comfortable);
    assert_eq!(published(Density::Compact), ui::Density::Compact);
}

#[test]
fn motion_plays_only_with_animations_on_and_no_system_reduced_motion() {
    let effective = AppearanceOwner::new(DARK, system(true)).effective();
    let animate = |animations, reduced_motion| {
        let saved = Preferences {
            animations,
            ..Preferences::default()
        };
        ui_theme(&effective, &Presentation::resolve(&saved), reduced_motion).animate
    };
    // Animations are off by default (THM-004, DSN-008).
    assert!(!Preferences::default().animations);
    assert!(!animate(false, false));
    assert!(!animate(false, true));
    assert!(!animate(true, true));
    assert!(animate(true, false));
}

#[test]
fn artwork_follows_the_shown_base_including_a_contrast_theme() {
    let presentation = Presentation::resolve(&Preferences::default());
    let dark = |owner: AppearanceOwner| ui_theme(&owner.effective(), &presentation, false).dark;
    assert!(dark(AppearanceOwner::new(DARK, system(false))));
    assert!(!dark(AppearanceOwner::new(LIGHT, system(true))));
    assert!(dark(AppearanceOwner::new(
        ThemeSelection::System,
        system(true)
    )));
    let contrast = |window, window_text| SystemTheme {
        dark: false,
        contrast: Some(ContrastColors {
            window,
            window_text,
            highlight: Color::opaque(0x1AEBFF),
            highlight_text: Color::BLACK,
            hot_light: Color::opaque(0xFFFF00),
            gray_text: Color::opaque(0x3FF23F),
        }),
    };
    // A black contrast window has a dark base even under a light selection.
    assert!(dark(AppearanceOwner::new(
        LIGHT,
        contrast(Color::BLACK, Color::WHITE)
    )));
    assert!(!dark(AppearanceOwner::new(
        DARK,
        contrast(Color::WHITE, Color::BLACK)
    )));
}

fn color(color: gpui::Hsla) -> Color {
    let gpui::Rgba { r, g, b, a } = color.into();
    let channel = |value: f32| (value * 255.).round() as u8;
    Color {
        red: channel(r),
        green: channel(g),
        blue: channel(b),
        alpha: channel(a),
    }
}

#[test]
fn control_palettes_keep_text_and_boundaries_legible() {
    for theme in [BuiltinTheme::Dark, BuiltinTheme::Light] {
        let colors = palette(&ResolvedTheme::builtin(theme));
        // Fills that tint are seen over the canvas.
        let canvas = color(colors.canvas);
        let ratio = |a, b| {
            let b = color(b).over(canvas);
            color(a).over(b).contrast_ratio(b)
        };
        assert!(!colors.contrast);
        // A ghost control shows no boundary outside a contrast theme.
        assert_eq!(colors.quiet_line, gpui::transparent_black());
        // Text on filled actions (CLR-011) and the identifying edge of an
        // unchecked box and the focus indicator (A11Y-003, CMP-011).
        for (name, minimum, foreground, background) in [
            ("primary label", 4.5, colors.on_accent, colors.accent),
            ("primary hover", 4.5, colors.on_accent, colors.accent_strong),
            (
                "primary pressed",
                4.5,
                colors.on_accent,
                colors.accent_pressed,
            ),
            ("destructive label", 4.5, colors.on_danger, colors.danger),
            (
                "destructive hover",
                4.5,
                colors.on_danger,
                colors.danger_strong,
            ),
            (
                "destructive pressed",
                4.5,
                colors.on_danger,
                colors.danger_pressed,
            ),
            ("hovered text", 4.5, colors.text_strong, colors.hover),
            ("pressed text", 4.5, colors.text_strong, colors.pressed),
            // Toggles that are on and selected text in a field.
            ("selected text", 4.5, colors.selected_text, colors.selected),
            // Segmented controls, navigation items, selected list rows and
            // committed picker options (CMP-009, CMP-010, CMP-015, CMP-036)
            // and the slider thumb that identifies its value (CMP-017).
            ("chosen segment", 4.5, colors.raised_text, colors.raised),
            // Menu and picker rows on their surface (CMP-014, CMP-015).
            ("menu item", 4.5, colors.text, colors.popup),
            (
                "destructive menu item",
                4.5,
                colors.danger_strong,
                colors.popup,
            ),
            // A separator between menu groups or under a picker's search
            // field is decorative, but a line that vanishes into the surface
            // leaves an unexplained gap (CMP-019).
            ("popup separator", 1.2, colors.line, colors.popup),
            // Tooltip caption text on its surface (CMP-024).
            ("tooltip text", 4.5, colors.text_strong, colors.popup),
            // A dialog's heading, body and description (CMP-025).
            ("dialog heading", 4.5, colors.text_strong, colors.dialog),
            ("dialog text", 4.5, colors.text, colors.dialog),
            ("dialog description", 4.5, colors.muted, colors.dialog),
            ("segment label", 4.5, colors.muted, colors.track),
            ("slider thumb", 3., colors.accent, colors.canvas),
            ("checkbox edge", 3., colors.box_line, colors.canvas),
            ("focus indicator", 3., colors.focus, colors.canvas),
            // Text fields (CMP-012, COPY-007): text, placeholder and
            // validation message, and the field's boundary in each state.
            ("grouped actions", 4.5, colors.text, colors.panel),
            ("field text", 4.5, colors.text, colors.surface),
            ("field placeholder", 4.5, colors.muted, colors.surface),
            ("field boundary", 3., colors.box_line, colors.surface),
            ("focused field boundary", 3., colors.accent, colors.surface),
            ("invalid field boundary", 3., colors.error, colors.surface),
            ("validation message", 4.5, colors.error, colors.canvas),
            // The message and the Required marker on a surface, such as a dialog.
            (
                "validation message on a surface",
                4.5,
                colors.error,
                colors.surface,
            ),
        ] {
            let shown = ratio(foreground, background);
            assert!(shown >= minimum, "{theme:?} {name}: {shown:.2}");
        }
        // Each status tone's title and glyph on its own fill, on the canvas
        // and on a dialog, and the outcome text of an operation (CMP-031,
        // CLR-009). The muted detail of a notice sits on the same fill.
        for (tone, colors_of) in [
            ("info", colors.info),
            ("success", colors.success),
            ("warning", colors.warning),
            ("failure", colors.failure),
        ] {
            for (surface, under) in [("canvas", colors.canvas), ("dialog", colors.dialog)] {
                let fill = color(colors_of.fill).over(color(under));
                let on_fill =
                    |foreground: gpui::Hsla| color(foreground).over(fill).contrast_ratio(fill);
                let title = on_fill(colors_of.text);
                assert!(
                    title >= 4.5,
                    "{theme:?} {tone} title on {surface}: {title:.2}"
                );
                let detail = on_fill(colors.muted);
                assert!(
                    detail >= 4.5,
                    "{theme:?} {tone} detail on {surface}: {detail:.2}"
                );
                let outcome = ratio(colors_of.text, under);
                assert!(
                    outcome >= 4.5,
                    "{theme:?} {tone} outcome on {surface}: {outcome:.2}"
                );
            }
        }
        // The progress indicator against the canvas; its value text states
        // the same progress.
        let indicator = ratio(colors.accent, colors.canvas);
        assert!(
            indicator >= 3.,
            "{theme:?} progress indicator: {indicator:.2}"
        );
    }
}

#[test]
fn a_contrast_theme_fills_control_states_from_the_system_colors() {
    let system = ContrastColors {
        window: Color::opaque(0x000000),
        window_text: Color::opaque(0xFFFFFF),
        highlight: Color::opaque(0x1AEBFF),
        highlight_text: Color::opaque(0x202020),
        hot_light: Color::opaque(0xFFFF00),
        gray_text: Color::opaque(0x3FF23F),
    };
    let colors = palette(&ResolvedTheme::system_contrast(system));
    let system_color = |color: Color| hsla(color);
    assert!(colors.contrast);
    assert_eq!(colors.quiet_line, system_color(system.window_text));
    assert_eq!(colors.line, system_color(system.window_text));
    assert_eq!(colors.selected, system_color(system.highlight));
    assert_eq!(colors.selected_text, system_color(system.highlight_text));
    assert_eq!(colors.raised, system_color(system.highlight));
    assert_eq!(colors.raised_text, system_color(system.highlight_text));
    assert_eq!(colors.divider, system_color(system.window_text));
    // Menus and pickers stay on the window color, unlike raised controls.
    assert_eq!(colors.popup, system_color(system.window));
    assert_eq!(colors.tinted_surface(0.46), system_color(system.window));
    // So do dialogs, framed in the text color.
    assert_eq!(colors.dialog, system_color(system.window));
    // Tooltip text on that surface.
    assert_eq!(colors.text_strong, system_color(system.window_text));
    assert_eq!(colors.accent, system_color(system.highlight));
    assert_eq!(colors.on_accent, system_color(system.highlight_text));
    assert_eq!(colors.accent_strong, system_color(system.highlight));
    assert_eq!(colors.accent_pressed, system_color(system.highlight));
    for fill in [colors.danger, colors.danger_strong, colors.danger_pressed] {
        assert_eq!(fill, system_color(system.window_text));
    }
    assert_eq!(colors.focus, system_color(system.highlight));
    assert_eq!(colors.disabled, system_color(system.gray_text));
    // No state is carried by a tint the system colors do not include.
    for fill in [
        colors.hover,
        colors.pressed,
        colors.box_fill,
        colors.canvas,
        colors.on_danger,
        colors.surface,
    ] {
        assert_eq!(fill, system_color(system.window));
    }
    assert_eq!(colors.error, system_color(system.window_text));
    // A progress indicator stays distinct from its rail.
    assert_ne!(colors.accent, colors.line);
    // Status tones keep the system pair; glyphs and wording tell them apart.
    for tone in [colors.info, colors.success, colors.warning, colors.failure] {
        assert_eq!(tone.text, system_color(system.window_text));
        assert_eq!(tone.line, system_color(system.window_text));
        assert_eq!(tone.fill, system_color(system.window));
    }
}

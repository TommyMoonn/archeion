use domain::theme::*;
use serde_json::{Value, json};

// Independently transcribed from the colors specification (CLR-005): shared
// roles, then publication roles, as (key, Dark, Light).
const SHARED: &[(&str, &str, &str)] = &[
    ("canvas", "#0B0B0C", "#F7F8F7"),
    ("canvasDeep", "#080808", "#E4E5E4"),
    ("surface", "#1A1A1B", "#FFFFFF"),
    ("surfaceRaised", "#252526", "#FCFCFC"),
    ("surfaceHover", "#323233", "#EEEFEE"),
    ("frame", "#090909", "#F1F2F1"),
    ("sidebar", "#0A0A0B", "#ECEDEC"),
    ("main", "#0B0B0C", "#F9FAF9"),
    ("mainRaised", "#1F1F1F", "#FBFBFB"),
    ("line", "#262627", "#DDDEDD"),
    ("lineStrong", "#39393A", "#C8C9C8"),
    ("text", "#D6D9DC", "#42484D"),
    ("textStrong", "#F0F2F4", "#20262B"),
    ("muted", "#BDC3C8", "#5B636A"),
    ("mutedSoft", "#858D93", "#858C91"),
    ("accent", "#8BBDE0", "#4A7796"),
    ("accentStrong", "#9EC8E5", "#2E5B7D"),
    ("focus", "#97C4E3", "#4A7796"),
    ("success", "#8FBF9D", "#477B58"),
    ("warning", "#D8B46D", "#8A641F"),
    ("error", "#E07D9D", "#A64B68"),
    ("info", "#82A9E0", "#3C67A6"),
];

const PUBLICATION: &[(&str, &str, &str)] = &[
    ("background", "#0B0B0C", "#F8F9F8"),
    ("surface", "#1A1A1B", "#ECEDEC"),
    ("line", "#262627", "#DDDEDD"),
    ("text", "#D6D9DC", "#30373C"),
    ("strong", "#F0F2F4", "#20262B"),
    ("muted", "#BDC3C8", "#5B636A"),
    ("focus", "#97C4E3", "#4A7796"),
    ("danger", "#E58A96", "#963E49"),
    ("link", "#ADD0E9", "#2E5B7D"),
    ("codeBackground", "#1A1A1B", "#ECEDEC"),
    ("selection", "#1B2E3E", "#DDE8EF"),
];

fn hex(value: &str) -> Color {
    Color::parse_hex(value).unwrap()
}

fn spec_value(table: &[(&str, &str, &str)], key: &str, theme: BuiltinTheme) -> Color {
    let (_, dark, light) = table.iter().find(|(name, ..)| *name == key).unwrap();
    hex(match theme {
        BuiltinTheme::Dark => dark,
        BuiltinTheme::Light => light,
    })
}

fn parse(value: Value) -> Result<ThemeManifest, Vec<ThemeDiagnostic>> {
    parse_manifest(value.to_string().as_bytes(), None)
}

fn codes(value: Value) -> Vec<(ThemeDiagnosticCode, String)> {
    parse(value)
        .unwrap_err()
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.path))
        .collect()
}

fn minimal() -> Value {
    json!({"schemaVersion": 2, "id": "moon-ink", "name": "Moon Ink", "base": "dark", "app": {"accent": "#8FC1E3"}})
}

#[test]
fn builtins_resolve_every_role_to_the_reference_palette() {
    assert_eq!(Role::ALL.len(), SHARED.len());
    assert_eq!(PublicationRole::ALL.len(), PUBLICATION.len());
    for theme in BuiltinTheme::ALL {
        let resolved = ResolvedTheme::builtin(theme);
        assert_eq!(resolved.base(), theme);
        for (key, ..) in SHARED {
            let role = Role::from_key(key).unwrap();
            assert_eq!(
                resolved.role(role),
                spec_value(SHARED, key, theme),
                "{theme:?} {key}"
            );
        }
        for (key, ..) in PUBLICATION {
            let role = PublicationRole::from_key(key).unwrap();
            assert_eq!(
                resolved.publication(role),
                spec_value(PUBLICATION, key, theme),
                "{theme:?} publication {key}"
            );
        }
    }
}

#[test]
fn exactly_two_builtins_with_dark_first_and_reserved_identities() {
    assert_eq!(BuiltinTheme::ALL, [BuiltinTheme::Dark, BuiltinTheme::Light]);
    assert_eq!(
        BuiltinTheme::ALL.map(|theme| (theme.id(), theme.name())),
        [
            ("archeion-dark", "Archeion Dark"),
            ("archeion-light", "Archeion Light")
        ]
    );
    assert_eq!(BuiltinTheme::from_key("sepia"), None);
}

#[test]
fn derived_roles_follow_their_sources_and_destructive_roles_follow_error() {
    for theme in BuiltinTheme::ALL {
        let resolved = ResolvedTheme::builtin(theme);
        let accent = resolved.role(Role::Accent);
        for (role, source) in [
            (DerivedRole::AccentSoft, Role::Accent),
            (DerivedRole::AccentBorder, Role::Accent),
            (DerivedRole::Selected, Role::Accent),
            (DerivedRole::Active, Role::Accent),
            (DerivedRole::SuccessSoft, Role::Success),
            (DerivedRole::WarningBorder, Role::Warning),
            (DerivedRole::ErrorSoft, Role::Error),
            (DerivedRole::InfoBorder, Role::Info),
            (DerivedRole::DisabledText, Role::Muted),
        ] {
            let derived = resolved.derived(role);
            let source = resolved.role(source);
            assert_eq!(
                (derived.red, derived.green, derived.blue),
                (source.red, source.green, source.blue),
                "{theme:?} {role:?} keeps its source hue"
            );
            assert!(
                !derived.is_opaque(),
                "{theme:?} {role:?} is a translucent variant"
            );
        }
        // Hover, selection and pressed states are distinct from each other.
        assert!(
            resolved.derived(DerivedRole::Selected).alpha
                < resolved.derived(DerivedRole::Active).alpha
        );
        assert_ne!(resolved.derived(DerivedRole::AccentSoft), accent);
        assert_eq!(
            resolved.derived(DerivedRole::Danger),
            resolved.role(Role::Error)
        );
        for (danger, error) in [
            (DerivedRole::DangerStrong, DerivedRole::ErrorStrong),
            (DerivedRole::DangerSoft, DerivedRole::ErrorSoft),
            (DerivedRole::DangerBorder, DerivedRole::ErrorBorder),
        ] {
            assert_eq!(resolved.derived(danger), resolved.derived(error));
        }
        // The emphasized error moves away from the canvas.
        let canvas = resolved.role(Role::Canvas);
        assert!(
            resolved
                .derived(DerivedRole::ErrorStrong)
                .contrast_ratio(canvas)
                > resolved.role(Role::Error).contrast_ratio(canvas)
        );
    }
}

#[test]
fn builtins_meet_contrast_baseline_on_composited_pairs() {
    for theme in BuiltinTheme::ALL {
        let checks = contrast_checks(&ResolvedTheme::builtin(theme));
        // Includes tinted selection/hover/status layers and publication pairs.
        assert!(checks.iter().any(|check| check.background.len() > 1));
        assert!(
            checks
                .iter()
                .any(|check| matches!(check.foreground, ContrastSubject::Publication(_)))
        );
        let failures: Vec<_> = checks.iter().filter(|check| !check.passes()).collect();
        assert!(failures.is_empty(), "{theme:?}: {failures:#?}");
    }
}

#[test]
fn contrast_ratio_matches_wcag_reference_values() {
    let ratio = |a: &str, b: &str| (hex(a).contrast_ratio(hex(b)) * 100.0).round() / 100.0;
    assert_eq!(ratio("#000000", "#FFFFFF"), 21.0);
    assert_eq!(ratio("#FFFFFF", "#FFFFFF"), 1.0);
    // Published WebAIM checker values.
    assert_eq!(ratio("#777777", "#FFFFFF"), 4.48);
    assert_eq!(ratio("#0000FF", "#FFFFFF"), 8.59);
    // Half-transparent black over white composites to mid grey.
    assert_eq!(hex("#00000080").over(Color::WHITE), hex("#7F7F7F"));
}

#[test]
fn custom_theme_resolves_overrides_aliases_and_builtin_publication_values() {
    let manifest = parse(json!({
        "schemaVersion": 2, "id": "moon-ink", "name": "Moon Ink", "author": "Ink", "description": "Moonlit",
        "base": "light",
        "app": {"muted": "#123456", "focus": "#ABCDEF", "accent": "#00000080"},
        "publication": {"surface": "#EEEEEE", "focus": "#112233"}
    }))
    .unwrap();
    assert_eq!(
        (manifest.author.as_deref(), manifest.description.as_deref()),
        (Some("Ink"), Some("Moonlit"))
    );
    let theme = manifest.resolve();
    let light = BuiltinTheme::Light;
    assert_eq!(theme.base(), light);
    assert_eq!(theme.role(Role::Muted), hex("#123456"));
    assert_eq!(theme.role(Role::Accent), hex("#00000080"));
    assert_eq!(
        theme.role(Role::Canvas),
        spec_value(SHARED, "canvas", light)
    );
    // Omitted aliased publication role follows the resolved shared role.
    assert_eq!(theme.publication(PublicationRole::Muted), hex("#123456"));
    // An explicit publication override wins over the alias.
    assert_eq!(theme.publication(PublicationRole::Focus), hex("#112233"));
    // Code background follows the resolved publication surface.
    assert_eq!(
        theme.publication(PublicationRole::CodeBackground),
        hex("#EEEEEE")
    );
    // Other omitted publication roles keep the built-in publication value.
    assert_eq!(
        theme.publication(PublicationRole::Text),
        spec_value(PUBLICATION, "text", light)
    );
    // Derived roles use the overridden values.
    assert_eq!(
        theme.derived(DerivedRole::Selected),
        hex("#00000080").with_opacity(0.18)
    );
    // Custom resolution is the built-in resolution plus overrides.
    let no_overrides = ResolvedTheme::resolve(
        light,
        &RoleOverrides::default(),
        &PublicationOverrides::default(),
    );
    assert_eq!(no_overrides, ResolvedTheme::builtin(light));
}

#[test]
fn custom_theme_contrast_failures_are_warnings_not_validation_errors() {
    let manifest = parse(json!({"schemaVersion": 2, "id": "low-ink", "name": "Low", "base": "dark", "app": {"text": "#151515"}})).unwrap();
    let failing: Vec<_> = contrast_checks(&manifest.resolve())
        .into_iter()
        .filter(|check| !check.passes())
        .map(|check| (check.foreground, check.background))
        .collect();
    assert!(failing.contains(&(
        ContrastSubject::Role(Role::Text),
        vec![ContrastSubject::Role(Role::Main)]
    )));
}

#[test]
fn manifest_rejects_non_color_content_and_invalid_identity() {
    use ThemeDiagnosticCode::*;
    let with = |key: &str, value: Value| {
        let mut manifest = minimal();
        manifest[key] = value;
        codes(manifest)
    };
    assert_eq!(
        with("fonts", json!({"ui": "Inter"})),
        [(UnknownProperty, "$.fonts".into())]
    );
    assert_eq!(
        with("app", json!({"radius": "#000000"})),
        [(UnknownProperty, "$.app.radius".into())]
    );
    assert_eq!(
        with("app", json!({"accent": "red"})),
        [(InvalidColor, "$.app.accent".into())]
    );
    assert_eq!(
        with("app", json!({"accent": "var(--x)"})),
        [(InvalidColor, "$.app.accent".into())]
    );
    assert_eq!(
        with("app", json!({"accent": "#12345"})),
        [(InvalidColor, "$.app.accent".into())]
    );
    assert_eq!(
        with("app", json!({"accent": 0x123456})),
        [(InvalidColor, "$.app.accent".into())]
    );
    assert_eq!(
        with("app", json!(["#000000"])),
        [(InvalidType, "$.app".into())]
    );
    assert_eq!(with("app", json!({})), [(NoOverrides, "$".into())]);
    assert_eq!(
        with("publication", json!({"base": "sepia"})),
        [(UnknownProperty, "$.publication.base".into())]
    );
    assert_eq!(
        with("base", json!("sepia")),
        [(InvalidValue, "$.base".into())]
    );
    assert_eq!(
        with("schemaVersion", json!(1)),
        [(UnsupportedSchemaVersion, "$.schemaVersion".into())]
    );
    assert_eq!(
        with("schemaVersion", json!("2")),
        [(InvalidType, "$.schemaVersion".into())]
    );
    assert_eq!(
        with("id", json!("archeion-dark")),
        [(ReservedId, "$.id".into())]
    );
    assert_eq!(with("id", json!("Moon")), [(InvalidValue, "$.id".into())]);
    assert_eq!(with("id", json!("con")), [(InvalidValue, "$.id".into())]);
    assert_eq!(with("name", json!(" ")), [(InvalidValue, "$.name".into())]);
    assert_eq!(
        with("name", json!("a\nb")),
        [(InvalidValue, "$.name".into())]
    );
    assert_eq!(
        with("name", json!("x".repeat(81))),
        [(InvalidValue, "$.name".into())]
    );
    assert_eq!(
        with("description", json!("é".repeat(241))),
        [(InvalidValue, "$.description".into())]
    );
    assert!(parse(json!({"schemaVersion": 2, "id": "moon-ink", "name": "é".repeat(80), "base": "dark", "app": {"accent": "#8fc1e3ff"}})).is_ok());

    let mut missing = minimal();
    missing.as_object_mut().unwrap().remove("base");
    assert_eq!(codes(missing), [(MissingProperty, "$.base".into())]);
    assert_eq!(
        parse_manifest(minimal().to_string().as_bytes(), Some("other-ink")).unwrap_err()[0].code,
        IdMismatch
    );
    assert!(parse_manifest(minimal().to_string().as_bytes(), Some("moon-ink")).is_ok());
    assert_eq!(
        parse_manifest(b"{\"id\": ", None).unwrap_err()[0].code,
        InvalidJson
    );
    assert_eq!(
        parse_manifest(b"[]", None).unwrap_err()[0].code,
        InvalidType
    );
    let oversized = vec![b' '; MAX_MANIFEST_BYTES + 1];
    assert_eq!(
        parse_manifest(&oversized, None).unwrap_err()[0].code,
        TooLarge
    );
}

#[test]
fn manifest_reports_every_failure() {
    let diagnostics = codes(
        json!({"schemaVersion": 3, "id": "x", "base": "sepia", "app": {"accent": "blue", "glow": "#FFFFFF"}}),
    );
    let paths: Vec<_> = diagnostics.iter().map(|(_, path)| path.as_str()).collect();
    for path in [
        "$.schemaVersion",
        "$.id",
        "$.name",
        "$.base",
        "$.app.accent",
        "$.app.glow",
    ] {
        assert!(paths.contains(&path), "{path} in {paths:?}");
    }
}

#[test]
fn row_states_stay_visually_distinct_on_navigation_and_workspace_planes() {
    // Hover, selection and pressed states must not collapse into each other
    // (CLR-007, CLR-008); 1.05:1 is a floor well below the reference spacing.
    for theme in BuiltinTheme::ALL {
        let resolved = ResolvedTheme::builtin(theme);
        for plane in [Role::Sidebar, Role::Main] {
            let base = resolved.role(plane);
            let state = |role: DerivedRole| resolved.derived(role).over(base);
            let states = [
                ("plain", base),
                ("hover", state(DerivedRole::ShellHover)),
                ("selected", state(DerivedRole::Selected)),
                ("active", state(DerivedRole::Active)),
            ];
            for (index, (first, first_color)) in states.iter().enumerate() {
                for (second, second_color) in &states[index + 1..] {
                    let ratio = first_color.contrast_ratio(*second_color);
                    assert!(
                        ratio >= 1.05,
                        "{theme:?} {plane:?} {first}/{second}: {ratio:.3}"
                    );
                }
            }
            let soft = state(DerivedRole::AccentSoft);
            assert!(
                soft.contrast_ratio(state(DerivedRole::Selected)) >= 1.05,
                "{theme:?} {plane:?} accentSoft/selected"
            );
        }
    }
}

#[test]
fn translucent_publication_surfaces_are_measured_over_the_page() {
    let manifest = parse(json!({
        "schemaVersion": 2, "id": "glass-page", "name": "Glass", "base": "light",
        "app": {"canvas": "#000000"},
        "publication": {"surface": "#FFFFFF20"}
    }))
    .unwrap();
    let theme = manifest.resolve();
    let page = theme.publication(PublicationRole::Background);
    let surface = hex("#FFFFFF20").over(page);
    let expected = theme
        .publication(PublicationRole::Muted)
        .contrast_ratio(surface);
    let check = contrast_checks(&theme)
        .into_iter()
        .find(|check| {
            check.foreground == ContrastSubject::Publication(PublicationRole::Muted)
                && check.background.last()
                    == Some(&ContrastSubject::Publication(PublicationRole::Surface))
        })
        .unwrap();
    assert!(
        (check.ratio - expected).abs() < 1e-9,
        "{} vs {expected}",
        check.ratio
    );
}

// A Windows "Night sky"-like contrast theme and a light one.
fn contrast(dark: bool) -> ContrastColors {
    let [window, text] = if dark {
        ["#000000", "#FFFFFF"]
    } else {
        ["#FFFAEF", "#202020"]
    };
    ContrastColors {
        window: hex(window),
        window_text: hex(text),
        highlight: hex("#8EE3F0"),
        highlight_text: hex("#263B50"),
        hot_light: hex("#75E9FC"),
        gray_text: hex("#A6A6A6"),
    }
}

fn custom_candidate() -> ThemeCandidate {
    let mut shared = RoleOverrides::default();
    shared.set(Role::Canvas, hex("#203040"));
    ThemeCandidate::Custom {
        id: "harbor".into(),
        theme: Box::new(ResolvedTheme::resolve(
            BuiltinTheme::Light,
            &shared,
            &PublicationOverrides::default(),
        )),
    }
}

#[test]
fn appearance_follows_contrast_then_preview_then_the_committed_selection() {
    use domain::preferences::ThemeSelection;
    let system = |dark| SystemTheme {
        dark,
        contrast: None,
    };
    let none = |_: &str| None;
    for dark in [true, false] {
        let expected = if dark {
            BuiltinTheme::Dark
        } else {
            BuiltinTheme::Light
        };
        // System mode resolves the current system appearance, committed or previewed.
        let committed = resolve_appearance(&ThemeSelection::System, None, system(dark), none);
        assert_eq!(committed.theme, ResolvedTheme::builtin(expected));
        assert_eq!(
            committed.source,
            AppearanceSource::Committed { fallback: false }
        );
        let preview = resolve_appearance(
            &ThemeSelection::Builtin(BuiltinTheme::Dark),
            Some(&ThemeCandidate::System),
            system(dark),
            none,
        );
        assert_eq!(preview.theme, ResolvedTheme::builtin(expected));
        assert_eq!(preview.source, AppearanceSource::Preview);
    }

    // A preview replaces the committed theme without changing what is saved.
    let candidate = custom_candidate();
    assert_eq!(
        candidate.selection(),
        ThemeSelection::Custom("harbor".into())
    );
    let ThemeCandidate::Custom { theme, .. } = &candidate else {
        unreachable!()
    };
    let previewed = resolve_appearance(
        &ThemeSelection::Builtin(BuiltinTheme::Light),
        Some(&candidate),
        system(true),
        none,
    );
    assert_eq!(previewed.theme, **theme);
    assert!(!previewed.contrast_override());

    // An installed committed custom theme resolves; a missing one keeps its
    // identity outside the result and shows Archeion Dark, whatever the system.
    let saved = ThemeSelection::Custom("harbor".into());
    let installed = resolve_appearance(&saved, None, system(false), |id| {
        (id == "harbor").then(|| (**theme).clone())
    });
    assert_eq!(installed.theme, **theme);
    let missing = resolve_appearance(&saved, None, system(false), none);
    assert_eq!(missing.theme, ResolvedTheme::builtin(BuiltinTheme::Dark));
    assert_eq!(
        missing.source,
        AppearanceSource::Committed { fallback: true }
    );

    // A system contrast theme overrides previews, custom themes and built-ins.
    for dark in [true, false] {
        let colors = contrast(dark);
        let system = SystemTheme {
            dark: !dark,
            contrast: Some(colors),
        };
        for (committed, preview) in [
            (ThemeSelection::Builtin(BuiltinTheme::Light), None),
            (saved.clone(), None),
            (ThemeSelection::System, Some(&candidate)),
        ] {
            let shown =
                resolve_appearance(&committed, preview, system, |_| Some((**theme).clone()));
            assert!(shown.contrast_override());
            assert_eq!(shown.theme, ResolvedTheme::system_contrast(colors));
            assert_eq!(
                shown.source,
                if preview.is_some() {
                    AppearanceSource::Preview
                } else {
                    AppearanceSource::Committed { fallback: false }
                }
            );
        }
    }
}

#[test]
fn contrast_treatment_uses_only_system_colors_and_no_subtle_fills() {
    for dark in [true, false] {
        let colors = contrast(dark);
        let theme = ResolvedTheme::system_contrast(colors);
        assert_eq!(theme.system_contrast_colors(), Some(colors));
        assert_eq!(
            theme.base(),
            if dark {
                BuiltinTheme::Dark
            } else {
                BuiltinTheme::Light
            }
        );
        let system = [
            colors.window,
            colors.window_text,
            colors.highlight,
            colors.hot_light,
            colors.gray_text,
        ];
        let roles = Role::ALL.iter().map(|&role| theme.role(role));
        let publication = PublicationRole::ALL
            .iter()
            .map(|&role| theme.publication(role));
        for color in roles.chain(publication) {
            assert!(system.contains(&color), "{color} is not a system color");
        }
        for &role in DerivedRole::ALL {
            let color = theme.derived(role);
            assert!(
                color.alpha == 0 || system.contains(&color),
                "{} is a tint: {color}",
                role.key()
            );
        }
        // Text, boundaries and state are the system's own pairs.
        for role in [Role::Text, Role::Muted, Role::Line, Role::Error] {
            assert_eq!(theme.role(role), colors.window_text, "{}", role.key());
        }
        assert_eq!(theme.role(Role::Canvas), colors.window);
        assert_eq!(theme.role(Role::Focus), colors.highlight);
        assert_eq!(theme.derived(DerivedRole::AccentBorder), colors.highlight);
        assert_eq!(theme.derived(DerivedRole::Selected).alpha, 0);
        assert_eq!(theme.derived(DerivedRole::DisabledText), colors.gray_text);
        assert_eq!(
            theme.publication(PublicationRole::Selection),
            colors.highlight
        );
        assert_eq!(theme.publication(PublicationRole::Link), colors.hot_light);
    }
}

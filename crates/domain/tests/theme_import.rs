//! Version 1 theme import (COMPAT-008) and the repository-only optional
//! packages under `themes/native/` (CLR-018, THM-009).

use std::{fs, path::PathBuf};

use domain::theme::*;
use serde_json::{Value, json};

/// The optional repository themes. None is built in or installed by default.
const REPOSITORY: [&str; 6] = [
    "archeion-chalk",
    "archeion-classic-dark",
    "archeion-classic-light",
    "archeion-mono",
    "archeion-nocturne",
    "archeion-sepia",
];

fn themes_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../themes")
}

fn hex(value: &str) -> Color {
    Color::parse_hex(value).unwrap()
}

fn import(value: Value) -> Result<ThemeImport, Vec<ThemeDiagnostic>> {
    import_manifest(value.to_string().as_bytes(), None)
}

fn codes(value: Value) -> Vec<(ThemeDiagnosticCode, String)> {
    import(value)
        .unwrap_err()
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.path))
        .collect()
}

fn legacy() -> Value {
    json!({
        "$schema": "https://tommymoonn.github.io/archeion/schemas/archeion-theme-v1.schema.json",
        "schemaVersion": 1,
        "id": "moon-ink",
        "name": "Moon Ink",
        "author": "A. Author",
        "description": "Dark application with a sepia Reader.",
        "base": "dark",
        "app": {"accent": "#8fc1e3", "surface": "#202022"},
        "reader": {"base": "sepia", "link": "#123456"}
    })
}

#[test]
fn version_1_reader_palette_becomes_explicit_publication_roles() {
    let imported = import(legacy()).unwrap();
    assert_eq!(imported.source_version, 1);
    let manifest = &imported.manifest;
    assert_eq!(
        (
            manifest.id.as_str(),
            manifest.name.as_str(),
            manifest.author.as_deref(),
            manifest.description.as_deref(),
            manifest.base,
        ),
        (
            "moon-ink",
            "Moon Ink",
            Some("A. Author"),
            Some("Dark application with a sepia Reader."),
            BuiltinTheme::Dark,
        )
    );

    let theme = manifest.resolve();
    assert_eq!(theme.role(Role::Accent), hex("#8FC1E3"));
    assert_eq!(theme.role(Role::Surface), hex("#202022"));
    assert_eq!(theme.role(Role::Canvas), hex("#0B0B0C"));
    // The former Reader Sepia base (colors specification) with the link
    // override, although the application base is Dark.
    for (role, color) in [
        (PublicationRole::Background, "#EEE5D2"),
        (PublicationRole::Surface, "#E4D8C0"),
        (PublicationRole::Line, "#D1C2A7"),
        (PublicationRole::Text, "#4B4033"),
        (PublicationRole::Strong, "#2E271F"),
        (PublicationRole::Muted, "#6D5A47"),
        (PublicationRole::Focus, "#765F43"),
        (PublicationRole::Danger, "#8F3F47"),
        (PublicationRole::Link, "#123456"),
        (PublicationRole::CodeBackground, "#E4D8C0"),
        (PublicationRole::Selection, "#EDE0C8"),
    ] {
        assert_eq!(theme.publication(role), hex(color), "{role:?}");
    }
    // `codeBackground` follows the explicit publication surface.
    assert_eq!(
        manifest.publication.get(PublicationRole::CodeBackground),
        None
    );
    // Reader controls now take the application colors.
    assert_eq!(
        imported.notices,
        [ImportNotice::ReaderControlsUseApplicationColors]
    );
}

#[test]
fn version_1_reader_colors_matching_native_resolution_stay_implicit() {
    let mut value = legacy();
    value["app"] = json!({"accent": "#8FC1E3"});
    value["reader"] = json!({"base": "dark", "focus": "#97C4E3", "link": "#ABD1EA"});
    let imported = import(value).unwrap();
    let publication = &imported.manifest.publication;
    assert_eq!(publication.len(), 1);
    assert_eq!(publication.get(PublicationRole::Link), Some(hex("#ABD1EA")));
    assert_eq!(imported.notices, []);

    let mut value = legacy();
    value.as_object_mut().unwrap().remove("reader");
    let imported = import(value).unwrap();
    assert!(imported.manifest.publication.is_empty());
    assert_eq!(imported.notices, [ImportNotice::PublicationFollowsTheme]);
}

#[test]
fn version_1_validation_matches_the_reference_schema() {
    use ThemeDiagnosticCode::*;
    let with = |key: &str, value: Value| {
        let mut manifest = legacy();
        manifest[key] = value;
        codes(manifest)
    };
    assert_eq!(
        with("$schema", json!("https://example.com/schema.json")),
        [(InvalidValue, "$.$schema".into())]
    );
    assert_eq!(
        with("publication", json!({"link": "#000000"})),
        [(UnknownProperty, "$.publication".into())]
    );
    assert_eq!(with("app", json!({})), [(NoOverrides, "$.app".into())]);
    assert_eq!(
        with("app", json!({"glow": "#000000"})),
        [
            (UnknownProperty, "$.app.glow".into()),
            (NoOverrides, "$.app".into())
        ]
    );
    assert_eq!(
        with("reader", json!({"base": "sepia"})),
        [(NoOverrides, "$.reader".into())]
    );
    assert_eq!(
        with("reader", json!({"link": "#000000"})),
        [(MissingProperty, "$.reader.base".into())]
    );
    assert_eq!(
        with("reader", json!({"base": "night", "link": "#000000"})),
        [(InvalidValue, "$.reader.base".into())]
    );
    assert_eq!(
        with("reader", json!({"base": "dark", "link": "blue"})),
        [(InvalidColor, "$.reader.link".into())]
    );
    assert_eq!(
        with("reader", json!("sepia")),
        [(InvalidType, "$.reader".into())]
    );
    assert_eq!(
        with("base", json!("sepia")),
        [(InvalidValue, "$.base".into())]
    );
    // A package must not replace a built-in.
    assert_eq!(
        with("id", json!("archeion-light")),
        [(ReservedId, "$.id".into())]
    );
    let mut missing = legacy();
    missing.as_object_mut().unwrap().remove("app");
    assert_eq!(codes(missing), [(MissingProperty, "$.app".into())]);
    assert_eq!(
        import_manifest(legacy().to_string().as_bytes(), Some("sun-ink")).unwrap_err()[0].code,
        IdMismatch
    );

    // As in the reference, any JSON number equal to 1 is version 1.
    let float = legacy()
        .to_string()
        .replace("\"schemaVersion\":1", "\"schemaVersion\":1.0");
    assert!(float.contains("1.0"));
    assert_eq!(
        import_manifest(float.as_bytes(), None)
            .unwrap()
            .source_version,
        1
    );

    // Only import accepts version 1; installed packages are native.
    assert!(
        parse_manifest(legacy().to_string().as_bytes(), None)
            .unwrap_err()
            .iter()
            .any(|diagnostic| diagnostic.code == UnsupportedSchemaVersion)
    );
    let native = json!({"schemaVersion": 2, "id": "moon-ink", "name": "Moon Ink", "base": "dark", "app": {"accent": "#8FC1E3"}});
    let imported = import(native.clone()).unwrap();
    assert_eq!(
        (imported.source_version, imported.notices.as_slice()),
        (2, [].as_slice())
    );
    assert_eq!(
        imported.manifest,
        parse_manifest(native.to_string().as_bytes(), None).unwrap()
    );
    let mut future = native;
    future["schemaVersion"] = json!(3);
    assert_eq!(
        codes(future),
        [(UnsupportedSchemaVersion, "$.schemaVersion".into())]
    );
}

#[test]
fn repository_holds_exactly_the_six_optional_native_packages() {
    let mut ids: Vec<String> = fs::read_dir(themes_dir().join("native"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_dir())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    ids.sort();
    assert_eq!(ids, REPOSITORY);

    for id in REPOSITORY {
        assert!(BuiltinTheme::ALL.iter().all(|theme| theme.id() != id));
        let bytes = fs::read(themes_dir().join("native").join(id).join("theme.json")).unwrap();
        let manifest = parse_manifest(&bytes, Some(id))
            .unwrap_or_else(|diagnostics| panic!("{id}: {diagnostics:?}"));
        assert!(manifest.author.is_some(), "{id} names its author");
        let failures: Vec<_> = contrast_checks(&manifest.resolve())
            .into_iter()
            .filter(|check| !check.passes())
            .collect();
        assert!(failures.is_empty(), "{id}: {failures:#?}");
    }
}

#[test]
fn native_packages_keep_the_colors_of_their_version_1_originals() {
    for id in REPOSITORY.into_iter().filter(|id| *id != "archeion-sepia") {
        let original = fs::read(themes_dir().join(id).join("theme.json")).unwrap();
        let native = fs::read(themes_dir().join("native").join(id).join("theme.json")).unwrap();
        let translated = import_manifest(&original, Some(id)).unwrap();
        let native = parse_manifest(&native, Some(id)).unwrap();
        assert_eq!(translated.manifest.resolve(), native.resolve(), "{id}");
        assert_eq!(
            (
                &translated.manifest.name,
                &translated.manifest.author,
                &translated.manifest.description
            ),
            (&native.name, &native.author, &native.description),
            "{id}"
        );

        // Every application and Reader color of the original, read directly.
        let original: Value = serde_json::from_slice(&original).unwrap();
        let theme = native.resolve();
        for (key, color) in original["app"].as_object().unwrap() {
            let role = Role::from_key(key).unwrap();
            assert_eq!(theme.role(role), hex(color.as_str().unwrap()), "{id} {key}");
        }
        for (key, color) in original["reader"].as_object().unwrap() {
            if key == "base" {
                continue;
            }
            let role = PublicationRole::from_key(key).unwrap();
            assert_eq!(
                theme.publication(role),
                hex(color.as_str().unwrap()),
                "{id} {key}"
            );
        }
    }
}

#[test]
fn sepia_book_pages_keep_the_former_reader_sepia_colors() {
    // The colors specification's Sepia reference table. Only `selection`
    // changes (themes/native/README.md): the former color was practically
    // invisible on the page.
    let bytes = fs::read(themes_dir().join("native/archeion-sepia/theme.json")).unwrap();
    let theme = parse_manifest(&bytes, Some("archeion-sepia"))
        .unwrap()
        .resolve();
    assert_eq!(theme.base(), BuiltinTheme::Light);
    for (role, color) in [
        (PublicationRole::Background, "#EEE5D2"),
        (PublicationRole::Surface, "#E4D8C0"),
        (PublicationRole::Line, "#D1C2A7"),
        (PublicationRole::Text, "#4B4033"),
        (PublicationRole::Strong, "#2E271F"),
        (PublicationRole::Muted, "#6D5A47"),
        (PublicationRole::Focus, "#765F43"),
        (PublicationRole::Danger, "#8F3F47"),
        (PublicationRole::Link, "#5A4024"),
        (PublicationRole::CodeBackground, "#E4D8C0"),
    ] {
        assert_eq!(theme.publication(role), hex(color), "{role:?}");
    }
    assert_ne!(
        theme.publication(PublicationRole::Selection),
        hex("#EDE0C8")
    );
}

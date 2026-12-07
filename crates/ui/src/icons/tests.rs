//! Asset contract checks for the bundled icon families (AST-002, AST-006,
//! DEP-016, DEP-017). They verify the approved inventory, provenance record,
//! role coverage, reviewed fallbacks and that every glyph draws, never
//! particular SVG geometry.

use std::{collections::BTreeSet, fs, path::Path};

use serde_json::Value;

use super::*;

/// A family with more reviewed gaps than this is rejected instead of mixing
/// Lucide glyphs throughout the application (AST-002).
const MAX_FALLBACKS: usize = 6;

fn icons_directory() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons"))
}

fn manifest() -> Value {
    let text = fs::read_to_string(icons_directory().join("icons.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The manifest's upstream glyph for `role` in `family`; `None` is a reviewed
/// Lucide fallback.
fn mapped(manifest: &Value, family: IconFamily, role: IconRole) -> Option<&str> {
    let glyph = &manifest["roles"][role.name()][family.directory()];
    assert!(
        glyph.is_string() || glyph.is_null(),
        "{family:?}/{role:?} has no reviewed mapping"
    );
    glyph.as_str()
}

#[test]
fn lucide_is_the_default_family() {
    assert_eq!(IconFamily::default(), IconFamily::Lucide);
}

#[test]
fn the_manifest_pins_each_bundled_family_and_maps_every_role() {
    let manifest = manifest();
    let families: BTreeSet<&str> = manifest["families"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let expected: BTreeSet<&str> = IconFamily::ALL.iter().map(|f| f.directory()).collect();
    assert_eq!(families, expected);
    let roles: BTreeSet<&str> = manifest["roles"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let expected: BTreeSet<&str> = IconRole::ALL.iter().map(|role| role.name()).collect();
    assert_eq!(roles, expected);
    assert_eq!(expected.len(), IconRole::ALL.len(), "duplicate role names");

    for family in IconFamily::ALL {
        let source = &manifest["families"][family.directory()];
        let commit = source["commit"].as_str().unwrap();
        assert!(
            commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{family:?} must pin a full upstream commit"
        );
        for field in ["repository", "release", "directory", "license"] {
            assert!(
                source[field]
                    .as_str()
                    .is_some_and(|value| !value.is_empty()),
                "{family:?} lacks {field}"
            );
        }
        let license = icons_directory().join(family.directory()).join("LICENSE");
        assert!(
            fs::metadata(&license).is_ok_and(|license| license.len() > 0),
            "{family:?} lacks its upstream license"
        );
    }
}

#[test]
fn every_role_resolves_with_only_reviewed_isolated_fallbacks() {
    let manifest = manifest();
    for family in IconFamily::ALL {
        let mut fallbacks = 0;
        for &role in IconRole::ALL {
            let own = bundled(family, role).map(|glyph| glyph.2);
            match mapped(&manifest, family, role) {
                Some(_) => assert!(own.is_some(), "{family:?}/{role:?} is not bundled"),
                None => {
                    assert!(own.is_none(), "{family:?}/{role:?} is bundled but unmapped");
                    fallbacks += 1;
                }
            }
            let lucide = bundled(IconFamily::Lucide, role).map(|glyph| glyph.2);
            assert!(lucide.is_some(), "Lucide must cover {role:?}");
            assert_eq!(resolve(family, role), own.or(lucide));
        }
        if family == IconFamily::Lucide {
            assert_eq!(fallbacks, 0);
        }
        assert!(
            fallbacks <= MAX_FALLBACKS,
            "{family:?} has {fallbacks} gaps; reject it instead of mixing styles"
        );
    }
    // Nothing is bundled outside the reviewed families and roles.
    for glyph in GLYPHS {
        assert!(
            IconFamily::ALL
                .iter()
                .any(|family| family.directory() == glyph.0)
                && IconRole::ALL.iter().any(|role| role.name() == glyph.1),
            "unexpected bundled glyph {}",
            glyph.2
        );
    }
}

#[test]
fn every_bundled_glyph_loads_offline_and_draws() {
    let options = resvg::usvg::Options::default();
    for glyph in GLYPHS {
        let data = Assets.load(glyph.2).unwrap().unwrap();
        let tree = resvg::usvg::Tree::from_data(&data, &options)
            .unwrap_or_else(|error| panic!("{} does not parse: {error}", glyph.2));
        let mut pixmap = resvg::tiny_skia::Pixmap::new(32, 32).unwrap();
        let size = tree.size();
        let scale = 32.0 / size.width().max(size.height());
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        assert!(
            pixmap.pixels().iter().any(|pixel| pixel.alpha() > 0),
            "{} draws nothing",
            glyph.2
        );
    }
    assert_eq!(Assets.load("icons/lucide/not-a-role.svg").unwrap(), None);
}

//! Asset contract checks for the bundled fonts (AST-007, AST-008, AST-009,
//! TYP-001, TYP-012). They verify the inventory against the provenance record,
//! the exact upstream files, the family names the text system registers, the
//! license beside each family, and the weights and Vietnamese coverage each
//! role needs.

use std::{collections::BTreeSet, fs, path::Path};

use serde_json::Value;
use sha2::{Digest, Sha256};
use ttf_parser::{Face, Tag, name_id};

use super::*;

fn fonts_directory() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts"))
}

fn manifest() -> Value {
    let text = fs::read_to_string(fonts_directory().join("fonts.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The family name a text system registers for `face`.
fn family(face: &Face) -> String {
    let names = face.names();
    let name = |id| {
        names
            .into_iter()
            .find(|name| name.name_id == id && name.is_unicode())
            .and_then(|name| name.to_string())
    };
    name(name_id::TYPOGRAPHIC_FAMILY)
        .or_else(|| name(name_id::FAMILY))
        .unwrap()
}

#[test]
fn the_manifest_records_every_embedded_file_with_its_upstream_hash_and_family() {
    let manifest = manifest();
    let families = manifest["families"].as_object().unwrap();
    let mut recorded = BTreeSet::new();
    for (name, family_record) in families {
        for (path, hash) in family_record["files"].as_object().unwrap() {
            recorded.insert(path.as_str());
            let (_, data) = FILES
                .iter()
                .find(|(file, _)| file == path)
                .unwrap_or_else(|| panic!("{path} is recorded but not embedded"));
            assert_eq!(
                format!("{:x}", Sha256::digest(data)),
                hash.as_str().unwrap(),
                "{path} differs from the pinned upstream file"
            );
            let face = Face::parse(data, 0).unwrap();
            assert_eq!(&family(&face), name, "{path} registers another family");
        }
        let commit = family_record["commit"].as_str().unwrap();
        assert!(
            commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{name} is not pinned to a full commit"
        );
    }
    let embedded: BTreeSet<&str> = FILES.iter().map(|(path, _)| *path).collect();
    assert_eq!(embedded, recorded, "embedded files without provenance");
}

/// The text system's name for each family is checked natively; here each
/// registered name maps to one recorded family in its role.
#[test]
fn each_role_bundles_its_licensed_families() {
    let manifest = manifest();
    let role = |registered: &str| {
        let families = manifest["families"].as_object().unwrap();
        let (_, family) = families
            .iter()
            .find(|(_, family)| family["registered"] == registered)
            .unwrap_or_else(|| panic!("{registered} is not recorded"));
        family["role"].as_str().unwrap()
    };
    for name in [INTER_VARIABLE, SOURCE_SERIF_4] {
        assert_eq!(role(name), "application", "{name}");
    }
    for name in [LITERATA, ATKINSON_HYPERLEGIBLE] {
        assert_eq!(role(name), "reader", "{name}");
    }
    assert_eq!(manifest["families"].as_object().unwrap().len(), 4);
    for (name, family_record) in manifest["families"].as_object().unwrap() {
        let license = family_record["license"].as_str().unwrap();
        let text = fs::read_to_string(fonts_directory().join(license)).unwrap();
        assert!(
            text.starts_with("Copyright")
                && text.contains("SIL Open Font License, Version 1.1")
                && text.contains("TERMINATION"),
            "{name} lacks its copyright notice and full license"
        );
    }
}

/// The weights the shared type scale uses, 400 to 700 (TYP-001), come from the
/// variable weight axis of the application defaults and Literata.
#[test]
fn variable_families_cover_the_required_weights() {
    for path in [
        "inter/InterVariable.ttf",
        "source-serif-4/SourceSerif4Variable-Roman.ttf",
        "literata/Literata[opsz,wght].ttf",
        "literata/Literata-Italic[opsz,wght].ttf",
    ] {
        let (_, data) = FILES.iter().find(|(file, _)| *file == path).unwrap();
        let face = Face::parse(data, 0).unwrap();
        let weight = face
            .variation_axes()
            .into_iter()
            .find(|axis| axis.tag == Tag::from_bytes(b"wght"))
            .unwrap_or_else(|| panic!("{path} has no weight axis"));
        assert!(
            weight.min_value <= 400.0 && weight.max_value >= 700.0,
            "{path}"
        );
    }
}

#[test]
fn serif_and_interface_families_cover_vietnamese() {
    // Every precomposed Vietnamese letter, the combining tone marks and the
    // dong sign.
    let vietnamese = "ĂăÂâĐđÊêÔôƠơƯư\u{300}\u{301}\u{303}\u{309}\u{323}₫"
        .chars()
        .chain('\u{1EA0}'..='\u{1EF9}');
    let vietnamese: Vec<char> = vietnamese.collect();
    for path in [
        "inter/InterVariable.ttf",
        "source-serif-4/SourceSerif4Variable-Roman.ttf",
        "literata/Literata[opsz,wght].ttf",
        "literata/Literata-Italic[opsz,wght].ttf",
    ] {
        let (_, data) = FILES.iter().find(|(file, _)| *file == path).unwrap();
        let face = Face::parse(data, 0).unwrap();
        let missing: String = vietnamese
            .iter()
            .filter(|&&c| face.glyph_index(c).is_none())
            .collect();
        assert_eq!(missing, "", "{path} lacks Vietnamese characters");
    }
}

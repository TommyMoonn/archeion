//! Provenance and loading of the embedded brand artwork (DSN-007, AST-005).
//! The hashes are the approved files recorded in `assets/brand/README.md`.

use std::{fs, path::Path};

use gpui::AssetSource;
use sha2::{Digest, Sha256};

use super::*;
use crate::Assets;

const APPROVED: [(&str, &str); 3] = [
    (
        "archeion-logo-dark.png",
        "89832875ec9f7ce1fe0ef821fef0f6c8e484450ee8c6b058879170ae94e6902d",
    ),
    (
        "archeion-logo-light.png",
        "49fe7ec9e4128dd1b06b0ade96faafc4ab77f7051c0091869ae2e14f26e1e7ac",
    ),
    (
        "archeion.ico",
        "c6440cec34f799a958b8a5bb2c3eee03232760f83a22bf84e95d7aa8e5125f9e",
    ),
];

fn brand_directory() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/brand"))
}

#[test]
fn every_brand_file_is_the_approved_artwork_and_has_provenance() {
    let readme = fs::read_to_string(brand_directory().join("README.md")).unwrap();
    let mut on_disk: Vec<String> = fs::read_dir(brand_directory())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name != "README.md")
        .collect();
    on_disk.sort();
    let mut approved: Vec<String> = APPROVED.iter().map(|(name, _)| name.to_string()).collect();
    approved.sort();
    assert_eq!(on_disk, approved, "brand files without an approved hash");
    for (name, hash) in APPROVED {
        let data = fs::read(brand_directory().join(name)).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(&data)),
            hash,
            "{name} differs from the approved artwork"
        );
        assert!(readme.contains(hash), "{name} has no provenance record");
    }
}

#[test]
fn both_logos_load_offline_as_square_artwork() {
    for (path, embedded) in FILES {
        let name = path.strip_prefix("brand/").unwrap();
        assert_eq!(
            embedded,
            fs::read(brand_directory().join(name)).unwrap(),
            "{path} is not the file on disk"
        );
        let data = Assets.load(path).unwrap().unwrap();
        // PNG signature, then the IHDR width and height.
        assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n", "{path} is not a PNG");
        assert_eq!(&data[12..16], b"IHDR");
        let dimension = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
        assert_eq!((dimension(16), dimension(20)), (500, 500), "{path}");
    }
    let mut listed = Assets.list("brand/").unwrap();
    listed.sort();
    assert_eq!(listed, [DARK, LIGHT]);
}

#[test]
fn the_logo_follows_the_palette_base() {
    assert_eq!(variant(true), DARK);
    assert_eq!(variant(false), LIGHT);
}

#[test]
fn the_window_icon_holds_every_shell_size() {
    let data = fs::read(brand_directory().join("archeion.ico")).unwrap();
    let field = |at: usize| u16::from_le_bytes([data[at], data[at + 1]]);
    assert_eq!((field(0), field(2)), (0, 1), "not an icon file");
    // A width byte of 0 means 256 pixels.
    let mut sizes: Vec<u32> = (0..usize::from(field(4)))
        .map(|entry| match data[6 + 16 * entry] {
            0 => 256,
            width => u32::from(width),
        })
        .collect();
    sizes.sort();
    assert_eq!(sizes, [16, 24, 32, 48, 64, 256]);
}

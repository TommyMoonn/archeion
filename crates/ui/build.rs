//! Embeds the bundled icon glyphs so the application never reads them from
//! disk or the network at runtime (DEP-017). Each family directory under
//! `assets/icons` holds one SVG per semantic role it covers.

use std::{env, fs, io, path::Path};

fn main() -> io::Result<()> {
    let manifest = env::var("CARGO_MANIFEST_DIR").map_err(io::Error::other)?;
    let icons = Path::new(&manifest).join("assets").join("icons");
    println!("cargo:rerun-if-changed={}", icons.display());

    let mut glyphs = Vec::new();
    for family in fs::read_dir(&icons)? {
        let family = family?;
        if !family.file_type()?.is_dir() {
            continue;
        }
        let family_name = utf8(family.file_name())?;
        for glyph in fs::read_dir(family.path())? {
            let path = glyph?.path();
            if path.extension().is_some_and(|extension| extension == "svg") {
                let role = path.file_stem().map(|stem| stem.to_os_string());
                let role = utf8(role.ok_or_else(|| io::Error::other("unnamed glyph"))?)?;
                glyphs.push((family_name.clone(), role, path));
            }
        }
    }
    // Sorted by family and role for binary search.
    glyphs.sort();

    let mut table = String::from("&[\n");
    for (family, role, path) in &glyphs {
        let path = path
            .to_str()
            .ok_or_else(|| io::Error::other("non-UTF-8 glyph path"))?;
        table.push_str(&format!(
            "    ({family:?}, {role:?}, \"icons/{family}/{role}.svg\", include_bytes!({path:?})),\n"
        ));
    }
    table.push(']');
    let out = env::var("OUT_DIR").map_err(io::Error::other)?;
    fs::write(Path::new(&out).join("glyphs.rs"), table)
}

fn utf8(name: std::ffi::OsString) -> io::Result<String> {
    name.into_string()
        .map_err(|name| io::Error::other(format!("non-UTF-8 icon name {name:?}")))
}

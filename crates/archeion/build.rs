//! Embeds the approved application icon as icon resource 1, which GPUI loads
//! for every window and Windows shows for the executable (DSN-007, AST-005).
//! `crates/ui/assets/brand/README.md` records its provenance.

use std::{env, error::Error, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let manifest = env::var("CARGO_MANIFEST_DIR")?;
    let brand = Path::new(&manifest).join("../ui/assets/brand");
    let script = Path::new(&manifest).join("archeion.rc");
    println!(
        "cargo:rerun-if-changed={}",
        brand.join("archeion.ico").display()
    );
    println!("cargo:rerun-if-changed={}", script.display());
    // The script names the icon relative to an include directory, so the
    // resource compiler never reads a checkout path, which may contain
    // characters outside the ANSI code page it reads scripts in.
    // A target other than Windows has no resources; this is not an error.
    embed_resource::compile(&script, embed_resource::ParamsIncludeDirs([&brand]))
        .manifest_optional()?;
    Ok(())
}

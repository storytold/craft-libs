//! Embeds the fixture checkout in `../fixture/craft-fonts` the way an app's build.rs embeds
//! `CRAFT_FONTS_DIR`, so the generated tables are compiled by a real `include!`: once embedded,
//! once served from `OUT_DIR/served` and once packed, with one font file packed by itself.
//!
//! The fixture checkout's faces are short text files, which embedding copies without parsing.
//! Serving and packing read a face's tables, so those come from a checkout written to
//! `OUT_DIR/served-checkout` that holds a real face, `../fixture/subset/Tiny-glyf.ttf`.
use std::path::{Path, PathBuf};

/// The SHA-256 of `../fixture/subset/Tiny-glyf.ttf`.
const TINY_SHA256: &str = "c73a4ffc39388a4d66bea347f39f36ffa6686e6eb8e928bfb0737a6faf41917e";

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let embedded = craft_fonts_build::Embed::new()
        .dir(root.join("../fixture/craft-fonts"))
        .required(true)
        .scripts(&["Jpan", "Hant"])
        .filter(|face| face.style == "Regular")
        .write("craft_fonts.rs");
    let served = served_checkout(&root, &out).map_err(|e| e.to_string()).and_then(|checkout| {
        let embed = || craft_fonts_build::Embed::new().dir(&checkout).required(true);
        embed().serve(out.join("served"), "fonts/").write("craft_fonts_served.rs").map_err(|e| e.to_string())?;
        embed().pack().write("craft_fonts_packed.rs").map_err(|e| e.to_string())?;
        embed().required(false).filter(|_| false).pack().write("craft_fonts_packed_none.rs").map_err(|e| e.to_string())
    });
    let own = craft_fonts_build::pack_file(root.join("../fixture/subset/Tiny-glyf.ttf"), out.join("own"))
        .map_err(|e| e.to_string())
        .and_then(|source| std::fs::write(out.join("own_font.rs"), source).map_err(|e| e.to_string()));
    if let Err(e) = embedded.map_err(|e| e.to_string()).and(served).and(own) {
        println!("cargo::error={e}");
    }
}

/// A craft-fonts checkout in `out` with one face, a copy of the subset fixture's TrueType face.
fn served_checkout(root: &Path, out: &Path) -> std::io::Result<PathBuf> {
    let face = root.join("../fixture/subset/Tiny-glyf.ttf");
    println!("cargo::rerun-if-changed={}", face.display());
    let checkout = out.join("served-checkout");
    let fonts = checkout.join("fonts/tiny");
    std::fs::create_dir_all(&fonts)?;
    write_if_changed(&fonts.join("Tiny-Regular.ttf"), &std::fs::read(&face)?)?;
    write_if_changed(&fonts.join("OFL.txt"), b"fixture: license text\n")?;
    let manifest = format!(
        "Tiny | Regular | fonts/tiny/Tiny-Regular.ttf | Latn | OFL-1.1 | fonts/tiny/OFL.txt | {TINY_SHA256} | https://example.invalid/tiny\n"
    );
    write_if_changed(&checkout.join("fonts/manifest.txt"), manifest.as_bytes())?;
    Ok(checkout)
}

/// Writes `bytes` to `path` unless it already holds them. The embedding prints
/// `cargo::rerun-if-changed` for the checkout's files, and a file newer than the start of this script runs it again in the
/// next build. So the file gets an old time.
fn write_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    std::fs::write(path, bytes)?;
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::File::options().write(true).open(path)?.set_modified(old)
}

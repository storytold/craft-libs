//! The suite's default fonts: its interface face, Inter, and egui's default faces. The web build stores them deflated
//! and inflates each on first use; desktop builds embed them uncompressed, so the bytes stay in the binary's read-only
//! data and take no heap.

use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use std::sync::LazyLock;

use super::SEMIBOLD;
use egui::{FontData, FontDefinitions, FontFamily, FontTweak};

/// A font deflated by build.rs.
#[cfg(target_arch = "wasm32")]
macro_rules! deflated {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/egui_fonts/", $name, ".ttf.deflate"))
    };
}

/// A font copied uncompressed by build.rs.
#[cfg(not(target_arch = "wasm32"))]
macro_rules! embedded {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/egui_fonts/", $name, ".ttf"))
    };
}

/// A face's bytes: the embedded slice on desktop, the inflated copy on the web.
#[cfg(not(target_arch = "wasm32"))]
macro_rules! bytes {
    ($face:ident) => {
        $face
    };
}

/// A face's bytes: the embedded slice on desktop, the inflated copy on the web.
#[cfg(target_arch = "wasm32")]
macro_rules! bytes {
    ($face:ident) => {
        $face.as_slice()
    };
}

/// The names of the suite's interface faces among the default faces.
pub(super) const SUITE_FACES: [&str; 2] = ["Inter-Regular", "Inter-SemiBold"];

#[cfg(not(target_arch = "wasm32"))]
static HACK: &[u8] = embedded!("Hack-Regular");
#[cfg(not(target_arch = "wasm32"))]
static EGUI_ICONS: &[u8] = embedded!("egui-icons");
#[cfg(not(target_arch = "wasm32"))]
static UBUNTU_LIGHT: &[u8] = embedded!("Ubuntu-Light");
#[cfg(not(target_arch = "wasm32"))]
static NOTO_EMOJI: &[u8] = embedded!("NotoEmoji-Regular");
#[cfg(not(target_arch = "wasm32"))]
static EMOJI_ICON_FONT: &[u8] = embedded!("emoji-icon-font");
#[cfg(not(target_arch = "wasm32"))]
static INTER_REGULAR: &[u8] = embedded!("Inter-Regular");
#[cfg(not(target_arch = "wasm32"))]
static INTER_SEMIBOLD: &[u8] = embedded!("Inter-SemiBold");

#[cfg(target_arch = "wasm32")]
static HACK: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Hack-Regular")));
#[cfg(target_arch = "wasm32")]
static EGUI_ICONS: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("egui-icons")));
#[cfg(target_arch = "wasm32")]
static UBUNTU_LIGHT: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Ubuntu-Light")));
#[cfg(target_arch = "wasm32")]
static NOTO_EMOJI: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("NotoEmoji-Regular")));
#[cfg(target_arch = "wasm32")]
static EMOJI_ICON_FONT: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("emoji-icon-font")));
#[cfg(target_arch = "wasm32")]
static INTER_REGULAR: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Inter-Regular")));
#[cfg(target_arch = "wasm32")]
static INTER_SEMIBOLD: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Inter-SemiBold")));

/// Inflated fonts are bounded (the largest is 0.42 MB), so corrupt data can't exhaust memory.
#[cfg(target_arch = "wasm32")]
const MAX_INFLATED_BYTES: u64 = 16 << 20;

/// Inflates a font. Data that doesn't inflate gives empty bytes (the font is left out), never a panic.
#[cfg(target_arch = "wasm32")]
fn inflate(deflated: &[u8]) -> Vec<u8> {
    use std::io::Read as _;
    let mut out = Vec::new();
    match flate2::read::DeflateDecoder::new(deflated).take(MAX_INFLATED_BYTES + 1).read_to_end(&mut out) {
        Ok(_) if out.len() as u64 <= MAX_INFLATED_BYTES => out,
        _ => Vec::new(),
    }
}

/// The suite's default font definitions: the interface face (Inter Regular leads the proportional family, Inter
/// SemiBold the [`SEMIBOLD`] family) ahead of egui's default faces (without egui's optional emoji fonts), with egui's
/// tweaks and family order. Every font stack starts from these, so an app that supplies no face of its own draws in
/// the suite's. The web build stores the faces deflated, for builds without egui's `default_fonts` (the web size gate),
/// and desktop builds embed them uncompressed; this crate's build script makes the copies from `fonts/inter` and
/// `epaint_default_fonts`.
pub fn deflated_default_definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let faces: [(&str, &'static [u8], f32); 5] = [
        ("Inter-Regular", bytes!(INTER_REGULAR), 1.0),
        ("Inter-SemiBold", bytes!(INTER_SEMIBOLD), 1.0),
        ("Hack", bytes!(HACK), 1.0),
        ("Ubuntu-Light", bytes!(UBUNTU_LIGHT), 1.0),
        // The handful of icons in `egui::special_emojis`, which no platform font has.
        ("egui-icons", bytes!(EGUI_ICONS), 0.90),
    ];
    for (name, bytes, scale) in faces {
        if bytes.is_empty() {
            log::error!("egui default font {name} is unavailable");
            continue;
        }
        let data = FontData::from_static(bytes).tweak(FontTweak { scale, ..Default::default() });
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
    }
    let stack = |names: &[&str]| -> Vec<String> { names.iter().filter(|n| fonts.font_data.contains_key(**n)).map(|n| (*n).to_owned()).collect() };
    // egui 0.37's family order: egui-icons last, as a fallback.
    let monospace = stack(&["Hack", "Ubuntu-Light", "egui-icons"]);
    let proportional = stack(&["Inter-Regular", "Ubuntu-Light", "egui-icons"]);
    let semibold = stack(&["Inter-SemiBold", "Ubuntu-Light", "egui-icons"]);
    fonts.families.insert(FontFamily::Monospace, monospace);
    fonts.families.insert(FontFamily::Proportional, proportional);
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), semibold);
    fonts
}

/// egui's monochrome emoji face, Noto Emoji Regular, at egui's own scale: for [`Emoji::monochrome`](super::Emoji) in an
/// app that builds egui without `default_fonts`. The web build's stored copy is deflated, and an app that never calls this links
/// none of its bytes. `None` when the copy doesn't inflate.
pub fn noto_emoji() -> Option<FontData> {
    emoji_face("NotoEmoji-Regular", bytes!(NOTO_EMOJI), 0.81)
}

/// egui's `emoji-icon-font` (a few pictographs Noto Emoji lacks) at egui's own scale, for
/// [`UiFonts::app_face`](super::UiFonts::app_face). `None` when the copy doesn't inflate.
pub fn emoji_icon_font() -> Option<FontData> {
    emoji_face("emoji-icon-font", bytes!(EMOJI_ICON_FONT), 0.90)
}

fn emoji_face(name: &str, bytes: &'static [u8], scale: f32) -> Option<FontData> {
    if bytes.is_empty() {
        log::error!("egui default font {name} is unavailable");
        return None;
    }
    Some(FontData::from_static(bytes).tweak(FontTweak { scale, ..Default::default() }))
}

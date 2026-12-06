//! The suite's default fonts: its interface face, Inter, and egui's default faces, stored deflated.

use std::sync::{Arc, LazyLock};

use super::SEMIBOLD;
use egui::{FontData, FontDefinitions, FontFamily, FontTweak};

/// A font deflated by build.rs.
macro_rules! deflated {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/egui_fonts/", $name, ".ttf.deflate"))
    };
}

/// The names of the suite's interface faces among the default faces.
pub(super) const SUITE_FACES: [&str; 2] = ["Inter-Regular", "Inter-SemiBold"];

static HACK: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Hack-Regular")));
static EGUI_ICONS: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("egui-icons")));
static UBUNTU_LIGHT: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Ubuntu-Light")));
static NOTO_EMOJI: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("NotoEmoji-Regular")));
static EMOJI_ICON_FONT: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("emoji-icon-font")));
static INTER_REGULAR: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Inter-Regular")));
static INTER_SEMIBOLD: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Inter-SemiBold")));

/// Inflated fonts are bounded (the largest is 0.42 MB), so corrupt data can't exhaust memory.
const MAX_INFLATED_BYTES: u64 = 16 << 20;

/// Inflates a font. Data that doesn't inflate gives empty bytes (the font is left out), never a panic.
fn inflate(deflated: &[u8]) -> Vec<u8> {
    use std::io::Read as _;
    let mut out = Vec::new();
    match flate2::read::DeflateDecoder::new(deflated).take(MAX_INFLATED_BYTES + 1).read_to_end(&mut out) {
        Ok(_) if out.len() as u64 <= MAX_INFLATED_BYTES => out,
        _ => Vec::new(),
    }
}

/// One face of a set of definitions: its name, its inflated bytes and egui's scale for it.
type Face = (&'static str, &'static [u8], f32);

/// egui's own default faces, with the scale egui gives each.
///
/// The Inter statics are read only by [`deflated_default_definitions`], never here, so a build that asks for these
/// alone inflates and links none of the Inter bytes.
fn egui_faces() -> [Face; 3] {
    [
        ("Hack", HACK.as_slice(), 1.0),
        ("Ubuntu-Light", UBUNTU_LIGHT.as_slice(), 1.0),
        // The handful of icons in `egui::special_emojis`, which no platform font has.
        ("egui-icons", EGUI_ICONS.as_slice(), 0.90),
    ]
}

/// Definitions of `faces` (a face whose copy didn't inflate is left out) with each family of `families` holding those
/// of its names that exist.
fn definitions(faces: &[Face], families: &[(FontFamily, &[&str])]) -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    for &(name, bytes, scale) in faces {
        if bytes.is_empty() {
            log::error!("egui default font {name} is unavailable");
            continue;
        }
        let data = FontData::from_static(bytes).tweak(FontTweak { scale, ..Default::default() });
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
    }
    for (family, names) in families {
        let chain = names.iter().filter(|n| fonts.font_data.contains_key(**n)).map(|n| (*n).to_owned()).collect();
        fonts.families.insert(family.clone(), chain);
    }
    fonts
}

/// The suite's default font definitions: the interface face (Inter Regular leads the proportional family, Inter
/// SemiBold the [`SEMIBOLD`] family) ahead of egui's default faces (without egui's optional emoji fonts), with egui's
/// tweaks and family order. Every font stack starts from these, so an app that supplies no face of its own draws in
/// the suite's. The faces are stored deflated, for builds without egui's `default_fonts` (the web size gate); this
/// crate's build script makes the copies from `fonts/inter` and `epaint_default_fonts`. An app that installs its own
/// interface face asks for [`deflated_egui_definitions`] instead.
///
/// This is the starting point of [`UiFonts`](super::UiFonts), which keeps these defaults and adds the app's faces to
/// them. Install the definitions yourself with [`load`](super::load) only to bypass `UiFonts`.
pub fn deflated_default_definitions() -> FontDefinitions {
    let [hack, ubuntu, icons] = egui_faces();
    let faces = [("Inter-Regular", INTER_REGULAR.as_slice(), 1.0), ("Inter-SemiBold", INTER_SEMIBOLD.as_slice(), 1.0), hack, ubuntu, icons];
    // egui 0.37's family order: egui-icons last, as a fallback.
    definitions(
        &faces,
        &[
            (FontFamily::Monospace, &["Hack", "Ubuntu-Light", "egui-icons"]),
            (FontFamily::Proportional, &["Inter-Regular", "Ubuntu-Light", "egui-icons"]),
            (FontFamily::Name(SEMIBOLD.into()), &["Inter-SemiBold", "Ubuntu-Light", "egui-icons"]),
        ],
    )
}

/// egui's default faces alone (Hack, Ubuntu Light and egui's icons), as the suite's defaults carry them, in egui
/// 0.37's family order: for an app that installs its own interface face and would only drop the suite's Inter faces
/// from [`deflated_default_definitions`]. It holds the monospace and proportional families, not the [`SEMIBOLD`] one,
/// which is the slot of the suite's Inter SemiBold. The stored copies of Inter are neither inflated nor, in a build
/// that never calls [`deflated_default_definitions`], linked.
///
/// This differs from [`UiFonts`](super::UiFonts), which keeps the suite's defaults and builds the whole fallback
/// order (the app's faces, the craft-fonts faces for the UI language and other scripts, system fonts, emoji and egui's
/// faces) itself. The definitions here are installed as they are, so an app adds its interface face to the
/// proportional family itself and installs the result with [`load`](super::load):
///
/// ```
/// # extern crate craft_ui_contract as craft_ui;
/// use std::sync::Arc;
///
/// use craft_ui::fonts::{deflated_egui_definitions, load};
/// use egui::{Context, FontData, FontFamily};
///
/// fn install_app_face(ctx: &Context, app_face: &'static [u8]) {
///     let mut definitions = deflated_egui_definitions();
///     definitions.font_data.insert("App-Regular".to_owned(), Arc::new(FontData::from_static(app_face)));
///     definitions.families.entry(FontFamily::Proportional).or_default().insert(0, "App-Regular".to_owned());
///     load(ctx, definitions);
/// }
/// ```
pub fn deflated_egui_definitions() -> FontDefinitions {
    definitions(
        &egui_faces(),
        &[(FontFamily::Monospace, &["Hack", "Ubuntu-Light", "egui-icons"]), (FontFamily::Proportional, &["Ubuntu-Light", "egui-icons"])],
    )
}

/// egui's monochrome emoji face, Noto Emoji Regular, at egui's own scale: for [`Emoji::monochrome`](super::Emoji) in an
/// app that builds egui without `default_fonts`. The stored copy is deflated, and an app that never calls this links
/// none of its bytes. `None` when the copy doesn't inflate.
pub fn noto_emoji() -> Option<FontData> {
    emoji_face("NotoEmoji-Regular", NOTO_EMOJI.as_slice(), 0.81)
}

/// egui's `emoji-icon-font` (a few pictographs Noto Emoji lacks) at egui's own scale, for
/// [`UiFonts::app_face`](super::UiFonts::app_face). `None` when the copy doesn't inflate.
pub fn emoji_icon_font() -> Option<FontData> {
    emoji_face("emoji-icon-font", EMOJI_ICON_FONT.as_slice(), 0.90)
}

fn emoji_face(name: &str, bytes: &'static [u8], scale: f32) -> Option<FontData> {
    if bytes.is_empty() {
        log::error!("egui default font {name} is unavailable");
        return None;
    }
    Some(FontData::from_static(bytes).tweak(FontTweak { scale, ..Default::default() }))
}

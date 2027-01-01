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
pub(super) const SUITE_FACES: [&str; 4] = ["Inter-Regular", "Inter-SemiBold", "InterKeys-Regular", "InterKeys-SemiBold"];

#[cfg(not(any(feature = "egui_fonts", target_arch = "wasm32")))]
static HACK: &[u8] = embedded!("Hack-Regular");
#[cfg(not(any(feature = "egui_fonts", target_arch = "wasm32")))]
static EGUI_ICONS: &[u8] = embedded!("egui-icons");
#[cfg(not(any(feature = "egui_fonts", target_arch = "wasm32")))]
static UBUNTU_LIGHT: &[u8] = embedded!("Ubuntu-Light");
#[cfg(not(target_arch = "wasm32"))]
static NOTO_EMOJI: &[u8] = embedded!("NotoEmoji-Regular");
#[cfg(not(target_arch = "wasm32"))]
static EMOJI_ICON_FONT: &[u8] = embedded!("emoji-icon-font");
#[cfg(not(target_arch = "wasm32"))]
static INTER_REGULAR: &[u8] = embedded!("Inter-Regular");
#[cfg(not(target_arch = "wasm32"))]
static INTER_SEMIBOLD: &[u8] = embedded!("Inter-SemiBold");
#[cfg(not(target_arch = "wasm32"))]
static INTER_KEYS_REGULAR: &[u8] = embedded!("InterKeys-Regular");
#[cfg(not(target_arch = "wasm32"))]
static INTER_KEYS_SEMIBOLD: &[u8] = embedded!("InterKeys-SemiBold");

#[cfg(all(target_arch = "wasm32", not(feature = "egui_fonts")))]
static HACK: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Hack-Regular")));
#[cfg(all(target_arch = "wasm32", not(feature = "egui_fonts")))]
static EGUI_ICONS: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("egui-icons")));
#[cfg(all(target_arch = "wasm32", not(feature = "egui_fonts")))]
static UBUNTU_LIGHT: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Ubuntu-Light")));
#[cfg(target_arch = "wasm32")]
static NOTO_EMOJI: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("NotoEmoji-Regular")));
#[cfg(target_arch = "wasm32")]
static EMOJI_ICON_FONT: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("emoji-icon-font")));
#[cfg(target_arch = "wasm32")]
static INTER_REGULAR: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Inter-Regular")));
#[cfg(target_arch = "wasm32")]
static INTER_SEMIBOLD: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("Inter-SemiBold")));
#[cfg(target_arch = "wasm32")]
static INTER_KEYS_REGULAR: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("InterKeys-Regular")));
#[cfg(target_arch = "wasm32")]
static INTER_KEYS_SEMIBOLD: LazyLock<Vec<u8>> = LazyLock::new(|| inflate(deflated!("InterKeys-SemiBold")));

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

/// One face of a set of definitions: its name and its data at egui's scale for it; `None` when it is unavailable.
type Face = (&'static str, Option<FontData>);

/// The font `name` of the inflated `bytes` at `scale`; `None` with a log line when they are empty.
fn font_data(name: &str, bytes: &'static [u8], scale: f32) -> Option<FontData> {
    if bytes.is_empty() {
        log::error!("egui default font {name} is unavailable");
        return None;
    }
    Some(FontData::from_static(bytes).tweak(FontTweak { scale, ..Default::default() }))
}

/// egui's own default faces, with the scale egui gives each.
///
/// The Inter statics are read only by [`deflated_default_definitions`], never here, so a build that asks for these
/// alone inflates and links none of the Inter bytes.
#[cfg(not(feature = "egui_fonts"))]
fn egui_faces() -> [Face; 3] {
    // egui-icons has the handful of icons in `egui::special_emojis`, which no platform font has.
    [("Hack", bytes!(HACK), 1.0), ("Ubuntu-Light", bytes!(UBUNTU_LIGHT), 1.0), ("egui-icons", bytes!(EGUI_ICONS), 0.90)]
        .map(|(name, bytes, scale)| (name, font_data(name, bytes, scale)))
}

/// egui's own default faces, as its `default_fonts` has them.
#[cfg(feature = "egui_fonts")]
fn egui_faces() -> [Face; 3] {
    let mut egui = FontDefinitions::default().font_data;
    ["Hack", "Ubuntu-Light", "egui-icons"].map(|name| (name, egui.remove(name).map(Arc::unwrap_or_clone)))
}

/// Definitions of `faces` (an unavailable face is left out) with each family of `families` holding those of its names
/// that exist.
fn definitions(faces: impl IntoIterator<Item = Face>, families: &[(FontFamily, &[&str])]) -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    for (name, data) in faces {
        if let Some(data) = data {
            fonts.font_data.insert(name.to_owned(), Arc::new(data));
        }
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
/// the suite's. The web build stores the faces deflated, for builds without egui's `default_fonts` (the web size gate),
/// and desktop builds embed them uncompressed; this crate's build script makes the copies from `fonts/inter` and
/// `epaint_default_fonts`. With the crate feature `egui_fonts`, egui's faces come from egui's `default_fonts` instead, so
/// an app that builds egui with it has one copy of them. An app that installs its own interface face asks for
/// [`deflated_egui_definitions`] instead.
///
/// This is the starting point of [`UiFonts`](super::UiFonts), which keeps these defaults and adds the app's faces to
/// them. Install the definitions yourself with [`load`](super::load) only to bypass `UiFonts`.
pub fn deflated_default_definitions() -> FontDefinitions {
    let inter = [
        ("Inter-Regular", bytes!(INTER_REGULAR)),
        ("Inter-SemiBold", bytes!(INTER_SEMIBOLD)),
        ("InterKeys-Regular", bytes!(INTER_KEYS_REGULAR)),
        ("InterKeys-SemiBold", bytes!(INTER_KEYS_SEMIBOLD)),
    ]
    .map(|(name, bytes)| (name, font_data(name, bytes, 1.0)));
    // egui 0.37's family order: egui-icons last, as a fallback.
    definitions(
        inter.into_iter().chain(egui_faces()),
        &[
            (FontFamily::Monospace, &["Hack", "Ubuntu-Light", "InterKeys-Regular", "egui-icons"]),
            (FontFamily::Proportional, &["Inter-Regular", "InterKeys-Regular", "Ubuntu-Light", "egui-icons"]),
            (FontFamily::Name(SEMIBOLD.into()), &["Inter-SemiBold", "InterKeys-SemiBold", "Ubuntu-Light", "egui-icons"]),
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
        egui_faces(),
        &[(FontFamily::Monospace, &["Hack", "Ubuntu-Light", "egui-icons"]), (FontFamily::Proportional, &["Ubuntu-Light", "egui-icons"])],
    )
}

/// egui's monochrome emoji face, Noto Emoji Regular, at egui's own scale: for [`Emoji::monochrome`](super::Emoji) in an
/// app that builds egui without `default_fonts`. The web build's stored copy is deflated, and an app that never calls this links
/// none of its bytes. `None` when the copy doesn't inflate.
pub fn noto_emoji() -> Option<FontData> {
    font_data("NotoEmoji-Regular", bytes!(NOTO_EMOJI), 0.81)
}

/// egui's `emoji-icon-font` (a few pictographs Noto Emoji lacks) at egui's own scale, for
/// [`UiFonts::app_face`](super::UiFonts::app_face). `None` when the copy doesn't inflate.
pub fn emoji_icon_font() -> Option<FontData> {
    font_data("emoji-icon-font", bytes!(EMOJI_ICON_FONT), 0.90)
}

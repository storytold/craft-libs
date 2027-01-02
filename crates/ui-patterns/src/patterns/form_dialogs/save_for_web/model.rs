//! Save for Web's values: formats, palettes, dither, metadata, views, options, presets, variants, the result and animations.

use super::panes::WebPane;
use super::{Last, MAX_SIDE, percent_of, web_size_at};
#[cfg(doc)]
use super::{SaveForWebDialog, four_up_variants};
use crate::patterns::form_dialogs::host_requests::PreviewRequest;
use crate::patterns::form_dialogs::{LinkedSize, Resample};
use crate::runtime::env::Label;
use crate::runtime::env::UnitKind;
use crate::runtime::memory::SaveKey;
use craft_behavior::{PixelSize, Selection, SelectionChange, SelectionModel, newer_or_start as kept};
use egui::Context;
use egui::load::SizedTexture;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// The White matte.
const WHITE: [u8; 3] = [255, 255, 255];
/// The Black matte.
const BLACK: [u8; 3] = [0, 0, 0];

/// Loads both sides in pixels without changing the unit shown in the fields.
pub(super) fn set_pixels(link: &mut LinkedSize, size: PixelSize) {
    let unit = link.unit();
    let linked = link.is_linked();
    link.set_unit(UnitKind::Pixels);
    link.lock(false);
    link.set_width(f64::from(size.width));
    link.set_height(f64::from(size.height));
    link.lock(linked);
    link.set_unit(unit);
}

/// The formats of Save for Web.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum WebFormat {
    /// GIF, indexed colour.
    Gif,
    /// PNG with an indexed palette of at most 256 colours.
    Png8,
    /// PNG with 24-bit colour.
    Png24,
    /// JPEG.
    #[default]
    Jpeg,
    /// WebP, lossy or lossless.
    WebP,
    /// Wireless bitmap: one bit per pixel.
    Wbmp,
}

impl WebFormat {
    /// Every format, in the order of the format list: the reference application's GIF, JPEG, PNG-8, PNG-24 and WBMP,
    /// then WebP, which it does not offer. Settings name a format, not its place, so the order can change.
    pub const ALL: [WebFormat; 6] = [WebFormat::Gif, WebFormat::Jpeg, WebFormat::Png8, WebFormat::Png24, WebFormat::Wbmp, WebFormat::WebP];

    /// The extension of a file in this format, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            WebFormat::Gif => "gif",
            WebFormat::Png8 | WebFormat::Png24 => "png",
            WebFormat::Jpeg => "jpg",
            WebFormat::WebP => "webp",
            WebFormat::Wbmp => "wbmp",
        }
    }

    /// The format list's entry.
    pub fn name(self) -> &'static str {
        match self {
            WebFormat::Gif => "GIF",
            WebFormat::Png8 => "PNG-8",
            WebFormat::Png24 => "PNG-24",
            WebFormat::Jpeg => "JPEG",
            WebFormat::WebP => "WebP",
            WebFormat::Wbmp => "WBMP",
        }
    }

    /// Whether the format has a palette.
    pub fn indexed(self) -> bool {
        matches!(self, WebFormat::Gif | WebFormat::Png8)
    }
}

/// How an indexed format's palette is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ColorTable {
    /// A palette weighted toward colours the eye notices.
    Perceptual,
    /// As Perceptual, favouring broad areas of colour and web-safe colours.
    #[default]
    Selective,
    /// A palette sampled from the colours most common in the image.
    Adaptive,
    /// The 216 web-safe colours.
    Restrictive,
    /// The image's own colours, when it has at most 256.
    Exact,
    /// Black and white.
    BlackWhite,
    /// Evenly spaced greys.
    Grayscale,
    /// The table as the user edited it by hand. A host that lists it sees the dialog switch to it when the user changes
    /// the table's colours in the Color Table.
    Custom,
    /// The fixed system palette of the classic Macintosh desktop.
    SystemMac,
    /// The fixed system palette of the 256-colour Windows desktop.
    SystemWindows,
}

/// Whether a change of the palette's reduction from `before` to `after` drops the host's edits of the generated table:
/// any change of the format, the colour count or the table, except a switch to the Custom table, which is those edits.
/// A switch to Custom leaves the count as it was; what the automatic count hid of it comes to show, which is no change.
pub(super) fn reduction_drops_edits(before: (WebFormat, ColorTable, u16, bool), after: (WebFormat, ColorTable, u16, bool)) -> bool {
    let (format, table, colors, _) = after;
    if format != before.0 {
        return true;
    }
    if table == ColorTable::Custom && before.1 != ColorTable::Custom {
        return !before.3 && colors != before.2;
    }
    before != after
}

/// The groups of the Color Table list; a separator stands between entries of different groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TableGroup {
    /// Palettes the encoder generates from the image.
    Generated,
    /// The table as edited by hand.
    Custom,
    /// Fixed palettes that do not depend on the image.
    Fixed,
}

impl ColorTable {
    /// The group of the Color Table list the entry belongs to.
    pub(super) fn group(self) -> TableGroup {
        match self {
            ColorTable::Perceptual | ColorTable::Selective | ColorTable::Adaptive | ColorTable::Restrictive | ColorTable::Exact => {
                TableGroup::Generated
            }
            ColorTable::Custom => TableGroup::Custom,
            ColorTable::BlackWhite | ColorTable::Grayscale | ColorTable::SystemMac | ColorTable::SystemWindows => TableGroup::Fixed,
        }
    }
}

/// How an indexed format spreads colour error.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Dither {
    /// Nearest palette colour, no dither.
    None,
    /// Error diffusion; the amount sets its strength.
    #[default]
    Diffusion,
    /// A regular halftone-like pattern.
    Pattern,
    /// Random noise.
    Noise,
}

/// What fills the transparency of a format that cannot keep it: the entries of the Matte list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum WebMatte {
    /// No matte: the export fills nothing.
    None,
    /// The colour the dialog's eyedropper picked, held in [`SaveForWebOptions::matte`].
    Eyedropper,
    /// The host's foreground colour.
    Foreground,
    /// The host's background colour.
    Background,
    /// White.
    #[default]
    White,
    /// Black.
    Black,
    /// A colour from the colour picker, held in [`SaveForWebOptions::matte`].
    Other,
}

impl WebMatte {
    /// Whether the entry's colour is its own, held in [`SaveForWebOptions::matte`], and not one the entry stands for.
    fn holds_color(self) -> bool {
        matches!(self, WebMatte::Eyedropper | WebMatte::Other)
    }

    /// Whether the Matte list offers the entry to a host with these colours: the dialog has no eyedropper, and
    /// Foreground Color and Background Color need the host's colour.
    pub(super) fn offered(self, foreground: Option<[u8; 3]>, background: Option<[u8; 3]>) -> bool {
        match self {
            WebMatte::Eyedropper => false,
            WebMatte::Foreground => foreground.is_some(),
            WebMatte::Background => background.is_some(),
            WebMatte::None | WebMatte::White | WebMatte::Black | WebMatte::Other => true,
        }
    }
}

/// What metadata goes into a web file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum WebMetadata {
    /// No metadata.
    None,
    /// The copyright notice only.
    #[default]
    Copyright,
    /// The copyright notice and contact details.
    CopyrightAndContact,
    /// All metadata except the camera information (the photo's EXIF: camera, date taken, location).
    AllExceptCameraInfo,
    /// All metadata.
    All,
}

/// How the preview panes simulate the colours a display shows. It changes the previews only, never the written file;
/// the app applies the transform, and says so for an entry it does not simulate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum WebPreviewColor {
    /// The colours as this display shows them.
    #[default]
    MonitorColor,
    /// A legacy Macintosh display, without colour management.
    LegacyMacintosh,
    /// A standard sRGB display, without colour management.
    InternetStandardRgb,
    /// The colours as the document's own profile describes them.
    DocumentProfile,
}

impl WebPreviewColor {
    /// The entries in the order the list shows them.
    pub const ALL: [WebPreviewColor; 4] =
        [WebPreviewColor::MonitorColor, WebPreviewColor::LegacyMacintosh, WebPreviewColor::InternetStandardRgb, WebPreviewColor::DocumentProfile];
}

/// The view tabs over the panes. 2-Up is the default; the last tab is remembered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum WebView {
    /// The document alone.
    Original,
    /// The current settings' encode alone.
    Optimized,
    /// Original beside the current settings' encode.
    #[default]
    TwoUp,
    /// Original, the current settings and two cheaper variants (`four_up_variants`).
    FourUp,
}

impl WebView {
    /// The panes this view shows, in reading order.
    pub fn panes(self) -> &'static [WebPane] {
        match self {
            WebView::Original => &[WebPane::Original],
            WebView::Optimized => &[WebPane::Encoded(0)],
            WebView::TwoUp => &[WebPane::Original, WebPane::Encoded(0)],
            WebView::FourUp => &[WebPane::Original, WebPane::Encoded(0), WebPane::Encoded(1), WebPane::Encoded(2)],
        }
    }
}

/// The anti-aliasing of a vector document's raster output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum WebAntiAlias {
    /// No anti-aliasing.
    None,
    /// Art optimised (supersampled).
    #[default]
    Art,
    /// Type optimised.
    Type,
}

/// The Download select's speeds in Kbps, one list for every app; 56.6 is the opening speed.
pub const WEB_SPEEDS: [f64; 8] = [28.8, 56.6, 128.0, 256.0, 512.0, 1024.0, 2048.0, 8192.0];

/// A color table action: the host applies edits or handles file requests.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ColorTableEdit {
    /// Locks the colours.
    Lock,
    /// Unlocks the colours.
    Unlock,
    /// Unlocks every colour.
    UnlockAll,
    /// Makes the colours transparent.
    Transparent,
    /// Makes the transparent colours opaque again.
    Unmap,
    /// Makes every transparent colour opaque again.
    UnmapAll,
    /// Adds a colour to the table; the host picks it. `colors` are the selected colours.
    New,
    /// Shifts the colours to their web-safe colours.
    WebShift,
    /// Shifts the colours to the colour `to`, the colour the palette answered with.
    Shift([u8; 3]),
    /// Unshifts the colours.
    Unshift,
    /// Unshifts every colour.
    UnshiftAll,
    /// Deletes the colours.
    Delete,
    /// Sorts the table.
    Sort(TableOrder),
    /// Restores the generated table.
    Restore,
    /// The preset's name at the time of the pick. The host replaces the current table with the preset's table,
    /// or restores the generated table if the preset has none. This event follows any [`ColorTableEdit::Restore`]
    /// from the same pick. In every pass, the host takes and applies table events before applying preset events
    /// so the name still resolves. Escape in the Format list or the Color Table list reports the preset again that was
    /// picked when the list opened, when an entry of the list had replaced its table.
    ///
    /// The dialog requests the wanted variants with a new revision even if the settings stay equal. The host
    /// applies the event before encoding those variants.
    Preset(String),
    /// Save Color Table…: the host asks for a path and writes the shown table to a color table file.
    Save,
    /// Load Color Table…: the host asks for a color table file and makes its colors the table.
    Load,
}

/// The order a colour table sorts in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TableOrder {
    /// The order the table was generated in.
    #[default]
    Unsorted,
    /// By hue.
    Hue,
    /// By luminance.
    Luminance,
    /// By how many pixels use the colour.
    Popularity,
}

/// A table edit and the colours it applies to.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ColorTableEvent {
    /// The edit.
    pub edit: ColorTableEdit,
    /// The selected colors, so the host skips those the shown table no longer has.
    /// Empty for the edits that apply to the whole table, not to a selection: [`ColorTableEdit::UnlockAll`],
    /// [`ColorTableEdit::UnmapAll`], [`ColorTableEdit::UnshiftAll`], [`ColorTableEdit::Sort`],
    /// [`ColorTableEdit::Restore`], [`ColorTableEdit::Preset`], [`ColorTableEdit::Save`] and [`ColorTableEdit::Load`].
    /// The host applies the All edits to every colour that carries the mark.
    pub colors: Vec<[u8; 3]>,
}

/// What the host's table says, for the cell marks (web-safe is computed).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TableMarks {
    /// The locked colours.
    pub locked: Vec<[u8; 3]>,
    /// The transparent colours.
    pub transparent: Vec<[u8; 3]>,
    /// The shifted colours, from and to.
    pub shifted: Vec<([u8; 3], [u8; 3])>,
    /// Web-shifted colours, identified by the same RGB entries the host supplies in the palette.
    /// `None` keeps separate Shift and Unshift controls for a host that does not report this state.
    pub web_shifted: Option<Vec<[u8; 3]>>,
    /// The order the table is sorted in, which the table menu marks. `None` marks no order, for a host that does not
    /// report it.
    pub order: Option<TableOrder>,
}

/// What the dialog is for: a raster document or a vector one.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum WebDocument {
    /// A raster document: Image Size shows the resample method.
    #[default]
    Raster,
    /// A vector document: Image Size shows Anti-aliasing, Clip to Artboard and the Artboard select in place of
    /// Resample; an Output row follows Metadata; Slices has no HTML check.
    #[non_exhaustive]
    Vector {
        /// The artboards' names.
        artboards: Vec<String>,
        /// The host encodes artboard fills and offers the Include Artboard Fill checkbox.
        artboard_fill_control: bool,
    },
}

impl WebDocument {
    /// A vector document with the artboards `artboards`.
    pub fn vector(artboards: Vec<String>) -> Self {
        WebDocument::Vector { artboards, artboard_fill_control: false }
    }

    /// A vector document whose host can include or omit artboard fills when clipped.
    pub fn vector_with_artboard_fill(artboards: Vec<String>) -> Self {
        WebDocument::Vector { artboards, artboard_fill_control: true }
    }
}

/// The search Optimize to File Size… asks the host to run.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct OptimizeRequest {
    /// The desired file size in K.
    pub desired_k: f64,
    /// Where the search starts.
    pub start: OptimizeStart,
    /// Which slices it covers.
    pub scope: OptimizeScope,
    /// The options the search starts from.
    pub options: SaveForWebOptions,
}

/// Where an optimize search starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum OptimizeStart {
    /// The current settings.
    #[default]
    Current,
    /// An automatically selected GIF or JPEG.
    Auto,
}

/// Which slices an optimize search covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum OptimizeScope {
    /// Every slice, together.
    #[default]
    AllSlices,
    /// Every slice by itself.
    EachSlice,
    /// The current slice.
    CurrentSlice,
}

/// The host's answer to an [`OptimizeRequest`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct OptimizeAnswer {
    /// The options found, taken when given.
    pub options: Option<SaveForWebOptions>,
    /// The size the found options give, in bytes.
    pub bytes: u64,
    /// The size asked for, in bytes.
    pub target_bytes: u64,
    /// Whether the found options fit the target.
    pub achieved: bool,
}

impl OptimizeAnswer {
    /// An answer with the found `options`, their size `bytes`, the `target_bytes` and whether it was `achieved`.
    pub fn new(options: Option<SaveForWebOptions>, bytes: u64, target_bytes: u64, achieved: bool) -> Self {
        OptimizeAnswer { options, bytes, target_bytes, achieved }
    }
}

/// What a preset row asked of the host; the host stores the presets and gives the new list back.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WebPresetEvent {
    /// The current options were saved under a new name.
    Saved(WebPreset),
    /// A saved preset was renamed.
    #[non_exhaustive]
    Renamed {
        /// The old name.
        from: String,
        /// The new name.
        to: String,
    },
    /// A saved preset was deleted.
    Deleted(String),
}

/// Save for Web's settings: the result, what is remembered, and what the app encodes each variant with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SaveForWebOptions {
    /// The file format.
    pub format: WebFormat,
    /// 0 to 100 (JPEG, lossy WebP).
    pub quality: u8,
    /// 0 to 2, two decimals: how much a JPEG is softened before it is encoded; 0 leaves it as it is.
    #[serde(default)]
    pub blur: f64,
    /// The palette method; used by indexed formats.
    pub color_table: ColorTable,
    /// 2 to 256 (GIF, PNG-8).
    pub colors: u16,
    /// With the Restrictive table, the count is automatic: Colors reads Auto, and the host keeps only the table's colors
    /// the image uses instead of `colors`. Picking Restrictive turns it on; a typed count turns it off. Other tables
    /// ignore it.
    #[serde(default)]
    pub auto_colors: bool,
    /// How colour error is spread; used by indexed formats.
    pub dither: Dither,
    /// 0 to 100.
    pub dither_amount: u8,
    /// Keeps transparency where the format allows it; otherwise the matte fills it.
    pub transparency: bool,
    /// How an indexed format with transparency treats partly transparent pixels: `None` makes those under half
    /// opacity transparent; the others make some of them transparent in a dither.
    #[serde(default = "transparency_dither_default")]
    pub transparency_dither: Dither,
    /// 0 to 100: the strength of the `Diffusion` transparency dither.
    #[serde(default = "transparency_dither_amount_default")]
    pub transparency_dither_amount: u8,
    /// Writes an interlaced file (GIF, PNG).
    pub interlaced: bool,
    /// 0 to 100.
    pub web_snap: u8,
    /// Writes a progressive JPEG.
    pub progressive: bool,
    /// Optimizes the JPEG encoding for a smaller file.
    pub optimized: bool,
    /// Encodes WebP losslessly; the quality is then ignored.
    pub lossless: bool,
    /// Embeds the colour profile in the file.
    pub embed_profile: bool,
    /// How much a GIF is allowed to lose to shrink, 0 to 100.
    #[serde(default)]
    pub lossy: u8,
    /// The anti-aliasing of a vector document's output.
    #[serde(default)]
    pub anti_alias: WebAntiAlias,
    /// A vector document's output is clipped to the artboard.
    #[serde(default)]
    pub clip_to_artboard: bool,
    /// Includes the artboard's fill in the export when clipped to the artboard.
    #[serde(default = "include_artboard_fill_default")]
    pub include_artboard_fill: bool,
    /// The artboard a clipped vector document is written for.
    #[serde(default)]
    pub artboard: Option<usize>,
    /// The matte colour, red, green and blue: the colour `matte_kind` stands for, which the dialog keeps up to date.
    /// A host that writes another colour here on a White or Black entry gets that colour, as entry `Other`; so does a
    /// Foreground or Background entry of a host that gives the dialog no such colour.
    pub matte: [u8; 3],
    /// The Matte list's entry. Settings saved before the list existed read as `Other`, so they keep their colour.
    #[serde(default = "matte_kind_default")]
    pub matte_kind: WebMatte,
    /// Converts the colours to sRGB before encoding.
    pub convert_srgb: bool,
    /// How the preview panes simulate display colours; the written file does not depend on it.
    #[serde(default)]
    pub preview_color: WebPreviewColor,
    /// What metadata goes into the file.
    pub metadata: WebMetadata,
    /// The output size in percent of the document, 0.01 to 4096 with two decimals; the output keeps every side within
    /// 8192 pixels. Beside an exact `size` it is the width's percent of the document, which that size decides: a
    /// document under 200 pixels wide set to a wider size reads more than 4096.
    pub percent: f64,
    /// Exact output dimensions after editing either side, when those take precedence over percent.
    #[serde(default)]
    pub size: Option<PixelSize>,
    /// Makes the other side follow the document's proportions when one side is edited.
    #[serde(default = "constrain_default")]
    pub constrain_proportions: bool,
    /// How the pixels are made when the size differs from the document's.
    pub resample: Resample,
    /// Which slices of the document the file holds.
    #[serde(default)]
    pub slices: WebSlices,
    /// Whether the export writes an HTML file beside the images.
    #[serde(default = "html_default")]
    pub html: bool,
}

fn constrain_default() -> bool {
    true
}

/// Existing vector export settings include the artboard fill.
fn include_artboard_fill_default() -> bool {
    true
}

/// The serde default of [`SaveForWebOptions::transparency_dither`]: none.
fn transparency_dither_default() -> Dither {
    Dither::None
}

/// The serde default of [`SaveForWebOptions::transparency_dither_amount`]: 100.
fn transparency_dither_amount_default() -> u8 {
    100
}

/// The serde default of [`SaveForWebOptions::matte_kind`]: the colour in `matte`.
fn matte_kind_default() -> WebMatte {
    WebMatte::Other
}

/// The serde default of [`SaveForWebOptions::html`]: on.
fn html_default() -> bool {
    true
}

/// Which slices of the document Save for Web writes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum WebSlices {
    /// The whole image as one file.
    #[default]
    All,
    /// The user slices.
    User,
    /// The slices with these numbers.
    Selected(Vec<u32>),
}

impl WebSlices {
    /// The numbers of the selected slices; none unless the choice is `Selected`.
    pub(super) fn selected(&self) -> &[u32] {
        match self {
            WebSlices::Selected(numbers) => numbers,
            _ => &[],
        }
    }

    /// A click on slice `number`: it becomes the one selected slice, or with `add` (Shift) it is added to the
    /// selection or, when already selected, removed from it.
    pub(super) fn select(&mut self, number: u32, add: bool) {
        let items = self.selected().to_vec();
        let last = items.last().copied();
        let mut selection = Selection::new(items, last, last);
        selection.apply(if add { SelectionChange::Toggle(number) } else { SelectionChange::Set(vec![number]) });
        *self = WebSlices::Selected(selection.items);
    }
}

/// A slice of the document: its number and its rectangle in document pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct WebSlice {
    /// The slice's number.
    pub number: u32,
    /// The slice's rectangle in document pixels.
    pub rect: egui::Rect,
    /// A generated slice yields to a plain alternative-pane click in 4-Up.
    pub automatic: bool,
}

impl WebSlice {
    /// The slice numbered `number` over `rect`.
    pub const fn new(number: u32, rect: egui::Rect) -> Self {
        Self { number, rect, automatic: false }
    }

    /// Marks a generated slice. Explicit user and layer slices take clicks before the pane.
    pub const fn automatic(mut self, automatic: bool) -> Self {
        self.automatic = automatic;
        self
    }
}

impl Default for SaveForWebOptions {
    /// The opening values: JPEG quality 60, Selective 128 colours, Diffusion 88 %, transparency without a transparency
    /// dither (amount 100 %), the White matte,
    /// Optimized, Convert to sRGB, Copyright, 100 %.
    fn default() -> Self {
        Self {
            format: WebFormat::Jpeg,
            quality: 60,
            blur: 0.0,
            color_table: ColorTable::Selective,
            colors: 128,
            auto_colors: false,
            dither: Dither::Diffusion,
            dither_amount: 88,
            transparency: true,
            transparency_dither: transparency_dither_default(),
            transparency_dither_amount: transparency_dither_amount_default(),
            interlaced: false,
            web_snap: 0,
            progressive: false,
            optimized: true,
            lossless: false,
            embed_profile: false,
            lossy: 0,
            anti_alias: WebAntiAlias::default(),
            clip_to_artboard: false,
            include_artboard_fill: include_artboard_fill_default(),
            artboard: None,
            matte: WHITE,
            matte_kind: WebMatte::White,
            convert_srgb: true,
            preview_color: WebPreviewColor::MonitorColor,
            metadata: WebMetadata::Copyright,
            percent: 100.0,
            size: None,
            constrain_proportions: true,
            resample: Resample::Bicubic,
            slices: WebSlices::All,
            html: true,
        }
    }
}

/// An exact size with each side held to 1 to [`MAX_SIDE`] pixels.
fn clamped_exact_size(size: PixelSize) -> PixelSize {
    let clamp = |side: u32| side.clamp(1, MAX_SIDE as u32);
    PixelSize::new(clamp(size.width), clamp(size.height))
}

impl SaveForWebOptions {
    /// The output size of a document of `original` pixels: the exact `size` when set, else the `percent` of
    /// `original`. A percent is held to the Percent row's range and the size to Save for Web's side limit (8192
    /// pixels a side), proportions kept, so a document over the limit is written smaller than its percent says.
    /// An exact `size` is held to 1 to 8192 pixels on each side, as the width and height fields hold it.
    /// A host that encodes a preview from these options calls this to get the size the dialog shows and saves.
    pub fn output_size(&self, original: PixelSize) -> PixelSize {
        self.size.map_or_else(|| web_size_at(original, self.percent), clamped_exact_size)
    }

    /// Keeps supplied exact dimensions within the same bounds as the width and height fields.
    pub(super) fn clamp_exact_size(&mut self, original: PixelSize) {
        let Some(size) = self.size else { return };
        let clamped = clamped_exact_size(size);
        if clamped != size {
            self.size = Some(clamped);
            self.percent = percent_of(clamped, original);
        }
    }

    pub(super) fn apply_size(&mut self, link: &mut LinkedSize) {
        self.clamp_exact_size(link.original());
        let size = self.output_size(link.original());
        if size != link.pixels() {
            set_pixels(link, size);
        }
        link.lock(self.constrain_proportions);
    }

    pub(super) fn set_exact_size(&mut self, link: &LinkedSize) {
        self.size = Some(link.pixels());
        self.percent = percent_of(link.pixels(), link.original());
    }

    pub(super) fn constrain(&mut self, link: &mut LinkedSize, constrain: bool) {
        self.constrain_proportions = constrain;
        link.lock(constrain);
        if constrain {
            let unit = link.unit();
            link.set_unit(UnitKind::Pixels);
            let width = f64::from(link.pixels().width);
            link.set_width(width);
            link.set_unit(unit);
            self.set_exact_size(link);
        }
    }

    /// The options as the next open remembers them: the slices and the artboard belong to one document, so they are
    /// left at their defaults, and the next document starts at its full size with proportions linked.
    pub(super) fn without_document_fields(&self) -> Self {
        SaveForWebOptions { percent: 100.0, size: None, constrain_proportions: true, slices: WebSlices::default(), artboard: None, ..self.clone() }
    }

    /// The options as the next open remembers them: [`without_document_fields`](Self::without_document_fields), and
    /// the default table in place of [`ColorTable::Custom`], which is one document's hand edits of its generated table
    /// and which the next open, on this document or another, starts without.
    pub(super) fn remembered(&self) -> Self {
        let mut options = self.without_document_fields();
        if options.color_table == ColorTable::Custom {
            options.color_table = SaveForWebOptions::default().color_table;
        }
        options
    }

    /// What decides the palette the encoder generates: a change of it drops the host's edits of the generated table.
    /// An automatic count ignores `colors`, so the count is left out while it is on.
    pub(super) fn reduction(&self) -> (WebFormat, ColorTable, u16, bool) {
        let automatic = self.automatic_colors();
        (self.format, self.color_table, if automatic { 0 } else { self.colors }, automatic)
    }

    /// Picks `table`. Every pick, also of the table already held, makes the count automatic for Restrictive (dropping a
    /// count typed since) and drops the flag for another table, which ignores it, so settings that look the same
    /// compare equal.
    pub(super) fn pick_color_table(&mut self, table: ColorTable) {
        (self.color_table, self.auto_colors) = Self::table_pick(table);
    }

    /// The color table and the automatic count that a pick of `table` gives.
    pub(super) fn table_pick(table: ColorTable) -> (ColorTable, bool) {
        (table, table == ColorTable::Restrictive)
    }

    /// `start` with each setting that differs between `left`, the settings that an edit left, and `now`: what a cancel of
    /// the edit puts back when something else changed the settings since. The color table and its automatic count are one
    /// setting, and so are the matte color and the entry that it belongs to.
    pub(super) fn merged(start: &Self, left: &Self, now: &Self) -> Self {
        let table = |options: &Self| (options.color_table, options.auto_colors);
        let (color_table, auto_colors) = kept(&table(start), &table(left), &table(now));
        let matte = |options: &Self| (options.matte, options.matte_kind);
        let (matte, matte_kind) = kept(&matte(start), &matte(left), &matte(now));
        SaveForWebOptions {
            format: kept(&start.format, &left.format, &now.format),
            quality: kept(&start.quality, &left.quality, &now.quality),
            blur: kept(&start.blur, &left.blur, &now.blur),
            color_table,
            colors: kept(&start.colors, &left.colors, &now.colors),
            auto_colors,
            dither: kept(&start.dither, &left.dither, &now.dither),
            dither_amount: kept(&start.dither_amount, &left.dither_amount, &now.dither_amount),
            transparency: kept(&start.transparency, &left.transparency, &now.transparency),
            transparency_dither: kept(&start.transparency_dither, &left.transparency_dither, &now.transparency_dither),
            transparency_dither_amount: kept(&start.transparency_dither_amount, &left.transparency_dither_amount, &now.transparency_dither_amount),
            interlaced: kept(&start.interlaced, &left.interlaced, &now.interlaced),
            web_snap: kept(&start.web_snap, &left.web_snap, &now.web_snap),
            progressive: kept(&start.progressive, &left.progressive, &now.progressive),
            optimized: kept(&start.optimized, &left.optimized, &now.optimized),
            lossless: kept(&start.lossless, &left.lossless, &now.lossless),
            embed_profile: kept(&start.embed_profile, &left.embed_profile, &now.embed_profile),
            lossy: kept(&start.lossy, &left.lossy, &now.lossy),
            anti_alias: kept(&start.anti_alias, &left.anti_alias, &now.anti_alias),
            clip_to_artboard: kept(&start.clip_to_artboard, &left.clip_to_artboard, &now.clip_to_artboard),
            include_artboard_fill: kept(&start.include_artboard_fill, &left.include_artboard_fill, &now.include_artboard_fill),
            artboard: kept(&start.artboard, &left.artboard, &now.artboard),
            matte,
            matte_kind,
            convert_srgb: kept(&start.convert_srgb, &left.convert_srgb, &now.convert_srgb),
            preview_color: kept(&start.preview_color, &left.preview_color, &now.preview_color),
            metadata: kept(&start.metadata, &left.metadata, &now.metadata),
            percent: kept(&start.percent, &left.percent, &now.percent),
            size: kept(&start.size, &left.size, &now.size),
            constrain_proportions: kept(&start.constrain_proportions, &left.constrain_proportions, &now.constrain_proportions),
            resample: kept(&start.resample, &left.resample, &now.resample),
            slices: kept(&start.slices, &left.slices, &now.slices),
            html: kept(&start.html, &left.html, &now.html),
        }
    }

    /// The options with what the color count hides left out, for comparing settings by what they show: an automatic
    /// count ignores `colors`, and another table ignores `auto_colors`. The options themselves keep both.
    fn without_hidden_colors(&self) -> Self {
        let automatic = self.automatic_colors();
        SaveForWebOptions { auto_colors: automatic, colors: if automatic { 0 } else { self.colors }, ..self.clone() }
    }

    /// Whether the color count is automatic: [`auto_colors`](Self::auto_colors) with the Restrictive table, the one
    /// table that offers it. The host then keeps only the table's colors the image uses, and Colors reads Auto.
    pub fn automatic_colors(&self) -> bool {
        self.auto_colors && self.color_table == ColorTable::Restrictive
    }

    /// The colour the matte fills transparency with; `None` for no matte.
    pub fn matte_color(&self) -> Option<[u8; 3]> {
        (self.matte_kind != WebMatte::None).then_some(self.matte)
    }

    /// Makes `matte` the colour `matte_kind` stands for: white, black, or the host's `foreground` or `background` when
    /// it gave them. No matte, the eyedropper's colour and a picked colour keep `matte` as it is.
    pub(super) fn resolve_matte(&mut self, foreground: Option<[u8; 3]>, background: Option<[u8; 3]>) {
        let color = match self.matte_kind {
            WebMatte::White => Some(WHITE),
            WebMatte::Black => Some(BLACK),
            WebMatte::Foreground => foreground,
            WebMatte::Background => background,
            WebMatte::None | WebMatte::Eyedropper | WebMatte::Other => None,
        };
        if let Some(color) = color {
            self.matte = color;
        }
    }

    /// The matte of settings that come from outside the dialog (the host's, a preset's, an Optimize answer's). A White
    /// or Black entry whose `matte` is another colour is a host that wrote the colour alone, as it did before the list
    /// existed. A Foreground or Background entry without the host's colour has nothing to stand for, and the list does
    /// not offer it. Each becomes `Other` and keeps `matte`. Then `matte` follows the entry ([`Self::resolve_matte`]).
    pub(super) fn settle_matte(&mut self, foreground: Option<[u8; 3]>, background: Option<[u8; 3]>) {
        let host_entry = matches!(self.matte_kind, WebMatte::Foreground | WebMatte::Background);
        self.matte_kind = if host_entry && !self.matte_kind.offered(foreground, background) { WebMatte::Other } else { self.written_matte_kind() };
        self.resolve_matte(foreground, background);
    }

    /// `Other` for a White or Black entry whose `matte` is another colour, otherwise the entry as it is.
    fn written_matte_kind(&self) -> WebMatte {
        let stands_for = match self.matte_kind {
            WebMatte::White => Some(WHITE),
            WebMatte::Black => Some(BLACK),
            _ => None,
        };
        if stands_for.is_some_and(|color| color != self.matte) { WebMatte::Other } else { self.matte_kind }
    }

    /// The entry presets are compared by: [`Self::written_matte_kind`], with an `Other` that holds white or black
    /// counted as that entry, as settings saved before the list existed hold those.
    fn compared_matte_kind(&self) -> WebMatte {
        match (self.written_matte_kind(), self.matte) {
            (WebMatte::Other, WHITE) => WebMatte::White,
            (WebMatte::Other, BLACK) => WebMatte::Black,
            (kind, _) => kind,
        }
    }

    /// Whether `current` shows these settings apart from what belongs to the document.
    fn is_shown_by(&self, current: &Self) -> bool {
        let kind = self.compared_matte_kind();
        kind == current.compared_matte_kind()
            && self.without_hidden_colors()
                == SaveForWebOptions {
                    matte: if kind.holds_color() { current.matte } else { self.matte },
                    matte_kind: self.matte_kind,
                    percent: self.percent,
                    size: self.size,
                    constrain_proportions: self.constrain_proportions,
                    resample: self.resample,
                    slices: self.slices.clone(),
                    artboard: self.artboard,
                    preview_color: self.preview_color,
                    ..current.clone()
                }
                .without_hidden_colors()
    }

    /// Whether the matte row shows: the matte fills the transparency of formats that cannot keep it.
    pub fn has_matte(&self) -> bool {
        !matches!(self.format, WebFormat::Png24 | WebFormat::WebP) || !self.transparency
    }

    /// Whether the quality row shows.
    pub fn has_quality(&self) -> bool {
        match self.format {
            WebFormat::Jpeg => true,
            WebFormat::WebP => !self.lossless,
            _ => false,
        }
    }
}

/// A named set of options in the Preset list.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WebPreset {
    /// The name in the list.
    pub name: String,
    /// The options the preset sets.
    pub options: SaveForWebOptions,
    /// A built-in preset is not renamed or deleted.
    pub built_in: bool,
    /// Switching the Format list from one of these formats to the preset's own format applies the preset, as picking
    /// it does. When several presets name the same switch, the first of the host's list applies.
    pub switched_from: Vec<WebFormat>,
}

impl WebPreset {
    /// A preset named `name`.
    pub fn new(name: impl Into<String>, options: SaveForWebOptions) -> Self {
        WebPreset { name: name.into(), options, built_in: false, switched_from: Vec::new() }
    }

    /// Switching the Format list from one of `formats` to the preset's own format applies the preset; a switch from
    /// any other format changes only the format. When several presets name the same switch, the first of the host's
    /// list applies.
    #[must_use]
    pub fn switched_from(mut self, formats: impl IntoIterator<Item = WebFormat>) -> Self {
        self.switched_from = formats.into_iter().collect();
        self
    }

    /// Whether the preset is what `current` shows apart from what belongs to the document: the size and its link, the
    /// resample method, the slices and the artboard, and the preview colour. The matte is compared by its entry; its colour counts only for
    /// an entry that holds one (a picked colour), not for one that stands for a colour or for no matte. A picked white
    /// or black counts as the White or Black entry, and a White or Black entry holding another colour as that picked
    /// colour. A Foreground Color or Background Color preset is also what `current` shows when `current` holds its
    /// saved colour as a picked one, which applying it gives a host without that colour.
    pub fn is_set_in(&self, current: &SaveForWebOptions) -> bool {
        self.options.is_shown_by(current) || self.is_applied_in(current, None, None)
    }

    /// Whether `current` shows what applying the preset gives a host with these colours.
    pub(super) fn is_applied_in(&self, current: &SaveForWebOptions, foreground: Option<[u8; 3]>, background: Option<[u8; 3]>) -> bool {
        let mut applied = self.options.clone();
        applied.settle_matte(foreground, background);
        applied.is_shown_by(current)
    }
}

/// One encoded pane the app hands back for a variant the dialog asked for.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct WebVariant {
    /// Which pane: 0 is the current settings, 1 and 2 the 4-Up variants.
    pub index: usize,
    /// The revision `WantedVariant::revision` gave; older answers are dropped.
    pub revision: u64,
    /// The encoded picture, drawn at `size` in document pixels (a reduced proxy texture is drawn at the full size),
    /// or why the encode failed.
    pub picture: Result<SizedTexture, Label>,
    /// The encoded file size in bytes.
    pub bytes: u64,
    /// The palette size of an indexed format.
    pub colors: Option<u16>,
    /// The texture is a reduced proxy (the long side is capped at 2048 px).
    pub proxy: bool,
    /// The palette the encode used, as red, green and blue, when it is an indexed format.
    pub palette: Option<Vec<[u8; 3]>>,
    /// The encoded pixels the readout under the pointer reads; without them the readout shows no values for this pane.
    pub pixels: Option<WebPixels>,
}

impl WebVariant {
    /// The encoded pane `index` of `revision`, shown from `texture`.
    pub fn new(index: usize, revision: u64, texture: SizedTexture, bytes: u64) -> Self {
        WebVariant { index, revision, picture: Ok(texture), bytes, colors: None, proxy: false, palette: None, pixels: None }
    }

    /// The pane `index` of `revision` whose encode failed with `message`.
    pub fn failed(index: usize, revision: u64, message: impl Into<Label>) -> Self {
        WebVariant { index, revision, picture: Err(message.into()), bytes: 0, colors: None, proxy: false, palette: None, pixels: None }
    }

    /// The palette size of an indexed format.
    #[must_use]
    pub fn colors(mut self, colors: u16) -> Self {
        self.colors = Some(colors);
        self
    }

    /// The palette the encode used.
    #[must_use]
    pub fn palette(mut self, palette: Vec<[u8; 3]>) -> Self {
        self.palette = Some(palette);
        self
    }

    /// Marks the texture as a reduced proxy.
    #[must_use]
    pub fn proxy(mut self, proxy: bool) -> Self {
        self.proxy = proxy;
        self
    }

    /// The encoded pixels, for the readout of the pixel under the pointer.
    #[must_use]
    pub fn pixels(mut self, pixels: WebPixels) -> Self {
        self.pixels = Some(pixels);
        self
    }
}

/// The pixels of an encoded pane as the file decodes, which the readout under the pointer reads: the reduced colours,
/// not the document's. They may be those of a reduced proxy; the readout scales the pointer to them.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct WebPixels {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// Red, green, blue and alpha of each pixel, row by row from the top left.
    pub rgba: Arc<[u8]>,
    /// The colour table entry of each pixel, in the same order, for an indexed format.
    pub indices: Option<Arc<[u8]>>,
}

impl std::fmt::Debug for WebPixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebPixels").field("width", &self.width).field("height", &self.height).field("indexed", &self.indices.is_some()).finish()
    }
}

impl WebPixels {
    /// `width` by `height` pixels, four bytes (red, green, blue, alpha) each, row by row.
    pub fn new(width: u32, height: u32, rgba: impl Into<Arc<[u8]>>) -> Self {
        WebPixels { width, height, rgba: rgba.into(), indices: None }
    }

    /// The colour table entry of each pixel, for an indexed format.
    #[must_use]
    pub fn indices(mut self, indices: impl Into<Arc<[u8]>>) -> Self {
        self.indices = Some(indices.into());
        self
    }

    /// The pixel at column `x` and row `y`; `None` outside the pixels or past the end of a short buffer.
    pub fn at(&self, x: u32, y: u32) -> Option<WebPixel> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = (y as usize).checked_mul(self.width as usize)?.checked_add(x as usize)?;
        let start = at.checked_mul(4)?;
        let rgba: [u8; 4] = self.rgba.get(start..start.checked_add(4)?)?.try_into().ok()?;
        let index = self.indices.as_ref().and_then(|indices| indices.get(at).copied());
        Some(WebPixel { rgba, index })
    }

    /// The pixel under `point` of a picture drawn `drawn` units large (a pane's picture point and its texture size).
    pub(super) fn under(&self, point: egui::Pos2, drawn: egui::Vec2) -> Option<WebPixel> {
        if !(drawn.x > 0.0 && drawn.y > 0.0) || self.width == 0 || self.height == 0 {
            return None;
        }
        let column = |at: f32, length: f32, count: u32| ((at / length * count as f32).floor().max(0.0) as u32).min(count - 1);
        self.at(column(point.x, drawn.x, self.width), column(point.y, drawn.y, self.height))
    }
}

/// One encoded pixel as the readout shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WebPixel {
    /// Red, green, blue and alpha, 0 to 255.
    pub rgba: [u8; 4],
    /// Its colour table entry, for an indexed format.
    pub index: Option<u8>,
}

/// A pane the dialog wants encoded.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WantedVariant {
    /// Which pane: 0 is the current settings, 1 and 2 the 4-Up variants.
    pub index: usize,
    /// The options to encode with and the revision to answer with.
    pub request: PreviewRequest<SaveForWebOptions>,
}

/// What Save for Web returns.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SaveForWebResult {
    /// The settings the user confirmed.
    pub options: SaveForWebOptions,
    /// The file the user chose to write; `None` when the dialog closed with Done (keep the settings, write nothing).
    pub path: Option<PathBuf>,
    /// The output width in pixels.
    pub width: u32,
    /// The output height in pixels.
    pub height: u32,
    /// The color table events still pending from [`HostedSaveForWeb`](super::HostedSaveForWeb) at confirmation,
    /// in order. The host applies them before it uses `options`.
    pub table_events: Vec<ColorTableEvent>,
    pub(super) remember: Option<(SaveKey, Last)>,
}

impl SaveForWebResult {
    /// Stores the settings and the view for the next open of a dialog built with
    /// [`SaveForWebDialog::remember`]. The app calls it after the file is written; without a remember key it does
    /// nothing.
    pub fn remember(&self, ctx: &Context) {
        if let Some((key, last)) = &self.remember {
            crate::runtime::memory::set_saved_value(ctx, key, Some(last.clone()));
        }
    }
}

/// An animation: the panes show one frame, and Play steps through them.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Animation {
    /// The number of frames; fewer than two shows no play row.
    pub frames: u32,
    /// Frames per second; 30 when it is not positive.
    pub fps: f32,
}

impl Animation {
    /// An animation of `frames` frames at `fps`.
    pub fn new(frames: u32, fps: f32) -> Self {
        Animation { frames, fps }
    }
}

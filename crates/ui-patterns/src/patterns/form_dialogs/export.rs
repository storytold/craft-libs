//! The export dialogs of the form-dialogs family: Export As, the format options asked after the file name is chosen,
//! and the output path row. The dialogs take plain format descriptions and settings from the app and give settings and
//! a path back; encoding stays in the app.
//!
//! [`export_file_name`] is the pure file-name rule the export dialogs share.

pub(crate) mod as_dialog;
pub(crate) mod options;
pub(crate) mod path_row;

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::PreviewRequest;
use crate::contract::SaveKey;
use crate::runtime::env::Label;
use craft_behavior::PixelSize;
use egui::load::SizedTexture;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub use as_dialog::{ExportAsDialog, ExportAsOutput, HostedExportAs};
pub use options::{
    DdsCompression, DdsOptions, ExportOptionsKind, FormatOptions, FormatOptionsDialog, FormatOptionsOutput, FormatOptionsWords, HostedFormatOptions,
    JpegFormat, JpegOptions, JpegPreset, TargaOptions, TiffCompression, TiffOptions, jpeg_quality_percent,
};
pub use path_row::{OutputPathOutput, OutputPathRow, OutputPathWords};

use super::{EXPORT_MAX_SCALE, MAX_DOCUMENT_SIDE, Resample, SizeError, resize_from_scale_up_to, resize_from_side};

craft_ui::words! {
    /// The words of Export As, beside the common OK and Cancel.
    pub struct ExportWords {
        title: "export.title" = "Export As";
        export: "export.export" = "Export…";
        file_settings: "export.fileSettings" = "File Settings";
        format: "export.format" = "Format";
        quality: "export.quality" = "Quality";
        /// The caption under the first step of a format's Quality scale.
        quality_low: "export.qualityLow" = "Low";
        /// The caption under the last step of a format's Quality scale.
        quality_high: "export.qualityHigh" = "High";
        lossless: "export.lossless" = "Lossless";
        transparency: "export.transparency" = "Transparency";
        image_size: "export.imageSize" = "Image Size";
        scale: "export.scale" = "Scale";
        width: "export.width" = "Width";
        height: "export.height" = "Height";
        constrain: "export.constrain" = "Constrain Proportions";
        metadata: "export.metadata" = "Metadata";
        metadata_none: "export.metadataNone" = "None";
        metadata_exif: "export.metadataExif" = "EXIF";
        metadata_all: "export.metadataAll" = "All";
        metadata_copyright: "export.metadataCopyright" = "Copyright and Contact Info";
        color_space: "export.colorSpace" = "Color Space";
        document_profile: "export.documentProfile" = "Document Profile";
        convert_srgb: "export.convertSrgb" = "Convert to sRGB";
        embed_profile: "export.embedProfile" = "Embed Color Profile";
        bits: "export.bits" = "Bits/Pixel";
        auto: "export.auto" = "Auto";
        preview: "export.preview" = "Preview";
        /// Shown in the preview's place for an asset that has no pixels.
        image_empty: "export.imageEmpty" = "Image is empty.";
        /// What a row that is not ticked says.
        row_not_exported: "export.rowNotExported" = "Image will not be exported. Select item to get more details.";
        fit_preview: "export.fitPreview" = "Fit";
        actual_pixels: "export.actualPixels" = "Actual Pixels";
        ico_limit: "export.icoLimit" = "ICO is limited to 256 × 256 pixels";
        scale_range: "export.scaleRange" = "Scale must be within 1–7500 percent";
        /// Shown under the size while the size was rounded to whole pixels or held to the limits.
        size_inexact: "export.sizeInexact" = "The size could not be met exactly as typed and was rounded or limited. For an exact size, use Canvas Size or scale the layer.";
        pixel_range: "export.pixelRange" = "Export size must be within 1–300,000 pixels";
        no_estimate: "export.noEstimate" = "—";
        estimating: "export.estimating" = "…";
        untitled: "export.untitled" = "Untitled";
        scale_all: "export.scaleAll" = "Scale All";
        add_size: "export.addSize" = "Add a size";
        /// `{n}` is the row's number.
        size_n: template "export.sizeN" = "Size {n}";
        suffix: "export.suffix" = "Suffix";
        /// `{n}` is the row's number.
        suffix_n: template "export.suffixN" = "Suffix {n}";
        /// `{n}` is the row's number.
        remove_size: template "export.removeSize" = "Remove size {n}";
        folder_needed: "export.folderNeeded" = "Exporting several sizes at once needs a folder, which this build can't write to; export one size at a time";
        preset: "export.preset" = "Preset";
        new_preset_name: "export.newPresetName" = "Export Preset";
        /// `{size}`: the estimated file size, shown while the exact one is computed.
        estimate: template "export.estimate" = "≈ {size}";
        /// `{width}` and `{height}`: the output size in pixels.
        dimensions: template "export.dimensions" = "{width} × {height} px";
        /// `{format}`: the format's name, `{estimate}`: the size estimate or its placeholder.
        preview_line: template "export.previewLine" = "{format}  {estimate}";
        /// The title of the list of assets (artboards) the export can write one by one.
        assets: "export.assets" = "Assets";
        /// The tick box over every asset of the list.
        select_all: "export.selectAll" = "Select All";
        /// Shown under the list while no asset is ticked; Export waits for one.
        no_assets: "export.noAssets" = "Select at least one asset to export";
        /// Shown while several assets are ticked and the build can't write a folder.
        folder_needed_assets: "export.folderNeededAssets" = "Exporting several assets at once needs a folder, which this build can't write to; select one asset at a time";
    }
}

/// A format Export As offers, described by the app (the dialogs never encode).
#[derive(Clone, Debug, PartialEq, crate::contract::Props)]
#[non_exhaustive]
pub struct ExportFormat {
    /// Stable id, also the settings value: `"png"`.
    pub id: &'static str,
    /// The list's label: "PNG".
    pub name: &'static str,
    /// The extension a picked file gets, without the dot.
    pub extension: &'static str,
    /// Shows Quality (JPG, lossy WebP).
    #[prop]
    pub quality: bool,
    /// The Quality scale this format offers: whole steps from its first to its last value, with the
    /// row captioning the two ends. `None`, which every format used before this row option existed,
    /// keeps the 1 to 100 percent scale. A value outside the scale is clamped into it, by the row, by
    /// the format switch and by [`ExportOptions::fitted`]: an app that wants an older, wider quality
    /// to land on the nearest step of a scale it owns maps it before it hands the settings here.
    #[prop]
    pub quality_scale: Option<std::ops::RangeInclusive<u8>>,
    /// Shows Lossless (WebP); Quality hides while it is checked.
    #[prop]
    pub lossless: bool,
    /// Shows Transparency.
    #[prop]
    pub transparency: bool,
    /// Shows Bits/Pixel with these choices besides Auto (TGA: 24, 32); empty for no such row.
    #[prop]
    pub bits: &'static [u8],
    /// The largest side the format can hold (ICO: 256); the dialog warns under the size when the output is larger.
    #[prop(quantity = "document pixels")]
    pub max_side: Option<u32>,
}

impl ExportFormat {
    /// A format with no options: `id` is also its extension.
    pub fn new(id: &'static str, name: &'static str) -> Self {
        ExportFormat { id, name, extension: id, quality: false, quality_scale: None, lossless: false, transparency: false, bits: &[], max_side: None }
    }

    /// The Quality scale this format's row holds: its own whole steps when it declares them, else the
    /// 1 to 100 percent scale. A scale named back to front (`7..=1`) holds the same steps as its
    /// ascending form, so no clamp of the row, the format switch or [`ExportOptions::fitted`] is given
    /// a minimum above its maximum.
    pub fn quality_steps(&self) -> std::ops::RangeInclusive<u8> {
        let steps = self.quality_scale.clone().unwrap_or(QUALITY);
        let (first, last) = steps.into_inner();
        first.min(last)..=first.max(last)
    }

    /// PNG, JPG, WebP, TIFF, TGA and ICO.
    pub fn standard() -> Vec<ExportFormat> {
        const TGA_BITS: &[u8] = &[24, 32];
        const ICO_SIDE: u32 = 256;
        vec![
            ExportFormat::new("png", "PNG").transparency(true),
            ExportFormat::new("jpg", "JPG").quality(true),
            ExportFormat::new("webp", "WebP").quality(true).lossless(true).transparency(true),
            ExportFormat::new("tif", "TIFF").transparency(true),
            ExportFormat::new("tga", "TGA").transparency(true).bits(TGA_BITS),
            ExportFormat::new("ico", "ICO").transparency(true).max_side(ICO_SIDE),
        ]
    }
}

/// How the output size is given.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ExportSize {
    /// Percent of the document, 1 to 7500 ([`EXPORT_MAX_SCALE`]), decimals allowed. With an asset list
    /// ([`ExportOptions::asset_output_size`]) the same percent applies to each asset's own size.
    Scale(f64),
    /// Pixel width and height (any size the aspect lock allows).
    #[non_exhaustive]
    Pixels {
        /// The width in pixels.
        width: u32,
        /// The height in pixels.
        height: u32,
    },
}

impl ExportSize {
    /// A size in pixels.
    pub fn pixels(width: u32, height: u32) -> Self {
        ExportSize::Pixels { width, height }
    }

    /// The size in pixels for a document of size `source`.
    fn output(self, source: PixelSize) -> PixelSize {
        match self {
            ExportSize::Scale(scale) => resize_from_scale_up_to(source, scale, EXPORT_MAX_SCALE).unwrap_or(source),
            ExportSize::Pixels { width, height } => PixelSize::new(width, height),
        }
    }
}

/// What metadata goes into the file. `None` also drops the resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ExportMetadata {
    /// Writes no metadata.
    #[default]
    None,
    /// Writes the EXIF block only.
    Exif,
    /// Writes all metadata.
    All,
    /// Writes only the copyright and contact fields of the XMP packet (title, author, copyright notice and URL, and
    /// the document's ids). Export As offers this and `None`; an earlier `Exif` or `All` loads as this.
    Copyright,
}

/// The colour profile of the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ExportProfile {
    /// Uses the document's own profile.
    Document,
    /// Converts to sRGB.
    #[default]
    Srgb,
}

/// A Scale All size: a multiple of the export size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ScaleSize {
    #[allow(missing_docs)]
    #[serde(rename = "0.1x")]
    X0_1,
    #[allow(missing_docs)]
    #[serde(rename = "0.25x")]
    X0_25,
    #[allow(missing_docs)]
    #[serde(rename = "0.3x")]
    X0_3,
    #[allow(missing_docs)]
    #[serde(rename = "0.33x")]
    X0_33,
    #[allow(missing_docs)]
    #[serde(rename = "0.5x")]
    X0_5,
    #[allow(missing_docs)]
    #[serde(rename = "0.75x")]
    X0_75,
    /// The export size itself.
    #[default]
    #[serde(rename = "1x")]
    X1,
    #[allow(missing_docs)]
    #[serde(rename = "1.25x")]
    X1_25,
    #[allow(missing_docs)]
    #[serde(rename = "1.5x")]
    X1_5,
    #[allow(missing_docs)]
    #[serde(rename = "2x")]
    X2,
    #[allow(missing_docs)]
    #[serde(rename = "3x")]
    X3,
}

impl ScaleSize {
    /// Every size in the list's order.
    pub const ALL: [ScaleSize; 11] = [
        ScaleSize::X0_1,
        ScaleSize::X0_25,
        ScaleSize::X0_3,
        ScaleSize::X0_33,
        ScaleSize::X0_5,
        ScaleSize::X0_75,
        ScaleSize::X1,
        ScaleSize::X1_25,
        ScaleSize::X1_5,
        ScaleSize::X2,
        ScaleSize::X3,
    ];

    /// The sizes the add button gives, in turn: the first one no row has yet (0.3x is never added).
    pub const ADD_ORDER: [ScaleSize; 9] = [
        ScaleSize::X0_5,
        ScaleSize::X0_75,
        ScaleSize::X0_25,
        ScaleSize::X2,
        ScaleSize::X0_33,
        ScaleSize::X1_5,
        ScaleSize::X0_1,
        ScaleSize::X3,
        ScaleSize::X1_25,
    ];

    /// The multiple of the export size.
    pub fn factor(self) -> f64 {
        match self {
            ScaleSize::X0_1 => 0.1,
            ScaleSize::X0_25 => 0.25,
            ScaleSize::X0_3 => 0.3,
            ScaleSize::X0_33 => 0.33,
            ScaleSize::X0_5 => 0.5,
            ScaleSize::X0_75 => 0.75,
            ScaleSize::X1 => 1.0,
            ScaleSize::X1_25 => 1.25,
            ScaleSize::X1_5 => 1.5,
            ScaleSize::X2 => 2.0,
            ScaleSize::X3 => 3.0,
        }
    }

    /// The size as the list shows it and a suffix names it: `0.5x`, `2x`.
    pub fn name(self) -> &'static str {
        match self {
            ScaleSize::X0_1 => "0.1x",
            ScaleSize::X0_25 => "0.25x",
            ScaleSize::X0_3 => "0.3x",
            ScaleSize::X0_33 => "0.33x",
            ScaleSize::X0_5 => "0.5x",
            ScaleSize::X0_75 => "0.75x",
            ScaleSize::X1 => "1x",
            ScaleSize::X1_25 => "1.25x",
            ScaleSize::X1_5 => "1.5x",
            ScaleSize::X2 => "2x",
            ScaleSize::X3 => "3x",
        }
    }
}

/// One Scale All row: a size and the suffix its file name takes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ScaleRow {
    /// The multiple of the export size.
    pub size: ScaleSize,
    /// What the file name of this size ends with, before the extension; empty for none.
    pub suffix: String,
}

impl ScaleRow {
    /// The most rows Scale All holds.
    pub const MAX_ROWS: usize = 10;
    /// The most characters of a suffix.
    pub const MAX_SUFFIX: usize = 64;

    /// A row of `size` with `suffix`.
    pub fn new(size: ScaleSize, suffix: impl Into<String>) -> Self {
        ScaleRow { size, suffix: suffix.into() }
    }

    /// The row the add button appends to `rows`: the next size of [`ScaleSize::ADD_ORDER`] no row has, with the suffix
    /// `@<size>`; `None` at [`MAX_ROWS`](Self::MAX_ROWS) or when every size is taken.
    pub fn next(rows: &[ScaleRow]) -> Option<ScaleRow> {
        if rows.len() >= Self::MAX_ROWS {
            return None;
        }
        let size = ScaleSize::ADD_ORDER.into_iter().find(|size| rows.iter().all(|row| row.size != *size))?;
        Some(ScaleRow::new(size, format!("@{}", size.name())))
    }
}

/// One part of the document Export As can write as a file of its own (an artboard): the app's id for it, the name the
/// list shows, its own size in pixels and whether it is ticked for export.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExportAsset {
    /// The app's id of the asset; the answer names each written asset by it. Ids are unique within one list.
    pub id: String,
    /// The name the list shows and names the asset's tick box by, as the app passes it.
    pub name: String,
    /// The asset's own size in pixels.
    pub size: PixelSize,
    /// Ticked: the export writes the asset.
    pub export: bool,
}

impl ExportAsset {
    /// The asset `id` named `name`, of size `size`, ticked.
    pub fn new(id: impl Into<String>, name: impl Into<String>, size: PixelSize) -> Self {
        ExportAsset { id: id.into(), name: name.into(), size, export: true }
    }

    /// The same asset ticked (`true`) or not.
    #[must_use]
    pub fn export(mut self, on: bool) -> Self {
        self.export = on;
        self
    }
}

/// One asset an export writes: its id, its output size and its files.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExportAssetOutput {
    /// The [`ExportAsset::id`] of the asset.
    pub id: String,
    /// The asset's output size in pixels ([`ExportOptions::asset_output_size`]).
    pub size: PixelSize,
    /// The asset's files, one per Scale All row ([`ExportOptions::asset_outputs`]).
    pub outputs: Vec<ExportOutput>,
}

/// One file an export writes: its size and the suffix its name takes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExportOutput {
    /// The output size in pixels.
    pub size: PixelSize,
    /// What the file name ends with, before the extension; empty for none.
    pub suffix: String,
}

/// Export As's values: the dialog's result and what the app keeps between opens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ExportOptions {
    /// An [`ExportFormat::id`].
    pub format: String,
    /// On the format's [`ExportFormat::quality_steps`]: 1 to 100 unless the format names its own steps.
    pub quality: u8,
    /// Lossless encoding; applies to WebP.
    pub lossless: bool,
    /// Keeps the alpha channel for formats that support it.
    pub transparency: bool,
    /// The size to export at.
    pub size: ExportSize,
    /// Keeps the document's aspect ratio when one of the pixel dimensions is edited.
    pub lock_aspect: bool,
    /// What metadata goes into the file.
    pub metadata: ExportMetadata,
    /// The colour profile of the file.
    pub profile: ExportProfile,
    /// Embeds the colour profile in the file.
    pub embed_profile: bool,
    /// Bits per pixel; 0 is Auto.
    pub bits: u8,
    /// How the pixels are made when the output size differs from the document's.
    #[serde(default = "default_resample")]
    pub resample: Resample,
    /// Scale All: one file per row, each at its multiple of the export size. Empty reads as one 1x row with no
    /// suffix.
    #[serde(default)]
    pub scale_all: Vec<ScaleRow>,
}

impl Default for ExportOptions {
    /// PNG at 100 percent, aspect locked, quality 85, converted to sRGB with the profile embedded, no metadata.
    fn default() -> Self {
        Self {
            format: "png".to_owned(),
            quality: ExportFormatDefaults::default().jpeg_quality,
            lossless: false,
            transparency: true,
            size: ExportSize::Scale(FULL_SCALE),
            lock_aspect: true,
            metadata: ExportMetadata::None,
            profile: ExportProfile::Srgb,
            embed_profile: true,
            bits: 0,
            resample: default_resample(),
            scale_all: Vec::new(),
        }
    }
}

/// The method a settings value saved without one reads as.
fn default_resample() -> Resample {
    Resample::Automatic
}

/// The scale of the document's own size, in percent.
const FULL_SCALE: f64 = 100.0;
/// The least and greatest quality.
const QUALITY: std::ops::RangeInclusive<u8> = 1..=100;
/// The least side of an output, in pixels.
const MIN_SIDE: f64 = 1.0;

impl ExportOptions {
    /// The options as the controls can hold them for a document of size `source`: a format the list has (the first
    /// when not), a resample method of `methods` (Automatic when listed, else the first; any method when `methods` is empty), a quality
    /// the format's scale holds (1 to 100 unless the format declares its own steps), and a size the document can take. A linked pixel width keeps its width and
    /// takes the height from this document (the last export's proportions would stretch another shape); unlinked
    /// pixels stay as asked when in range; anything out of range becomes 100 percent.
    #[must_use]
    pub fn fitted(mut self, formats: &[ExportFormat], methods: &[Resample], source: PixelSize) -> Self {
        if let Some(first) = formats.first()
            && !formats.iter().any(|format| format.id == self.format)
        {
            self.format = first.id.to_owned();
        }
        if !methods.is_empty() && !methods.contains(&self.resample) {
            self.resample = if methods.contains(&default_resample()) { default_resample() } else { methods[0] };
        }
        let steps = formats.iter().find(|format| format.id == self.format).map_or(QUALITY, ExportFormat::quality_steps);
        self.quality = self.quality.clamp(*steps.start(), *steps.end());
        // Export As offers None and Copyright and Contact Info; settings saved with the earlier EXIF or All load as
        // the second, so they never write the whole packet.
        if matches!(self.metadata, ExportMetadata::Exif | ExportMetadata::All) {
            self.metadata = ExportMetadata::Copyright;
        }
        let in_range = |side: u32| (MIN_SIDE..=MAX_DOCUMENT_SIDE).contains(&f64::from(side));
        self.size = match self.size {
            ExportSize::Pixels { width, height } if !self.lock_aspect && in_range(width) && in_range(height) => self.size,
            ExportSize::Pixels { width, .. } => match resize_from_side(source, f64::from(width), 0.0, true, true) {
                Ok((size, scale)) if (1.0..=EXPORT_MAX_SCALE).contains(&scale) => ExportSize::pixels(size.width, size.height),
                _ => ExportSize::Scale(FULL_SCALE),
            },
            ExportSize::Scale(scale) if resize_from_scale_up_to(source, scale, EXPORT_MAX_SCALE).is_ok() => ExportSize::Scale(scale),
            ExportSize::Scale(_) => ExportSize::Scale(FULL_SCALE),
        };
        self
    }

    /// The output size in pixels for a document of size `source`.
    pub fn output_size(&self, source: PixelSize) -> PixelSize {
        self.size.output(source)
    }

    /// Scale All's rows: the set ones, or one 1x row with no suffix.
    pub fn scale_rows(&self) -> Vec<ScaleRow> {
        if self.scale_all.is_empty() { vec![ScaleRow::default()] } else { self.scale_all.clone() }
    }

    /// The files an export of a document of size `source` writes: one per Scale All row, each side the output size's
    /// times the row's multiple, rounded, in 1 to the largest document side.
    pub fn outputs(&self, source: PixelSize) -> Vec<ExportOutput> {
        self.outputs_at(self.output_size(source))
    }

    /// The output size of an asset of size `asset` exported with the settings made for a source of size `source`. Scale
    /// applies to the asset as it does to the source; where it takes a side of the asset over the pixel limit (the
    /// scale was held to the source's limit, not the asset's), that side is held to the limit. A size in pixels applies as the scale it is of the source, on each
    /// side (the width's of the source width, the height's of the source height), so every asset keeps its own
    /// proportions where the source keeps its own. Each side is rounded and held to 1 to the largest document side.
    pub fn asset_output_size(&self, source: PixelSize, asset: PixelSize) -> PixelSize {
        match self.size {
            ExportSize::Scale(scale) => match resize_from_scale_up_to(asset, scale, EXPORT_MAX_SCALE) {
                Ok(size) => size,
                // The scale fits the source, not this asset: each side is held to the pixel limit, as a pixel size is.
                Err(SizeError::Pixels) => {
                    let side = |own: u32| (f64::from(own.max(1)) * scale / 100.0).round().clamp(MIN_SIDE, MAX_DOCUMENT_SIDE) as u32;
                    PixelSize::new(side(asset.width), side(asset.height))
                }
                Err(_) => asset,
            },
            ExportSize::Pixels { width, height } => {
                let side = |own: u32, made: u32, of: u32| {
                    (f64::from(own) * f64::from(made) / f64::from(of.max(1))).round().clamp(MIN_SIDE, MAX_DOCUMENT_SIDE) as u32
                };
                PixelSize::new(side(asset.width, width, source.width), side(asset.height, height, source.height))
            }
        }
    }

    /// The files an export of an asset of size `asset` writes with the settings made for a source of size `source`: as
    /// [`outputs`](Self::outputs), from the asset's [`asset_output_size`](Self::asset_output_size).
    pub fn asset_outputs(&self, source: PixelSize, asset: PixelSize) -> Vec<ExportOutput> {
        self.outputs_at(self.asset_output_size(source, asset))
    }

    /// One file per Scale All row of an export at `size`.
    fn outputs_at(&self, size: PixelSize) -> Vec<ExportOutput> {
        let side = |n: u32, factor: f64| (f64::from(n) * factor).round().clamp(1.0, MAX_DOCUMENT_SIDE) as u32;
        self.scale_rows()
            .into_iter()
            .map(|row| ExportOutput {
                size: PixelSize::new(side(size.width, row.size.factor()), side(size.height, row.size.factor())),
                suffix: row.suffix,
            })
            .collect()
    }
}

/// The file size line under the preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SizeEstimate {
    /// Scaled from an encode of the downscaled proxy: shown with "≈".
    Proxy(u64),
    /// From an encode of the full image.
    Exact(u64),
}

/// The quality and WebP mode a format takes when the user switches to it, from the app's Export preferences. Qualities
/// are on the format's [`ExportFormat::quality_steps`] (1 to 100 unless it names its own); one outside them is clamped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, crate::contract::Props)]
#[non_exhaustive]
pub struct ExportFormatDefaults {
    /// Quality when JPG is chosen.
    #[prop]
    pub jpeg_quality: u8,
    /// Quality when WebP is chosen.
    #[prop]
    pub webp_quality: u8,
    /// Lossless when WebP is chosen.
    #[prop]
    pub webp_lossless: bool,
}

impl Default for ExportFormatDefaults {
    /// Quality 85 for both, lossless WebP.
    fn default() -> Self {
        Self { jpeg_quality: 85, webp_quality: 85, webp_lossless: true }
    }
}

/// The preview and estimate the app computes for one revision of the settings. The dialog reports each revision it
/// wants in `ExportAsOutput::wanted_preview`; the app gives the answer back with `ExportAsDialog::preview` for as long
/// as it is the newest. An answer for a revision older than the one last asked for is dropped.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ExportPreview {
    /// The revision of `wanted_preview` this answers.
    pub revision: u64,
    /// What the preview pane shows: the encoded proxy, or that it is still being made or failed.
    pub state: super::PreviewState,
    /// The file size estimate for these settings; `None` until the app has one.
    pub estimate: Option<SizeEstimate>,
    /// Whether the host rendered the full output into the texture at one texel per output pixel.
    output_pixels: bool,
}

impl ExportPreview {
    /// The answer for `revision`.
    pub fn new(revision: u64, state: super::PreviewState) -> Self {
        ExportPreview { revision, state, estimate: None, output_pixels: false }
    }

    /// Marks a ready texture whose texels are the full export's pixels at the output dimensions.
    /// This enables the Actual Pixels view. An overview or a reduced proxy should use the default.
    #[must_use]
    pub fn output_pixels(mut self) -> Self {
        self.output_pixels = true;
        self
    }

    /// The same answer with the size estimate of the settings.
    #[must_use]
    pub fn estimate(mut self, estimate: SizeEstimate) -> Self {
        self.estimate = Some(estimate);
        self
    }
}

/// One asset an Export As of several assets offers, as the app describes it: the dialog reads nothing of the app's
/// document, the way it reads no pixels for the preview.
#[derive(Clone, Debug, PartialEq, crate::contract::Props)]
#[non_exhaustive]
pub struct ExportAsAsset {
    /// The app's id for the asset; the row, its estimate answers and the result carry it. Ids must be unique: a row is
    /// selected by its id, an estimate answer reaches the row of that id, and the answer names each row by its id, so
    /// two rows carrying one id cannot be told apart. The name an app passes may repeat — a layers panel holds layers
    /// of the same name — so the host makes the ids differ where its names do not.
    pub id: String,
    /// The name as the app passes it: the row's text, and the accessible name of the row and of its tick box.
    pub name: String,
    /// The asset's own size in pixels: the size the row shows and the size its settings scale.
    pub source: PixelSize,
    /// The asset has no pixels to export. Its row has no thumbnail, format, size or estimate, and selecting it says so.
    #[prop]
    pub empty: bool,
    /// The row's picture, at the size it is drawn in; `None` shows no thumbnail.
    #[prop]
    pub thumbnail: Option<SizedTexture>,
    /// The settings this row opens with.
    #[prop]
    pub options: ExportOptions,
}

impl ExportAsAsset {
    /// The asset with the app's `id` and `name`, of `source` pixels, opening with [`ExportOptions::default`], not
    /// empty and without a thumbnail.
    pub fn new(id: impl Into<String>, name: impl Into<String>, source: PixelSize) -> Self {
        ExportAsAsset { id: id.into(), name: name.into(), source, empty: false, thumbnail: None, options: ExportOptions::default() }
    }
}

/// One row of an asset list, as the dialog keeps it while it is open.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ExportAsRow {
    /// The asset the row stands for.
    pub asset: ExportAsAsset,
    /// The settings the row exports with: the dialog's settings edit the selected row's, and its row column shows them.
    pub options: ExportOptions,
    /// Whether the row takes part in the export. Space and a press on the tick box change it.
    pub ticked: bool,
}

/// One estimate of a row: the settings the app was asked to measure, and its answer.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ExportAsRowEstimate {
    /// The asset's id.
    pub id: String,
    /// The settings the dialog asked the app to measure, as it asked for no more of them.
    pub asked: ExportOptions,
    /// The app's answer for `asked`; `None` while it has given none, and when it answered that it cannot measure the
    /// row ([`answered`](Self::answered)).
    pub estimate: Option<SizeEstimate>,
    /// Whether the app has answered for `asked`, with an estimate or with none. A row waits ("…") only while this is
    /// false; an answer of none shows the row's no-estimate mark.
    pub answered: bool,
}

/// The asset list as the dialog keeps it while it is open: one row per asset, which row the settings edit, and the
/// estimates the app has been asked for.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ExportAsRows {
    /// The rows, in the order the app gave them: the order the list draws them and the order Export answers them.
    pub rows: Vec<ExportAsRow>,
    /// The selected row, counted from 0; the row whose settings the dialog's right-hand rows edit.
    pub selected: usize,
    /// The estimates asked for, oldest first. A row shows the entry asked for the settings it holds, and waits while
    /// that entry has no answer.
    pub estimates: Vec<ExportAsRowEstimate>,
}

impl ExportAsRows {
    /// One row per asset: each opens with the settings the asset carries and ticked unless the asset is empty, and the
    /// first row is selected.
    pub fn new(assets: impl IntoIterator<Item = ExportAsAsset>) -> Self {
        ExportAsRows {
            rows: assets.into_iter().map(|asset| ExportAsRow { ticked: !asset.empty, options: asset.options.clone(), asset }).collect(),
            selected: 0,
            estimates: Vec::new(),
        }
    }

    /// The rows Export writes, in the list's order.
    pub fn ticked(&self) -> impl Iterator<Item = &ExportAsRow> {
        self.rows.iter().filter(|row| row.ticked)
    }
}

/// One row an asset-list Export As answers with: the asset, the settings confirmed for it, and what it writes.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ExportAsRowResult {
    /// The asset's id, as the app gave it.
    pub id: String,
    /// The settings the user confirmed for this row.
    pub options: ExportOptions,
    /// The row's output size in pixels, from the asset's own size.
    pub size: PixelSize,
    /// The files this row writes ([`ExportOptions::outputs`]): one per Scale All row.
    pub outputs: Vec<ExportOutput>,
}

/// What Export As answers with at Export: the options, the chosen path and the output size.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ExportAsResult {
    /// The settings the user confirmed. With an asset list these are the selected row's; the rows carry each row's.
    pub options: ExportOptions,
    /// The file the user chose to write; the folder when the export writes more than one file.
    pub path: PathBuf,
    /// The output size in pixels. With a row list ([`ExportAsRows`]) this is the selected row's, measured from that
    /// row's own asset. With ticked `assets` ([`ExportAsDialog::assets`]) it describes the document, not a file to
    /// write: each asset has its own `size`. The document's size otherwise.
    pub size: PixelSize,
    /// The files to write ([`ExportOptions::outputs`]), measured the way [`size`](Self::size) is. With more than one,
    /// `path` is the folder the user chose and the app names each file `<name><suffix>.<extension>`. With ticked
    /// `assets` these are the document's files, not to be written: write each asset's own `outputs`.
    pub outputs: Vec<ExportOutput>,
    /// The rows to write when the dialog was opened with a row list ([`ExportAsRows`]): the ticked rows, in the
    /// list's order, each with its own settings. Empty when the dialog was opened over one file, as
    /// [`files`](as_dialog::ExportAsDialog::files) counts it.
    pub rows: Vec<ExportAsRowResult>,
    /// The ticked assets of a dialog with an asset list ([`ExportAsDialog::assets`]), in the list's order, each with its
    /// own output size and files; empty without a list. With more than one file in all (more than one asset, or
    /// more than one file for an asset), `path` is the folder the user chose; the dialog asks for one only where the
    /// app can write one (`folder_export`).
    pub assets: Vec<ExportAssetOutput>,
    remember: Option<(SaveKey, ExportOptions)>,
}

impl ExportAsResult {
    /// Stores the settings of a dialog built with [`ExportAsDialog::remember`] for the next open. The app calls it
    /// after its export succeeds, so a failed export leaves the previous settings; without a key it does nothing.
    pub fn remember(&self, ctx: &egui::Context) {
        if let Some((key, options)) = &self.remember {
            crate::runtime::memory::set_saved_value::<Option<ExportOptions>>(ctx, key, Some(options.clone()));
        }
    }
}

/// The numbering of the settings an app computes something for (a preview, a size estimate): a new revision for each
/// change of the settings, reported once, and the rule that decides whether an answer is still wanted.
#[derive(Clone)]
struct Revisions<T> {
    /// The newest revision of the settings.
    revision: u64,
    /// The settings `revision` numbers.
    requested: Option<T>,
    /// The newest revision reported by [`request`](Revisions::request).
    taken: u64,
}

impl<T> Default for Revisions<T> {
    fn default() -> Self {
        Revisions { revision: 0, requested: None, taken: 0 }
    }
}

impl<T: Clone + PartialEq> Revisions<T> {
    /// Numbers the settings anew when they differ from the ones the newest revision stands for, and returns the request
    /// when the revision was not reported yet.
    fn request(&mut self, settings: &T) -> Option<PreviewRequest<T>> {
        if self.requested.as_ref() != Some(settings) {
            self.revision += 1;
            self.requested = Some(settings.clone());
        }
        (self.revision != self.taken).then(|| {
            self.taken = self.revision;
            PreviewRequest::new(self.revision, settings.clone())
        })
    }

    /// Forgets the settings the newest revision stands for, so the next [`request`](Revisions::request) numbers them
    /// anew even when they are equal: what the settings are applied to changed, not the settings.
    fn renew(&mut self) {
        self.requested = None;
    }

    /// Whether an answer for `revision` is not older than the newest one reported.
    fn adopts(&self, revision: u64) -> bool {
        revision >= self.taken
    }
}

/// The file name a save dialog suggests for `name`: each control character and each character a file name can't hold
/// (`< > : " / \ | ? *`) turned into `_`, at most 80 characters; spaces and dots at the ends stay as the name holds
/// them. `fallback` for a name of nothing but whitespace and dots.
pub(crate) fn export_file_name(name: &str, fallback: &str) -> String {
    let name: String = name.chars().take(MAX_NAME_CHARS).map(|c| if c.is_control() || RESERVED.contains(c) { '_' } else { c }).collect();
    if name.chars().all(|c| c.is_whitespace() || c == '.') { fallback.to_owned() } else { name }
}

const MAX_NAME_CHARS: usize = 80;
const RESERVED: &str = "<>:\"/\\|?*";

/// The words for a size error.
pub(crate) fn size_error_label(words: &ExportWords, error: SizeError) -> Label {
    match error {
        SizeError::Scale => words.scale_range.clone(),
        _ => words.pixel_range.clone(),
    }
}

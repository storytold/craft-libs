//! Save Images: the options RAW Develop's Save Options window edits and an app's writer reads, and the rules both
//! sides share: the file names of a list, the size a picture is fitted to and the begin number after a save.
//!
//! The options serialize with camelCase names, so an app's command takes the same object its automation sends and
//! the window remembers. Unknown fields are refused, so a request is never answered as done for an option that was not
//! read. The file names come from [`craft_naming`]: up to four parts, one serial counter across the list.
//!
//! A format's own options are read by some writers only; so far TIFF has one, its compression. The app names the
//! formats whose own options its writer reads, to the window and to [`SaveImagesOptions::problem_for`]; options that
//! set the own option of any other format are refused, as an unknown field is. JPEG's options are not part of this:
//! the window shows them for every app.

use serde::{Deserialize, Serialize};

pub use craft_naming::{DateOrder, MAX_SERIAL_DIGITS, NameCase, NameInput, NamePart};

/// How many name parts the File Naming rows hold.
pub const NAME_PARTS: usize = 4;

/// The JPEG quality scale's top: 0 to 12, as the reference application's.
pub const MAX_QUALITY: u8 = 12;

/// The file format the photos are saved in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SaveFormat {
    /// Digital Negative.
    Dng,
    /// JPEG.
    #[default]
    Jpeg,
    /// JPEG XL.
    JpegXl,
    /// AVIF.
    Avif,
    /// OpenEXR.
    OpenExr,
    /// TIFF.
    Tiff,
    /// The layered document format.
    Psd,
    /// PNG.
    Png,
}

impl SaveFormat {
    /// Every format, in the order the Format list shows them.
    pub const ALL: [SaveFormat; 8] = [
        SaveFormat::Dng,
        SaveFormat::Jpeg,
        SaveFormat::JpegXl,
        SaveFormat::Avif,
        SaveFormat::OpenExr,
        SaveFormat::Tiff,
        SaveFormat::Psd,
        SaveFormat::Png,
    ];

    /// The file extension, lower case and without its dot.
    pub fn extension(self) -> &'static str {
        match self {
            SaveFormat::Dng => "dng",
            SaveFormat::Jpeg => "jpg",
            SaveFormat::JpegXl => "jxl",
            SaveFormat::Avif => "avif",
            SaveFormat::OpenExr => "exr",
            SaveFormat::Tiff => "tif",
            SaveFormat::Psd => "psd",
            SaveFormat::Png => "png",
        }
    }

    /// The name the automation uses for it (its serde name).
    pub fn id(self) -> &'static str {
        match self {
            SaveFormat::Dng => "dng",
            SaveFormat::Jpeg => "jpeg",
            SaveFormat::JpegXl => "jpegXl",
            SaveFormat::Avif => "avif",
            SaveFormat::OpenExr => "openExr",
            SaveFormat::Tiff => "tiff",
            SaveFormat::Psd => "psd",
            SaveFormat::Png => "png",
        }
    }

    /// Whether the format holds only 8 bits per channel.
    pub fn eight_bit_only(self) -> bool {
        matches!(self, SaveFormat::Jpeg)
    }
}

/// Where the files go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SaveDestination {
    /// The folder each original is in.
    #[default]
    SameLocation,
    /// The folder of [`SaveImagesOptions::folder`].
    NewLocation,
}

/// The case of the file extension.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtensionCase {
    /// `.jpg`.
    #[default]
    Lower,
    /// `.JPG`.
    Upper,
}

/// Which metadata a JPEG keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SaveMetadata {
    /// The copyright only.
    CopyrightOnly,
    /// The copyright and the contact details.
    CopyrightAndContact,
    /// Everything but the develop settings.
    AllExceptDevelopSettings,
    /// Everything but the camera data and the develop settings.
    AllExceptCameraAndDevelop,
    /// Everything.
    #[default]
    All,
}

impl SaveMetadata {
    /// Every choice, in the list's order.
    pub const ALL: [SaveMetadata; 5] = [
        SaveMetadata::CopyrightOnly,
        SaveMetadata::CopyrightAndContact,
        SaveMetadata::AllExceptDevelopSettings,
        SaveMetadata::AllExceptCameraAndDevelop,
        SaveMetadata::All,
    ];
}

/// The colour space the photos are converted to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SaveSpace {
    /// sRGB.
    #[default]
    Srgb,
    /// Adobe RGB (1998) compatible.
    AdobeRgb,
    /// ProPhoto RGB.
    ProPhoto,
    /// Display P3.
    DisplayP3,
}

impl SaveSpace {
    /// Every space, in the list's order.
    pub const ALL: [SaveSpace; 4] = [SaveSpace::AdobeRgb, SaveSpace::DisplayP3, SaveSpace::ProPhoto, SaveSpace::Srgb];
}

/// Bits per channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SaveDepth {
    /// 8 bits per channel.
    #[default]
    Bits8,
    /// 16 bits per channel.
    Bits16,
}

/// The rendering intent of the colour conversion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SaveIntent {
    /// Perceptual.
    #[default]
    Perceptual,
    /// Relative colorimetric.
    Relative,
    /// Saturation.
    Saturation,
    /// Absolute colorimetric.
    Absolute,
}

impl SaveIntent {
    /// Every intent, in the list's order.
    pub const ALL: [SaveIntent; 4] = [SaveIntent::Perceptual, SaveIntent::Relative, SaveIntent::Saturation, SaveIntent::Absolute];
}

/// What Resize to Fit fits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SaveFit {
    /// Inside a box of [`width`](SaveImagesOptions::width) by [`height`](SaveImagesOptions::height).
    #[default]
    WidthHeight,
    /// The long side inside the larger of width and height, the short side inside the smaller, whichever way the
    /// photo is turned.
    Dimensions,
    /// The long side at [`side`](SaveImagesOptions::side).
    LongSide,
    /// The short side at [`side`](SaveImagesOptions::side).
    ShortSide,
    /// About [`megapixels`](SaveImagesOptions::megapixels) million pixels.
    Megapixels,
    /// [`percent`](SaveImagesOptions::percent) of the size.
    Percentage,
}

impl SaveFit {
    /// Every choice, in the list's order.
    pub const ALL: [SaveFit; 6] =
        [SaveFit::WidthHeight, SaveFit::Dimensions, SaveFit::LongSide, SaveFit::ShortSide, SaveFit::Megapixels, SaveFit::Percentage];
}

/// The output the sharpening is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SharpenFor {
    /// A screen.
    #[default]
    Screen,
    /// Matte paper.
    MattePaper,
    /// Glossy paper.
    GlossyPaper,
}

/// How strong the output sharpening is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SharpenAmount {
    /// Low.
    Low,
    /// Standard.
    #[default]
    Standard,
    /// High.
    High,
}

/// The preset the options came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SavePreset {
    /// The user's own options.
    #[default]
    Custom,
    /// The built-in Save as DNG.
    SaveAsDng,
    /// The built-in Save as JPEG.
    SaveAsJpeg,
}

/// The band of the JPEG quality scale a quality falls in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QualityBand {
    /// 0 to 4.
    Low,
    /// 5 to 7.
    Medium,
    /// 8 and 9.
    High,
    /// 10 to 12.
    Maximum,
}

impl QualityBand {
    /// Every band, low to high.
    pub const ALL: [QualityBand; 4] = [QualityBand::Low, QualityBand::Medium, QualityBand::High, QualityBand::Maximum];

    /// The band `quality` falls in.
    pub fn of(quality: u8) -> QualityBand {
        match quality {
            0..=4 => QualityBand::Low,
            5..=7 => QualityBand::Medium,
            8 | 9 => QualityBand::High,
            _ => QualityBand::Maximum,
        }
    }

    /// The quality a pick of the band sets: its top.
    pub fn quality(self) -> u8 {
        match self {
            QualityBand::Low => 4,
            QualityBand::Medium => 7,
            QualityBand::High => 9,
            QualityBand::Maximum => MAX_QUALITY,
        }
    }
}

/// How a TIFF's pixel data is compressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum TiffCompression {
    /// No compression.
    #[default]
    None,
    /// LZW.
    Lzw,
    /// ZIP (Deflate).
    Zip,
}

/// What Save Images writes: the Save Options window's settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SaveImagesOptions {
    /// The preset the options came from; any other edit makes them Custom.
    pub preset: SavePreset,
    /// Where the files go.
    pub destination: SaveDestination,
    /// The folder of Save in New Location.
    pub folder: String,
    /// The File Naming rows: up to [`NAME_PARTS`] parts, `None` for an empty row.
    pub parts: Vec<Option<NamePart>>,
    /// Begin Numbering: the first file's serial number.
    pub begin: u32,
    /// The case of the file extension.
    pub extension: ExtensionCase,
    /// The file format.
    pub format: SaveFormat,
    /// JPEG: the metadata kept.
    pub metadata: SaveMetadata,
    /// JPEG: Remove Location Info.
    pub remove_location: bool,
    /// JPEG: 0 to [`MAX_QUALITY`].
    pub quality: u8,
    /// JPEG: Limit File Size To.
    pub limit_size: bool,
    /// JPEG: the limit, in kilobytes.
    pub limit_kb: u32,
    /// Color Space: the space converted to.
    pub space: SaveSpace,
    /// Color Space: the bits per channel.
    pub depth: SaveDepth,
    /// Color Space: the rendering intent.
    pub intent: SaveIntent,
    /// Image Sizing: Resize to Fit.
    pub resize: bool,
    /// What Resize to Fit fits.
    pub fit: SaveFit,
    /// Width & Height and Dimensions: the box's width, in pixels.
    pub width: u32,
    /// Width & Height and Dimensions: the box's height, in pixels.
    pub height: u32,
    /// Long Side and Short Side, in pixels.
    pub side: u32,
    /// Megapixels: millions of pixels.
    pub megapixels: f64,
    /// Percentage: percent of the size.
    pub percent: f64,
    /// Don't Enlarge: a photo smaller than the fit keeps its size.
    pub dont_enlarge: bool,
    /// Pixels per inch.
    pub resolution: u32,
    /// Output Sharpening: Sharpen For.
    pub sharpen: bool,
    /// The output the sharpening is for.
    pub sharpen_for: SharpenFor,
    /// How strong the sharpening is.
    pub amount: SharpenAmount,
    /// TIFF: how the pixel data is compressed.
    pub tiff_compression: TiffCompression,
}

impl Default for SaveImagesOptions {
    fn default() -> Self {
        SaveImagesOptions {
            preset: SavePreset::Custom,
            destination: SaveDestination::SameLocation,
            folder: String::new(),
            parts: vec![Some(NamePart::Name(NameCase::AsIs)), None, None, None],
            begin: 1,
            extension: ExtensionCase::Lower,
            format: SaveFormat::Jpeg,
            metadata: SaveMetadata::All,
            remove_location: false,
            quality: 8,
            limit_size: false,
            limit_kb: 500,
            space: SaveSpace::Srgb,
            depth: SaveDepth::Bits8,
            intent: SaveIntent::Perceptual,
            resize: false,
            fit: SaveFit::WidthHeight,
            width: 2000,
            height: 2000,
            side: 2000,
            megapixels: 12.0,
            percent: 100.0,
            dont_enlarge: true,
            resolution: 300,
            sharpen: false,
            sharpen_for: SharpenFor::Screen,
            amount: SharpenAmount::Standard,
            // Measured in the reference application (photocraft#28753): no compression.
            tiff_compression: TiffCompression::None,
        }
    }
}

impl SaveImagesOptions {
    /// `self` with the built-in `preset` applied: Save as DNG and Save as JPEG set the format (JPEG at quality 10, as
    /// the band Maximum starts); Custom changes nothing but the name. Destination and naming stay.
    #[must_use]
    pub fn with_preset(mut self, preset: SavePreset) -> Self {
        self.preset = preset;
        match preset {
            SavePreset::SaveAsDng => self.format = SaveFormat::Dng,
            SavePreset::SaveAsJpeg => {
                self.format = SaveFormat::Jpeg;
                self.quality = 10;
                self.depth = SaveDepth::Bits8;
            }
            SavePreset::Custom => {}
        }
        self
    }

    /// The name parts that are set, in row order: an empty row and empty typed text add nothing.
    pub fn name_parts(&self) -> Vec<NamePart> {
        self.parts.iter().take(NAME_PARTS).flatten().filter(|part| !matches!(part, NamePart::Text(text) if text.is_empty())).cloned().collect()
    }

    /// The file extension with its case, without the dot.
    pub fn extension_text(&self) -> String {
        let ext = self.format.extension();
        match self.extension {
            ExtensionCase::Lower => ext.to_owned(),
            ExtensionCase::Upper => ext.to_ascii_uppercase(),
        }
    }

    /// The file names of `inputs`, saved in their order: one serial counter from [`begin`](Self::begin).
    pub fn names(&self, inputs: &[NameInput]) -> Vec<String> {
        craft_naming::names_from_parts(&self.name_parts(), inputs, self.begin, &self.extension_text())
    }

    /// The file name of the `index`th file (from 0) of a save: its serial number is Begin Numbering plus `index`. The
    /// same as [`names`](Self::names) gives that file, for a writer that learns each file's date as it goes.
    pub fn name_at(&self, input: &NameInput, index: usize) -> String {
        let serial = self.begin.saturating_add(u32::try_from(index).unwrap_or(u32::MAX));
        craft_naming::name_from_parts(&self.name_parts(), input, serial, index, &self.extension_text())
    }

    /// The Example line: the name the first file gets.
    pub fn example(&self, first: &NameInput) -> String {
        craft_naming::example_name(&self.name_parts(), first, self.begin, &self.extension_text())
    }

    /// Whether a name part counts serial numbers, so Begin Numbering applies.
    pub fn numbers(&self) -> bool {
        craft_naming::serial_width(&self.name_parts()).is_some()
    }

    /// Begin Numbering as the field shows it, padded to the serial's width (`7` → `007`); `None` without a serial
    /// number part.
    pub fn begin_text(&self) -> Option<String> {
        craft_naming::begin_number_text(&self.name_parts(), self.begin)
    }

    /// The options after `saved` files were saved with them: Begin Numbering moves on past the last number used.
    #[must_use]
    pub fn after_save(&self, saved: usize) -> Self {
        let mut next = self.clone();
        if self.numbers() {
            next.begin = craft_naming::next_begin_number(self.begin, saved);
        }
        next
    }

    /// The bits per channel the file gets: 8 for a format that holds no more.
    pub fn bits(&self) -> SaveDepth {
        if self.format.eight_bit_only() { SaveDepth::Bits8 } else { self.depth }
    }

    /// The size a picture of `width` by `height` pixels is saved at: unchanged without Resize to Fit, else fitted as
    /// [`fit`](Self::fit) says, keeping its proportions, never larger with Don't Enlarge, at least one pixel a side.
    pub fn fitted(&self, width: u32, height: u32) -> (u32, u32) {
        if !self.resize || width == 0 || height == 0 {
            return (width, height);
        }
        let (w, h) = (f64::from(width), f64::from(height));
        let (long, short) = (w.max(h), w.min(h));
        let positive = |v: f64| if v.is_finite() && v > 0.0 { v } else { 1.0 };
        let box_w = positive(f64::from(self.width));
        let box_h = positive(f64::from(self.height));
        let side = positive(f64::from(self.side));
        let scale = match self.fit {
            SaveFit::WidthHeight => (box_w / w).min(box_h / h),
            SaveFit::Dimensions => (box_w.max(box_h) / long).min(box_w.min(box_h) / short),
            SaveFit::LongSide => side / long,
            SaveFit::ShortSide => side / short,
            SaveFit::Megapixels => (positive(self.megapixels) * 1.0e6 / (w * h)).sqrt(),
            SaveFit::Percentage => positive(self.percent) / 100.0,
        };
        let scale = if self.dont_enlarge { scale.min(1.0) } else { scale };
        let size = |v: f64| (v * scale).round().clamp(1.0, f64::from(u32::MAX)) as u32;
        (size(w), size(h))
    }

    /// Why the options can't be saved with, or `None`: Save in New Location needs a folder, the quality and the sizes
    /// must be in range, and the TIFF compression must be none. This is the check of a writer that does not read the
    /// compression; one that does asks [`problem_for`](Self::problem_for).
    pub fn problem(&self) -> Option<String> {
        self.problem_for(&[])
    }

    /// [`problem`](Self::problem) for a writer that reads the own options of `formats`. So far TIFF has one,
    /// [`tiff_compression`](Self::tiff_compression): unless TIFF is among `formats` it must be none, so a save is
    /// never answered as done for an option that was not read. JPEG's options are not part of this check.
    pub fn problem_for(&self, formats: &[SaveFormat]) -> Option<String> {
        if self.destination == SaveDestination::NewLocation && self.folder.trim().is_empty() {
            return Some("Save in New Location needs a folder".to_owned());
        }
        if self.quality > MAX_QUALITY {
            return Some(format!("the quality must be 0 to {MAX_QUALITY}"));
        }
        if self.parts.len() > NAME_PARTS {
            return Some(format!("the file name takes at most {NAME_PARTS} parts"));
        }
        if self.resize {
            let bad = match self.fit {
                SaveFit::WidthHeight | SaveFit::Dimensions => self.width == 0 || self.height == 0,
                SaveFit::LongSide | SaveFit::ShortSide => self.side == 0,
                SaveFit::Megapixels => !(self.megapixels.is_finite() && self.megapixels > 0.0),
                SaveFit::Percentage => !(self.percent.is_finite() && self.percent > 0.0),
            };
            if bad {
                return Some("Resize to Fit needs a size above zero".to_owned());
            }
        }
        if self.limit_size && self.limit_kb == 0 {
            return Some("Limit File Size needs a size above zero".to_owned());
        }
        if self.resolution == 0 {
            return Some("the resolution must be above zero".to_owned());
        }
        self.unread_options(formats)
    }

    /// The last refusal of [`problem_for`](Self::problem_for) alone: the TIFF compression is set, and the writer, which
    /// reads the own options of `formats`, does not read TIFF's.
    pub(crate) fn unread_options(&self, formats: &[SaveFormat]) -> Option<String> {
        if self.tiff_compression != TiffCompression::None && !formats.contains(&SaveFormat::Tiff) {
            return Some("the TIFF compression is not read by this writer yet: leave tiffCompression at none".to_owned());
        }
        None
    }

    /// `self` as a writer that reads the own options of `formats` can be given it: the TIFF compression is none again
    /// unless it reads TIFF's. For options kept from a writer that read more.
    #[cfg(feature = "ui")]
    #[must_use]
    pub(crate) fn without_unread_options(mut self, formats: &[SaveFormat]) -> Self {
        if !formats.contains(&SaveFormat::Tiff) {
            self.tiff_compression = TiffCompression::None;
        }
        self
    }
}

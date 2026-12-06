//! [`PsdBuilder`]: construct PSD/PSB files from pixel buffers.
//!
//! The builder never composites. Supply the merged image with
//! [`PsdBuilder::composite`]; otherwise a white placeholder is written and
//! resource 1057 records `has_real_merged_data = false`.

use crate::blend::BlendMode;
use crate::compression::Compression;
use crate::error::{PsdError, Result};
use crate::file::{GlobalLayerMask, LayerInfoPlacement, PsdFile};
use crate::header::{ColorMode, Header, Version};
use crate::image_data::ImageData;
use crate::io::encode_legacy_name;
use crate::layer::{BlendingRanges, ChannelData, LayerFlags, LayerInfo, LayerMask, LayerRecord, MaskData, Rect};
use crate::resources::{ImageResource, ResolutionInfo, ids, version_info_resource};
use crate::tagged::{SectionType, TaggedBlock};

/// Interleaved pixel data with alpha. CMYK values are *ink amounts*
/// (0 = no ink); the builder stores them inverted as Photoshop does.
#[derive(Debug, Clone, PartialEq)]
pub enum PixelData {
    /// RGBA, 8-bit.
    Rgba8(Vec<u8>),
    /// RGBA, 16-bit.
    Rgba16(Vec<u16>),
    /// Gray + alpha, 8-bit.
    GrayA8(Vec<u8>),
    /// Gray + alpha, 16-bit.
    GrayA16(Vec<u16>),
    /// CMYK ink + alpha, 8-bit.
    Cmyka8(Vec<u8>),
    /// CMYK ink + alpha, 16-bit.
    Cmyka16(Vec<u16>),
    /// One pixel (a one-pixel buffer of another variant) over the whole layer.
    /// Only RLE repeats one packed row without building the plane. Raw and ZIP build
    /// the whole plane and reject planes larger than `MAX_DECODED_BYTES`.
    /// Layers only: [`PsdBuilder::composite`] refuses it at build time.
    Solid(Box<PixelData>),
}

impl PixelData {
    fn mode_depth(&self) -> (ColorMode, u16) {
        match self {
            PixelData::Solid(p) => p.mode_depth(),
            PixelData::Rgba8(_) => (ColorMode::Rgb, 8),
            PixelData::Rgba16(_) => (ColorMode::Rgb, 16),
            PixelData::GrayA8(_) => (ColorMode::Grayscale, 8),
            PixelData::GrayA16(_) => (ColorMode::Grayscale, 16),
            PixelData::Cmyka8(_) => (ColorMode::Cmyk, 8),
            PixelData::Cmyka16(_) => (ColorMode::Cmyk, 16),
        }
    }
    /// Samples per pixel including alpha.
    fn spp(&self) -> usize {
        match self.mode_depth().0 {
            ColorMode::Rgb => 4,
            ColorMode::Grayscale => 2,
            _ => 5,
        }
    }
    fn len(&self) -> usize {
        match self {
            PixelData::Rgba8(v) | PixelData::GrayA8(v) | PixelData::Cmyka8(v) => v.len(),
            PixelData::Rgba16(v) | PixelData::GrayA16(v) | PixelData::Cmyka16(v) => v.len(),
            PixelData::Solid(p) => p.len(),
        }
    }
    /// Planar big-endian plane for interleaved component `c`, as stored
    /// (CMYK inverted).
    fn plane(&self, c: usize, n: usize) -> Vec<u8> {
        let spp = self.spp();
        let invert = self.mode_depth().0 == ColorMode::Cmyk && c < 4;
        match self {
            PixelData::Rgba8(v) | PixelData::GrayA8(v) | PixelData::Cmyka8(v) => {
                (0..n).map(|i| if invert { 255 - v[i * spp + c] } else { v[i * spp + c] }).collect()
            }
            PixelData::Rgba16(v) | PixelData::GrayA16(v) | PixelData::Cmyka16(v) => (0..n)
                .flat_map(|i| {
                    let s = v[i * spp + c];
                    (if invert { 65535 - s } else { s }).to_be_bytes()
                })
                .collect(),
            PixelData::Solid(p) => p.plane(c, 1).repeat(n),
        }
    }
    fn alpha_is_opaque(&self, n: usize) -> bool {
        let spp = self.spp();
        match self {
            PixelData::Solid(p) => p.alpha_is_opaque(1),
            PixelData::Rgba8(v) | PixelData::GrayA8(v) | PixelData::Cmyka8(v) => (0..n).all(|i| v[i * spp + spp - 1] == 255),
            PixelData::Rgba16(v) | PixelData::GrayA16(v) | PixelData::Cmyka16(v) => (0..n).all(|i| v[i * spp + spp - 1] == 65535),
        }
    }

    /// `keep_hidden`: a fully transparent pixel keeps its color (an alpha plane is stored with
    /// it); otherwise it is white.
    fn composite_plane(&self, c: usize, n: usize, keep_hidden: bool) -> Vec<u8> {
        // Photoshop stores transparent composites against white; layer channels stay straight.
        // The matte works on the stored samples: white is the maximum, which in CMYK (stored
        // inverted) is no ink, so the inks are drawn on white paper at their coverage.
        let spp = self.spp();
        if c + 1 >= spp {
            return self.plane(c, n);
        }
        let invert = self.mode_depth().0 == ColorMode::Cmyk;
        match self {
            Self::Rgba8(v) | Self::GrayA8(v) | Self::Cmyka8(v) => v
                .chunks_exact(spp)
                .take(n)
                .map(|p| {
                    let s = if invert { 255 - p[c] } else { p[c] };
                    let (color, alpha) = (u32::from(s), u32::from(p[spp - 1]));
                    if alpha == 0 && keep_hidden { s } else { ((color * alpha + 127) / 255 + 255 - alpha) as u8 }
                })
                .collect(),
            Self::Rgba16(v) | Self::GrayA16(v) | Self::Cmyka16(v) => v
                .chunks_exact(spp)
                .take(n)
                .flat_map(|p| {
                    let s = if invert { 65535 - p[c] } else { p[c] };
                    let (color, alpha) = (u32::from(s), u32::from(p[spp - 1]));
                    let value = if alpha == 0 && keep_hidden { s } else { ((color * alpha + 32767) / 65535 + 65535 - alpha) as u16 };
                    value.to_be_bytes()
                })
                .collect(),
            Self::Solid(p) => p.composite_plane(c, 1, keep_hidden).repeat(n),
        }
    }
}

/// A layer mask given as 8-bit samples.
#[derive(Debug, Clone, PartialEq)]
pub struct MaskSpec {
    /// Mask rectangle in document coordinates.
    pub rect: Rect,
    /// `rect.width × rect.height` samples (0 = hidden, 255 = shown).
    pub data: Vec<u8>,
    /// Value outside the rectangle.
    pub default_color: u8,
    /// Mask disabled.
    pub disabled: bool,
}

/// A raster layer.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerSpec {
    /// Name (written both as legacy Pascal name and `luni`, cut to at most 255 UTF-16 code
    /// units on a character boundary).
    pub name: String,
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Pixels (must match the builder's color mode and depth).
    pub pixels: PixelData,
    /// Blend mode.
    pub blend_mode: BlendMode,
    /// Opacity 0..=255.
    pub opacity: u8,
    /// Fill opacity (`iOpa`), if not 255.
    pub fill_opacity: Option<u8>,
    /// Visible.
    pub visible: bool,
    /// Clipped to the layer below.
    pub clipping: bool,
    /// Optional user mask.
    pub mask: Option<MaskSpec>,
    /// Additional blocks appended verbatim.
    pub extra_blocks: Vec<TaggedBlock>,
}

impl LayerSpec {
    /// A visible normal layer at full opacity.
    pub fn new(name: impl Into<String>, left: i32, top: i32, width: u32, height: u32, pixels: PixelData) -> Self {
        LayerSpec {
            name: name.into(),
            left,
            top,
            width,
            height,
            pixels,
            blend_mode: BlendMode::Normal,
            opacity: 255,
            fill_opacity: None,
            visible: true,
            clipping: false,
            mask: None,
            extra_blocks: Vec::new(),
        }
    }
}

/// A group (folder).
#[derive(Debug, Clone, PartialEq)]
pub struct GroupSpec {
    /// Name.
    pub name: String,
    /// Blend mode (default pass-through).
    pub blend_mode: BlendMode,
    /// Opacity.
    pub opacity: u8,
    /// Visible.
    pub visible: bool,
    /// Open (expanded) in the layers panel.
    pub open: bool,
}

impl GroupSpec {
    /// A visible, open, pass-through group.
    pub fn new(name: impl Into<String>) -> Self {
        GroupSpec { name: name.into(), blend_mode: BlendMode::PassThrough, opacity: 255, visible: true, open: true }
    }
}

/// `name` cut to at most 255 UTF-16 code units, the longest name a layer can hold, before the
/// character that would pass the limit (never inside a surrogate pair).
fn layer_name(name: &str) -> &str {
    let mut units = 0;
    for (at, c) in name.char_indices() {
        units += c.len_utf16();
        if units > 255 {
            return &name[..at];
        }
    }
    name
}

/// Whether `dpi` is a resolution the 16.16 fixed-point fields store as more than zero.
fn storable_resolution(dpi: f64) -> bool {
    let fixed = (dpi * 65536.0).round();
    fixed.is_finite() && fixed >= 1.0 && fixed <= f64::from(u32::MAX)
}

/// The flags of a group's divider records: their channels hold no pixels that affect the document.
fn divider_flags() -> LayerFlags {
    let mut flags = LayerFlags(0);
    flags.set_pixel_data_irrelevant(true);
    flags
}

#[derive(Debug, Clone)]
enum Entry {
    Layer(LayerSpec),
    GroupStart,
    GroupEnd(GroupSpec),
}

/// Builds [`PsdFile`]s. Layers are pushed bottom-to-top.
#[derive(Debug, Clone)]
pub struct PsdBuilder {
    width: u32,
    height: u32,
    color_mode: ColorMode,
    depth: u16,
    version: Version,
    compression: Compression,
    entries: Vec<Entry>,
    open_groups: Vec<GroupSpec>,
    composite: Option<PixelData>,
    resources: Vec<ImageResource>,
    /// The first resolution [`Self::resolution`] was given that a file can't hold.
    bad_resolution: Option<f64>,
}

impl PsdBuilder {
    /// An 8-bit RGB PSD using RLE compression.
    pub fn new(width: u32, height: u32) -> Self {
        PsdBuilder {
            width,
            height,
            color_mode: ColorMode::Rgb,
            depth: 8,
            version: Version::Psd,
            compression: Compression::Rle,
            entries: Vec::new(),
            open_groups: Vec::new(),
            composite: None,
            resources: Vec::new(),
            bad_resolution: None,
        }
    }
    /// Sets the color mode (RGB, Grayscale or CMYK).
    pub fn color_mode(mut self, mode: ColorMode) -> Self {
        self.color_mode = mode;
        self
    }
    /// Sets the depth (8 or 16).
    pub fn depth(mut self, depth: u16) -> Self {
        self.depth = depth;
        self
    }
    /// Sets PSD or PSB.
    pub fn version(mut self, v: Version) -> Self {
        self.version = v;
        self
    }
    /// Sets the compression used for all channels and the merged image.
    pub fn compression(mut self, c: Compression) -> Self {
        self.compression = c;
        self
    }
    /// Adds a resolution resource. [`Self::build`] returns an error when `dpi` is not finite, or
    /// is outside what the format's 16.16 fixed-point fields store as more than zero.
    pub fn resolution(mut self, dpi: f64) -> Self {
        if !storable_resolution(dpi) {
            self.bad_resolution.get_or_insert(dpi);
            return self;
        }
        self.resources.push(ImageResource::new(ids::RESOLUTION_INFO, ResolutionInfo::from_dpi(dpi).to_bytes()));
        self
    }
    /// Adds an ICC profile resource.
    pub fn icc_profile(mut self, icc: Vec<u8>) -> Self {
        self.resources.push(ImageResource::new(ids::ICC_PROFILE, icc));
        self
    }
    /// Adds an arbitrary image resource.
    pub fn resource(mut self, r: ImageResource) -> Self {
        self.resources.push(r);
        self
    }
    /// Pushes a layer above the previous one.
    pub fn push_layer(&mut self, spec: LayerSpec) -> &mut Self {
        self.entries.push(Entry::Layer(spec));
        self
    }
    /// Opens a group; subsequent layers go inside until [`Self::end_group`].
    pub fn begin_group(&mut self, spec: GroupSpec) -> &mut Self {
        self.entries.push(Entry::GroupStart);
        self.open_groups.push(spec);
        self
    }
    /// Closes the innermost open group.
    pub fn end_group(&mut self) -> Result<&mut Self> {
        let g = self.open_groups.pop().ok_or_else(|| PsdError::invalid("end_group without begin_group"))?;
        self.entries.push(Entry::GroupEnd(g));
        Ok(self)
    }
    /// Supplies the merged composite (straight samples, same format as layers, full canvas).
    /// A transparent composite is stored against white, quantized at the document depth, as
    /// Photoshop stores it: RGB and gray over white, CMYK inks at their coverage on white paper.
    /// [`PsdFile::composite_rgba8`] and [`PsdFile::composite_f32`] remove the matte again. A file
    /// without layers stores no alpha plane: its composite is the colors on white.
    pub fn composite(&mut self, pixels: PixelData) -> &mut Self {
        self.composite = Some(pixels);
        self
    }

    fn color_channels(&self) -> Result<usize> {
        match self.color_mode {
            ColorMode::Rgb => Ok(3),
            ColorMode::Grayscale => Ok(1),
            ColorMode::Cmyk => Ok(4),
            m => Err(PsdError::Unsupported(format!("builder color mode {m:?}"))),
        }
    }

    fn check_pixels(&self, p: &PixelData, n: usize) -> Result<()> {
        // Before `mode_depth`, which unwraps a solid fill.
        if let PixelData::Solid(one) = p
            && matches!(**one, PixelData::Solid(_))
        {
            return Err(PsdError::invalid("a solid fill holds one pixel"));
        }
        if p.mode_depth() != (self.color_mode, self.depth) {
            return Err(PsdError::invalid(format!("pixel format {:?} does not match document {:?}/{}", p.mode_depth(), self.color_mode, self.depth)));
        }
        if let PixelData::Solid(one) = p {
            if one.len() != one.spp() {
                return Err(PsdError::invalid("a solid fill holds one pixel"));
            }
            return Ok(());
        }
        let expected = n.checked_mul(p.spp()).ok_or(PsdError::LimitExceeded("layer sample count"))?;
        if p.len() != expected {
            return Err(PsdError::invalid(format!("pixel buffer has {} samples, expected {expected}", p.len())));
        }
        Ok(())
    }

    fn channel(&self, id: i16, plane: &[u8], w: usize, h: usize) -> Result<ChannelData> {
        ChannelData::encode(id, self.compression, plane, w, h, self.depth, self.version)
    }

    /// A `w` × `h` channel of one `sample` (big-endian, at the document depth). An RLE channel
    /// repeats one packed row, so its plane is never built; raw and ZIP channels hold or encode
    /// the whole plane, within the decoded-size limit. The repeated RLE rows and raw planes are
    /// taken out of `budget`, which every solid channel of one build shares.
    fn solid_channel(&self, id: i16, sample: &[u8], w: usize, h: usize, budget: &mut u64) -> Result<ChannelData> {
        let mut charge = |len: Option<usize>| -> Result<()> {
            *budget =
                len.and_then(|len| budget.checked_sub(len as u64)).ok_or(PsdError::LimitExceeded("solid layers exceed the solid layer budget"))?;
            Ok(())
        };
        if w == 0 || h == 0 {
            // An empty RLE channel still holds a byte count for every row.
            let empty = self.channel(id, &[], w, h)?;
            charge(Some(empty.data.len()))?;
            return Ok(empty);
        }
        // `parts`, each repeated `times`, one after the other, allocated fallibly.
        let repeat = |parts: &[&[u8]], times: usize| -> Result<Vec<u8>> {
            let len = parts.iter().map(|p| p.len()).sum::<usize>().checked_mul(times).ok_or(PsdError::LimitExceeded("channel size"))?;
            let mut data = Vec::new();
            data.try_reserve_exact(len).map_err(|_| PsdError::OutOfMemory("not enough memory for the channel"))?;
            for part in parts {
                for _ in 0..times {
                    data.extend_from_slice(part);
                }
            }
            Ok(data)
        };
        let within = |len: Option<usize>| match len {
            Some(len) if len as u64 <= crate::compression::MAX_DECODED_BYTES => Ok(()),
            _ => Err(PsdError::LimitExceeded("solid channel exceeds MAX_DECODED_BYTES")),
        };
        within(sample.len().checked_mul(w))?;
        let row = repeat(&[sample], w)?;
        match self.compression {
            Compression::Rle => {
                // One row's byte count, then its packed bytes.
                let one = self.channel(id, &row, w, 1)?;
                let count_len = if self.version == Version::Psb { 4 } else { 2 };
                let (count, packed) = one.data.split_at_checked(count_len).ok_or_else(|| PsdError::invalid("RLE row"))?;
                charge((count.len() + packed.len()).checked_mul(h))?;
                Ok(ChannelData::new(id, Some(Compression::Rle), repeat(&[count, packed], h)?))
            }
            Compression::Raw => {
                // Stored as is, so the whole plane comes out of the budget.
                within(row.len().checked_mul(h))?;
                charge(row.len().checked_mul(h))?;
                Ok(ChannelData::new(id, Some(Compression::Raw), repeat(&[&row], h)?))
            }
            _ => {
                within(row.len().checked_mul(h))?;
                self.channel(id, &repeat(&[&row], h)?, w, h)
            }
        }
    }

    fn empty_channels(&self, cc: usize) -> Result<Vec<ChannelData>> {
        let mut v = vec![self.channel(-1, &[], 0, 0)?];
        for c in 0..cc {
            v.push(self.channel(c as i16, &[], 0, 0)?);
        }
        Ok(v)
    }

    fn layer_record(&self, spec: &LayerSpec, cc: usize, id: u32, budget: &mut u64) -> Result<LayerRecord> {
        let right = i32::try_from(i64::from(spec.left) + i64::from(spec.width)).map_err(|_| PsdError::LimitExceeded("layer right edge"))?;
        let bottom = i32::try_from(i64::from(spec.top) + i64::from(spec.height)).map_err(|_| PsdError::LimitExceeded("layer bottom edge"))?;
        let rect = Rect { left: spec.left, top: spec.top, right, bottom };
        // The 30,000 px PSD limit is the canvas's; a layer may reach past the canvas up to the
        // 300,000 px that `Rect::size` allows in either version.
        let (w, h) = rect.size()?;
        // A solid fill has no pixel buffer to size.
        let n = match spec.pixels {
            PixelData::Solid(_) => 0,
            _ => w.checked_mul(h).ok_or(PsdError::LimitExceeded("layer size"))?,
        };
        self.check_pixels(&spec.pixels, n)?;
        let mut channels = Vec::with_capacity(cc + 2);
        for (id, c) in std::iter::once((-1, cc)).chain((0..cc).map(|c| (c as i16, c))) {
            channels.push(match &spec.pixels {
                PixelData::Solid(one) => self.solid_channel(id, &one.plane(c, 1), w, h, budget)?,
                pixels => self.channel(id, &pixels.plane(c, n), w, h)?,
            });
        }
        let mut mask = MaskData::None;
        if let Some(m) = &spec.mask {
            let (mw, mh) = m.rect.size()?;
            if m.data.len() != mw * mh {
                return Err(PsdError::invalid("mask buffer size mismatch"));
            }
            let plane: Vec<u8> =
                if self.depth == 16 { m.data.iter().flat_map(|&v| (u16::from(v) * 257).to_be_bytes()).collect() } else { m.data.clone() };
            channels.push(self.channel(-2, &plane, mw, mh)?);
            let flags = if m.disabled { LayerMask::FLAG_DISABLED } else { 0 };
            mask = MaskData::Mask(LayerMask::new(m.rect, m.default_color, flags));
        }
        let mut flags = LayerFlags(0);
        flags.set_hidden(!spec.visible);
        let mut blocks = vec![TaggedBlock::unicode_name(layer_name(&spec.name)), TaggedBlock::layer_id(id)];
        if let Some(f) = spec.fill_opacity {
            blocks.push(TaggedBlock::fill_opacity(f));
        }
        blocks.extend(spec.extra_blocks.iter().cloned());
        Ok(LayerRecord {
            rect,
            channels,
            blend_mode: spec.blend_mode,
            opacity: spec.opacity,
            clipping: u8::from(spec.clipping),
            flags,
            filler: 0,
            mask,
            blending_ranges: BlendingRanges::full(cc),
            name: encode_legacy_name(layer_name(&spec.name)),
            blocks,
            extra_trailing: Vec::new(),
        })
    }

    /// Builds the file model.
    pub fn build(&self) -> Result<PsdFile> {
        self.build_within(self.solid_budget(), self.section_limit())
    }

    /// The most bytes the layer and mask section may take: its 32-bit length for PSD.
    fn section_limit(&self) -> Option<u64> {
        match self.version {
            Version::Psd => Some(u64::from(u32::MAX)),
            Version::Psb => None,
        }
    }

    /// Refuses a model whose layer and mask section is longer than `limit`: the solid budget
    /// counts only the stored rows of solid layers, while the section also holds every layer
    /// record, compression field, other channel and padding.
    fn check_section(file: &PsdFile, limit: Option<u64>) -> Result<()> {
        let Some(limit) = limit else { return Ok(()) };
        // Header, color mode data length and bytes, resources, section length field, merged
        // compression field and data: everything in the file outside the section.
        let outside = 26u64
            .saturating_add(4)
            .saturating_add(file.color_mode_data.len() as u64)
            .saturating_add(crate::resources::section_len(&file.resources))
            .saturating_add(4)
            .saturating_add(2)
            .saturating_add(file.image_data.encoded_len());
        if file.encoded_len()?.saturating_sub(outside) > limit {
            return Err(PsdError::LimitExceeded("layer section too large for 32-bit length (use PSB)"));
        }
        Ok(())
    }

    /// Bytes the stored rows of all solid RLE and raw layers may take: the decoded-size limit, and
    /// for PSD also the 32-bit length of the layer section that holds them.
    fn solid_budget(&self) -> u64 {
        let limit = crate::compression::MAX_DECODED_BYTES;
        match self.version {
            Version::Psd => limit.min(u64::from(u32::MAX)),
            Version::Psb => limit,
        }
    }

    /// [`Self::build`] with `budget` bytes for the stored rows of every solid RLE and raw layer,
    /// and at most `section` bytes for the whole layer and mask section.
    fn build_within(&self, mut budget: u64, section: Option<u64>) -> Result<PsdFile> {
        if self.version == Version::Psd && (self.width > self.version.max_dimension() || self.height > self.version.max_dimension()) {
            return Err(PsdError::LimitExceeded("PSD dimensions exceed 30000; use PSB"));
        }
        if let Some(dpi) = self.bad_resolution {
            return Err(PsdError::invalid(format!("a resolution of {dpi} pixels per inch can't be stored")));
        }
        if !self.open_groups.is_empty() {
            return Err(PsdError::invalid("unclosed group"));
        }
        if !matches!(self.depth, 8 | 16) {
            return Err(PsdError::Unsupported(format!("builder depth {}", self.depth)));
        }
        let cc = self.color_channels()?;
        let mut layers = Vec::new();
        for (id, e) in (1u32..).zip(self.entries.iter()) {
            match e {
                Entry::Layer(spec) => layers.push(self.layer_record(spec, cc, id, &mut budget)?),
                Entry::GroupStart => layers.push(LayerRecord {
                    channels: self.empty_channels(cc)?,
                    blending_ranges: BlendingRanges::full(cc),
                    flags: divider_flags(),
                    name: b"</Layer group>".to_vec(),
                    blocks: vec![
                        TaggedBlock::unicode_name("</Layer group>"),
                        TaggedBlock::layer_id(id),
                        TaggedBlock::section_divider(SectionType::BoundingDivider, None, None),
                    ],
                    ..Default::default()
                }),
                Entry::GroupEnd(g) => {
                    let kind = if g.open { SectionType::OpenFolder } else { SectionType::ClosedFolder };
                    let mut flags = divider_flags();
                    flags.set_hidden(!g.visible);
                    layers.push(LayerRecord {
                        channels: self.empty_channels(cc)?,
                        blend_mode: g.blend_mode,
                        opacity: g.opacity,
                        flags,
                        blending_ranges: BlendingRanges::full(cc),
                        name: encode_legacy_name(layer_name(&g.name)),
                        blocks: vec![
                            TaggedBlock::unicode_name(layer_name(&g.name)),
                            TaggedBlock::layer_id(id),
                            TaggedBlock::section_divider(kind, Some(g.blend_mode), None),
                        ],
                        ..Default::default()
                    });
                }
            }
        }

        let (w, h) = (self.width as usize, self.height as usize);
        let n = w.checked_mul(h).ok_or(PsdError::LimitExceeded("image dimensions"))?;
        let (real, planes, with_alpha) = match &self.composite {
            Some(p) => {
                if matches!(p, PixelData::Solid(_)) {
                    return Err(PsdError::invalid("a solid fill is for layers, not the composite"));
                }
                self.check_pixels(p, n)?;
                let matted = !p.alpha_is_opaque(n);
                // Without layers a reader takes an alpha plane for an extra channel: the colors,
                // on white, are stored alone.
                let with_alpha = matted && !layers.is_empty();
                let mut planes = Vec::new();
                for c in 0..cc + usize::from(with_alpha) {
                    planes.extend(if matted { p.composite_plane(c, n, with_alpha) } else { p.plane(c, n) });
                }
                (true, planes, with_alpha)
            }
            None => {
                // Geometry first, so unsupported dimensions get the validation error, not an allocation.
                Header::new(self.version, self.width, self.height, cc as u16, self.depth, self.color_mode).validate()?;
                let bps = usize::from(self.depth / 8);
                let len = n
                    .checked_mul(bps)
                    .and_then(|v| v.checked_mul(cc))
                    .filter(|&v| v as u64 <= crate::compression::MAX_DECODED_BYTES)
                    .ok_or(PsdError::LimitExceeded("default composite exceeds MAX_DECODED_BYTES"))?;
                let mut plane = Vec::new();
                plane.try_reserve_exact(len).map_err(|_| PsdError::LimitExceeded("default composite allocation"))?;
                // White: 0xff in RGB/gray; no ink (stored inverted as 0xff) in CMYK.
                plane.resize(len, 0xff);
                (false, plane, false)
            }
        };
        let channels = (cc + usize::from(with_alpha)) as u16;
        let header = Header::new(self.version, self.width, self.height, channels, self.depth, self.color_mode);
        header.validate()?;
        let image_data = ImageData::encode(self.compression, &planes, &header)?;
        let mut resources = self.resources.clone();
        resources.push(version_info_resource(real));

        let has_layers = !layers.is_empty();
        let layer_info = has_layers.then_some(LayerInfo { merged_alpha: with_alpha, layers, padding: None });
        let layer_info_placement = if has_layers && self.depth == 16 {
            LayerInfoPlacement::GlobalBlock { index: 0, signature: *b"8BIM", key: *b"Lr16", padding: None }
        } else {
            LayerInfoPlacement::Section
        };
        let file = PsdFile {
            header,
            color_mode_data: Vec::new(),
            resources,
            layer_info,
            layer_info_placement,
            global_layer_mask: has_layers.then(GlobalLayerMask::default),
            global_blocks: Vec::new(),
            layer_mask_trailing: Vec::new(),
            image_data,
            write_as_psb: false,
        };
        Self::check_section(&file, section)?;
        Ok(file)
    }

    /// Builds and serializes.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.build()?.to_bytes()
    }
}

#[cfg(test)]
mod tests;

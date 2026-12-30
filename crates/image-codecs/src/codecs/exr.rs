//! OpenEXR via the pure-Rust `exr` crate: F16/F32, Y/YA/RGB/RGBA channels,
//! lossless compression. Multi-part files (a Maya/Arnold render writes one part
//! per AOV) open the part that looks most like a colour image, with a warning
//! naming how many parts exist; [`info`] lists every part and [`decode_part`]
//! decodes a chosen one. Pixel data is taken from the data window.

mod image_stream;

use std::io::{Cursor, Seek, SeekFrom};

use exr::block::{UncompressedBlock, chunk::TileCoordinates, lines::LineRef, reader::Reader};
use exr::image::read::layers::ChannelsReader;
use exr::math::Vec2;
use exr::meta::{MetaData, attribute::SampleType as ExrSample, header::Header};
use exr::prelude::{
    AnyChannel, AnyChannels, Blocks, Compression, Encoding, FlatSamples, Layer, LayerAttributes, LineOrder, ReadChannels, ReadLayers, WritableImage,
    read,
};
use half::f16;

use crate::Format;
use crate::error::CodecError;
use crate::fidelity::Plan;
use crate::image::{ChannelLayout, DecodeWarning, ExrChannelInfo, ExrPartInfo, Image, SampleType, base_channel_name, exr_color_channels};
use crate::options::{EncodeOptions, ExrCompression, Limits, alloc_zeroed};

const F: Format = Format::OpenExr;

fn err(e: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(F, e)
}

/// An `exr`-crate error, with its `NotSupported` kind kept distinct from malformed data
/// (the same split the TIFF codec makes), so unsupported features say so.
fn map_exr(e: exr::error::Error) -> CodecError {
    match e {
        exr::error::Error::NotSupported(message) => CodecError::unsupported(F, format!("not supported: {message}")),
        e => err(e),
    }
}

/// Refuses headers whose `preview` attributes declare more pixels than their value holds.
///
/// The `exr` crate sizes a preview's pixel buffer from its declared dimensions (up to 4 MiB at
/// once, zero-filled) before it finds the attribute too short, and in the non-pedantic mode
/// every reader here uses it then skips the attribute and goes on: thousands of tiny malformed
/// previews would each cost that allocation. This walks the raw headers (name, type, size,
/// value per attribute; an empty name ends a header, an empty header ends a multi-part list)
/// and checks each preview against its own size, so the crate only reads consistent ones.
/// Anything else odd is left to the crate to report.
pub(crate) fn check_previews(b: &[u8]) -> Result<(), CodecError> {
    if b.get(..4) != Some(&[0x76, 0x2f, 0x31, 0x01][..]) {
        return Ok(());
    }
    let Some(flags) = b.get(4..8).and_then(|v| <[u8; 4]>::try_from(v).ok()).map(u32::from_le_bytes) else { return Ok(()) };
    let multipart = flags & 0x1000 != 0;
    let cstr = |at: usize| -> Option<(&[u8], usize)> {
        let rest = b.get(at..)?;
        let n = rest.iter().position(|&c| c == 0)?;
        Some((rest.get(..n)?, at + n + 1))
    };
    let u32_at = |at: usize| b.get(at..at.checked_add(4)?).and_then(|v| <[u8; 4]>::try_from(v).ok()).map(u32::from_le_bytes);
    let mut at = 8;
    loop {
        // One header's attributes.
        loop {
            let Some((name, next)) = cstr(at) else { return Ok(()) };
            at = next;
            if name.is_empty() {
                break;
            }
            let Some((kind, next)) = cstr(at) else { return Ok(()) };
            let Some(size) = u32_at(next).and_then(|n| i32::try_from(n).ok()).and_then(|n| usize::try_from(n).ok()) else { return Ok(()) };
            let value = next + 4;
            let end = match value.checked_add(size) {
                Some(end) if end <= b.len() => end,
                _ => return Ok(()),
            };
            if kind == b"preview" {
                let declared = u32_at(value)
                    .zip(u32_at(value + 4))
                    .and_then(|(w, h)| u64::from(w).checked_mul(u64::from(h))?.checked_mul(4))
                    .filter(|_| size >= 8);
                if declared.is_none_or(|n| n > (size - 8) as u64) {
                    return Err(err("a preview attribute declares more pixels than it holds"));
                }
            }
            at = end;
        }
        // A multi-part list ends with an empty header (a lone NUL).
        if !multipart || b.get(at) == Some(&0) {
            return Ok(());
        }
    }
}

/// Read the headers without the `exr` crate's validation (it rejects deep parts outright),
/// after checking every part's declared size against the limits, before any pixel allocation.
/// The display window is not checked here, because only the readers that place a part on it
/// allocate that size: see [`stage_of`].
pub(super) fn read_meta(bytes: &[u8], limits: &Limits) -> Result<MetaData, CodecError> {
    check_previews(bytes)?;
    let meta = MetaData::read_from_buffered(Cursor::new(bytes), false).map_err(err)?;
    // Flat decoding reads every part at once, so the parts' sizes are also capped together.
    let mut total: u64 = 0;
    // DWAA/DWAB parts are counted apart: they go past 2^16:1 (a flat 8192x4320 frame with 12
    // alpha-scheme mattes is about 30 KB, over 75000:1).
    let mut dwa: u64 = 0;
    for header in &meta.headers {
        let size = header.layer_size;
        let (w, h) = (u32::try_from(size.0).unwrap_or(u32::MAX), u32::try_from(size.1).unwrap_or(u32::MAX));
        let bpp = header.channels.list.len().max(1) as u64 * 4;
        limits.check_bytes(w, h, bpp)?;
        let bytes = u64::from(w).saturating_mul(u64::from(h)).saturating_mul(bpp);
        total = total.saturating_add(bytes);
        if matches!(header.compression, Compression::DWAA(_) | Compression::DWAB(_)) {
            dwa = dwa.saturating_add(bytes);
        }
    }
    if total > limits.max_alloc {
        return Err(CodecError::LimitExceeded(format!("{total} bytes across {} parts exceed max_alloc {}", meta.headers.len(), limits.max_alloc)));
    }
    // A flat part's samples are allocated before its chunks are read, so the file
    // must be able to hold them (#8597). The other compressions stay far below 2^16:1 even
    // against this f32 budget. DWA's run-length channels are zlib-packed on top and reach about
    // 132000:1, so DWA parts get 2^18:1. Deep parts size their samples from the file's own counts.
    if !meta.requirements.has_deep_data {
        Limits::check_plausible(total.saturating_sub(dwa).saturating_add(dwa / 4), bytes.len(), 1 << 16)?;
    }
    Ok(meta)
}

/// Header facts of one part, in file order.
fn part_info(index: usize, header: &exr::meta::header::Header) -> ExrPartInfo {
    let (w, h) = (u32::try_from(header.layer_size.0).unwrap_or(u32::MAX), u32::try_from(header.layer_size.1).unwrap_or(u32::MAX));
    let sample = |t: exr::meta::attribute::SampleType| match t {
        exr::meta::attribute::SampleType::F16 => SampleType::F16,
        // U32 channels (Arnold ID buffers) are listed as F32: exact up to 2^24.
        exr::meta::attribute::SampleType::F32 | exr::meta::attribute::SampleType::U32 => SampleType::F32,
    };
    let display = &header.shared_attributes.display_window;
    ExrPartInfo {
        index,
        name: header.own_attributes.layer_name.as_ref().map(|n| n.to_string()),
        view: header.own_attributes.view_name.as_ref().map(|v| v.to_string()),
        width: w,
        height: h,
        data_window: (header.own_attributes.layer_position.0, header.own_attributes.layer_position.1, w, h),
        display_window: (
            display.position.0,
            display.position.1,
            u32::try_from(display.size.0).unwrap_or(u32::MAX),
            u32::try_from(display.size.1).unwrap_or(u32::MAX),
        ),
        deep: header.deep,
        tiled: matches!(header.blocks, exr::meta::BlockDescription::Tiles(_)),
        channels: header.channels.list.iter().map(|c| ExrChannelInfo { name: c.name.to_string(), sample: sample(c.sample_type) }).collect(),
    }
}

/// Lists every part of the file (header facts only, no pixel data): what a multi-part
/// chooser offers, and what [`decode_part`] takes an index into.
pub(crate) fn info(bytes: &[u8], limits: &Limits) -> Result<Vec<ExrPartInfo>, CodecError> {
    let meta = read_meta(bytes, limits)?;
    Ok(meta.headers.iter().enumerate().map(|(i, h)| part_info(i, h)).collect())
}

/// The part plain [`decode`] opens: the highest [`ExrPartInfo::color_rank`], earliest wins.
fn pick_part(meta: &MetaData) -> usize {
    let mut best = 0;
    let mut best_rank = meta.headers.first().map_or(0, |h| part_info(0, h).color_rank());
    for (i, header) in meta.headers.iter().enumerate().skip(1) {
        let rank = part_info(i, header).color_rank();
        if rank > best_rank {
            best = i;
            best_rank = rank;
        }
    }
    best
}

/// Selects one part for the `exr` crate's first-valid-layer reader: `create_channels_reader`
/// is asked about the headers in file order and the first `Ok` wins, so every header before
/// `index` (and, harmlessly, those after it) is declined. Only the chosen part's chunks are
/// then decompressed and only its planes allocated; the other parts are skipped unread.
struct OnlyPart<C> {
    inner: C,
    index: usize,
    seen: std::cell::Cell<usize>,
}

impl<'s, C: ReadChannels<'s>> ReadChannels<'s> for OnlyPart<C> {
    type Reader = C::Reader;

    fn create_channels_reader(&'s self, header: &exr::meta::header::Header) -> exr::error::Result<Self::Reader> {
        let position = self.seen.get();
        self.seen.set(position.saturating_add(1));
        if position == self.index { self.inner.create_channels_reader(header) } else { Err(exr::error::Error::Invalid("part not requested".into())) }
    }
}

/// Decode one part's flat layer via the `exr` crate (it handles every flat compression).
/// Other parts are not decompressed, so an AOV file costs one part per request, not the file.
pub(super) fn read_layer(bytes: &[u8], index: usize) -> Result<Layer<AnyChannels<FlatSamples>>, CodecError> {
    check_previews(bytes)?;
    let only = OnlyPart { inner: read().no_deep_data().largest_resolution_level().all_channels(), index, seen: std::cell::Cell::new(0) };
    only.first_valid_layer().all_attributes().from_buffered(Cursor::new(bytes)).map(|image| image.layer_data).map_err(map_exr)
}

/// Which of a part's channels make the image, and the samples it gets.
struct ColorPlan {
    layout: ChannelLayout,
    /// F16 when every chosen channel is, otherwise F32.
    sample: SampleType,
    /// For each channel of the part, in file order, its place in a pixel of the image.
    slots: Vec<Option<usize>>,
}

impl ColorPlan {
    /// `picks` holds the index in the part of each of the image's channels, in the order of `layout`.
    fn new(header: &Header, layout: ChannelLayout, picks: &[usize]) -> Result<Self, CodecError> {
        let channels = &header.channels.list;
        let mut slots = vec![None; channels.len()];
        let mut sample = SampleType::F16;
        for (slot, &index) in picks.iter().enumerate() {
            let (Some(channel), Some(place)) = (channels.get(index), slots.get_mut(index)) else {
                return Err(err("selected channel is missing"));
            };
            *place = Some(slot);
            if channel.sample_type != ExrSample::F16 {
                sample = SampleType::F32;
            }
        }
        Ok(ColorPlan { layout, sample, slots })
    }

    /// The channels that [`decode`] and [`decode_part`] show.
    fn of_part(header: &Header) -> Result<Self, CodecError> {
        let names: Vec<_> = header.channels.list.iter().map(|c| c.name.to_string()).collect();
        let (layout, picks) =
            exr_color_channels(names.iter().map(String::as_str)).ok_or_else(|| CodecError::unsupported(F, "no R/G/B or Y channels"))?;
        Self::new(header, layout, &picks)
    }
}

/// The display window that a part opens on: its size, and where the data window starts in it.
struct Stage {
    size: (u32, u32),
    origin: (usize, usize),
}

/// Writes each decompressed block of one part straight into the bytes of the image, so neither the
/// part's channels nor an image of the data window's size is held beside them.
struct PixelReader {
    plan: ColorPlan,
    /// The width of the image in pixels.
    width: usize,
    /// Where the part's first pixel is in the image.
    origin: (usize, usize),
    pixels: Vec<u8>,
}

impl PixelReader {
    fn read_line(&mut self, line: &LineRef<'_>, source: ExrSample) -> exr::error::UnitResult {
        let at = line.location;
        let Some(slot) = self.plan.slots.get(at.channel).copied().flatten() else { return Ok(()) };
        let stride = self.plan.layout.channels();
        let pixel = stride * self.plan.sample.bytes();
        let start = ((self.origin.1 + at.position.1) * self.width + self.origin.0 + at.position.0) * pixel;
        let row = self
            .pixels
            .get_mut(start..start + at.sample_count * pixel)
            .ok_or_else(|| exr::error::Error::Invalid("a block lies outside the image".into()))?;
        match (source, self.plan.sample) {
            (ExrSample::F16, SampleType::F16) => scatter::<2, 2>(row, slot, stride, line.value, |v| v),
            (ExrSample::F16, _) => scatter::<2, 4>(row, slot, stride, line.value, |v| f16::from_ne_bytes(v).to_f32().to_ne_bytes()),
            (ExrSample::F32, _) => scatter::<4, 4>(row, slot, stride, line.value, |v| v),
            (ExrSample::U32, _) => scatter::<4, 4>(row, slot, stride, line.value, |v| (u32::from_ne_bytes(v) as f32).to_ne_bytes()),
        }
        Ok(())
    }
}

/// Writes `samples` (native order, as the `exr` crate hands them out) to channel `slot` of the
/// pixels in `row`, which have `stride` channels of `M` bytes.
fn scatter<const N: usize, const M: usize>(row: &mut [u8], slot: usize, stride: usize, samples: &[u8], convert: impl Fn([u8; N]) -> [u8; M]) {
    let places = row.as_chunks_mut::<M>().0.iter_mut().skip(slot).step_by(stride);
    for (place, sample) in places.zip(samples.as_chunks::<N>().0) {
        *place = convert(*sample);
    }
}

impl ChannelsReader for PixelReader {
    type Channels = Vec<u8>;

    fn filter_block(&self, tile: TileCoordinates) -> bool {
        tile.level_index == Vec2(0, 0)
    }

    fn read_block(&mut self, header: &Header, block: UncompressedBlock) -> exr::error::UnitResult {
        for line in block.lines(&header.channels) {
            if let Some(channel) = header.channels.list.get(line.location.channel) {
                self.read_line(&line, channel.sample_type)?;
            }
        }
        Ok(())
    }

    fn into_channels(self) -> Vec<u8> {
        self.pixels
    }
}

/// Hands its reader to the one part that [`OnlyPart`] asks about.
struct ReadPixels(std::cell::Cell<Option<PixelReader>>);

impl<'s> ReadChannels<'s> for ReadPixels {
    type Reader = PixelReader;

    fn create_channels_reader(&'s self, _: &Header) -> exr::error::Result<PixelReader> {
        self.0.take().ok_or_else(|| exr::error::Error::Invalid("the part was already read".into()))
    }
}

/// The `exr` crate's reader of a flat file, its headers read and checked. The crate refuses some that
/// [`read_meta`] accepts, such as those with subsampled channels, and does so here, before
/// [`read_image`] allocates. [`read_meta`] has checked the file's previews.
fn open_chunks(bytes: &[u8]) -> Result<Reader<Cursor<&[u8]>>, CodecError> {
    exr::block::read(Cursor::new(bytes), false).map_err(map_exr)
}

/// Decodes the channels of `plan` from part `index` of the file that [`open_chunks`] opened, on
/// `stage` when there is one. The image's own buffer is the only one of its size.
fn read_image(chunks: Reader<Cursor<&[u8]>>, header: &Header, index: usize, plan: ColorPlan, stage: Option<Stage>) -> Result<Image, CodecError> {
    let (w, h) = match &stage {
        Some(stage) => stage.size,
        None => (u32::try_from(header.layer_size.0).map_err(err)?, u32::try_from(header.layer_size.1).map_err(err)?),
    };
    let (layout, sample) = (plan.layout, plan.sample);
    let len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(layout.channels() * sample.bytes()))
        .ok_or_else(|| CodecError::LimitExceeded("image too large".into()))?;
    let origin = stage.as_ref().map_or((0, 0), |stage| stage.origin);
    let reader = PixelReader { plan, width: w as usize, origin, pixels: alloc_zeroed(len)? };
    let only = OnlyPart { inner: ReadPixels(std::cell::Cell::new(Some(reader))), index, seen: std::cell::Cell::new(0) };
    let part = only.first_valid_layer().all_attributes().from_chunks(chunks).map_err(map_exr)?;
    let mut image = Image::from_raw(w, h, layout, sample, part.layer_data.channel_data)?;
    if stage.is_some() {
        let origin = (i32::try_from(origin.0).map_err(err)?, i32::try_from(origin.1).map_err(err)?);
        image.warnings.push(DecodeWarning::DisplayWindowStage { stage: (w, h), origin });
    }
    Ok(image)
}

/// The display window's size when it holds the part's data window, which [`stage_of`] then
/// places the pixels on. `None` (a data window larger than or outside the display window) keeps
/// the data window's size. A window whose image would take more than the limits at
/// `bytes_per_pixel` is an error.
fn contained_stage(header: &exr::meta::header::Header, bytes_per_pixel: usize, limits: &Limits) -> Result<Option<(u32, u32)>, CodecError> {
    let data = header.own_attributes.layer_position;
    let display = header.shared_attributes.display_window;
    let (dw, dh) = (header.layer_size.0 as i64, header.layer_size.1 as i64);
    let (sw, sh) = (display.size.0 as i64, display.size.1 as i64);
    let contained = data.0 >= display.position.0
        && data.1 >= display.position.1
        && i64::from(data.0) + dw <= i64::from(display.position.0) + sw
        && i64::from(data.1) + dh <= i64::from(display.position.1) + sh;
    if !contained {
        return Ok(None);
    }
    let side = |n: i64| u32::try_from(n).map_err(|_| CodecError::LimitExceeded(format!("a display window side of {n} pixels")));
    let (w, h) = (side(sw)?, side(sh)?);
    limits.check_bytes(w, h, bytes_per_pixel as u64)?;
    Ok(Some((w, h)))
}

/// The [`Stage`] of a part, `None` when it opens at the size of its data window. The limits count the
/// stage at the pixel size of the image that `plan` makes from the part.
fn stage_of(header: &Header, plan: &ColorPlan, limits: &Limits) -> Result<Option<Stage>, CodecError> {
    let data = header.own_attributes.layer_position;
    let display = header.shared_attributes.display_window;
    if data == display.position && header.layer_size == display.size {
        return Ok(None);
    }
    let Some(size) = contained_stage(header, plan.layout.channels() * plan.sample.bytes(), limits)? else {
        return Ok(None);
    };
    let x = usize::try_from(data.0 - display.position.0).map_err(err)?;
    let y = usize::try_from(data.1 - display.position.1).map_err(err)?;
    Ok(Some(Stage { size, origin: (x, y) }))
}

pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let meta = read_meta(bytes, limits)?;

    // Deep parts are rejected by the `exr` crate's reader; walk their chunks ourselves and
    // composite the samples into the flat image (a warning says what was lost).
    if meta.requirements.has_deep_data {
        // Check the display window at the flattened image's F32 pixel size before reading
        // samples. For an unsupported layout, keep the one-channel check and let `flatten`
        // report the unsupported channels. `decode_deep` still drops windows wider or taller
        // than 32768 pixels.
        if let Some(header) = meta.headers.iter().find(|h| h.deep) {
            let channels = &header.channels.list;
            let layout = super::deep_exr::flattened_layout(channels.len(), |name| channels.iter().any(|c| c.name.eq(name)));
            let count = layout.map_or(1, ChannelLayout::channels);
            contained_stage(header, count * SampleType::F32.bytes(), limits)?;
        }
        let deep = super::deep_exr::decode_deep(&meta, bytes, limits)?;
        return super::deep_exr::flatten(&deep, limits);
    }

    let pick = pick_part(&meta);
    let header = meta.headers.get(pick).ok_or_else(|| err("no parts"))?;
    let chunks = open_chunks(bytes)?;
    let plan = ColorPlan::of_part(header)?;
    let stage = stage_of(header, &plan, limits)?;
    let mut img = read_image(chunks, header, pick, plan, stage)?;
    if meta.headers.len() > 1 {
        let total = u32::try_from(meta.headers.len()).ok();
        img.warnings.push(DecodeWarning::MoreParts { total });
    }
    Ok(img)
}

/// The size of the part [`decode`] opens, from the headers alone. Deep files are refused (their
/// flattened size comes from the deep decoder), as is a part [`decode`] cannot show.
pub(crate) fn probe(bytes: &[u8], limits: &Limits) -> Result<(u32, u32), CodecError> {
    let meta = read_meta(bytes, limits)?;
    if meta.requirements.has_deep_data {
        return Err(CodecError::unsupported(F, "no header-only size probe for deep data"));
    }
    let pick = pick_part(&meta);
    let header = meta.headers.get(pick).ok_or_else(|| err("no parts"))?;
    let plan = ColorPlan::of_part(header)?;
    let info = part_info(pick, header);
    Ok(stage_of(header, &plan, limits)?.map_or((info.width, info.height), |stage| stage.size))
}

/// Decode one part of a multi-part file by its index into [`info`]'s list. A file with
/// deep parts is not mixed: the deep decoder composites those instead.
pub(crate) fn decode_part(bytes: &[u8], index: usize, limits: &Limits) -> Result<Image, CodecError> {
    let meta = read_meta(bytes, limits)?;
    if meta.requirements.has_deep_data {
        return Err(CodecError::unsupported(
            F,
            "this file has deep parts; the deep decoder composites those (mixing flat and deep parts is not supported)",
        ));
    }
    let header = meta.headers.get(index).ok_or_else(|| err(format!("part index {index} is out of range ({} parts)", meta.headers.len())))?;
    let chunks = open_chunks(bytes)?;
    let plan = ColorPlan::of_part(header)?;
    let stage = stage_of(header, &plan, limits)?;
    read_image(chunks, header, index, plan, stage)
}

/// Decodes the named channels of one flat part (exact names as the file stores them, e.g.
/// `diffuse.R`) into an image: R/G/B (plus A when named) give Rgba, a lone Y gives Gray. This
/// is how a channel group renders without the part's other channels in the way.
pub(crate) fn decode_channels(bytes: &[u8], index: usize, names: &[&str], limits: &Limits) -> Result<Image, CodecError> {
    let meta = read_meta(bytes, limits)?;
    if meta.requirements.has_deep_data {
        return Err(CodecError::unsupported(
            F,
            "this file has deep parts; the deep decoder composites those (mixing flat and deep parts is not supported)",
        ));
    }
    if index >= meta.headers.len() {
        return Err(err(format!("part index {index} is out of range ({} parts)", meta.headers.len())));
    }
    let header = &meta.headers[index];
    let chunks = open_chunks(bytes)?;
    let mut picked: Vec<usize> = Vec::with_capacity(names.len());
    for name in names {
        let at = header.channels.list.iter().position(|c| c.name.to_string() == *name);
        picked.push(at.ok_or_else(|| err(format!("the part has no channel {name}")))?);
    }
    let all_f16 = picked.iter().all(|&i| header.channels.list.get(i).is_some_and(|c| c.sample_type == ExrSample::F16));
    let at = |base: &str| names.iter().position(|name| base_channel_name(name) == base).and_then(|i| picked.get(i).copied());
    let (layout, picks) = match (at("R"), at("G"), at("B"), at("Y"), at("A")) {
        (Some(r), Some(g), Some(b), _, Some(a)) => (ChannelLayout::Rgba, vec![r, g, b, a]),
        (Some(r), Some(g), Some(b), _, None) => (ChannelLayout::Rgb, vec![r, g, b]),
        (_, _, _, Some(y), Some(a)) => (ChannelLayout::GrayA, vec![y, a]),
        (_, _, _, Some(y), None) => (ChannelLayout::Gray, vec![y]),
        _ if picked.len() == 1 => (ChannelLayout::Gray, picked),
        _ => return Err(CodecError::unsupported(F, "the named channels are no R/G/B or Y set")),
    };
    let mut plan = ColorPlan::new(header, layout, &picks)?;
    if !all_f16 {
        // Also when the wider channel is a named one that the layout leaves out.
        plan.sample = SampleType::F32;
    }
    read_image(chunks, header, index, plan, None)
}

/// Encode an image as named floating-point EXR channels using the requested compression.
pub(crate) fn encode(src: &Image, plan: Plan, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    let mut cursor = Cursor::new(Vec::new());
    write_image(&mut cursor, src, plan, opts)?;
    Ok(cursor.into_inner())
}

pub(crate) fn encode_to(out: impl std::io::Write + std::io::Seek, src: &Image, plan: Plan, opts: &EncodeOptions) -> Result<(), CodecError> {
    let mut stream = image_stream::ImageStream::new(out).map_err(|e| CodecError::encode(F, e))?;
    write_image(&mut stream, src, plan, opts)?;
    stream.seek(SeekFrom::End(0)).map_err(|e| CodecError::encode(F, e))?;
    Ok(())
}

fn write_image(out: impl std::io::Write + Seek, src: &Image, plan: Plan, opts: &EncodeOptions) -> Result<(), CodecError> {
    let img = src.converted(plan.layout, plan.sample);
    let (w, h) = (img.width() as usize, img.height() as usize);
    let layout = img.layout();
    let names: &[&str] = match layout {
        ChannelLayout::Gray => &["Y"],
        ChannelLayout::GrayA => &["Y", "A"],
        ChannelLayout::Rgb => &["R", "G", "B"],
        ChannelLayout::Rgba => &["R", "G", "B", "A"],
        l => return Err(CodecError::encode(F, format!("unsupported layout {l:?}"))),
    };
    let nc = names.len();
    let mut list: Vec<AnyChannel<FlatSamples>> = Vec::with_capacity(nc);
    match img.sample_type() {
        SampleType::F16 => {
            let samples = img.data().as_chunks::<2>().0;
            for (ci, n) in names.iter().enumerate() {
                let v: Vec<f16> = samples.iter().skip(ci).step_by(nc).map(|bytes| f16::from_bits(u16::from_ne_bytes(*bytes))).collect();
                list.push(AnyChannel::new(*n, FlatSamples::F16(v)));
            }
        }
        SampleType::F32 => {
            let samples = img.data().as_chunks::<4>().0;
            for (ci, n) in names.iter().enumerate() {
                let v: Vec<f32> = samples.iter().skip(ci).step_by(nc).map(|bytes| f32::from_ne_bytes(*bytes)).collect();
                list.push(AnyChannel::new(*n, FlatSamples::F32(v)));
            }
        }
        s => return Err(CodecError::encode(F, format!("unsupported sample {s:?}"))),
    }
    let compression = match opts.exr_compression {
        ExrCompression::None => Compression::Uncompressed,
        ExrCompression::Rle => Compression::RLE,
        ExrCompression::Zip1 => Compression::ZIP1,
        ExrCompression::Zip16 => Compression::ZIP16,
        ExrCompression::Piz => Compression::PIZ,
    };
    let encoding = Encoding { compression, blocks: Blocks::ScanLines, line_order: LineOrder::Increasing };
    let channels = AnyChannels::sort(list.into_iter().collect());
    let layer = Layer::new((w, h), LayerAttributes::default(), encoding, channels);
    let mut image = exr::image::Image::from_layer(layer);
    if let Some([red, green, blue, white]) = opts.exr_chromaticities {
        image.attributes.chromaticities = Some(exr::meta::attribute::Chromaticities {
            red: Vec2(red[0], red[1]),
            green: Vec2(green[0], green[1]),
            blue: Vec2(blue[0], blue[1]),
            white: Vec2(white[0], white[1]),
        });
    }
    let writer = image.write();
    #[cfg(target_arch = "wasm32")]
    let writer = writer.non_parallel();
    writer.to_buffered(out).map_err(|e| CodecError::encode(F, e))
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    use exr::meta::attribute::{AttributeValue, Preview, Text};
    use exr::prelude::{ImageAttributes, IntegerBounds};

    /// A 2x2 layer at (1, 1) with the given channels.
    fn staged_layer(mut attrs: LayerAttributes, channels: &[(&str, SampleType)]) -> Layer<AnyChannels<FlatSamples>> {
        let samples = |sample| match sample {
            SampleType::F16 => FlatSamples::F16(vec![f16::from_f32(0.5); 4]),
            _ => FlatSamples::F32(vec![0.5; 4]),
        };
        attrs.layer_position = exr::math::Vec2(1, 1);
        Layer::new(
            (2, 2),
            attrs,
            Encoding { compression: Compression::Uncompressed, blocks: Blocks::ScanLines, line_order: LineOrder::Increasing },
            AnyChannels::sort(channels.iter().map(|(name, sample)| AnyChannel::new(*name, samples(*sample))).collect()),
        )
    }

    /// A file with an 8x8 display window shared by its parts.
    fn staged(layers: Vec<Layer<AnyChannels<FlatSamples>>>) -> Vec<u8> {
        let image = exr::image::Image::from_layers(ImageAttributes::new(IntegerBounds::new((0, 0), (8, 8))), layers);
        let mut out = Cursor::new(Vec::new());
        image.write().to_buffered(&mut out).unwrap();
        out.into_inner()
    }

    /// `max_alloc` counts an image that opens on the display window at its own layout and sample
    /// size, in the size probe and in the decoders of the file and of one part.
    #[test]
    fn a_display_window_is_limited_by_the_size_of_its_image() {
        use SampleType::{F16, F32};
        let cases: [(&[(&str, SampleType)], u64); 5] = [
            (&[("Y", F16)], 2),
            (&[("Y", F32)], 4),
            (&[("R", F16), ("G", F16), ("B", F16), ("A", F16)], 8),
            // One float channel makes the whole image float. A channel that is not shown does not.
            (&[("R", F16), ("G", F32), ("B", F16)], 12),
            (&[("R", F16), ("G", F16), ("B", F16), ("Z", F32)], 6),
        ];
        for (channels, pixel) in cases {
            let bytes = staged(vec![staged_layer(LayerAttributes::default(), channels)]);
            let limits = |max_alloc| Limits { max_alloc, ..Limits::default() };
            let size = 8 * 8 * pixel;
            let image = decode(&bytes, &limits(size)).unwrap_or_else(|e| panic!("{channels:?}: {e}"));
            assert_eq!((image.dimensions(), image.data().len() as u64), ((8, 8), size), "{channels:?}");
            assert_eq!(probe(&bytes, &limits(size)).unwrap(), (8, 8), "{channels:?}");
            assert_eq!(decode_part(&bytes, 0, &limits(size)).unwrap().dimensions(), (8, 8), "{channels:?}");

            let short = limits(size - 1);
            for refused in [decode(&bytes, &short).map(|_| ()), probe(&bytes, &short).map(|_| ()), decode_part(&bytes, 0, &short).map(|_| ())] {
                assert!(matches!(refused, Err(CodecError::LimitExceeded(_))), "{channels:?}: {refused:?}");
            }
            // The list of parts and a channel on its own do not use the window's size.
            assert_eq!(info(&bytes, &short).unwrap()[0].display_window, (0, 0, 8, 8), "{channels:?}");
            assert_eq!(decode_channels(&bytes, 0, &[channels[0].0], &short).unwrap().dimensions(), (2, 2), "{channels:?}");
        }
    }

    #[test]
    fn choosing_a_smaller_part_can_fit_the_display_window() {
        use SampleType::{F16, F32};
        let gray = staged_layer(LayerAttributes::named("gray"), &[("Y", F16)]);
        let rgba = staged_layer(LayerAttributes::named("rgba"), &[("R", F32), ("G", F32), ("B", F32), ("A", F32)]);
        let bytes = staged(vec![gray, rgba]);
        assert_eq!(decode(&bytes, &Limits::default()).unwrap().layout(), ChannelLayout::Rgba);

        let limits = Limits { max_alloc: 8 * 8 * 2, ..Limits::default() };
        assert!(matches!(decode(&bytes, &limits), Err(CodecError::LimitExceeded(_))));
        let image = decode_part(&bytes, 0, &limits).unwrap();
        assert_eq!((image.dimensions(), image.layout(), image.sample_type()), ((8, 8), ChannelLayout::Gray, F16));
    }

    #[test]
    fn cryptomatte_uses_the_data_window_under_a_tight_limit() {
        let mut attrs = LayerAttributes::named("crypto");
        let key = format!("cryptomatte/{}/name", crate::cryptomatte_key("crypto"));
        attrs.other.insert(Text::new_or_panic(&key), AttributeValue::Text(Text::new_or_panic("crypto")));
        let bytes = staged(vec![staged_layer(attrs, &[("crypto00.R", SampleType::F32), ("crypto00.G", SampleType::F32)])]);
        // Four pixels need 224 bytes including pair lists on 64-bit targets.
        let limits = Limits { max_alloc: 256, ..Limits::default() };
        let matte = crate::decode_cryptomatte(&bytes, "crypto", &limits).unwrap();
        assert_eq!((matte.width, matte.height), (2, 2));
        assert_eq!(matte.at(0, 0), &[(0.5, 0.5)]);
    }

    #[test]
    fn a_multipart_file_with_no_parts_is_malformed() {
        // EXR magic, version 2 with the multipart flag, then the header list terminator.
        let bytes = b"\x76\x2f\x31\x01\x02\x10\0\0\0";
        let limits = Limits::default();
        for result in [decode(bytes, &limits).map(|_| ()), probe(bytes, &limits).map(|_| ())] {
            assert!(matches!(&result, Err(CodecError::Malformed { message, .. }) if message == "no parts"), "{result:?}");
        }
    }

    /// A 2x2 single-part file whose layer carries a 2x1 preview.
    fn with_preview() -> Vec<u8> {
        let mut attrs = LayerAttributes::named("rgb");
        attrs.preview = Some(Preview { size: exr::math::Vec2(2, 1), pixel_data: vec![7; 8] });
        let list = ["R", "G", "B"].into_iter().map(|n| AnyChannel::new(n, FlatSamples::F32(vec![0.5; 4]))).collect();
        let layer = Layer::new(
            (2, 2),
            attrs,
            Encoding { compression: Compression::Uncompressed, blocks: Blocks::ScanLines, line_order: LineOrder::Increasing },
            AnyChannels::sort(list),
        );
        let image = exr::image::Image::from_layers(ImageAttributes::new(IntegerBounds::new((0, 0), (2, 2))), vec![layer]);
        let mut out = Cursor::new(Vec::new());
        image.write().to_buffered(&mut out).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_preview_declaring_more_pixels_than_it_holds_is_refused_before_the_crate_reads_it() {
        let good = with_preview();
        check_previews(&good).unwrap();
        assert_eq!(decode(&good, &Limits::default()).unwrap().dimensions(), (2, 2));
        // Patch the preview to 1024x1024 (4 MiB) while its value still holds 8 bytes.
        let tag = b"preview\0preview\0";
        let at = good.windows(tag.len()).position(|w| w == tag).unwrap() + tag.len() + 4;
        let mut bad = good.clone();
        bad[at..at + 4].copy_from_slice(&1024u32.to_le_bytes());
        bad[at + 4..at + 8].copy_from_slice(&1024u32.to_le_bytes());
        for r in [check_previews(&bad), decode(&bad, &Limits::default()).map(|_| ()), read_layer(&bad, 0).map(|_| ())] {
            assert!(matches!(&r, Err(CodecError::Malformed { message, .. }) if message.contains("preview")), "{r:?}");
        }
        // A header cut off mid-attribute is left to the crate.
        check_previews(&good[..at]).unwrap();
    }

    /// A refused pixel buffer is an error, and does not abort, for half and for full float samples.
    #[test]
    fn a_refused_allocation_is_an_error() {
        let float = Image::from_f32(2, 1, ChannelLayout::Rgb, &[0.5; 6]).unwrap();
        for img in [float.convert(ChannelLayout::Rgb, SampleType::F16), float] {
            let file = encode(&img, Plan { layout: img.layout(), sample: img.sample_type() }, &EncodeOptions::default()).unwrap();
            assert_eq!(decode(&file, &Limits::default()).unwrap().data(), img.data());
            assert_eq!(crate::options::refusal::count(|| decode(&file, &Limits::default())), 1);
            // On a 3 x 2 display window: the window's buffer is the only one here too.
            let tag = b"displayWindow\0box2i\0";
            let at = file.windows(tag.len()).position(|w| w == tag).unwrap() + tag.len() + 4 + 8;
            let mut cropped = file.clone();
            cropped[at..at + 8].copy_from_slice(&[2i32.to_le_bytes(), 1i32.to_le_bytes()].concat());
            assert_eq!(decode(&cropped, &Limits::default()).unwrap().dimensions(), (3, 2));
            assert_eq!(crate::options::refusal::count(|| decode(&cropped, &Limits::default())), 1);
        }
    }

    /// Channel sampling that the reader refuses is reported before the image's buffer is allocated,
    /// and before the channels are chosen. Every allocation is refused here, so the error for a failed
    /// one would show.
    #[test]
    fn refused_channel_sampling_is_reported_before_the_buffer_is_allocated() {
        let img = Image::from_f32(2, 2, ChannelLayout::Rgb, &[0.5; 12]).unwrap();
        let mut file = encode(&img, Plan { layout: ChannelLayout::Rgb, sample: SampleType::F32 }, &EncodeOptions::default()).unwrap();
        // The first channel, B: its name, sample type and linearity, then its x and y sampling.
        let tag = b"channels\0chlist\0";
        let at = file.windows(tag.len()).position(|w| w == tag).unwrap() + tag.len() + 4 + 2 + 8;
        assert_eq!(file[at..at + 8], [1, 0, 0, 0, 1, 0, 0, 0]);
        let limits = Limits::default();
        for (sampling, malformed) in [(2u32, false), (0, true)] {
            file[at..at + 4].copy_from_slice(&sampling.to_le_bytes());
            file[at + 4..at + 8].copy_from_slice(&sampling.to_le_bytes());
            let results = crate::options::refusal::after(0, || {
                [
                    decode(&file, &limits),
                    decode_part(&file, 0, &limits),
                    decode_channels(&file, 0, &["R", "G", "B"], &limits),
                    decode_channels(&file, 0, &["Z"], &limits),
                ]
            });
            for (i, result) in results.into_iter().enumerate() {
                let error = result.map(|image| image.dimensions()).unwrap_err();
                // Subsampling is a feature that is not there; a factor of 0 is damage.
                let expected = if malformed {
                    matches!(&error, CodecError::Malformed { message, .. } if message.contains("sampling"))
                } else {
                    matches!(&error, CodecError::Unsupported { reason, .. } if reason.contains("subsampling"))
                };
                assert!(expected, "sampling {sampling}, call {i}: {error:?}");
            }
        }
    }

    #[test]
    fn encode_writes_chromaticities_attribute() {
        let img = Image::from_f32(2, 2, ChannelLayout::Rgb, &[0.5; 12]).unwrap();
        let chroma = [[0.713, 0.293], [0.165, 0.830], [0.128, 0.044], [0.32168, 0.33767]];
        let opts = EncodeOptions { exr_chromaticities: Some(chroma), ..EncodeOptions::default() };
        let encoded = encode(&img, Plan { layout: ChannelLayout::Rgb, sample: SampleType::F32 }, &opts).unwrap();
        let meta = MetaData::read_from_buffered(Cursor::new(&encoded), false).unwrap();
        let c = meta.headers[0].shared_attributes.chromaticities.unwrap();
        assert_eq!([[c.red.0, c.red.1], [c.green.0, c.green.1], [c.blue.0, c.blue.1], [c.white.0, c.white.1]], chroma);
    }
}

//! OpenEXR via the pure-Rust `exr` crate: F16/F32, Y/YA/RGB/RGBA channels,
//! lossless compression. Multi-part files (a Maya/Arnold render writes one part
//! per AOV) open the part that looks most like a colour image, with a warning
//! naming how many parts exist; [`info`] lists every part and [`decode_part`]
//! decodes a chosen one. Pixel data is taken from the data window.

mod image_stream;

use std::io::{Cursor, Seek, SeekFrom};

use exr::meta::MetaData;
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
pub(super) fn read_meta(bytes: &[u8], limits: &Limits) -> Result<MetaData, CodecError> {
    check_previews(bytes)?;
    let meta = MetaData::read_from_buffered(Cursor::new(bytes), false).map_err(err)?;
    // Flat decoding reads every part at once, so the parts' sizes are also capped together.
    let mut total: u64 = 0;
    // DWAA/DWAB parts are counted apart: they go past 2^16:1 (a flat 8192x4320 frame with 12
    // alpha-scheme mattes is about 30 KB, over 75000:1).
    let mut dwa: u64 = 0;
    let selected = if meta.requirements.has_deep_data { None } else { Some(pick_part(&meta)) };
    for (index, header) in meta.headers.iter().enumerate() {
        let size = header.layer_size;
        let (w, h) = (u32::try_from(size.0).unwrap_or(u32::MAX), u32::try_from(size.1).unwrap_or(u32::MAX));
        let bpp = header.channels.list.len().max(1) as u64 * 4;
        limits.check_bytes(w, h, bpp)?;
        let bytes = u64::from(w).saturating_mul(u64::from(h)).saturating_mul(bpp);
        total = total.saturating_add(bytes);
        if matches!(header.compression, Compression::DWAA(_) | Compression::DWAB(_)) {
            dwa = dwa.saturating_add(bytes);
        }
        let data = header.own_attributes.layer_position;
        let display = header.shared_attributes.display_window;
        let contained = data.0 >= display.position.0
            && data.1 >= display.position.1
            && i64::from(data.0) + size.0 as i64 <= i64::from(display.position.0) + display.size.0 as i64
            && i64::from(data.1) + size.1 as i64 <= i64::from(display.position.1) + display.size.1 as i64;
        if contained && (selected.is_none() || selected == Some(index)) {
            let sw = u32::try_from(display.size.0).unwrap_or(u32::MAX);
            let sh = u32::try_from(display.size.1).unwrap_or(u32::MAX);
            limits.check_bytes(sw, sh, 16)?;
        }
    }
    if total > limits.max_alloc {
        return Err(CodecError::LimitExceeded(format!("{total} bytes across {} parts exceed max_alloc {}", meta.headers.len(), limits.max_alloc)));
    }
    // The `exr` crate allocates a flat part's samples before reading its chunks, so the file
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

fn layer_to_image(layer: &Layer<AnyChannels<FlatSamples>>) -> Result<Image, CodecError> {
    let (w, h) = (layer.size.0, layer.size.1);
    let channels = &layer.channel_data.list;
    let names: Vec<_> = channels.iter().map(|c| c.name.to_string()).collect();
    let (layout, selected) =
        exr_color_channels(names.iter().map(String::as_str)).ok_or_else(|| CodecError::unsupported(F, "no R/G/B or Y channels"))?;
    let color: Vec<_> = selected.iter().map(|i| channels.get(*i).ok_or_else(|| err("selected channel is missing"))).collect::<Result<_, _>>()?;
    let all_f16 = color.iter().all(|c| matches!(c.sample_data, FlatSamples::F16(_)));
    let sample = if all_f16 { SampleType::F16 } else { SampleType::F32 };
    let npx = w * h;
    if color.iter().any(|c| c.sample_data.len() != npx) {
        return Err(err("channel sample count mismatch (subsampled channels are unsupported)"));
    }
    let data = interleave(color.iter().map(|c| Some(&c.sample_data)), sample, npx, color.len())?;
    Image::from_raw(w as u32, h as u32, layout, sample, data)
}

/// The native-order bytes of an image of `npx` pixels and `nc` channels, channel `i` read from the
/// `i`th of `planes` (`None` leaves it 0). `sample` is F16 only when every plane is, otherwise F32.
fn interleave<'a>(planes: impl Iterator<Item = Option<&'a FlatSamples>>, sample: SampleType, npx: usize, nc: usize) -> Result<Vec<u8>, CodecError> {
    let len = npx.checked_mul(nc).ok_or_else(|| CodecError::LimitExceeded("image too large".into()))?;
    if sample == SampleType::F16 {
        let mut out = alloc_zeroed::<[u8; 2]>(len)?;
        for (ci, plane) in planes.enumerate() {
            let Some(FlatSamples::F16(values)) = plane else { continue };
            for (d, v) in out.iter_mut().skip(ci).step_by(nc).zip(values) {
                *d = v.to_ne_bytes();
            }
        }
        return Ok(out.into_flattened());
    }
    let mut out = alloc_zeroed::<[u8; 4]>(len)?;
    for (ci, plane) in planes.enumerate() {
        let Some(plane) = plane else { continue };
        for (d, v) in out.iter_mut().skip(ci).step_by(nc).zip(plane.values_as_f32()) {
            *d = v.to_ne_bytes();
        }
    }
    Ok(out.into_flattened())
}

/// The display window's size when it holds the part's data window, which [`stage_image`] then
/// places the pixels on. `None` (a data window larger than or outside the display window) keeps
/// the data window's size.
fn contained_stage(header: &exr::meta::header::Header) -> Option<(i64, i64)> {
    let data = header.own_attributes.layer_position;
    let display = header.shared_attributes.display_window;
    let (dw, dh) = (header.layer_size.0 as i64, header.layer_size.1 as i64);
    let (sw, sh) = (display.size.0 as i64, display.size.1 as i64);
    let contained = data.0 >= display.position.0
        && data.1 >= display.position.1
        && i64::from(data.0) + dw <= i64::from(display.position.0) + sw
        && i64::from(data.1) + dh <= i64::from(display.position.1) + sh;
    contained.then_some((sw, sh))
}

fn stage_image(mut image: Image, header: &exr::meta::header::Header, limits: &Limits) -> Result<Image, CodecError> {
    let data = header.own_attributes.layer_position;
    let display = header.shared_attributes.display_window;
    if data == display.position && header.layer_size == display.size {
        return Ok(image);
    }
    let Some((sw, sh)) = contained_stage(header) else {
        return Ok(image);
    };
    let (w, h) = (u32::try_from(sw).map_err(err)?, u32::try_from(sh).map_err(err)?);
    limits.check_bytes(w, h, 16)?;
    let x = usize::try_from(data.0 - display.position.0).map_err(err)?;
    let y = usize::try_from(data.1 - display.position.1).map_err(err)?;
    let pixel = image.layout().channels() * image.sample_type().bytes();
    let npx = usize::try_from(w).map_err(err)?.checked_mul(usize::try_from(h).map_err(err)?).ok_or_else(|| err("EXR stage size"))?;
    let mut pixels = alloc_zeroed::<u8>(npx.checked_mul(pixel).ok_or_else(|| err("EXR stage allocation"))?)?;
    let row_len = image.width() as usize * pixel;
    for (row, source) in image.data().chunks_exact(row_len.max(1)).enumerate() {
        let dst = ((y + row) * w as usize + x) * pixel;
        pixels.get_mut(dst..dst + row_len).ok_or_else(|| err("EXR stage row"))?.copy_from_slice(source);
    }
    image = Image::from_raw(w, h, image.layout(), image.sample_type(), pixels)?;
    image
        .warnings
        .push(DecodeWarning::DisplayWindowStage { stage: (w, h), origin: (i32::try_from(x).map_err(err)?, i32::try_from(y).map_err(err)?) });
    Ok(image)
}

pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let meta = read_meta(bytes, limits)?;

    // Deep parts are rejected by the `exr` crate's reader; walk their chunks ourselves and
    // composite the samples into the flat image (a warning says what was lost).
    if meta.requirements.has_deep_data {
        let deep = super::deep_exr::decode_deep(&meta, bytes, limits)?;
        return super::deep_exr::flatten(&deep, limits);
    }

    let pick = pick_part(&meta);
    // The layer's own samples are freed before the stage is allocated.
    let image = layer_to_image(&read_layer(bytes, pick)?)?;
    let mut img = stage_image(image, &meta.headers[pick], limits)?;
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
    let info = meta.headers.get(pick).map(|h| part_info(pick, h)).ok_or_else(|| err("no parts"))?;
    if info.color_rank() == 0 {
        return Err(CodecError::unsupported(F, "no R/G/B or Y channels"));
    }
    match meta.headers.get(pick).and_then(contained_stage) {
        Some((w, h)) => {
            let (w, h) = (u32::try_from(w).map_err(err)?, u32::try_from(h).map_err(err)?);
            limits.check_bytes(w, h, 16)?;
            Ok((w, h))
        }
        None => Ok((info.width, info.height)),
    }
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
    if index >= meta.headers.len() {
        return Err(err(format!("part index {index} is out of range ({} parts)", meta.headers.len())));
    }
    let image = layer_to_image(&read_layer(bytes, index)?)?;
    stage_image(image, &meta.headers[index], limits)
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
    let layer = read_layer(bytes, index)?;
    let (w, h) = (layer.size.0, layer.size.1);
    let channels = &layer.channel_data.list;
    let npx = w * h;
    let mut picked: Vec<&AnyChannel<FlatSamples>> = Vec::with_capacity(names.len());
    for name in names {
        let c = channels.iter().find(|c| c.name.to_string() == *name).ok_or_else(|| err(format!("the part has no channel {name}")))?;
        if c.sample_data.len() != npx {
            return Err(err("channel sample count mismatch (subsampled channels are unsupported)"));
        }
        picked.push(c);
    }
    let base = |c: &AnyChannel<FlatSamples>| -> String { base_channel_name(&c.name.to_string()).to_string() };
    let has = |n: &str| picked.iter().any(|c| base(c) == n);
    let (layout, order): (ChannelLayout, Vec<Option<usize>>) = if has("R") && has("G") && has("B") {
        let at = |n: &str| picked.iter().position(|c| base(c) == n);
        match has("A").then(|| at("A")) {
            Some(a) => (ChannelLayout::Rgba, vec![at("R"), at("G"), at("B"), a]),
            None => (ChannelLayout::Rgb, vec![at("R"), at("G"), at("B"), None]),
        }
    } else if has("Y") {
        let y = picked.iter().position(|c| base(c) == "Y");
        match picked.iter().position(|c| base(c) == "A") {
            Some(a) => (ChannelLayout::GrayA, vec![y, Some(a)]),
            None => (ChannelLayout::Gray, vec![y]),
        }
    } else if picked.len() == 1 {
        (ChannelLayout::Gray, vec![Some(0)])
    } else {
        return Err(CodecError::unsupported(F, "the named channels are no R/G/B or Y set"));
    };
    let all_f16 = picked.iter().all(|c| matches!(c.sample_data, FlatSamples::F16(_)));
    let sample = if all_f16 { SampleType::F16 } else { SampleType::F32 };
    // The None slots sit past the layout's own channels (the absent A of an RGB pick) and
    // are skipped, so the buffer keeps its pixel stride.
    let planes = order.iter().map(|pick| pick.and_then(|i| picked.get(i)).map(|c| &c.sample_data));
    let data = interleave(planes, sample, npx, layout.channels())?;
    Image::from_raw(w as u32, h as u32, layout, sample, data).map_err(|e| CodecError::encode(F, e))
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
        use exr::math::Vec2;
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
    use exr::meta::attribute::Preview;
    use exr::prelude::{ImageAttributes, IntegerBounds};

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
            // On a 3 x 2 display window: the window's own buffer comes second.
            let tag = b"displayWindow\0box2i\0";
            let at = file.windows(tag.len()).position(|w| w == tag).unwrap() + tag.len() + 4 + 8;
            let mut cropped = file.clone();
            cropped[at..at + 8].copy_from_slice(&[2i32.to_le_bytes(), 1i32.to_le_bytes()].concat());
            assert_eq!(decode(&cropped, &Limits::default()).unwrap().dimensions(), (3, 2));
            assert_eq!(crate::options::refusal::count(|| decode(&cropped, &Limits::default())), 2);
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

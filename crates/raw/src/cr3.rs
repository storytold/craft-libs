//! Canon CR3 container, camera metadata and sensor geometry.
//!
//! Sources: Laurent Clévy's public CR3 format description (`CMP1`, `CDI1/IAD1`, `CMT3`),
//! <https://github.com/lclevy/canon_cr3/blob/master/readme.md>, and ExifTool's published Canon
//! tag-name tables (`SensorInfo`, `ColorData9`…`ColorData12`, `LensModel`),
//! <https://exiftool.org/TagNames/Canon.html>. No third-party decoder source was consulted.
//!
//! `IAD1` stores the valid sensor area separately from the recommended image crop. Both use inclusive
//! sensor offsets. The CFA is anchored at the full sensor's origin; cropping shifts its phase later.
//!
//! The in-camera aspect ratio (3:2, 4:3, 16:9, 1:1 ...) is not applied to the sensor data: the raw always
//! holds the whole image. The maker note's `AspectInfo` (tag `0x009a`; ExifTool names `AspectRatio`,
//! `CroppedImageWidth`, `CroppedImageHeight`, `CroppedImageLeft`, `CroppedImageTop`) holds the shot's rectangle
//! as five 32-bit values, measured from the top-left of the recommended image crop (the "Canon image", whose
//! size is ExifTool's `CanonImageWidth` x `CanonImageHeight`). That rectangle replaces the crop. Established
//! on the CC0 PowerShot SX70 HS, EOS 250D, PowerShot G5 X Mark II and EOS M6 Mark II samples shot at 3:2, 4:3,
//! 16:9 and 1:1: the rectangle is centred, has the shot's aspect, and files shot at the sensor's own aspect
//! store the whole image.
//! Unknown camera metadata versions are ignored rather than assigned a guessed white balance.

use crate::crx;
use crate::shared::{aspect_crop, black_from_columns, white_from_data};
use crate::{BlackLevel, Camera, Cfa, ColorData, Limits, Mode, OpcodeLists, Orientation, RawData, RawError, RawFormat, RawImage, Rect, Result};
use craft_metadata::cr3::{Cr3ImageArea, Cr3Track, Cr3TrackKind, parse_cr3};
use craft_tiff::{Ifd, Tiff};

const SENSOR_INFO: u16 = 0x00e0;
const COLOR_DATA: u16 = 0x4001;

/// Pick the first largest raw track. Equal-sized later tracks can be the Dual Pixel delta, which
/// must never replace the main sensor image. An invalid full-size descriptor is reported, not
/// silently replaced with the reduced raw preview.
pub(crate) fn main_track(tracks: &[Cr3Track]) -> Option<&Cr3Track> {
    let mut best = None;
    let mut best_area = 0u64;
    for track in tracks {
        if let Cr3TrackKind::Raw { width, height, .. } = track.kind {
            let area = u64::from(width) * u64::from(height);
            if area > best_area {
                best = Some(track);
                best_area = area;
            }
        }
    }
    best
}

fn cfa(pattern: u8) -> Option<Cfa> {
    let name = match pattern {
        0 => "RGGB",
        1 => "GRBG",
        2 => "GBRG",
        3 => "BGGR",
        _ => return None,
    };
    Some(Cfa::bayer_static(name))
}

/// Inclusive offsets, clipped to the sample dimensions (some Canon crop-mode files record right
/// and bottom borders a few pixels beyond the encoded image).
fn inclusive_rect(bounds: [u16; 4], width: usize, height: usize) -> Option<Rect> {
    let [left, top, right, bottom] = bounds.map(usize::from);
    if left >= width || top >= height || right < left || bottom < top {
        return None;
    }
    let end_x = right.checked_add(1)?.min(width);
    let end_y = bottom.checked_add(1)?.min(height);
    Some(Rect::new(left, top, end_x.checked_sub(left)?, end_y.checked_sub(top)?))
}

fn relative_crop(crop: Rect, active: Rect) -> Option<Rect> {
    let x = crop.x.checked_sub(active.x)?;
    let y = crop.y.checked_sub(active.y)?;
    if crop.width < 2 || crop.height < 2 || x.checked_add(crop.width)? > active.width || y.checked_add(crop.height)? > active.height {
        return None;
    }
    Some(Rect::new(x, y, crop.width, crop.height))
}

fn sensor_crop(maker: Option<&Ifd>, width: usize, height: usize) -> Option<Rect> {
    let data = maker?.u64s(SENSOR_INFO)?;
    let bounds = data.get(5..9)?;
    inclusive_rect(
        [
            u16::try_from(*bounds.first()?).ok()?,
            u16::try_from(*bounds.get(1)?).ok()?,
            u16::try_from(*bounds.get(2)?).ok()?,
            u16::try_from(*bounds.get(3)?).ok()?,
        ],
        width,
        height,
    )
}

fn geometry(area: Option<&Cr3ImageArea>, maker: Option<&Ifd>, width: usize, height: usize) -> (Rect, Rect) {
    let area = area.filter(|a| usize::from(a.width) == width && usize::from(a.height) == height);
    let sensor = sensor_crop(maker, width, height);
    let mut active = area.and_then(|a| a.active).and_then(|b| inclusive_rect(b, width, height)).or(sensor).unwrap_or(Rect::new(0, 0, width, height));
    // The recommended crop. `AspectInfo` is measured from its origin, so it is applied on top of it.
    let stated = area.and_then(|a| inclusive_rect(a.crop, width, height)).or(sensor);
    let mut recommended = stated.and_then(|c| relative_crop(c, active));
    // Some crop-mode files (EOS R5 Mark II APS-C, 5376 x 3574) state an active area that starts in the dark
    // columns and stops short of the image, while their recommended crop lies on the image (measured: columns
    // 132..~256 sit at the black level, the image runs to the right edge). The recommended crop is then the
    // valid area.
    if recommended.is_none()
        && let Some(c) = stated.filter(|c| c.width >= 2 && c.height >= 2)
    {
        active = c;
        recommended = Some(Rect::new(0, 0, c.width, c.height));
    }
    let crop = recommended.map(|c| aspect_crop(maker, c).unwrap_or(c)).unwrap_or(Rect::new(0, 0, active.width, active.height));
    (active, crop)
}

#[derive(Default)]
struct CameraLevels {
    wb: Option<[f32; 3]>,
    black: Option<[f32; 4]>,
    white: Option<f32>,
}

/// The Kelvin scale of a body without colour matrices, from the presets in `ColorData` (see [`crate::cr2`] for the
/// record layout): Daylight, Shade, Cloudy, Tungsten and Flash at their stated temperatures. Word positions from
/// `exiftool -v3` run as a black-box tool on files of each version: versions 16-19 Daylight at word 136, 32 and 33 at
/// 150, 34 and 48 at 205 (each with Flash thirty words after Daylight), 64 to 66 at 110 with Flash twenty-five
/// after (no Auto / Measured / Kelvin records in these). Other versions give none.
fn kelvin_presets(maker: Option<&Ifd>) -> Option<crate::kelvin::KelvinPresets> {
    let v = maker?.u64s(COLOR_DATA)?;
    let rows = match v.first().copied()? {
        16..=19 => crate::cr2::preset_records(136, 166),
        32 | 33 => crate::cr2::preset_records(150, 180),
        34 | 48 => crate::cr2::preset_records(205, 235),
        64..=66 => crate::cr2::preset_records(110, 135),
        _ => return None,
    };
    crate::cr2::presets_at(&v, &rows)
}

/// Canon's versioned word arrays. Offsets are word indices from the published tag tables, not
/// byte offsets. The four as-shot WB values are R, G, G, B, independent of the CFA layout.
/// A version without a white-level offset takes its white level from the data (see `docs/cr3.md`).
fn camera_levels(maker: Option<&Ifd>, bits: u8) -> CameraLevels {
    let Some(values) = maker.and_then(|m| m.u64s(COLOR_DATA)) else { return CameraLevels::default() };
    let offsets = match values.first().copied() {
        Some(16..=19) => (71, 329, Some(797)),
        Some(32 | 33) => (85, 343, Some(811)),
        Some(34 | 48) => (105, 363, Some(641)),
        Some(64 | 65) => (105, 383, Some(661)),
        Some(66) => (105, 383, None),
        _ => return CameraLevels::default(),
    };
    let full = ((1u32 << u32::from(bits.clamp(1, 16))) - 1) as f32;
    let quadruple = |at: usize| -> Option<[f32; 4]> {
        let v = values.get(at..at + 4)?;
        Some([*v.first()? as f32, *v.get(1)? as f32, *v.get(2)? as f32, *v.get(3)? as f32])
    };
    let wb = quadruple(offsets.0).and_then(|[r, g1, g2, b]| {
        let green = (g1 + g2) * 0.5;
        if !(64.0..=32767.0).contains(&green) || (g1 - g2).abs() > green * 0.1 {
            return None;
        }
        let red = r / green;
        let blue = b / green;
        ((0.1..8.0).contains(&red) && (0.1..8.0).contains(&blue)).then_some([red, 1.0, blue])
    });
    let black = quadruple(offsets.1).filter(|v| v.iter().any(|&b| b > 0.0) && v.iter().all(|&b| b >= 0.0 && b < full * 0.5));
    let max_black = black.map(|v| v.into_iter().fold(0.0f32, f32::max)).unwrap_or(0.0);
    let white = offsets.2.and_then(|at| values.get(at)).map(|&v| v as f32).filter(|&v| v > max_black && v >= full * 0.5 && v <= full);
    CameraLevels { wb, black, white }
}

fn black_at_active(levels: [f32; 4], pattern: u8, active: Rect) -> BlackLevel {
    // Convert Canon's channel order to full-sensor site order, then shift to the active origin.
    let sites = match pattern {
        1 => [1, 0, 3, 2],
        2 => [2, 3, 0, 1],
        3 => [3, 2, 1, 0],
        _ => [0, 1, 2, 3],
    };
    let values = (0..4)
        .map(|i| {
            let x = (active.x + i % 2) % 2;
            let y = (active.y + i / 2) % 2;
            levels.get(*sites.get(y * 2 + x).unwrap_or(&0)).copied().unwrap_or(0.0)
        })
        .collect();
    BlackLevel { repeat_rows: 2, repeat_cols: 2, values, delta_h: vec![], delta_v: vec![] }
}

/// Orientation metadata usable for embedded-preview fallback even when the raw track is unsupported.
pub(crate) fn orientation(bytes: &[u8]) -> Option<u16> {
    let container = parse_cr3(bytes)?;
    let cmt1 = container.cmt.first().and_then(|b| *b).and_then(|b| Tiff::parse(b).ok())?;
    Some(cmt1.ifds.first()?.u16(craft_tiff::tags::ORIENTATION).unwrap_or(1))
}

pub(crate) fn decode(bytes: &[u8], mode: Mode, limits: &Limits) -> Result<RawImage> {
    let container = parse_cr3(bytes).ok_or(RawError::NotRaw)?;
    let track = main_track(&container.tracks).ok_or_else(|| RawError::Unsupported("CR3 without a Bayer raw track".into()))?;
    let coding = track.compression(bytes).ok_or_else(|| RawError::Corrupt("CR3 raw track has an invalid CMP1 descriptor".into()))?;
    if coding.planes != 4 || !matches!(coding.encoding, 0 | 3) {
        return Err(RawError::Unsupported(format!("Canon CR3 encoding {} with {} planes", coding.encoding, coding.planes)));
    }
    let (width, height) = (coding.width as usize, coding.height as usize);
    let samples = width.checked_mul(height).filter(|&n| n > 0 && n <= limits.samples()).ok_or(RawError::Limit("CR3 sensor dimensions"))?;
    let cfa = cfa(coding.cfa_pattern).ok_or_else(|| RawError::Unsupported(format!("Canon CR3 CFA {}", coding.cfa_pattern)))?;
    let (offset, len) = track.data.ok_or_else(|| RawError::Corrupt("CR3 raw sample outside file".into()))?;
    let sample =
        offset.checked_add(len).and_then(|end| bytes.get(offset..end)).ok_or_else(|| RawError::Corrupt("CR3 raw sample outside file".into()))?;
    if coding.header_size as usize > sample.len() {
        return Err(RawError::Corrupt("CR3 coding header outside sample".into()));
    }
    if coding.encoding == 3 {
        if track.raw_sample_count(bytes) != Some(1) {
            return Err(RawError::Unsupported("Canon CR3 encoding 3 requires a single raw sample".into()));
        }
        if track.has_extended_compression(bytes) {
            return Err(RawError::Unsupported("Canon CRX extended encoding 3 descriptor".into()));
        }
    }
    crx::validate(sample, &coding)?;
    let data = match mode {
        Mode::Full => {
            let data = crx::decode(sample, &coding)?;
            if data.len() != samples {
                return Err(RawError::Corrupt("CR3 decoded sample count does not match CMP1".into()));
            }
            data
        }
        Mode::Header => vec![],
    };
    let static_maker = container.cmt.get(2).and_then(|b| *b).and_then(|b| Tiff::parse(b).ok());
    let maker = static_maker.as_ref().and_then(|m| m.ifds.first());
    // Retain only the first useful timed maker note: repeated CTMD records must not accumulate
    // independent copies of every bounded TIFF value in memory.
    // Records aliasing the same bytes are parsed once, and all parses share a budget of twice the file (at least 1 MiB);
    // a record past what is left is skipped, a later smaller one still parsed.
    let mut seen = std::collections::HashSet::new();
    let mut left = bytes.len().saturating_mul(2).max(1 << 20);
    let timed_maker = container
        .timed_exif(bytes)
        .into_iter()
        .filter(|b| b.tag == 0x927c)
        .filter(|b| seen.insert((b.data.as_ptr() as usize, b.data.len())))
        .filter(|b| match left.checked_sub(b.data.len()) {
            Some(rest) => {
                left = rest;
                true
            }
            None => false,
        })
        .filter_map(|b| Tiff::parse(b.data).ok())
        .find(|t| t.ifds.first().is_some_and(|m| m.contains(COLOR_DATA)));
    let color_maker = timed_maker.as_ref().and_then(|t| t.ifds.first()).or(maker);
    let area = track.image_area(bytes);
    let (active, crop) = geometry(area.as_ref(), maker, width, height);
    let levels = camera_levels(color_maker, coding.bit_depth);
    let black = match levels.black {
        Some(levels) => black_at_active(levels, coding.cfa_pattern, active),
        None if active.x >= 8 => black_from_columns(&data, width, 2..active.x - 2, active.y..active.y + active.height, active),
        None => BlackLevel::uniform(0.0),
    };
    let white = levels.white.unwrap_or_else(|| white_from_data(&data, u32::from(coding.bit_depth)));
    // CMT1 is the file's IFD0: orientation, make and model
    let cmt1 = container.cmt.first().and_then(|b| *b).and_then(|b| Tiff::parse(b).ok());
    let ifd0 = cmt1.as_ref().and_then(|t| t.ifds.first());
    let mut image = RawImage {
        format: RawFormat::Cr3,
        width,
        height,
        cpp: 1,
        data: RawData::U16(data),
        cfa: Some(cfa),
        bits: u32::from(coding.bit_depth),
        black,
        white: vec![white],
        active_area: active,
        crop,
        orientation: Orientation::from_exif(ifd0.and_then(|i| i.u16(craft_tiff::tags::ORIENTATION)).unwrap_or(1)),
        color: ColorData { kelvin_presets: kelvin_presets(color_maker), ..Default::default() },
        wb_multipliers: levels.wb,
        linearized: false,
        linearization_table: None,
        pixel_aspect: 1.0,
        opcodes: OpcodeLists::default(),
        camera: ifd0.map(Camera::from_ifd0).unwrap_or_default(),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        notices: Default::default(),
        level_sources: Default::default(),
    };
    // Canon's stated white level can sit below where the sensor saturates (see `docs/cr3.md` → White level). A
    // white level measured from the data is already the top of the data.
    if mode == Mode::Full && levels.white.is_some() {
        extend_white(&mut image);
    }
    image.validate_for(mode)?;
    Ok(image)
}

/// Above the stated white level the search runs on coarse bins of this share of the range above black: a plateau
/// made by a digital ISO pull (Canon's −⅓-stop ISOs) is spread over a few hundred values, not one.
const ABOVE_BIN: f32 = 1.0 / 128.0;
/// Samples above the stated white level worth acting on: at least this share of the samples read, and
/// `ABOVE_MIN` of them.
const ABOVE_SHARE: f64 = 1e-5;
const ABOVE_MIN: u64 = 64;
/// A saturation plateau above the stated white level holds at least `PLATEAU_MIN` samples of its colour, and at
/// least `PLATEAU_SPIKE` times the mean of the `PLATEAU_REFERENCE` bins below it (skipping the one right under the
/// plateau, which a spread plateau spills into)...
const PLATEAU_MIN: u64 = 32;
const PLATEAU_SPIKE: f64 = 3.0;
const PLATEAU_REFERENCE: usize = 8;
/// ...and has next to nothing above it: at most this share of the plateau lies more than two bins over its peak.
const PLATEAU_MAX_ABOVE: f64 = 0.02;
/// Samples at the top of the data that are strays, not where the data ends.
const STRAYS: u64 = 16;

/// Where the sensor saturates when the samples run past Canon's stated white level: the lowest lower edge of a
/// colour's pile-up above that level, or the top of the bit depth when no pile-up is found but the data reaches that
/// top. `None` when next to nothing lies above the stated level, when the data ends under the top without piling up
/// (no measured saturation point), or when the image isn't single-plane CFA data with sane levels.
///
/// A sample above the stated level counts only when a same-colour neighbour is above it too: saturation covers an
/// area, while a hot pixel stands alone. A few dozen hot pixels at the top of the bit depth (a long night exposure)
/// would otherwise hide a pulled ISO's plateau far under it and leave that plateau unclipped.
fn saturation_above_white(image: &RawImage) -> Option<f32> {
    if image.format != RawFormat::Cr3 || image.cpp != 1 || !(1..=16).contains(&image.bits) {
        return None;
    }
    let (RawData::U16(data), Some(cfa)) = (&image.data, &image.cfa) else { return None };
    let full = ((1u32 << image.bits) - 1) as f32;
    let (white, black) = (image.white_at(0), image.black.mean());
    let a = image.active_area;
    let fits = |start: usize, len: usize, max: usize| start.checked_add(len).is_some_and(|end| end <= max);
    // a hostile file can state any levels: NaN, negative, inverted or per-sample ones are left alone
    let usable = black.is_finite()
        && white.is_finite()
        && black >= 0.0
        && white > black
        && white < full
        && image.white.iter().all(|&w| w == white)
        && cfa.valid()
        && image.width.checked_mul(image.height) == Some(data.len())
        && a.width > 0
        && a.height > 0
        && fits(a.x, a.width, image.width)
        && fits(a.y, a.height, image.height);
    if !usable {
        return None;
    }
    // coarse bins over the upper half of the range, reaching `PLATEAU_REFERENCE` + 1 bins under the stated level when
    // that is lower, so a plateau just over a low stated level has its full reference too
    let bin = ((ABOVE_BIN * (full - black)) as usize).max(1);
    let under = ((PLATEAU_REFERENCE + 1) * bin) as f32;
    let base = (black + 0.5 * (full - black)).min(white - under).max(black).floor() as usize;
    let top = full as usize;
    let bins = top.saturating_sub(base) / bin + 1;
    let mut hist = vec![[0u64; 3]; bins];
    // integer samples above `white` are those above its floor (`white` is finite, in 0..full)
    let white_floor = white as usize;
    let (right, bottom) = (a.x + a.width, a.y + a.height);
    let bright = |x: usize, y: usize| data.get(y * image.width + x).is_some_and(|&v| usize::from(v) > white_floor);
    let (pw, ph) = (cfa.width, cfa.height);
    let not_alone = |x: usize, y: usize| {
        (x >= a.x + pw && bright(x - pw, y))
            || (x + pw < right && bright(x + pw, y))
            || (y >= a.y + ph && bright(x, y - ph))
            || (y + ph < bottom && bright(x, y + ph))
    };
    let (mut read, mut above, mut at_top) = (0u64, 0u64, 0u64);
    for y in (a.y..bottom).step_by(crate::shared::sample_row_step(a.height)) {
        let Some(row) = data.get(y * image.width + a.x..).and_then(|r| r.get(..a.width)) else { continue };
        for (x, &v) in (a.x..).zip(row) {
            read += 1;
            let v = usize::from(v);
            if v < base {
                continue;
            }
            if v > white_floor {
                if !not_alone(x, y) {
                    continue;
                }
                above += 1;
                at_top += u64::from(v >= top);
            }
            if let Some(h) = hist.get_mut((v - base) / bin) {
                h[usize::from(cfa.color_at(x, y).min(2))] += 1;
            }
        }
    }
    if (above as f64) < (read as f64 * ABOVE_SHARE).max(ABOVE_MIN as f64) {
        return None;
    }
    // the bin holding the stated level: a pile-up can start in it (a stated level just under a spread plateau)
    let first = white_floor.saturating_sub(base) / bin;
    let pile_up = |c: usize| {
        let count = |i: usize| hist.get(i).map_or(0, |h| h[c]);
        // a pile-up is the top of the data (a few strays above it aside), not its busiest bin: a bright sky just over
        // the stated level can hold more samples than a small clipped patch
        let mut strays = 0;
        let top = (first..bins).rev().find(|&i| {
            strays += count(i);
            strays > STRAYS
        })?;
        let peak = (top.saturating_sub(2).max(first)..=top).max_by_key(|&i| (count(i), i))?;
        let n = count(peak);
        // the mean of the bins the reference range holds: fewer than `PLATEAU_REFERENCE` only next to black
        let below = peak.saturating_sub(1 + PLATEAU_REFERENCE)..peak.saturating_sub(1);
        let reference = below.clone().map(count).sum::<u64>() as f64 / below.len().max(1) as f64;
        let spike = PLATEAU_SPIKE * reference.max(1.0);
        let beyond: u64 = (peak + 3..bins).map(count).sum();
        if (n as f64) < spike || n < PLATEAU_MIN || beyond as f64 > PLATEAU_MAX_ABOVE * n as f64 {
            return None;
        }
        // a spread plateau covers the bins under its peak that still stand out from the reference
        let mut edge = peak;
        while edge > first && count(edge - 1) as f64 >= spike && count(edge - 1) * 2 >= n {
            edge -= 1;
        }
        Some(((base + edge * bin) as f32).clamp(white, full))
    };
    // No pile-up found: data that reaches the top of the bit depth piles up there behind a busy patch of light that
    // the bins can't tell from it; data that ends under the top has no measured saturation point and keeps the stated
    // level. A pile-up at or just over the stated level keeps it too.
    let level = match (0..3).filter_map(pile_up).reduce(f32::min) {
        Some(level) => level,
        None if at_top > STRAYS => full,
        None => return None,
    };
    (level > white + 1.0).then_some(level)
}

/// Raise Canon's stated white level to [`saturation_above_white`] and add the change to the baseline exposure, so
/// samples under the old level render as before while those above it stay real light instead of counting as
/// clipped. The samples are not touched. A header-only decode can't see the samples, so a full decode's
/// `baseline_exposure` minus the probe's is how far the white level was raised, in stops.
fn extend_white(image: &mut RawImage) -> bool {
    if !image.color.baseline_exposure.is_finite() {
        return false;
    }
    let Some(level) = saturation_above_white(image) else { return false };
    let (old, black) = (image.white_at(0), image.black.mean());
    let ev = (f64::from(level - black) / f64::from(old - black)).log2();
    if !ev.is_finite() || ev <= 0.0 {
        return false;
    }
    image.white.fill(level);
    image.color.baseline_exposure += ev;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::ASPECT_INFO;
    use craft_tiff::{IfdBuilder, Value};

    /// The presets of each verified `ColorData` version read back at their stated temperatures; other versions, short
    /// arrays and records that don't make a curve give none.
    #[test]
    fn color_data_presets_by_version() {
        let records = [(2013u16, 1479u16, 5200u16), (2300, 1280, 7000), (2153, 1374, 6000), (1442, 2089, 3200), (2203, 1371, 6156)];
        for (version, daylight, flash) in
            [(16, 136, 166), (19, 136, 166), (32, 150, 180), (33, 150, 180), (34, 205, 235), (48, 205, 235), (64, 110, 135), (66, 110, 135)]
        {
            let mut words = vec![0u16; 300];
            words[0] = version;
            for (i, (r, b, k)) in records.into_iter().enumerate() {
                let at = if i == 4 { flash } else { daylight + 5 * i };
                words[at..at + 5].copy_from_slice(&[r, 1024, 1024, b, k]);
            }
            let ifd = |w: Vec<u16>| {
                let b = IfdBuilder::new().with(COLOR_DATA, Value::Short(w));
                let bytes = craft_tiff::TiffWriter::new(craft_tiff::ByteOrder::Little, false).write(&[b]).unwrap();
                Tiff::parse(&bytes).unwrap().ifds.remove(0)
            };
            let p = kelvin_presets(Some(&ifd(words.clone()))).unwrap_or_else(|| panic!("{version}"));
            let pts = p.points();
            assert!(
                pts.iter().any(|&(k, m)| k == 7000.0 && (m[0] - 2300.0 / 1024.0).abs() < 1e-6 && (m[2] - 1280.0 / 1024.0).abs() < 1e-6),
                "{version}: {pts:?}"
            );
            assert_eq!(pts.len(), 5, "{version}");
            assert!(kelvin_presets(Some(&ifd(words[..flash].to_vec()))).is_none(), "{version}: short");
            words[0] = 255;
            assert!(kelvin_presets(Some(&ifd(words))).is_none(), "{version}: unknown");
        }
        assert!(kelvin_presets(None).is_none());
    }

    fn maker(version: u16, wb_at: usize, black_at: usize, white_at: usize) -> Ifd {
        let mut words = vec![0u16; white_at + 1];
        words[0] = version;
        words[wb_at..wb_at + 4].copy_from_slice(&[2048, 1024, 1024, 1536]);
        words[black_at..black_at + 4].copy_from_slice(&[100, 101, 102, 103]);
        words[white_at] = 15000;
        let b = IfdBuilder::new().with(COLOR_DATA, Value::Short(words));
        let bytes = craft_tiff::TiffWriter::new(craft_tiff::ByteOrder::Little, false).write(&[b]).unwrap();
        Tiff::parse(&bytes).unwrap().ifds.remove(0)
    }

    fn box_bytes(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(body);
        b
    }

    fn track(entry: &[u8], offset: u64, size: u32) -> Vec<u8> {
        let mapping = [0u32, 1, 1, 1, 1].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>();
        track_with_mapping(entry, offset, size, &mapping)
    }

    fn track_with_mapping(entry: &[u8], offset: u64, size: u32, mapping: &[u8]) -> Vec<u8> {
        track_with_table(entry, offset, size, b"stsc", mapping)
    }

    fn track_with_table(entry: &[u8], offset: u64, size: u32, table: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut stsd = vec![0u8; 4];
        stsd.extend(1u32.to_be_bytes());
        stsd.extend(entry);
        let mut stsz = vec![0u8; 4];
        stsz.extend(size.to_be_bytes());
        stsz.extend(1u32.to_be_bytes());
        let mut co64 = vec![0u8; 4];
        co64.extend(1u32.to_be_bytes());
        co64.extend(offset.to_be_bytes());
        let mapping = [0u32, 1, 1, 1, 1].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>();
        let offsets = if table == b"stco" { box_bytes(b"stco", payload) } else { box_bytes(b"co64", if table == b"co64" { payload } else { &co64 }) };
        let tables = [
            box_bytes(b"stsd", &stsd),
            box_bytes(b"stsc", if table == b"stsc" { payload } else { &mapping }),
            box_bytes(b"stsz", if table == b"stsz" { payload } else { &stsz }),
            offsets,
        ]
        .concat();
        box_bytes(b"trak", &box_bytes(b"mdia", &box_bytes(b"minf", &box_bytes(b"stbl", &tables))))
    }

    fn synthetic_header() -> Vec<u8> {
        synthetic_header_with(None)
    }

    fn synthetic_header_with(aspect: Option<[u32; 5]>) -> Vec<u8> {
        use craft_tiff::{ByteOrder, TiffWriter, tags as t};
        let tiff = |b: IfdBuilder| TiffWriter::new(ByteOrder::Little, false).write(&[b]).unwrap();
        let cmt1 = tiff(
            IfdBuilder::new()
                .with(t::MAKE, Value::Ascii("Canon".into()))
                .with(t::MODEL, Value::Ascii("EOS Test".into()))
                .with(t::ORIENTATION, Value::Short(vec![6])),
        );
        let cmt2 = tiff(IfdBuilder::new().with(t::ISO_SPEED, Value::Short(vec![800])));
        let mut cmt3 = IfdBuilder::new()
            .with(SENSOR_INFO, Value::Short(vec![34, 64, 48, 1, 1, 6, 4, 61, 45]))
            .with(0x0095, Value::Ascii("RF-S18-45mm F4.5-6.3 IS STM".into()));
        if let Some(a) = aspect {
            cmt3 = cmt3.with(ASPECT_INFO, Value::Long(a.to_vec()));
        }
        let cmt3 = tiff(cmt3);
        let mut canon = vec![0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48];
        canon.extend([box_bytes(b"CMT1", &cmt1), box_bytes(b"CMT2", &cmt2), box_bytes(b"CMT3", &cmt3)].concat());
        let mut coding = vec![0u8; 52];
        coding[0..2].copy_from_slice(&0xff00u16.to_be_bytes());
        coding[2..4].copy_from_slice(&48u16.to_be_bytes());
        coding[4..6].copy_from_slice(&0x100u16.to_be_bytes());
        for (at, value) in [(8, 64u32), (12, 48), (16, 32), (20, 48), (28, 216)] {
            coding[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        coding[24] = 14;
        coding[25] = 0x40;
        let mut area = vec![0u8; 48];
        for (at, value) in [
            (4, 64u16),
            (6, 48),
            (10, 2),
            (16, 6),
            (18, 4),
            (20, 61),
            (22, 45),
            (28, 3),
            (30, 47),
            (32, 4),
            (36, 63),
            (38, 1),
            (40, 4),
            (42, 2),
            (44, 63),
            (46, 47),
        ] {
            area[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
        let mut craw = vec![0u8; 82];
        craw[24..26].copy_from_slice(&64u16.to_be_bytes());
        craw[26..28].copy_from_slice(&48u16.to_be_bytes());
        craw.extend(box_bytes(b"CMP1", &coding));
        craw.extend(box_bytes(b"CDI1", &[vec![0u8; 4], box_bytes(b"IAD1", &area)].concat()));
        let levels = maker(48, 105, 363, 641).value(COLOR_DATA).unwrap().clone();
        let dynamic_maker = tiff(IfdBuilder::new().with(COLOR_DATA, levels));
        let mut item = ((dynamic_maker.len() + 8) as u32).to_le_bytes().to_vec();
        item.extend(0x927cu32.to_le_bytes());
        item.extend(dynamic_maker);
        let mut timed = vec![0u8; 12];
        timed[0..4].copy_from_slice(&((12 + item.len()) as u32).to_le_bytes());
        timed[4..6].copy_from_slice(&8u16.to_le_bytes());
        timed.extend(item);
        // Two tiles, each with four one-byte lossless plane streams. Header
        // probing checks the complete marker layout without decoding entropy.
        let mut sample = Vec::new();
        let marker = |out: &mut Vec<u8>, code: u16, size: u32, flags: u32| {
            out.extend(code.to_be_bytes());
            out.extend(8u16.to_be_bytes());
            out.extend(size.to_be_bytes());
            out.extend(flags.to_be_bytes());
        };
        for tile in 0..2 {
            marker(&mut sample, 0xff01, 4, tile << 16);
            for plane in 0..4 {
                marker(&mut sample, 0xff02, 1, (plane << 28) | 0x0800_0000);
                marker(&mut sample, 0xff03, 1, 0x0020_0000);
            }
        }
        assert_eq!(sample.len(), 216);
        sample.extend([0x1e; 8]);
        let moov =
            [box_bytes(b"uuid", &canon), track(&box_bytes(b"CRAW", &craw), 4096, 224), track(&box_bytes(b"CTMD", &[]), 4320, timed.len() as u32)]
                .concat();
        let mut file = box_bytes(b"ftyp", b"crx \0\0\0\x01crx isom");
        file.extend(box_bytes(b"moov", &moov));
        assert!(file.len() < 4096);
        file.resize(4096, 0);
        file.extend(sample);
        file.extend(timed);
        file
    }

    #[test]
    fn header_reads_timed_white_balance_and_distinct_geometry() {
        let bytes = synthetic_header();
        let image = decode(&bytes, Mode::Header, &Limits::default()).unwrap();
        assert_eq!((image.width, image.height, image.bits), (64, 48, 14));
        assert_eq!(image.active_area, Rect::new(4, 2, 60, 46));
        assert_eq!(image.crop, Rect::new(2, 2, 56, 42));
        assert_eq!(image.wb_multipliers, Some([2.0, 1.0, 1.5]));
        assert_eq!(image.black.values, vec![100.0, 101.0, 102.0, 103.0]);
        assert_eq!(image.white, vec![15000.0]);
        assert_eq!(image.info().developed_size(), (56, 42));
        assert_eq!((image.camera.make.as_deref(), image.camera.model.as_deref()), (Some("Canon"), Some("EOS Test")));
        assert_eq!(image.orientation, crate::Orientation::Rotate90);
        assert!(image.data.is_empty());
        assert!(decode(&bytes[..4200], Mode::Header, &Limits::default()).is_err());
    }

    #[test]
    fn aspect_info_replaces_the_crop() {
        // 16:9 inside the 56 x 42 recommended crop at (2, 2): 56 x 30, 6 rows down.
        let bytes = synthetic_header_with(Some([7, 56, 30, 0, 6]));
        let image = decode(&bytes, Mode::Header, &Limits::default()).unwrap();
        assert_eq!(image.active_area, Rect::new(4, 2, 60, 46));
        assert_eq!(image.crop, Rect::new(2, 8, 56, 30));
        assert_eq!(image.info().developed_size(), (56, 30));
        // 1:1 with a left offset.
        let image = decode(&synthetic_header_with(Some([1, 42, 42, 7, 0])), Mode::Header, &Limits::default()).unwrap();
        assert_eq!(image.crop, Rect::new(9, 2, 42, 42));
        // The whole image, as stored for a shot at the sensor's own aspect, changes nothing.
        let image = decode(&synthetic_header_with(Some([0, 56, 42, 0, 0])), Mode::Header, &Limits::default()).unwrap();
        assert_eq!(image.crop, Rect::new(2, 2, 56, 42));
    }

    #[test]
    fn aspect_info_that_does_not_fit_is_ignored() {
        for bad in [[7, 57, 30, 0, 6], [7, 56, 30, 0, 13], [7, 56, 30, 1, 6], [7, 1, 30, 0, 0], [7, 56, 0, 0, 0], [7, u32::MAX, 30, 0, 0]] {
            let image = decode(&synthetic_header_with(Some(bad)), Mode::Header, &Limits::default()).unwrap();
            assert_eq!(image.crop, Rect::new(2, 2, 56, 42), "{bad:?}");
        }
    }

    /// Some crop-mode files (EOS R5 Mark II 7883) record a recommended crop that reaches past their stated active
    /// area, which starts in dark columns. The recommended crop is then the valid area (no black band on the left),
    /// and `AspectInfo` applies from its origin.
    #[test]
    fn aspect_info_needs_a_consistent_recommended_crop() {
        let aspect = craft_tiff::IfdBuilder::new().with(ASPECT_INFO, Value::Long(vec![13, 5088, 3392, 0, 0]));
        let bytes = craft_tiff::TiffWriter::new(craft_tiff::ByteOrder::Little, false).write(&[aspect]).unwrap();
        let maker = Tiff::parse(&bytes).unwrap().ifds.remove(0);
        let area =
            |crop| Cr3ImageArea { width: 5376, height: 3574, crop, active: Some([132, 160, 5243, 3567]), masked_left: [0; 4], masked_top: None };
        // crop right edge 5359 > active right edge 5243: the recommended crop becomes the valid area
        assert_eq!(
            geometry(Some(&area([272, 172, 5359, 3563])), Some(&maker), 5376, 3574),
            (Rect::new(272, 172, 5088, 3392), Rect::new(0, 0, 5088, 3392))
        );
        // consistent crop: AspectInfo applies from its origin
        assert_eq!(geometry(Some(&area([140, 172, 5227, 3563])), Some(&maker), 5376, 3574).1, Rect::new(8, 12, 5088, 3392));
    }

    /// `AspectInfo` as the SX70 HS 16:9 sample stores it, byte for byte (little-endian LONG x 5), read through
    /// the TIFF parser: AspectRatio 7, 5184 x 2912 at (0, 488).
    #[test]
    fn aspect_info_known_bytes() {
        let mut tiff = b"II*     ".to_vec();
        tiff.extend_from_slice(&[0x9a, 0x00, 0x04, 0x00, 0x05, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00]);
        tiff.extend_from_slice(&[0, 0, 0, 0]);
        tiff.extend_from_slice(&[0x07, 0, 0, 0, 0x40, 0x14, 0, 0, 0x60, 0x0b, 0, 0, 0, 0, 0, 0, 0xe8, 0x01, 0, 0]);
        let parsed = Tiff::parse(&tiff).unwrap();
        let maker = parsed.ifds.first();
        assert_eq!(aspect_crop(maker, Rect::new(132, 40, 5184, 3888)), Some(Rect::new(132, 528, 5184, 2912)));
        assert_eq!(aspect_crop(maker, Rect::new(0, 0, 5184, 2000)), None);
        assert_eq!(aspect_crop(None, Rect::new(0, 0, 5184, 3888)), None);
    }

    fn prepend_tracks(bytes: &[u8], tracks: &[u8]) -> Vec<u8> {
        let ftyp_end = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        let moov_len = u32::from_be_bytes(bytes[ftyp_end..ftyp_end + 4].try_into().unwrap()) as usize;
        assert_eq!(&bytes[ftyp_end + 4..ftyp_end + 8], b"moov");
        let moov = [tracks, &bytes[ftyp_end + 8..ftyp_end + moov_len]].concat();
        let mut out = [bytes[..ftyp_end].to_vec(), box_bytes(b"moov", &moov)].concat();
        assert!(out.len() < 4096);
        out.resize(4096, 0);
        out.extend_from_slice(&bytes[4096..]);
        out
    }

    #[test]
    fn hevc_preview_with_equal_dimensions_does_not_replace_the_sensor_track() {
        let bytes = synthetic_header();
        let mut preview = vec![0u8; 82];
        preview[24..26].copy_from_slice(&64u16.to_be_bytes());
        preview[26..28].copy_from_slice(&48u16.to_be_bytes());
        preview.extend(box_bytes(b"HEVC", &[0; 4]));
        let bytes = prepend_tracks(&bytes, &track(&box_bytes(b"CRAW", &preview), 4096, 224));
        let container = parse_cr3(&bytes).unwrap();
        assert_eq!(container.tracks[0].kind, Cr3TrackKind::Other(*b"HEVC"));
        let image = decode(&bytes, Mode::Header, &Limits::default()).unwrap();
        assert_eq!((image.width, image.height, image.bits), (64, 48, 14));
        assert_eq!(image.active_area, Rect::new(4, 2, 60, 46));
    }

    #[test]
    fn corrupt_main_descriptor_is_not_replaced_by_the_reduced_raw() {
        let bytes = synthetic_header();
        let container = parse_cr3(&bytes).unwrap();
        let Cr3TrackKind::Raw { cmp1: Some((at, len)), .. } = main_track(&container.tracks).unwrap().kind else { panic!("raw fixture") };
        let mut reduced = vec![0u8; 82];
        reduced[24..26].copy_from_slice(&32u16.to_be_bytes());
        reduced[26..28].copy_from_slice(&24u16.to_be_bytes());
        reduced.extend(box_bytes(b"CMP1", &bytes[at..at + len]));
        let bytes = prepend_tracks(&bytes, &track(&box_bytes(b"CRAW", &reduced), 4096, 224));
        let container = parse_cr3(&bytes).unwrap();
        let Cr3TrackKind::Raw { cmp1: Some((at, len)), .. } = main_track(&container.tracks).unwrap().kind else { panic!("main raw fixture") };
        let mut malformed = bytes.clone();
        malformed[at..at + len].fill(0);
        assert!(matches!(decode(&malformed, Mode::Header, &Limits::default()), Err(RawError::Corrupt(_))));
        let mut missing = bytes;
        missing[at - 4..at].copy_from_slice(b"free");
        assert!(matches!(decode(&missing, Mode::Header, &Limits::default()), Err(RawError::Corrupt(_))));
    }

    /// Independently framed constant-value CRX: each 4x4 tile has four 2x2
    /// planes whose one-byte 0x1e entropy streams reconstruct sensor value8193.
    fn flat_raw_track(tiles: u32) -> (Vec<u8>, Vec<u8>) {
        let mut sample = Vec::new();
        let marker = |out: &mut Vec<u8>, code: u16, size: u32, flags: u32| {
            out.extend(code.to_be_bytes());
            out.extend(8u16.to_be_bytes());
            out.extend(size.to_be_bytes());
            out.extend(flags.to_be_bytes());
        };
        for tile in 0..tiles {
            marker(&mut sample, 0xff01, 4, tile << 16);
            for plane in 0..4 {
                marker(&mut sample, 0xff02, 1, (plane << 28) | 0x0800_0000);
                marker(&mut sample, 0xff03, 1, 0x0020_0000);
            }
        }
        let header_size = sample.len() as u32;
        sample.extend(std::iter::repeat_n(0x1e, tiles as usize * 4));
        let mut coding = vec![0u8; 52];
        coding[..2].copy_from_slice(&0xff00u16.to_be_bytes());
        coding[2..4].copy_from_slice(&48u16.to_be_bytes());
        coding[4..6].copy_from_slice(&0x100u16.to_be_bytes());
        for (offset, value) in [(8, tiles * 4), (12, 4), (16, 4), (20, 4), (28, header_size)] {
            coding[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
        }
        coding[24] = 14;
        coding[25] = 0x40;
        let mut entry = vec![0u8; 82];
        entry[24..26].copy_from_slice(&((tiles * 4) as u16).to_be_bytes());
        entry[26..28].copy_from_slice(&4u16.to_be_bytes());
        entry.extend(box_bytes(b"CMP1", &coding));
        (box_bytes(b"CRAW", &entry), sample)
    }

    fn burst_frame() -> (Vec<u8>, Vec<u8>) {
        // Synthetic 16x16 frame with constant transformed components: Y=-2, Cb=5,
        // green difference=3 after quantization, Cr=-3. No captured bytes are used.
        let mut entropy = vec![0, 0, 1, 0x2c, 0x94, 0, 0, 0];
        let mut headers = Vec::new();
        for (plane, ll) in [[0x10].as_slice(), &[0, 0x20], &[0x20], &[0x04]].into_iter().enumerate() {
            let flags = ((plane as u32) << 28) | if plane == 2 { 0 } else { 0x0800_0000 };
            headers.extend([0xff, 0x12, 0, 8]);
            headers.extend((ll.len() as u32 + 12).to_be_bytes());
            headers.extend(flags.to_be_bytes());
            entropy.extend(ll);
            entropy.extend([0x80; 3]);
            entropy.extend([0xf0; 3]);
            entropy.extend([0xff, 0xf8].repeat(3));
            for band in 0..10u32 {
                let size = match band {
                    0 => ll.len() as u32,
                    1..=6 => 1,
                    _ => 2,
                };
                let (base, gain) = if plane == 2 && band == 0 { (-3i32, 4) } else { (1, 0) };
                headers.extend([0xff, 0x13, 0, 16]);
                headers.extend(size.to_be_bytes());
                headers.extend(((band << 28) | gain).to_be_bytes());
                headers.extend(base.to_be_bytes());
                headers.extend([0; 4]);
            }
        }
        let mut sample = vec![0xff, 0x11, 0, 16];
        sample.extend((entropy.len() as u32).to_be_bytes());
        sample.extend([0, 0, 0x40, 0, 0, 0, 0, 5, 0, 3, 0, 0]);
        sample.extend(headers);
        let mut coding = vec![0u8; 52];
        coding[..6].copy_from_slice(&[0xff, 0x10, 0, 48, 2, 0]);
        for (at, value) in [(8, 16u32), (12, 16), (16, 16), (20, 16), (28, sample.len() as u32)] {
            coding[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        coding[24..27].copy_from_slice(&[14, 0x40, 0x33]);
        sample.extend(entropy);
        (coding, sample)
    }

    fn burst_file(coding: &[u8], sample: &[u8], count: u32) -> Vec<u8> {
        let mut entry = vec![0u8; 82];
        entry[24..28].copy_from_slice(&[0, 16, 0, 16]);
        entry.extend(box_bytes(b"CMP1", coding));
        raw_file_with_samples(&box_bytes(b"CRAW", &entry), sample, count)
    }

    fn raw_file_with_samples(entry: &[u8], sample: &[u8], count: u32) -> Vec<u8> {
        let mut track = track(entry, 4096, sample.len() as u32);
        let stsc = track.windows(4).position(|tag| tag == b"stsc").unwrap();
        let stsz = track.windows(4).position(|tag| tag == b"stsz").unwrap();
        track[stsc + 16..stsc + 20].copy_from_slice(&count.to_be_bytes());
        track[stsz + 12..stsz + 16].copy_from_slice(&count.to_be_bytes());
        let mut bytes = box_bytes(b"ftyp", b"crx \0\0\0\x01crx isom");
        bytes.extend(box_bytes(b"moov", &track));
        bytes.resize(4096, 0);
        bytes.extend(sample.repeat(count as usize));
        bytes
    }

    fn assert_burst_rejected(bytes: &[u8], reason: &str) {
        for mode in [Mode::Header, Mode::Full] {
            assert_eq!(decode(bytes, mode, &Limits::default()).unwrap_err(), RawError::Unsupported(reason.into()));
        }
    }

    #[test]
    fn extracted_burst_frame_reconstructs_sensor_colors() {
        let (coding, sample) = burst_frame();
        let bytes = burst_file(&coding, &sample, 1);
        let limits = Limits::default();
        let info = decode(&bytes, Mode::Header, &limits).unwrap();
        assert_eq!((info.width, info.height, info.bits), (16, 16, 14));
        let image = decode(&bytes, Mode::Full, &limits).unwrap();
        let expected = [[8186, 8193].repeat(8), [8190, 8199].repeat(8)].concat().repeat(8);
        assert_eq!(image.data, RawData::U16(expected));
    }

    #[test]
    fn encoding_three_requires_one_unambiguous_sample() {
        let (coding, sample) = burst_frame();
        let reason = "Canon CR3 encoding 3 requires a single raw sample";
        assert_burst_rejected(&burst_file(&coding, &sample, 2), reason);
        let mut ambiguous = burst_file(&coding, &sample, 1);
        let sizes = ambiguous.windows(4).position(|tag| tag == b"stsz").unwrap();
        ambiguous[sizes + 4] = 1;
        assert_burst_rejected(&ambiguous, reason);
    }

    #[test]
    fn encoding_zero_still_decodes_the_first_sample_of_a_multi_sample_track() {
        let (entry, sample) = flat_raw_track(1);
        let mut file = raw_file_with_samples(&entry, &sample, 2);
        file[4096 + sample.len()..].fill(0);
        let image = decode(&file, Mode::Full, &Limits::default()).unwrap();
        assert_eq!(image.data, RawData::U16(vec![8193; 16]));
    }

    #[test]
    fn encoding_three_rejects_unsupported_descriptors() {
        let (coding, sample) = burst_frame();
        let mut extended = coding.clone();
        extended.resize(84, 0);
        extended[32] = 0x80;
        extended[52..56].copy_from_slice(&32u32.to_be_bytes());
        assert_burst_rejected(&burst_file(&extended, &sample, 1), "Canon CRX extended encoding 3 descriptor");

        for (field, value) in [(25, 0x41), (4, 1), (27, 0x80)] {
            let mut variant = coding.clone();
            variant[field] = value;
            assert_burst_rejected(&burst_file(&variant, &sample, 1), "Canon CRX encoding 3 requires version 0x200 and a single RGGB tile");
        }
    }

    #[test]
    fn encoding_three_checks_plane_flags() {
        let (coding, sample) = burst_frame();
        let plane_two = sample.windows(4).enumerate().filter(|(_, marker)| *marker == [0xff, 0x12, 0, 8]).nth(2).unwrap().0;
        for flag in [0x0800_0000u32, 1] {
            let mut variant = sample.clone();
            variant[plane_two + 8..plane_two + 12].copy_from_slice(&(0x2000_0000 | flag).to_be_bytes());
            assert_burst_rejected(&burst_file(&coding, &variant, 1), "Canon CRX plane coding flags");
        }
    }

    #[test]
    fn truncated_main_sample_mapping_cannot_silently_select_a_valid_reduced_raw() {
        let mapping = [0u32, 1, 1, 1, 1].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>();
        let (reduced_entry, reduced_sample) = flat_raw_track(1);
        let (main_entry, main_sample) = flat_raw_track(2);
        let main_offset = 4096 + reduced_sample.len();
        let file = |main_table: Option<(&[u8; 4], &[u8])>, main_first: bool| {
            let reduced = track_with_mapping(&reduced_entry, 4096, reduced_sample.len() as u32, &mapping);
            let tracks = if let Some((table, payload)) = main_table {
                let main = track_with_table(&main_entry, main_offset as u64, main_sample.len() as u32, table, payload);
                if main_first { [main, reduced].concat() } else { [reduced, main].concat() }
            } else {
                reduced
            };
            let mut bytes = box_bytes(b"ftyp", b"crx \0\0\0\x01crx isom");
            bytes.extend(box_bytes(b"moov", &tracks));
            assert!(bytes.len() < 4096);
            bytes.resize(4096, 0);
            bytes.extend_from_slice(&reduced_sample);
            bytes.extend_from_slice(&main_sample);
            bytes
        };
        let mut co64 = vec![0u8; 4];
        co64.extend(1u32.to_be_bytes());
        co64.extend((main_offset as u64).to_be_bytes());
        let valid_tables = [
            (b"stsc", mapping.clone()),
            (b"stsz", [0u32, main_sample.len() as u32, 1].into_iter().flat_map(u32::to_be_bytes).collect()),
            (b"co64", co64),
            (b"stco", [0u32, 1, main_offset as u32].into_iter().flat_map(u32::to_be_bytes).collect()),
        ];
        for mode in [Mode::Header, Mode::Full] {
            // The smaller source is genuinely decodable, so dropping the larger
            // track would return success rather than merely a different failure.
            let reduced = decode(&file(None, false), mode, &Limits::default()).unwrap();
            assert_eq!((reduced.width, reduced.height), (4, 4));
            if mode == Mode::Full {
                assert_eq!(reduced.data, RawData::U16(vec![8193; 16]));
            }
            for main_first in [false, true] {
                for (table, payload) in &valid_tables {
                    let valid = decode(&file(Some((table, payload)), main_first), mode, &Limits::default()).unwrap();
                    assert_eq!((valid.width, valid.height), (8, 4));
                    if mode == Mode::Full {
                        assert_eq!(valid.data, RawData::U16(vec![8193; 32]));
                    }
                    for truncated in [vec![], vec![0; 4], vec![0, 0, 0, 0, 0, 0, 0, 1]] {
                        let bytes = file(Some((table, &truncated)), main_first);
                        let container = parse_cr3(&bytes).unwrap();
                        assert_eq!(container.tracks.len(), 2, "mapping damage cannot erase the main track");
                        let selected = main_track(&container.tracks).unwrap();
                        assert!(matches!(selected.kind, Cr3TrackKind::Raw { width: 8, height: 4, .. }));
                        assert!(selected.data.is_none());
                        assert!(selected.compression(&bytes).is_some());
                        assert!(
                            matches!(decode(&bytes, mode, &Limits::default()), Err(RawError::Corrupt(message)) if message.contains("sample")),
                            "{mode:?}/{table:?}: main mapping damage cannot decode the reduced source"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn color_data_uses_versioned_as_shot_offsets() {
        for (version, wb_at, black_at, white_at) in
            [(16, 71, 329, 797), (19, 71, 329, 797), (33, 85, 343, 811), (48, 105, 363, 641), (64, 105, 383, 661)]
        {
            let m = maker(version, wb_at, black_at, white_at);
            let levels = camera_levels(Some(&m), 14);
            assert_eq!(levels.wb, Some([2.0, 1.0, 1.5]));
            assert_eq!(levels.black, Some([100.0, 101.0, 102.0, 103.0]));
            assert_eq!(levels.white, Some(15000.0));
        }
        // A version without a white-level offset leaves the white level to the data.
        let levels = camera_levels(Some(&maker(66, 105, 383, 661)), 14);
        assert_eq!(levels.wb, Some([2.0, 1.0, 1.5]));
        assert_eq!(levels.black, Some([100.0, 101.0, 102.0, 103.0]));
        assert_eq!(levels.white, None);
        assert!(camera_levels(Some(&maker(255, 71, 329, 797)), 14).wb.is_none());
        assert!(camera_levels(None, 14).black.is_none());
    }

    #[test]
    fn crop_is_relative_to_the_valid_sensor_area() {
        let area = Cr3ImageArea {
            width: 6888,
            height: 4546,
            crop: [156, 158, 6875, 4537],
            active: Some([144, 46, 6887, 4545]),
            masked_left: [0, 0, 143, 4545],
            masked_top: None,
        };
        assert_eq!(geometry(Some(&area), None, 6888, 4546), (Rect::new(144, 46, 6744, 4500), Rect::new(12, 112, 6720, 4380)));
        assert_eq!(inclusive_rect([152, 46, 4353, 2851], 4352, 2850), Some(Rect::new(152, 46, 4200, 2804)));
        assert_eq!(inclusive_rect([100, 100, 50, 50], 200, 200), None);
        assert_eq!(relative_crop(Rect::new(0, 0, 100, 100), Rect::new(4, 4, 92, 92)), None);
    }

    #[test]
    fn first_full_size_track_wins_over_dual_pixel_delta() {
        let raw = |w, h, offset| Cr3Track { kind: Cr3TrackKind::Raw { width: w, height: h, cmp1: None, iad1: None }, data: Some((offset, 100)) };
        let tracks = [raw(1624, 1080, 1), raw(6888, 4546, 2), raw(6888, 4546, 3)];
        assert_eq!(main_track(&tracks).unwrap().data, Some((2, 100)));
    }

    #[test]
    fn cfa_and_black_follow_the_full_sensor_origin() {
        for (code, name) in [(0, "RGGB"), (1, "GRBG"), (2, "GBRG"), (3, "BGGR")] {
            assert_eq!(cfa(code).unwrap().name(), name);
        }
        let b = black_at_active([100.0, 101.0, 102.0, 103.0], 0, Rect::new(3, 1, 32, 20));
        assert_eq!(b.values, vec![103.0, 102.0, 101.0, 100.0]);
    }

    /// A 64 x 64 RGGB CR3 image with a gradient (black 528, 14 bits) stated to clip at `white`.
    fn levels_image(white: f32) -> RawImage {
        let data = (0..64 * 64).map(|i| 528 + ((i % 64) * 60 + (i / 64) * 7) as u16 % 4000).collect();
        RawImage {
            format: RawFormat::Cr3,
            width: 64,
            height: 64,
            cpp: 1,
            data: RawData::U16(data),
            cfa: Cfa::bayer("RGGB"),
            bits: 14,
            black: BlackLevel::uniform(528.0),
            white: vec![white],
            active_area: Rect::new(0, 0, 64, 64),
            crop: Rect::new(0, 0, 64, 64),
            orientation: Orientation::Normal,
            color: ColorData::default(),
            wb_multipliers: None,
            linearized: false,
            linearization_table: None,
            pixel_aspect: 1.0,
            opcodes: OpcodeLists::default(),
            camera: Camera::default(),
            cinema: Default::default(),
            lens_metadata: Default::default(),
            notices: Default::default(),
            level_sources: Default::default(),
        }
    }

    /// A 128 x 128 RGGB CR3 mosaic, 14 bits, black `black` and stated white `white`, whose samples are `scene(x, y)`.
    fn mosaic(black: f32, white: f32, scene: impl Fn(usize, usize) -> u16) -> RawImage {
        RawImage {
            width: 128,
            height: 128,
            data: RawData::U16((0..128 * 128).map(|i| scene(i % 128, i / 128)).collect()),
            black: BlackLevel::uniform(black),
            active_area: Rect::new(0, 0, 128, 128),
            crop: Rect::new(0, 0, 128, 128),
            ..levels_image(white)
        }
    }

    /// Light brightening from `black` at the left edge of a [`mosaic`] to `to` at its right edge, with a little noise.
    fn ramp(black: f32, to: f32, x: usize, y: usize) -> f32 {
        black + (to - black) * x as f32 / 127.0 + ((x * 31 + y * 17) % 23) as f32 - 11.0
    }

    /// EOS RP: `ColorData` says 14558; the sensor is linear up to a pile-up at 16383.
    fn eos_rp() -> RawImage {
        mosaic(512.0, 14558.0, |x, y| ramp(512.0, 18000.0, x, y).min(16383.0) as u16)
    }

    /// EOS R100 at ISO 640, a digitally pulled ISO: `ColorData` says `white`; the samples pile up over 13300..13700.
    fn r100(white: f32) -> RawImage {
        mosaic(2048.0, white, |x, y| {
            let v = ramp(2048.0, 16000.0, x, y);
            if v >= 13300.0 { 13300 + ((x * 7919 + y * 104_729) % 400) as u16 } else { v as u16 }
        })
    }

    /// One bin of the search above the stated level: 1/128 of the range above black.
    fn bin(black: f32) -> f32 {
        (16383.0 - black) / 128.0
    }

    /// Canon's stated white (EOS RP: 14558) under a pile-up at 16383 is raised to the pile-up's lower edge, the
    /// samples unchanged and the baseline exposure raised by the stops that keep every sample under the old level
    /// where it was; once only.
    #[test]
    fn white_extends_to_a_saturation_plateau_above_the_stated_level() {
        let mut r = eos_rp();
        r.color.baseline_exposure = 0.5;
        let samples = r.data.clone();
        assert!(extend_white(&mut r));
        let level = r.white_at(0);
        assert!((16383.0 - bin(512.0)..16383.0).contains(&level), "{level}");
        assert_eq!(r.data, samples);
        let ev = r.color.baseline_exposure - 0.5;
        let rendered = |v: f32, white: f32, ev: f64| (v - 512.0) / (white - 512.0) * 2f32.powf(ev as f32);
        assert!((rendered(9000.0, level, ev) - rendered(9000.0, 14558.0, 0.0)).abs() < 1e-5);
        assert!(!extend_white(&mut r), "idempotent");
        assert_eq!(r.color.baseline_exposure - 0.5, ev);
    }

    /// The visible bug: everything at or above the white level counts as clipped and gets rebuilt, so where a sky
    /// crosses the stated level a hard-edged pale band appears. After the raise the light between the stated level
    /// and the pile-up stays under the white level.
    #[test]
    fn light_between_the_stated_level_and_the_pile_up_is_not_clipped() {
        let mut r = eos_rp();
        let RawData::U16(d) = r.data.clone() else { panic!("u16 samples") };
        let between: Vec<u16> = d.iter().copied().filter(|&v| f32::from(v) > 14558.0 && f32::from(v) < 16383.0 - bin(512.0)).collect();
        assert!(between.len() > 1000, "the ramp crosses the stated level");
        assert!(extend_white(&mut r));
        assert!(between.iter().all(|&v| f32::from(v) < r.white_at(0)));
    }

    #[test]
    fn white_extension_leaves_other_formats_and_unequal_levels_alone() {
        let mut r = levels_image(14558.0);
        if let RawData::U16(d) = &mut r.data {
            d[..2048].fill(16383);
        }
        r.format = RawFormat::Dng;
        assert!(!extend_white(&mut r));
        assert_eq!(r.white_at(0), 14558.0);
        r.format = RawFormat::Cr3;
        r.white = vec![14558.0, 15000.0, 14558.0];
        assert!(!extend_white(&mut r));
        assert_eq!(r.color.baseline_exposure, 0.0);
    }

    #[test]
    fn white_extension_finds_a_spread_plateau() {
        let mut r = r100(10439.0);
        assert!(extend_white(&mut r), "the R100-style plateau spans hundreds of codes");
        assert!((13300.0 - 2.0 * bin(2048.0)..=13400.0).contains(&r.white_at(0)), "{}", r.white_at(0));
    }

    /// A stated level inside a spread plateau's lowest bin: the plateau is still a plateau, not unclipped light (the
    /// top of the range would leave its samples unflagged and turn them magenta).
    #[test]
    fn a_stated_level_just_under_a_spread_plateau_is_kept() {
        let r = r100(13320.0);
        // kept, or raised at most to where the plateau's samples still count as clipped (0.99 of the white level)
        let level = saturation_above_white(&r).unwrap_or(13320.0);
        assert!(level <= 2048.0 + (13300.0 - 2048.0) / 0.99, "{level}");
    }

    /// Most samples above the stated level are a sky just over it; the clipped patch where a pulled ISO saturates
    /// (16100, under the 14-bit range) is far smaller, yet it is the top of the data and so the saturation point.
    #[test]
    fn a_small_pile_up_above_a_bright_sky_is_found() {
        let r = mosaic(512.0, 14558.0, |x, y| match (x, y) {
            (100..112, 100..112) => 16100,
            (_, 0..64) => 14600 + ((x * 31 + y * 17) % 100) as u16,
            _ => ramp(512.0, 14000.0, x, y) as u16,
        });
        let level = saturation_above_white(&r).expect("found");
        assert!((16100.0 - bin(512.0)..=16100.0).contains(&level), "{level}");
    }

    /// Light above the stated level that ends under the top of the bit depth without piling up has no measured
    /// saturation point, so the stated level stays (a 90D at ISO 100 topped out at 15047 over a stated 13036, an R7 at
    /// ISO 25600 at 15673 over 13660).
    #[test]
    fn light_past_the_stated_level_that_ends_under_the_top_keeps_it() {
        let mut r = mosaic(2048.0, 14558.0, |x, y| ramp(2048.0, 15800.0, x, y) as u16);
        assert!(!extend_white(&mut r));
        assert_eq!((r.white_at(0), r.color.baseline_exposure), (14558.0, 0.0));
    }

    /// A stated level of 8000, under the middle of the range: light spreads evenly over the 10 bins under it and the 4
    /// over it, one column pair per bin, and ends in a fifth bin holding `top` pairs.
    fn low_stated_level(top: usize) -> RawImage {
        let b = bin(2048.0) as usize;
        mosaic(2048.0, 8000.0, |x, _| {
            let p = x / 2;
            let v = match p {
                0..4 => 8000 + p * b + 50,
                _ if p < 4 + top => 8000 + 4 * b + 10 + (p - 4) * 90 / top,
                _ if p < 14 + top => 8000 + 50 - (p - 3 - top) * b,
                _ => 3000,
            };
            v as u16
        })
    }

    /// A bin twice as full as the light under it is a shoulder, not a pile-up, also just over a low stated level, where
    /// the reference bins used to run out at the stated level while their sum was still divided by 8 (review on #5229:
    /// the level was raised to 8444).
    #[test]
    fn a_shoulder_just_over_a_low_stated_level_is_no_pile_up() {
        let mut r = low_stated_level(2);
        assert_eq!(saturation_above_white(&r), None);
        assert!(!extend_white(&mut r));
    }

    /// The same light piling up four times as thick is found, its reference reaching under the stated level.
    #[test]
    fn a_pile_up_just_over_a_low_stated_level_is_found() {
        let level = saturation_above_white(&low_stated_level(4)).expect("found");
        let b = bin(2048.0).floor();
        assert!((8000.0 + 3.0 * b..=8000.0 + 5.0 * b).contains(&level), "{level}");
    }

    #[test]
    fn a_coloured_highlight_need_not_clip_all_three_channels() {
        // a red light: the red sites of the top half saturate, green and blue stay under the stated level
        let mut r = mosaic(512.0, 14558.0, |x, y| match (x % 2, y % 2, y < 64) {
            (0, 0, true) => 16383,
            (_, _, true) => 9000,
            _ => ramp(512.0, 14000.0, x, y) as u16,
        });
        assert!(extend_white(&mut r));
        assert!((16383.0 - bin(512.0)..16383.0).contains(&r.white_at(0)), "{}", r.white_at(0));
    }

    /// The top half is a busy patch of light spread over the 8 bins under the top, which hides a pile-up at 16383 from
    /// the bin search; the data still reaches the top of the bit depth, so that is the saturation point.
    #[test]
    fn data_reaching_the_top_takes_it_when_a_busy_patch_hides_the_pile_up() {
        let r = mosaic(512.0, 14558.0, |x, y| match (x, y) {
            (0..16, 64..80) => 16383,
            (_, 0..64) => 15400 + ((x * 7919 + y * 104_729) % 980) as u16,
            _ => ramp(512.0, 14000.0, x, y) as u16,
        });
        assert_eq!(saturation_above_white(&r), Some(16383.0));
    }

    #[test]
    fn data_under_the_stated_level_and_lone_hot_pixels_are_left_alone() {
        let mut r = mosaic(512.0, 14558.0, |x, y| ramp(512.0, 14000.0, x, y) as u16);
        assert!(!extend_white(&mut r));
        // hot pixels above it, however many, are not light worth a new white level
        let mut r = mosaic(512.0, 14558.0, |x, y| if x % 5 == 0 && y % 5 == 0 { 16383 } else { ramp(512.0, 14000.0, x, y) as u16 });
        assert!(!extend_white(&mut r));
        assert_eq!((r.white_at(0), r.color.baseline_exposure), (14558.0, 0.0));
    }

    /// A long exposure's hot pixels at the top of the bit depth, about 20 of each colour, don't hide a pulled ISO's
    /// plateau far under it: with the white level at the top, the plateau's samples would land at 0.8 of it, count
    /// as unclipped light and turn magenta.
    #[test]
    fn hot_pixels_at_the_top_do_not_hide_a_lower_plateau() {
        let mut r = r100(10439.0);
        if let RawData::U16(d) = &mut r.data {
            // in the dark left of the frame, each one further than a CFA period from the others of its colour
            for k in 0..20 {
                let (x, y) = (8 * (k % 5) + 2, 8 * (k / 5) + 2);
                for (dx, dy) in [(0, 0), (3, 0), (0, 3), (3, 3)] {
                    d[(y + dy) * 128 + x + dx] = 16383;
                }
            }
        }
        let level = saturation_above_white(&r).expect("found");
        assert!((13300.0 - 2.0 * bin(2048.0)..=13400.0).contains(&level), "{level}");
    }

    #[test]
    fn hostile_levels_and_areas_keep_the_stated_white_level() {
        for (black, white) in [(f32::NAN, 14558.0), (-5.0, 14558.0), (512.0, f32::NAN), (512.0, 16383.0), (512.0, 70000.0), (15000.0, 14558.0)] {
            let mut r = eos_rp();
            r.black = BlackLevel::uniform(black);
            r.white = vec![white];
            assert!(!extend_white(&mut r), "{black} {white}");
        }
        let mut r = eos_rp();
        r.color.baseline_exposure = f64::NAN;
        assert!(!extend_white(&mut r));
        for area in [Rect::new(usize::MAX, 0, 2, 128), Rect::new(0, 0, 0, 0), Rect::new(100, 0, 64, 128)] {
            let mut r = eos_rp();
            r.active_area = area;
            assert!(!extend_white(&mut r), "{area:?}");
        }
    }
}

//! Sigma X3F stacked sensor data. See docs/x3f.md for the measured layouts.
//! [`decode_native`] preserves the three planes. [`crate::decode`] places
//! them on the common sensor grid for consumers of interleaved LinearRaw.
use crate::{
    BlackLevel, Camera, ColorData, LevelSource, LevelSources, Limits, Matrix3, Mode, Orientation, RawData, RawError, RawFormat, RawImage, RawInfo,
    Rect, Result,
};
mod calibration;
mod entropy;

fn bad() -> RawError {
    RawError::Corrupt("invalid X3F section, calibration or compressed data".into())
}
fn word(b: &[u8], p: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(*b.get(p..).and_then(|s| s.first_chunk()).ok_or_else(bad)?) as usize)
}
fn short(b: &[u8], p: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(*b.get(p..).and_then(|s| s.first_chunk()).ok_or_else(bad)?))
}

/// One stored plane, including its masked borders and any extra columns.
#[derive(Debug)]
#[non_exhaustive]
pub struct Plane {
    /// Number of samples per stored row.
    pub width: usize,
    /// Number of stored rows.
    pub height: usize,
    /// Row-major values. Format 6 signed readings have a +32768 pedestal.
    pub samples: Vec<u16>,
}

/// Native stacked samples and file calibration before any layer replication.
#[derive(Debug)]
#[non_exhaustive]
pub struct Native {
    /// Red, green and blue sensitive layers in storage order.
    pub planes: [Plane; 3],
    /// Full grid geometry, orientation and white balance.
    pub info: RawInfo,
    /// Per-channel black levels in native sample units.
    pub black: BlackLevel,
    /// Per-channel white levels in native sample units.
    pub white: Vec<f32>,
    /// Provenance of the native levels.
    pub level_sources: LevelSources,
    /// Textual WB setting on files with a named preset, even when the gains are unavailable.
    pub preset: Option<String>,
    /// Selected vendor CCMatrix, operating on white-balanced sensor values.
    /// Its output primaries are unspecified, so this is kept separate from XYZ.
    pub correction: Option<Matrix3>,
}

/// Read all three layers without resampling, under the same limits as [`crate::decode_with`].
pub fn decode_native(bytes: &[u8], limits: &Limits) -> Result<Native> {
    let (img, planes, correction) = read(bytes, Mode::Full, limits)?;
    Ok(Native {
        preset: named_preset(bytes).map(str::to_owned),
        black: img.black.clone(),
        white: img.white.clone(),
        level_sources: img.level_sources,
        info: img.into_info(),
        planes,
        correction,
    })
}

struct Sections<'a> {
    raw: &'a [u8],
    cam: Option<&'a [u8]>,
    camera: Camera,
}

fn camera(jpeg: &[u8]) -> Option<Camera> {
    let t = crate::preview::jpeg_exif_tiff(jpeg)?;
    Some(Camera::from_ifd0(t.ifds.first()?))
}

// Quattro headers carry an inline field directory. The four SHORTs
// are half-open edges relative to ActiveImageArea, unlike CAMF rectangles.
fn framing(b: &[u8], active: Rect, default: Rect) -> Result<Rect> {
    let n = word(b, 52)?;
    if n > 1024 {
        return Err(bad());
    }
    let mut edges = [None; 4];
    for record in b.get(56..56 + n * 12).ok_or_else(bad)?.as_chunks::<12>().0 {
        let tag = short(record, 0)?;
        if (31..=34).contains(&tag) {
            if short(record, 2)? != 3 || word(record, 4)? != 1 {
                return Err(bad());
            }
            let slot = &mut edges[usize::from(tag - 31)];
            if slot.replace(usize::from(short(record, 8)?)).is_some() {
                return Err(bad());
            }
        }
    }
    match edges {
        [None, None, None, None] => Ok(default),
        [Some(x), Some(y), Some(r), Some(b)] if x < r && r <= active.width && y < b && b <= active.height => Ok(Rect::new(x, y, r - x, b - y)),
        _ => Err(bad()),
    }
}

fn properties(s: &[u8]) -> Option<Camera> {
    let n = word(s, 8).ok()?;
    if n > 512 || !s.starts_with(b"SECp") {
        return None;
    }
    let pool = s.get(24 + 8 * n..)?;
    let string = |offset: usize| {
        let bytes = pool.get(offset.checked_mul(2)?..)?;
        let mut units = Vec::new();
        for pair in bytes.as_chunks::<2>().0.iter().take(128) {
            let unit = u16::from_le_bytes(*pair);
            if unit == 0 {
                return String::from_utf16(&units).ok();
            }
            units.push(unit)
        }
        None
    };
    let mut model = Camera::default();
    for pair in s[24..24 + n * 8].as_chunks::<8>().0 {
        let name = string(word(pair, 0).ok()?)?;
        let value = || string(word(pair, 4).ok()?).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        match name.as_str() {
            "CAMMANUF" => model.make = value(),
            "CAMMODEL" => model.model = value(),
            _ => {}
        }
    }
    (model.model.is_some() || model.make.is_some()).then_some(model)
}

fn sections(bytes: &[u8]) -> Result<Sections<'_>> {
    if !bytes.starts_with(b"FOVb") {
        return Err(RawError::NotRaw);
    }
    let end = bytes.len() - 4;
    let offset = word(bytes, end)?;
    let dir = bytes.get(offset..end).ok_or_else(bad)?;
    let count = word(dir, 8)?;
    if !dir.starts_with(b"SECd") || short(dir, 6)? != 2 || count > 64 || dir.len() != 12 + count * 12 {
        return Err(bad());
    }
    let header_end = match short(bytes, 6)? {
        4 => 56 + word(bytes, 52)?.min(1024) * 12,
        _ => 72,
    };
    let mut ranges = Vec::new();
    let (mut raw, mut cam) = (None, None);
    let (mut identity, mut previews) = (Camera::default(), Vec::new());
    for e in dir[12..].as_chunks::<12>().0 {
        let start = word(e, 0)?;
        let stop = start.checked_add(word(e, 4)?).ok_or_else(bad)?;
        if start < header_end || stop > offset || ranges.iter().any(|&(a, b)| a < stop && start < b) {
            return Err(bad());
        }
        ranges.push((start, stop));
        let s = bytes.get(start..stop).filter(|s| s.len() >= 8).ok_or_else(bad)?;
        match &e[8..] {
            b"IMA2" => {
                if !s.starts_with(b"SECi") || s.len() < 28 {
                    return Err(bad());
                }
                match word(s, 8)? {
                    1 | 3 => {
                        if short(s, 6)? != 2 || raw.replace(s).is_some() {
                            return Err(bad());
                        }
                    }
                    2 if word(s, 12)? == 18 => previews.push((word(s, 16)?, word(s, 20)?, s)),
                    _ => {}
                }
            }
            b"PROP" => {
                // Nonblank properties take precedence regardless of section order.
                if let Some(prop) = properties(s) {
                    identity.make = prop.make.or(identity.make);
                    identity.model = prop.model.or(identity.model);
                }
            }
            b"CAMF" if !s.starts_with(b"SECc") || short(s, 6)? != 2 || cam.is_some() => return Err(bad()),
            b"CAMF" => cam = Some(s),
            _ => {}
        }
    }
    // The largest JPEG supplies identity. Ties fall back to the section
    // bytes so that directory order cannot change the result. Smaller
    // previews and nonblank properties only fill or override fields.
    previews.sort_unstable_by(|a, b| (b.0.saturating_mul(b.1), b.0, b.1, b.2).cmp(&(a.0.saturating_mul(a.1), a.0, a.1, a.2)));
    for (.., s) in previews {
        if identity.model.is_some() && identity.make.is_some() && identity.unique_model.is_some() {
            break;
        }
        if let Some(exif) = camera(&s[28..]) {
            identity.make = identity.make.or(exif.make);
            identity.model = identity.model.or(exif.model);
            identity.unique_model = identity.unique_model.or(exif.unique_model);
        }
    }
    Ok(Sections { raw: raw.ok_or_else(bad)?, cam, camera: identity })
}

fn outside() -> RawError {
    RawError::Corrupt("X3F active area, crop or shield outside the sensor".into())
}

fn rectangle([x, y, right, bottom]: [usize; 4], w: usize, h: usize) -> Result<Rect> {
    if x > right || y > bottom || right >= w || bottom >= h {
        return Err(outside());
    }
    Ok(Rect::new(x, y, right + 1 - x, bottom + 1 - y))
}

fn masked(planes: &[Plane; 3], area: Rect) -> Vec<f32> {
    planes
        .iter()
        .map(|p| {
            let mut values = Vec::new();
            for y in area.y..area.y + area.height {
                let start = y * p.width + area.x;
                values.extend_from_slice(&p.samples[start..start + area.width]);
                if values.len() >= 65536 {
                    break;
                }
            }
            let mid = values.len() / 2;
            f32::from(*values.select_nth_unstable(mid).1)
        })
        .collect()
}

fn named_preset(b: &[u8]) -> Option<&str> {
    if !matches!(short(b, 6).ok()?, 2 | 3) {
        return None;
    }
    let text = b.get(40..72)?.split(|&v| v == 0).next()?;
    std::str::from_utf8(text).ok().filter(|s| !s.is_empty())
}

fn read(bytes: &[u8], mode: Mode, limits: &Limits) -> Result<(RawImage, [Plane; 3], Option<Matrix3>)> {
    let Sections { raw: s, cam, camera } = sections(bytes)?;
    let (header, preset) = match short(bytes, 6)? {
        2 | 3 => (28, named_preset(bytes).unwrap_or_default()),
        4 => (40, ""),
        v => return Err(RawError::Unsupported(format!("X3F version {v}"))),
    };
    let (cw, ch) = (word(bytes, header)?, word(bytes, header + 4)?);
    let orientation = match word(bytes, header + 8)? {
        0 => Orientation::Normal,
        90 => Orientation::Rotate90,
        180 => Orientation::Rotate180,
        270 => Orientation::Rotate270,
        _ => return Err(bad()),
    };
    let (w, h) = (word(s, 16)?, word(s, 20)?);
    let kind = word(s, 12)?;
    let split = matches!(kind, 35 | 37 | 39);
    if !matches!(kind, 6 | 30 | 35 | 37 | 39) {
        return Err(RawError::Unsupported(format!("X3F image format {kind}")));
    }
    if cw == 0 || ch == 0 || cw > w || ch > h || w > 65535 || h > 65535 {
        return Err(bad());
    }
    let limit = limits.samples().min(128 << 20);
    if w.checked_mul(h).and_then(|n| n.checked_mul(3)).is_none_or(|n| n > limit) {
        return Err(RawError::Limit("X3F samples"));
    }
    let mut planes = std::array::from_fn(|_| Plane { width: w, height: h, samples: Vec::new() });
    if split {
        if !w.is_multiple_of(2) || !h.is_multiple_of(2) {
            return Err(bad());
        }
        for (i, p) in planes.iter_mut().enumerate() {
            p.width = usize::from(short(s, 28 + 4 * i)?);
            p.height = usize::from(short(s, 30 + 4 * i)?);
            if i < 2 && (p.width, p.height) != (w / 2, h / 2) || i == 2 && (p.width < w || p.width > w + w / 2 || p.height != h) {
                return Err(bad());
            }
        }
    }
    let cal = cam.map(|c| calibration::read(c, preset)).transpose()?.unwrap_or_default();
    let active = match cal.active {
        Some(a) => rectangle(a, w, h)?,
        None => Rect::new((w - cw) / 2, (h - ch) / 2, cw, ch),
    };
    if cw > active.width || ch > active.height {
        return Err(outside());
    }
    let crop = if header == 40 {
        framing(bytes, active, Rect::new(0, 0, cw, ch))?
    } else {
        Rect::new((active.width - cw) / 2, (active.height - ch) / 2, cw, ch)
    };
    let bits = if kind == 6 { 16 } else { u32::from(cal.depth.unwrap_or(if split { 14 } else { 12 })) };
    if !(1..=16).contains(&bits) {
        return Err(bad());
    }
    // Check metadata geometry on both paths, before decoding the planes,
    // so a bad rectangle cannot cost a full decode.
    let shield = cal.shield.map(|area| rectangle(area, w, h)).transpose()?;
    let full = mode == Mode::Full;
    if kind == 6 {
        entropy::rows(s, &mut planes, full)?
    } else {
        entropy::planar(s, &mut planes, split, full)?
    }
    let mut sources = LevelSources { black: LevelSource::Fallback, white: LevelSource::Fallback };
    let pedestal = if kind == 6 { 32768. } else { 0. };
    // Optical-black medians already include the storage pedestal. CAMF
    // levels are sensor codes.
    let black = if let Some(v) = cal.black {
        sources.black = LevelSource::Metadata;
        BlackLevel::uniform(pedestal + f32::from(v))
    } else if let Some(area) = shield.filter(|_| full && !split) {
        sources.black = LevelSource::MaskedPixels;
        BlackLevel { values: masked(&planes, area), ..BlackLevel::uniform(0.) }
    } else {
        BlackLevel::uniform(pedestal)
    };
    let white = if let Some(v) = cal.white {
        sources.white = LevelSource::Metadata;
        v.map(|level| pedestal + f32::from(level)).to_vec()
    } else {
        vec![if kind == 6 { pedestal + 4095. } else { ((1u32 << bits) - 1) as f32 }; 3]
    };
    if (0..3).any(|i| white[i] > f32::from(u16::MAX) || white[i] <= black.at(0, 0, i, 3)) {
        return Err(bad());
    }
    let image = RawImage {
        format: RawFormat::X3f,
        width: w,
        height: h,
        cpp: 3,
        cfa: None,
        bits,
        data: RawData::U16(Vec::new()),
        black,
        white,
        active_area: active,
        crop,
        orientation,
        camera,
        color: ColorData { as_shot_neutral: cal.gains.map(|v| v.map(|x| 1. / f64::from(x))), ..Default::default() },
        wb_multipliers: cal.gains,
        linearized: false,
        linearization_table: None,
        pixel_aspect: 1.,
        opcodes: Default::default(),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        level_sources: sources,
        notices: Default::default(),
    };
    image.validate_for(Mode::Header)?;
    Ok((image, planes, cal.matrix))
}

pub(crate) fn decode(bytes: &[u8], mode: Mode, limits: &Limits) -> Result<RawImage> {
    let (mut image, planes, _) = read(bytes, mode, limits)?;
    if mode == Mode::Full {
        let (w, h) = (image.width, image.height);
        let mut data = Vec::with_capacity(w * h * 3);
        let [red, green, blue] = planes;
        let shift = usize::from(red.width != w);
        for y in 0..h {
            let start = (y >> shift) * red.width;
            for x in 0..w {
                let k = start + (x >> shift);
                data.extend([red.samples[k], green.samples[k], blue.samples[y * blue.width + x]]);
            }
        }
        image.data = RawData::U16(data);
    }
    image.validate_for(mode)?;
    Ok(image)
}

#[cfg(test)]
mod tests;

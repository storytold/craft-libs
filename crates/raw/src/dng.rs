//! DNG (Adobe Digital Negative Specification 1.7): raw IFD selection, pixel data (via [`crate::tiffraw`]),
//! linearization, black/white levels, active area, default crop, CFA description, colour tags, opcode lists.

use crate::gaintable::GainTableMap;
use crate::profile::{HsvTable, ProfileLook, ToneCurve};
use crate::tiffraw::{Packing, check_image, read_image_in};
use crate::{
    BlackLevel, Camera, Cfa, CinemaTags, ColorData, LevelSource, LevelSources, Limits, Matrix3, Mode, Orientation, RawData, RawError, RawFormat,
    RawImage, RawNotices, Rect, Result, Timecode, opcodes,
};
use craft_tiff::image::{ImageInfo, Layout};
use craft_tiff::tags::{self as t, photometric};
use craft_tiff::{ByteOrder, Ifd, Tiff, Value};

/// The main raw IFD: full-resolution (NewSubfileType 0) CFA or LinearRaw image with the most pixels.
pub(crate) fn raw_ifd(tiff: &Tiff) -> Option<&Ifd> {
    tiff.all_ifds()
        .into_iter()
        .filter(|i| i.u32(t::NEW_SUBFILE_TYPE).unwrap_or(0) == 0)
        .filter(|i| matches!(i.u16(t::PHOTOMETRIC), Some(photometric::CFA) | Some(photometric::LINEAR_RAW)))
        .max_by_key(|i| i.u64(t::IMAGE_WIDTH).unwrap_or(0).saturating_mul(i.u64(t::IMAGE_LENGTH).unwrap_or(0)))
}

/// Refuse a VC-5 image whose IFD declares another raster than the codec makes: one integer sample per pixel behind a
/// colour filter array, stored as decoded. A colour filter array that isn't a 2×2 cell is corrupt, whatever else the
/// IFD declares.
fn check_vc5_declarations(ifd: &Ifd, info: &ImageInfo) -> Result<()> {
    if info.photometric == photometric::CFA
        && (ifd.bytes(t::CFA_PATTERN_EP).is_none_or(|p| p.len() != 4) || ifd.u64s(t::CFA_REPEAT_PATTERN_DIM).is_some_and(|dim| dim != [2, 2]))
    {
        return Err(RawError::Corrupt("bad GoPro VC-5 CFAPattern".into()));
    }
    let factor = |tag| ifd.u16(tag).unwrap_or(1);
    let why = if info.samples_per_pixel != 1 {
        format!("{} samples per pixel", info.samples_per_pixel)
    } else if info.photometric != photometric::CFA {
        "no colour filter array".into()
    } else if info.sample_format != 1 || !(12..=16).contains(&info.bits()) {
        format!("{}-bit samples of format {}", info.bits(), info.sample_format)
    } else if factor(t::ROW_INTERLEAVE_FACTOR) > 1 || factor(t::COLUMN_INTERLEAVE_FACTOR) > 1 {
        "interleaved rows or columns".into()
    } else {
        return Ok(());
    };
    Err(RawError::Unsupported(format!("GoPro VC-5 raw with {why}")))
}

/// The layout of a GoPro GPR's VC-5 stream, from the 2×2 `CFAPattern`. `ifd0` is only asked whether an older
/// LightCraft wrote the file (see the CFA in [`decode_ifd`]). The caller has run [`check_vc5_declarations`].
fn vc5_layout(ifd0: &Ifd, ifd: &Ifd, info: &ImageInfo) -> Result<crate::vc5::Layout> {
    let (w, h) = (info.width as usize, info.height as usize);
    // The stream's layout is physical: CFAPattern's colour codes (0 red, 1 green, 2 blue), not the plane indices
    // CFAPlaneColor maps them to, which `decode_ifd` applies to `RawImage::cfa` as for any DNG.
    let pattern = ifd.bytes(t::CFA_PATTERN_EP).unwrap_or_default().to_vec();
    // the pattern is anchored at ActiveArea; the stream's layout at the tile origin
    let (top, left) = match ifd.u64s(t::ACTIVE_AREA).as_deref() {
        Some([top, left, bottom, right]) if bottom > top && right > left && *bottom <= h as u64 && *right <= w as u64 => {
            (*top as usize, *left as usize)
        }
        _ => (0, 0),
    };
    let at_area = Cfa { width: 2, height: 2, pattern, origin_x: 0, origin_y: 0 };
    let legacy_writer = [ifd, ifd0].iter().any(|i| i.string(t::SOFTWARE).as_deref().map(str::trim) == Some("LightCraft"));
    let cfa = if legacy_writer { at_area } else { at_area.shifted((2 - left % 2) % 2, (2 - top % 2) % 2) };
    crate::vc5::Layout::from_cfa(&cfa.pattern).ok_or_else(|| RawError::Unsupported(format!("GoPro VC-5 raw with CFA pattern {:?}", cfa.pattern)))
}

/// The mosaic of a GoPro GPR: one tile holding the whole image as a VC-5 stream ([`crate::vc5`]). The caller has
/// checked the image against its [`Limits`] ([`check_image`]) and [`check_vc5_declarations`].
fn vc5_image(bytes: &[u8], info: &ImageInfo, layout: crate::vc5::Layout) -> Result<Vec<u16>> {
    let (w, h) = (info.width as usize, info.height as usize);
    let chunks = info.chunks(bytes.len() as u64);
    let [chunk] = chunks.as_slice() else {
        return Err(RawError::Unsupported(format!("GoPro VC-5 raw in {} tiles", chunks.len())));
    };
    if chunk.x != 0 || chunk.y != 0 || chunk.plane != 0 || (chunk.width as usize) < w || (chunk.height as usize) < h {
        return Err(RawError::Unsupported("GoPro VC-5 tile smaller than the image".into()));
    }
    let end = chunk
        .offset
        .checked_add(chunk.len)
        .filter(|&end| end <= bytes.len() as u64)
        .ok_or_else(|| RawError::Corrupt("VC-5 tile range outside the file".into()))?;
    let start = usize::try_from(chunk.offset).map_err(|_| RawError::Corrupt("VC-5 tile offset is too large".into()))?;
    let end = usize::try_from(end).map_err(|_| RawError::Corrupt("VC-5 tile end is too large".into()))?;
    let src = bytes.get(start..end).ok_or_else(|| RawError::Corrupt("VC-5 tile outside the file".into()))?;
    crate::vc5::decode(src, w, h, layout)
}

/// Undo the DNG 1.7 row/column interleave, which reorders the stored raster without changing its
/// size: with `RowInterleaveFactor = n` the rows are stored as `n` consecutive fields, field `g`
/// holding rows `g, g+n, g+2n, …` of the image (and likewise for columns).
///
/// The tag counts fields, not a divisor of the raster — see [`field_map`] — so a dimension the
/// factor does not divide is decoded, with the trailing fields short, rather than refused.
///
/// Left alone, a file like this decodes as `n × m` scaled-down copies of the scene, one per
/// field, with the CFA pattern then read across permuted samples — so it is not merely misplaced,
/// it is the wrong colour as well (`RowInterleaveFactor = ColumnInterleaveFactor = 2` is what DNG
/// 1.7 JPEG XL files from Adobe's converter carry).
fn deinterleave(data: &mut RawData, w: usize, h: usize, cpp: usize, rows: usize, cols: usize) -> Result<()> {
    if rows <= 1 && cols <= 1 {
        return Ok(());
    }
    // The spec sets no bound on the value (it is only "the number of interleaved fields"); this
    // caps the field table we build and the permutation, and rejects a hostile tag.
    if !(1..=16).contains(&rows) || !(1..=16).contains(&cols) {
        return Err(RawError::Unsupported(format!("interleave factors {rows} × {cols}")));
    }
    let (map_r, map_c) = (field_map(h, rows), field_map(w, cols));
    let dest = |r: usize, c: usize| map_r[r] * w + map_c[c];
    match data {
        RawData::U16(v) => permute(v, w, h, cpp, dest),
        RawData::F32(v) => permute(v, w, h, cpp, dest),
    }
}

/// The stored-line → image-line map for one axis: a factor of `n` splits `len` lines into `n`
/// interleaved fields, field `g` holding lines `g, g+n, g+2n, …`. The fields are stored
/// consecutively, so field `g` starts at stored line `offs[g]` and its `k`-th line is image line
/// `g + n*k`. Field sizes follow from the round-robin split — field `g` has `ceil((len - g) / n)`
/// lines — so when `n` does not divide `len` the trailing fields are short, and when `n` exceeds
/// `len` the trailing fields are empty.
fn field_map(len: usize, n: usize) -> Vec<usize> {
    let mut offs = Vec::with_capacity(n + 1);
    let mut acc = 0usize;
    for g in 0..=n {
        offs.push(acc);
        if g < n && g < len {
            acc += (len - 1 - g) / n + 1;
        }
    }
    let mut map = vec![0usize; len];
    for g in 0..n {
        for (k, i) in (offs[g]..offs[g + 1]).enumerate() {
            map[i] = g + n * k;
        }
    }
    map
}

/// Move every `cpp`-sample pixel of `v` from its stored position to `dest(r, c)`, the image
/// position it belongs at. The permutation is not its own inverse, so it needs a destination.
fn permute<T: Copy + Default, F: Fn(usize, usize) -> usize>(v: &mut Vec<T>, w: usize, h: usize, cpp: usize, dest: F) -> Result<()> {
    let n = w.checked_mul(h).and_then(|n| n.checked_mul(cpp)).ok_or_else(|| RawError::Corrupt("image too large".into()))?;
    if v.len() != n {
        return Err(RawError::Corrupt("mosaic size does not match the image".into()));
    }
    let mut out = vec![T::default(); n];
    for r in 0..h {
        for c in 0..w {
            let (from, to) = ((r * w + c) * cpp, dest(r, c) * cpp);
            out[to..to + cpp].copy_from_slice(&v[from..from + cpp]);
        }
    }
    *v = out;
    Ok(())
}

/// A 3×3 matrix tag: nine finite values that can be inverted.
pub(crate) fn mat3(v: Option<Vec<f64>>) -> Option<Matrix3> {
    let v = v?;
    if v.len() != 9 || v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let m = [[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]];
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    (det.abs() > 1e-12).then_some(m)
}

fn vec3(v: Option<Vec<f64>>) -> Option<[f64; 3]> {
    let v = v?;
    (v.len() == 3 && v.iter().all(|x| x.is_finite() && *x > 0.0)).then(|| [v[0], v[1], v[2]])
}

/// Colour tags: DNG puts them in IFD0, but some writers use the raw IFD; prefer the raw IFD.
/// `order` is the file's byte order (for the binary gain-table-map tags).
pub(crate) fn color_data(ifd0: &Ifd, raw: &Ifd, order: ByteOrder) -> ColorData {
    let get = |tag: u16| raw.f64s(tag).or_else(|| ifd0.f64s(tag));
    let geti = |tag: u16| raw.u16(tag).or_else(|| ifd0.u16(tag));
    ColorData {
        illuminant: [geti(t::CALIBRATION_ILLUMINANT_1).unwrap_or(0), geti(t::CALIBRATION_ILLUMINANT_2).unwrap_or(0)],
        color_matrix: [mat3(get(t::COLOR_MATRIX_1)), mat3(get(t::COLOR_MATRIX_2))],
        forward_matrix: [mat3(get(t::FORWARD_MATRIX_1)), mat3(get(t::FORWARD_MATRIX_2))],
        camera_calibration: [mat3(get(t::CAMERA_CALIBRATION_1)), mat3(get(t::CAMERA_CALIBRATION_2))],
        analog_balance: vec3(get(t::ANALOG_BALANCE)),
        as_shot_neutral: vec3(get(t::AS_SHOT_NEUTRAL)),
        as_shot_white_xy: get(t::AS_SHOT_WHITE_XY).filter(|v| v.len() == 2 && v.iter().all(|c| *c > 0.0 && *c < 1.0)).map(|v| [v[0], v[1]]),
        baseline_exposure: get(t::BASELINE_EXPOSURE).and_then(|v| v.first().copied()).filter(|v| v.is_finite()).unwrap_or(0.0)
            + get(t::BASELINE_EXPOSURE_OFFSET).and_then(|v| v.first().copied()).filter(|v| v.is_finite()).unwrap_or(0.0),
        // DNG 1.7 BaselineSharpness (IFD 0 or the enhanced IFD); implausible values are ignored
        baseline_sharpness: get(t::BASELINE_SHARPNESS).and_then(|v| v.first().copied()).filter(|v| v.is_finite() && *v > 0.0 && *v <= 16.0),
        profile: profile_look(ifd0, raw, order),
        kelvin_presets: None,
        balanced_with: None,
    }
}

/// The profile look tags (`ProfileHueSatMap*`, `ProfileLookTable*`, `ProfileToneCurve`,
/// `ProfileGainTableMap*`); malformed ones are ignored. Like the colour tags, read from the raw IFD
/// first, else IFD 0.
pub(crate) fn profile_look(ifd0: &Ifd, raw: &Ifd, order: ByteOrder) -> ProfileLook {
    let pick = |tag: u16| if raw.contains(tag) { raw } else { ifd0 };
    let table = |dims: u16, data: u16, enc: u16| {
        let ifd = pick(dims);
        let dims = ifd.u64s(dims)?;
        let data = ifd.f64s(data)?;
        HsvTable::from_tags(&dims, &data, ifd.u64s(enc).and_then(|v| v.first().copied()).unwrap_or(0))
    };
    ProfileLook {
        hue_sat_map: [
            table(t::PROFILE_HUE_SAT_MAP_DIMS, t::PROFILE_HUE_SAT_MAP_DATA_1, t::PROFILE_HUE_SAT_MAP_ENCODING),
            table(t::PROFILE_HUE_SAT_MAP_DIMS, t::PROFILE_HUE_SAT_MAP_DATA_2, t::PROFILE_HUE_SAT_MAP_ENCODING),
        ],
        look_table: table(t::PROFILE_LOOK_TABLE_DIMS, t::PROFILE_LOOK_TABLE_DATA, t::PROFILE_LOOK_TABLE_ENCODING),
        tone_curve: pick(t::PROFILE_TONE_CURVE).f64s(t::PROFILE_TONE_CURVE).and_then(|v| ToneCurve::from_tag(&v)),
        gain_table_map: gain_table_map(ifd0, raw, order),
    }
}

/// The gain table map (DNG 1.7 precedence): `ProfileGainTableMap2` from IFD 0 (the embedded
/// camera profile), else from the raw IFD; else `ProfileGainTableMap` from the raw IFD (where DNG
/// 1.6 put it, and where Apple writes it), else from IFD 0 (where DNG 1.7 says it was meant to be).
/// A malformed tag falls through to the next one.
fn gain_table_map(ifd0: &Ifd, raw: &Ifd, order: ByteOrder) -> Option<GainTableMap> {
    let parse = |ifd: &Ifd, tag: u16| ifd.bytes(tag).and_then(|b| GainTableMap::parse(b, order, tag == t::PROFILE_GAIN_TABLE_MAP_2));
    parse(ifd0, t::PROFILE_GAIN_TABLE_MAP_2)
        .or_else(|| parse(raw, t::PROFILE_GAIN_TABLE_MAP_2))
        .or_else(|| parse(raw, t::PROFILE_GAIN_TABLE_MAP))
        .or_else(|| parse(ifd0, t::PROFILE_GAIN_TABLE_MAP))
}

pub(crate) fn decode(bytes: &[u8], mode: Mode, limits: &Limits) -> Result<RawImage> {
    decode_as(bytes, mode, RawFormat::Dng, limits)
}

/// Whether a TIFF that is not a DNG describes a raw image the way DNG does: a full-resolution CFA IFD
/// and DNG's own statement of the white balance (`AsShotNeutral`, in IFD0 or the raw IFD), in a coding
/// [`decode_as`] reads: uncompressed, or lossless JPEG whose scan header the lossless decoder accepts.
/// Such files (Hasselblad 3FR and FFF) carry no DNG version tag, so they are not DNGs, but nothing else
/// in them needs a maker-specific reader. Without the white-balance tag nothing in the file says how
/// to read its colour, and the file stays an undecodable raw.
pub(crate) fn is_plain_cfa_tiff(tiff: &Tiff, bytes: &[u8]) -> bool {
    let Some(raw) = raw_ifd(tiff) else { return false };
    if !raw.contains(t::AS_SHOT_NEUTRAL) && !tiff.ifds.first().is_some_and(|i| i.contains(t::AS_SHOT_NEUTRAL)) {
        return false;
    }
    let Ok(info) = raw.image() else {
        // Recognition must not turn a damaged, otherwise supported plain CFA
        // image into an unsupported container. Let decode_as report its layout
        // error; these tags alone never decompress or allocate pixel samples.
        return raw.u16(t::COMPRESSION).unwrap_or(1) == t::compression::NONE
            && raw.u16(t::SAMPLES_PER_PIXEL).unwrap_or(1) == 1
            && (1..=16).contains(&raw.u16(t::BITS_PER_SAMPLE).unwrap_or(1))
            && raw.u16(t::SAMPLE_FORMAT).unwrap_or(1) != 3;
    };
    if info.samples_per_pixel != 1 || !(1..=16).contains(&info.bits()) || info.sample_format == 3 {
        return false;
    }
    match info.compression {
        t::compression::NONE => true,
        t::compression::JPEG => info
            .chunks(bytes.len() as u64)
            .first()
            .and_then(|c| craft_tiff::image::chunk_bytes(bytes, c))
            .is_some_and(|src| crate::ljpeg::frame_info(src).is_ok()),
        _ => false,
    }
}

/// [`decode`] for the TIFF-based raws that follow the DNG layout without being DNGs (`format` says
/// which). They differ in one respect: when the raw IFD states no `CFAPattern`, the layout is RGGB
/// anchored at the sensor origin.
pub(crate) fn decode_as(bytes: &[u8], mode: Mode, format: RawFormat, limits: &Limits) -> Result<RawImage> {
    let tiff = Tiff::parse(bytes)?;
    let raw = raw_ifd(&tiff).ok_or_else(|| RawError::Corrupt("DNG without a raw image IFD".into()))?;
    decode_ifd(bytes, &tiff, raw, raw, mode, format, limits)
}

/// The smallest reduced-resolution copy of a DNG's LinearRaw image whose default crop still has a long edge of
/// `min_long` px: Adobe's merges keep 256, 512 and 2048 px copies beside the full image of its HDR and panorama
/// merges, so a thumbnail decodes a 512 px copy instead of a 24k × 7k image. Only a copy that the main
/// image's tags describe as well: same samples per pixel and aspect ratio (within 1 %), and a main image without
/// opcode lists, a linearization table or black-level deltas (all in full-size pixel coordinates).
fn reduced_ifd<'a>(tiff: &'a Tiff, main: &Ifd, min_long: usize) -> Option<&'a Ifd> {
    if main.u16(t::PHOTOMETRIC) != Some(photometric::LINEAR_RAW) {
        return None;
    }
    let full_size_tags =
        [t::OPCODE_LIST_1, t::OPCODE_LIST_2, t::OPCODE_LIST_3, t::LINEARIZATION_TABLE, t::BLACK_LEVEL_DELTA_H, t::BLACK_LEVEL_DELTA_V];
    if full_size_tags.iter().any(|&tag| main.contains(tag)) {
        return None;
    }
    let (mw, mh) = (main.u64(t::IMAGE_WIDTH)?, main.u64(t::IMAGE_LENGTH)?);
    if mw == 0 || mh == 0 {
        return None;
    }
    let crop_long = match main.f64s(t::DEFAULT_CROP_SIZE).as_deref() {
        Some([w, h]) if w.is_finite() && h.is_finite() && *w >= 1.0 && *h >= 1.0 => w.max(*h).min(mw.max(mh) as f64),
        _ => mw.max(mh) as f64,
    };
    let cpp = main.u16(t::SAMPLES_PER_PIXEL).unwrap_or(1);
    tiff.all_ifds()
        .into_iter()
        .filter(|i| i.u32(t::NEW_SUBFILE_TYPE) == Some(1) && i.u16(t::PHOTOMETRIC) == Some(photometric::LINEAR_RAW))
        .filter(|i| i.u16(t::SAMPLES_PER_PIXEL).unwrap_or(1) == cpp)
        .filter_map(|i| {
            let (w, h) = (i.u64(t::IMAGE_WIDTH)?, i.u64(t::IMAGE_LENGTH)?);
            let (a, b) = (w.checked_mul(mh)?, h.checked_mul(mw)?);
            let same_aspect = w > 0 && h > 0 && a.abs_diff(b).saturating_mul(100) <= a;
            let covers = crop_long * w as f64 / mw as f64 >= min_long as f64;
            (same_aspect && covers && w < mw && h < mh).then_some((i, w))
        })
        .min_by_key(|&(_, w)| w)
        .map(|(i, _)| i)
}

/// [`decode`] from the smallest reduced-resolution copy of the raw image that covers `min_long` ([`reduced_ifd`]):
/// the main image's levels, colour and metadata, its active area and default crop scaled to the copy. `None` when the
/// file keeps no such copy.
pub(crate) fn decode_reduced(bytes: &[u8], min_long: usize, limits: &Limits) -> Result<Option<RawImage>> {
    let tiff = Tiff::parse(bytes)?;
    let Some(main) = raw_ifd(&tiff) else { return Ok(None) };
    let Some(small) = reduced_ifd(&tiff, main, min_long) else { return Ok(None) };
    decode_ifd(bytes, &tiff, small, main, Mode::Full, RawFormat::Dng, limits).map(Some)
}

/// [`decode_as`] of the samples in `pixels`, described by the raw IFD `main`: the same IFD, or (see
/// [`decode_reduced`]) a reduced-resolution copy of it, whose own level tags win and whose geometry is `main`'s
/// scaled to its size.
fn decode_ifd(bytes: &[u8], tiff: &Tiff, pixels: &Ifd, main: &Ifd, mode: Mode, format: RawFormat, limits: &Limits) -> Result<RawImage> {
    let ifd0 = tiff.ifds.first().ok_or_else(|| RawError::Corrupt("TIFF without an IFD".into()))?;
    let raw = main;
    let mut info = pixels.image()?;
    if std::ptr::eq(pixels, raw) {
        extend_understated_strip(bytes, &mut info, raw);
    }
    let (w, h, cpp) = (info.width as usize, info.height as usize, info.samples_per_pixel as usize);
    // one sample (CFA or monochrome), RGB or four colours; two are neither and can't be developed (storytold/lightcraft#1511)
    if !matches!(cpp, 1 | 3 | 4) {
        return Err(RawError::Unsupported(format!("{cpp} samples per pixel")));
    }
    let mut bits = info.bits() as u32;
    // DNG 1.4 stores lossy JPEG at 8 bits per sample: the tiles are 8-bit baseline JPEGs whatever the tag says,
    // and reading them as a deeper sample would put the picture at the bottom of its range
    if info.compression == t::compression::LOSSY_JPEG {
        if bits != 8 {
            return Err(RawError::Unsupported(format!("lossy JPEG DNG with {bits}-bit samples (DNG allows only 8)")));
        }
        if !matches!(cpp, 1 | 3) {
            return Err(RawError::Unsupported(format!("lossy JPEG DNG with {cpp} samples per pixel")));
        }
    }
    // GoPro's GPR: the raw image is one VC-5 coded tile (`crate::vc5`), whose depth is the codec's, not the tag's
    let mut data = if info.compression == t::compression::VC5 {
        check_image(bytes, &info, limits)?;
        match check_vc5_declarations(pixels, &info).and_then(|()| vc5_layout(ifd0, pixels, &info)) {
            Ok(layout) => {
                bits = layout.bits();
                RawData::U16(if mode == Mode::Full { vc5_image(bytes, &info, layout)? } else { Vec::new() })
            }
            // a sound image the codec doesn't read: the header probe still describes it, as declared
            Err(RawError::Unsupported(_)) if mode == Mode::Header => read_image_in(mode, bytes, &info, tiff.order, Packing::Msb, limits)?,
            Err(e) => return Err(e),
        }
    } else {
        read_image_in(mode, bytes, &info, tiff.order, Packing::Msb, limits)?
    };

    // DNG 1.7 interleaved storage: the raster is a permutation of the mosaic, so undo it before
    // anything reads a sample as a pixel.
    if mode == Mode::Full {
        let factor = |tag| pixels.u16(tag).map(usize::from).unwrap_or(1);
        deinterleave(&mut data, w, h, cpp, factor(t::ROW_INTERLEAVE_FACTOR), factor(t::COLUMN_INTERLEAVE_FACTOR))?;
    }

    // linearization table (integer data only) and opcode lists. OpcodeList1 runs on the stored
    // codes first (DNG 1.7 chapter 7); see [`linearization_and_opcodes`].
    let (linearized, linearization_table, opcodes) = linearization_and_opcodes(pixels, raw, &mut data);
    // the largest value the table can give a sample: the white level when the file states none
    let table_max = linearization_table.as_deref().and_then(|t| t.iter().copied().max().filter(|&m| m > 0));

    // a reduced copy's own levels, where it states them
    let levels = |tag| if pixels.contains(tag) { pixels } else { raw };
    let float = matches!(data, RawData::F32(_));
    // WhiteLevel is in linearized values (DNG chapter 5 linearizes before it rescales), so without the tag a
    // linearized image's white is the table's largest output, not the stored depth's (PhotoCraft's reading: an
    // 8-bit file whose table expands to 16 bits would otherwise clip at 255)
    let default_white = match table_max {
        Some(max) => f32::from(max),
        None if float => 1.0,
        None => ((1u64 << bits.min(16)) - 1) as f32,
    };
    // (a DOUBLE past `f32::MAX` casts to infinity, which would black the picture out: ignored like a zero one)
    let mut white: Vec<f32> =
        levels(t::WHITE_LEVEL).f64s(t::WHITE_LEVEL).unwrap_or_default().into_iter().map(|v| v as f32).filter(|v| v.is_finite() && *v > 0.0).collect();
    let white_source = if !white.is_empty() || table_max.is_some() { LevelSource::Metadata } else { LevelSource::Fallback };
    if white.is_empty() {
        white = vec![default_white];
    }
    // No sensor records NaN or infinity, so such a float sample is damage. Left in, it turns into NaN in demosaic
    // arithmetic and spreads; NaN and −∞ read as black (0), +∞ as the white level (a clipped highlight). Finite
    // samples, negative or above white included, are kept as stored.
    if let RawData::F32(v) = &mut data {
        for (i, s) in v.iter_mut().enumerate() {
            if !s.is_finite() {
                *s = if *s > 0.0 { white.get(i % cpp).or(white.first()).copied().unwrap_or(default_white) } else { 0.0 };
            }
        }
    }

    let dim = levels(t::BLACK_LEVEL).u64s(t::BLACK_LEVEL_REPEAT_DIM).unwrap_or_default();
    let (br, bc) = match dim.as_slice() {
        [r, c] if (1..=16).contains(r) && (1..=16).contains(c) => (*r as usize, *c as usize),
        _ => (1, 1),
    };
    // (a FLOAT / DOUBLE tag can hold NaN or infinity: such a level reads as 0, in its place)
    let level = |v: f64| Some(v as f32).filter(|v| v.is_finite()).unwrap_or(0.0);
    let declared_black = levels(t::BLACK_LEVEL).f64s(t::BLACK_LEVEL).unwrap_or_default();
    let black_source = if !declared_black.is_empty() && declared_black.iter().all(|value| (*value as f32).is_finite()) {
        LevelSource::Metadata
    } else {
        LevelSource::Fallback
    };
    let mut values: Vec<f32> = declared_black.into_iter().map(level).collect();
    // A TIFF that is not a DNG may state four black levels without `BlackLevelRepeatDim`: one per site of its 2 × 2
    // CFA, row-major (PhotoCraft's reading of Hasselblad files). In a DNG the count has to match the repeat.
    let (br, bc) = if format != RawFormat::Dng && cpp == 1 && values.len() == 4 && !levels(t::BLACK_LEVEL).contains(t::BLACK_LEVEL_REPEAT_DIM) {
        (2, 2)
    } else {
        (br, bc)
    };
    if values.len() != br * bc * cpp {
        values = vec![values.first().copied().unwrap_or(0.0)];
    }
    let (br, bc) = if values.len() == 1 { (1, 1) } else { (br, bc) };
    let floats = |tag| raw.f64s(tag).unwrap_or_default().into_iter().map(level).collect::<Vec<f32>>();
    let black =
        BlackLevel { repeat_rows: br, repeat_cols: bc, values, delta_h: floats(t::BLACK_LEVEL_DELTA_H), delta_v: floats(t::BLACK_LEVEL_DELTA_V) };

    // geometry in the main image's pixels (a reduced copy's is scaled below)
    let (full_w, full_h) = if std::ptr::eq(pixels, raw) {
        (w, h)
    } else {
        (
            raw.u64(t::IMAGE_WIDTH).and_then(|v| usize::try_from(v).ok()).unwrap_or(0),
            raw.u64(t::IMAGE_LENGTH).and_then(|v| usize::try_from(v).ok()).unwrap_or(0),
        )
    };
    if full_w == 0 || full_h == 0 {
        return Err(RawError::Corrupt("raw image IFD without a size".into()));
    }
    if w > u32::MAX as usize || h > u32::MAX as usize || full_w > u32::MAX as usize || full_h > u32::MAX as usize {
        return Err(RawError::Limit("DNG dimensions exceed u32::MAX"));
    }
    let (active_area, crop, default_crop_adjusted) = active_area_and_crop(raw, w, h, full_w, full_h);

    let mut assumed_cfa = false;
    let cfa = if info.photometric == photometric::CFA {
        if raw.u16(t::CFA_LAYOUT).unwrap_or(1) != 1 {
            return Err(RawError::Unsupported("non-rectangular CFA layout".into()));
        }
        let dim = raw.u64s(t::CFA_REPEAT_PATTERN_DIM).unwrap_or_else(|| vec![2, 2]);
        let (rows, cols) = match dim.as_slice() {
            [r, c] if (1..=16).contains(r) && (1..=16).contains(c) => (*r as usize, *c as usize),
            _ => return Err(RawError::Corrupt("bad CFARepeatPatternDim".into())),
        };
        // a TIFF that is not a DNG may leave the layout out: RGGB from the sensor origin
        let assumed = [0u8, 1, 1, 2];
        let pat = match raw.bytes(t::CFA_PATTERN_EP) {
            Some(p) => p,
            None if format != RawFormat::Dng && (rows, cols) == (2, 2) => {
                assumed_cfa = true;
                &assumed
            }
            None => return Err(RawError::Corrupt("missing CFAPattern".into())),
        };
        if pat.len() != rows * cols {
            return Err(RawError::Corrupt("CFAPattern size mismatch".into()));
        }
        let planes = raw.bytes(t::CFA_PLANE_COLOR).map(|b| b.to_vec()).unwrap_or_else(|| vec![0, 1, 2]);
        let pattern: Vec<u8> = pat
            .iter()
            .map(|c| planes.iter().position(|p| p == c).map(|i| i as u8).filter(|&i| i < 3))
            .collect::<Option<_>>()
            .ok_or_else(|| RawError::Unsupported("CFA with more than three colours".into()))?;
        if cpp != 1 {
            return Err(RawError::Unsupported("CFA data with several samples per pixel".into()));
        }
        // DNG's CFAPattern is anchored at ActiveArea. Store one canonical CFA anchored at the
        // sensor origin instead: invert the ActiveArea phase before building RawImage::cfa.
        // Older LightCraft files wrote the pattern at the sensor origin and are identified by
        // their bare Software tag, so those keep the bytes as written.
        let at_area = Cfa { width: cols, height: rows, pattern, origin_x: 0, origin_y: 0 };
        let legacy_writer = [raw, ifd0].iter().any(|i| i.string(t::SOFTWARE).as_deref().map(str::trim) == Some("LightCraft"));
        let cfa = if legacy_writer { at_area } else { at_area.shifted((cols - active_area.x % cols) % cols, (rows - active_area.y % rows) % rows) };
        Some(cfa)
    } else {
        None
    };

    let color = color_data(ifd0, raw, tiff.order);
    let gain_table_omitted = [raw, ifd0].iter().any(|ifd| ifd.contains(t::PROFILE_GAIN_TABLE_MAP) || ifd.contains(t::PROFILE_GAIN_TABLE_MAP_2))
        && color.profile.gain_table_map.is_none();
    let img = RawImage {
        format,
        width: w,
        height: h,
        cpp,
        data,
        cfa,
        bits,
        black,
        white,
        active_area,
        crop,
        orientation: Orientation::from_exif(ifd0.u16(t::ORIENTATION).unwrap_or(1)),
        color,
        wb_multipliers: None,
        linearized,
        linearization_table,
        pixel_aspect: default_scale_aspect(raw.f64s(t::DEFAULT_SCALE).as_deref()),
        opcodes,
        camera: Camera::from_ifd0(ifd0),
        cinema: cinema_tags(ifd0, raw),
        lens_metadata: Default::default(),
        level_sources: LevelSources { black: black_source, white: white_source },
        notices: RawNotices { default_crop_adjusted, gain_table_omitted, assumed_cfa },
    };
    img.validate_for(mode)?;
    Ok(img)
}

/// Parse opcode lists and, for integer data, the LinearizationTable.
///
/// OpcodeList1 runs on the stored codes, then the table maps them to sensor values (DNG 1.7
/// chapter 7). Applying opcodes is the develop pipeline's work, so a non-empty list 1 leaves the
/// table unapplied (`linearized` is false) and available on the image.
fn linearization_and_opcodes(pixels: &Ifd, raw: &Ifd, data: &mut RawData) -> (bool, Option<Vec<u16>>, crate::OpcodeLists) {
    let opcode_list = |tag| raw.bytes(tag).map(opcodes::parse_list).unwrap_or_default();
    let opcodes =
        crate::OpcodeLists { list1: opcode_list(t::OPCODE_LIST_1), list2: opcode_list(t::OPCODE_LIST_2), list3: opcode_list(t::OPCODE_LIST_3) };
    let linearization_table = if matches!(data, RawData::U16(_)) {
        pixels.u64s(t::LINEARIZATION_TABLE).filter(|t| !t.is_empty()).map(|table| table.iter().map(|&x| x.min(65535) as u16).collect::<Vec<u16>>())
    } else {
        None
    };
    let mut linearized = false;
    if opcodes.list1.is_empty()
        && let (RawData::U16(v), Some(table)) = (data, linearization_table.as_deref())
    {
        let last = table.len() - 1;
        v.iter_mut().for_each(|s| *s = table[(*s as usize).min(last)]);
        linearized = true;
    }
    (linearized, linearization_table, opcodes)
}

/// CinemaDNG `TimeCodes` (CinemaDNG Image Data Format Specification 1.0, tag 51043).
const TIME_CODES: u16 = 51043;
/// CinemaDNG `FrameRate` (tag 51044).
const FRAME_RATE: u16 = 51044;
/// CinemaDNG `ReelName` (tag 51081).
const REEL_NAME: u16 = 51081;

/// A CinemaDNG `FrameRate` of `n / d` frames a second between 1/1000 and 1000 (shared with the
/// bounded `dng_metadata` reader).
pub(crate) fn plausible_frame_rate(n: i64, d: i64) -> bool {
    n > 0 && d > 0 && n <= 1000 * d && n * 1000 >= d
}

/// The CinemaDNG tags of a frame, from IFD 0 (where the specification puts them), else the raw IFD. A frame rate
/// outside 1/1000 to 1000 frames a second and a time code that is not valid BCD are ignored.
fn cinema_tags(ifd0: &Ifd, raw: &Ifd) -> CinemaTags {
    let pick = |tag: u16| if ifd0.contains(tag) { ifd0 } else { raw };
    let frame_rate = pick(FRAME_RATE).get(FRAME_RATE).and_then(|e| match &e.value {
        Value::SRational(v) => v.first().map(|&(n, d)| (i64::from(n), i64::from(d))),
        Value::Rational(v) => v.first().map(|&(n, d)| (i64::from(n), i64::from(d))),
        _ => None,
    });
    CinemaTags {
        frame_rate: frame_rate.filter(|&(n, d)| plausible_frame_rate(n, d)),
        timecode: pick(TIME_CODES).bytes(TIME_CODES).and_then(Timecode::from_bytes),
        reel_name: pick(REEL_NAME).string(REEL_NAME).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
    }
}

/// Trust the file over `StripByteCounts` for an uncompressed single-strip image whose byte count is exactly
/// `ActiveArea` columns by `ImageLength` rows while the file holds the whole `ImageWidth` by `ImageLength` raster from
/// the strip's offset on. DJI Mavic 3 DNGs write the count of the active columns (5280) for a strip of full 5376-wide
/// rows that ends at the end of the file, so reading only the counted bytes refuses a complete image
/// (storytold/craft-libs#2040). The strip is lengthened only then, so every other short strip is still refused, and
/// it never reaches past the end of the file. The active area has to start at column 0, so it is the stored rows'
/// leading columns.
fn extend_understated_strip(bytes: &[u8], info: &mut ImageInfo, raw: &Ifd) {
    let bits = u64::from(info.bits());
    if !matches!(info.layout, Layout::Strips { .. })
        || info.compression != t::compression::NONE
        || info.samples_per_pixel != 1
        || info.planar == 2
        || !matches!(info.sample_format, 1 | 2)
        || !matches!(bits, 8 | 16)
    {
        return;
    }
    let ([offset], [count]) = (&info.offsets[..], &info.byte_counts[..]) else { return };
    let Some([top, left, bottom, right]) = raw.u64s(t::ACTIVE_AREA).and_then(|a| <[u64; 4]>::try_from(a).ok()) else { return };
    if left != 0 || bottom <= top || bottom > u64::from(info.height) || right == 0 || right >= u64::from(info.width) {
        return;
    }
    let row_bytes = |width: u64| width.checked_mul(u64::from(info.height))?.checked_mul(bits / 8);
    let (Some(counted), Some(needed)) = (row_bytes(right), row_bytes(u64::from(info.width))) else { return };
    let fits = offset.checked_add(needed).is_some_and(|end| end <= bytes.len() as u64);
    if *count == counted && fits {
        info.byte_counts = vec![needed];
    }
}

fn active_area_and_crop(raw: &Ifd, w: usize, h: usize, full_w: usize, full_h: usize) -> (Rect, Rect, bool) {
    let active_area = match raw.u64s(t::ACTIVE_AREA).as_deref() {
        Some(&[top, left, bottom, right]) => {
            let coords = [top, left, bottom, right].map(|v| usize::try_from(v).ok());
            match coords {
                [Some(top), Some(left), Some(bottom), Some(right)]
                    if bottom > top && right > left && top <= full_h && left <= full_w && bottom <= full_h && right <= full_w =>
                {
                    Rect::new(left, top, right - left, bottom - top)
                }
                _ => Rect::new(0, 0, full_w, full_h),
            }
        }
        _ => Rect::new(0, 0, full_w, full_h),
    };
    let active_area = if active_area.width == 0 || active_area.height == 0 { Rect::new(0, 0, full_w, full_h) } else { active_area };
    let (crop, mut default_crop_adjusted) = default_crop(raw, active_area, full_w, full_h);
    if (full_w, full_h) == (w, h) {
        (active_area, crop, default_crop_adjusted)
    } else {
        let (sx, sy) = (w as f64 / full_w as f64, h as f64 / full_h as f64);
        let scale = |r: Rect| {
            let (x, y) = ((r.x as f64 * sx).round() as usize, (r.y as f64 * sy).round() as usize);
            let (x1, y1) = (((r.x + r.width) as f64 * sx).round() as usize, ((r.y + r.height) as f64 * sy).round() as usize);
            Rect::new(x, y, x1.saturating_sub(x).max(1), y1.saturating_sub(y).max(1))
        };
        let mut area = scale(active_area).clipped(w, h);
        let area_fell_back = area.width == 0 || area.height == 0;
        if area_fell_back {
            area = Rect::new(0, 0, w, h);
        }
        let scaled_crop = scale(crop);
        let mut c = if area_fell_back { Rect::new(0, 0, area.width, area.height) } else { scaled_crop.clipped(area.width, area.height) };
        if c.width == 0 || c.height == 0 {
            c = Rect::new(0, 0, area.width, area.height);
        }
        if (raw.contains(t::DEFAULT_CROP_ORIGIN) || raw.contains(t::DEFAULT_CROP_SIZE)) && (area_fell_back || c != scaled_crop) {
            default_crop_adjusted = true;
        }
        (area, c, default_crop_adjusted)
    }
}

/// The default crop is relative to ActiveArea. DNG 1.7.1 defines independent
/// defaults: origin (0, 0), size ImageWidth/ImageLength. An unusable optional crop
/// preserves the entire active image. Valid partly overlapping rectangles retain the
/// existing clipped-crop policy, with an explicit notice rather than silent adjustment.
fn default_crop(raw: &Ifd, active_area: Rect, full_width: usize, full_height: usize) -> (Rect, bool) {
    let whole = Rect::new(0, 0, active_area.width, active_area.height);
    if !raw.contains(t::DEFAULT_CROP_ORIGIN) && !raw.contains(t::DEFAULT_CROP_SIZE) {
        return (whole, false);
    }
    let pair = |tag: u16, default: [f64; 2]| -> Option<[usize; 2]> {
        let values = if raw.contains(tag) {
            match raw.f64s(tag).as_deref() {
                Some([a, b]) => [*a, *b],
                _ => return None,
            }
        } else {
            default
        };
        // Float-to-integer casts saturate. Refuse nonfinite/unrepresentable numbers before
        // casting so a hostile origin cannot become a seemingly valid clipped rectangle.
        if values.iter().any(|value| !value.is_finite() || value.round() >= usize::MAX as f64) {
            return None;
        }
        if values.iter().any(|value| *value < 0.0) {
            return None;
        }
        Some(values.map(|value| value.round() as usize))
    };
    let (Some([x, y]), Some([width, height])) =
        (pair(t::DEFAULT_CROP_ORIGIN, [0.0, 0.0]), pair(t::DEFAULT_CROP_SIZE, [full_width as f64, full_height as f64]))
    else {
        return (whole, true);
    };
    let requested = Rect::new(x, y, width, height);
    let crop = requested.clipped(active_area.width, active_area.height);
    if crop.width == 0 || crop.height == 0 {
        return (whole, true);
    }
    (crop, crop != requested)
}

/// Pixel height over width from `DefaultScale` (horizontal, vertical): only a clear 1.5 to 4 ratio counts (the rows stretch; a wider-than-tall pixel is left alone).
fn default_scale_aspect(scale: Option<&[f64]>) -> f32 {
    match scale {
        Some([h, v]) if *h > 0.0 && *v > 0.0 && (1.5..=4.0).contains(&(v / h)) => (v / h) as f32,
        _ => 1.0,
    }
}

#[cfg(test)]
mod compat_review_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn default_scale_makes_tall_pixels() {
        assert_eq!(default_scale_aspect(Some(&[1.0, 2.0])), 2.0);
        assert_eq!(default_scale_aspect(Some(&[1.0, 1.0])), 1.0);
        assert_eq!(default_scale_aspect(Some(&[2.0, 1.0])), 1.0);
        assert_eq!(default_scale_aspect(Some(&[1.0, 1.2])), 1.0);
        assert_eq!(default_scale_aspect(None), 1.0);
    }

    use super::*;

    /// Store `image` the way DNG 1.7 interleaves it: row `r` of the image is written to stored row
    /// `(r % rows) * (h / rows) + r / rows`, and columns likewise. This is the inverse of
    /// [`deinterleave`]'s destination map for a raster the factor divides, i.e. what a writer
    /// produces (the short-trailing-field case is covered by the hand-written fixtures below).
    fn interleave(image: &[u16], w: usize, h: usize, rows: usize, cols: usize) -> Vec<u16> {
        let (gh, gw) = (h / rows, w / cols);
        let mut out = vec![0u16; w * h];
        for r in 0..h {
            for c in 0..w {
                out[((r % rows) * gh + r / rows) * w + (c % cols) * gw + c / cols] = image[r * w + c];
            }
        }
        out
    }

    fn samples(d: &RawData) -> Vec<u16> {
        match d {
            RawData::U16(v) => v.clone(),
            RawData::F32(_) => Vec::new(),
        }
    }

    /// The image `image` laid out in stored order, given the image line each stored row and column
    /// holds. Written out by hand from the tag's plain reading, so it does not share a formula with
    /// the code under test.
    fn store(image: &[u16], w: usize, rows_img: &[usize], cols_img: &[usize]) -> Vec<u16> {
        let mut out = vec![0u16; image.len()];
        for (sr, &ir) in rows_img.iter().enumerate() {
            for (sc, &ic) in cols_img.iter().enumerate() {
                out[sr * w + sc] = image[ir * w + ic];
            }
        }
        out
    }

    #[test]
    fn deinterleaves_an_interleaved_raster() {
        // 3×3 rather than 2×2 on purpose: the 2×2 permutation is its own inverse, so a 2×2 fixture
        // would pass even with the direction of the permutation reversed. This is the shape a DNG
        // 1.7 file caught in the wild carried (JPEG XL, `RowInterleaveFactor`/`ColumnInterleaveFactor`
        // both 2) — its real-file ground truth is that it renders bit-identical to its
        // non-interleaved twin.
        let (w, h, rows, cols) = (12, 9, 3, 3);
        let image: Vec<u16> = (0..w * h).map(|i| i as u16).collect();
        let mut data = RawData::U16(interleave(&image, w, h, rows, cols));
        assert_ne!(samples(&data), image, "the fixture has to actually be permuted");
        deinterleave(&mut data, w, h, 1, rows, cols).unwrap();
        assert_eq!(samples(&data), image);

        // 2×2 as well, the shape Adobe's converter writes.
        let (w2, h2) = (12, 8);
        let image2: Vec<u16> = (0..w2 * h2).map(|i| i as u16).collect();
        let mut two = RawData::U16(interleave(&image2, w2, h2, 2, 2));
        deinterleave(&mut two, w2, h2, 1, 2, 2).unwrap();
        assert_eq!(samples(&two), image2);
    }

    #[test]
    fn deinterleave_pins_the_field_direction() {
        // Hand-computed ground truth for the tag's plain reading ("field g holds lines g, g+n,
        // g+2n, …"). The 3×3 test above round-trips against a helper written from the same reading
        // of the tag, so it fixes consistency but not the direction; and a 2×2 fixture cannot tell
        // the two directions apart, being its own inverse. These maps are written out literally so
        // a reversed permutation fails here. 3 row fields of h = 9 start at stored rows 0, 3, 6 and
        // hold image rows [0,3,6,1,4,7,2,5,8]; 2 column fields of w = 4 give [0,2,1,3].
        let (w, h) = (4, 9);
        let image: Vec<u16> = (0..(w * h) as u16).collect();
        let mut data = RawData::U16(store(&image, w, &[0, 3, 6, 1, 4, 7, 2, 5, 8], &[0, 2, 1, 3]));
        assert_ne!(samples(&data), image, "the fixture has to actually be permuted");
        deinterleave(&mut data, w, h, 1, 3, 2).unwrap();
        assert_eq!(samples(&data), image);
    }

    #[test]
    fn deinterleaves_a_raster_the_factor_does_not_divide() {
        // The spec fixes the number of fields, not that the size is a multiple of it: h = 7 over 3
        // row fields is 3 + 2 + 2 (the round-robin split), so field 0 starts at stored row 0 holding
        // image rows 0, 3, 6; field 1 at stored row 3 holding 1, 4; field 2 at stored row 5 holding
        // 2, 5. Columns: w = 5 over 2 fields is 3 + 2 → image columns [0,2,4,1,3].
        let (w, h) = (5, 7);
        let image: Vec<u16> = (0..(w * h) as u16).collect();
        let mut data = RawData::U16(store(&image, w, &[0, 3, 6, 1, 4, 2, 5], &[0, 2, 4, 1, 3]));
        assert_ne!(samples(&data), image, "the fixture has to actually be permuted");
        deinterleave(&mut data, w, h, 1, 3, 2).unwrap();
        assert_eq!(samples(&data), image);
    }

    #[test]
    fn deinterleave_is_a_no_op_at_one_and_refuses_a_hostile_factor() {
        let image: Vec<u16> = (0..48).collect();
        let mut plain = RawData::U16(image.clone());
        deinterleave(&mut plain, 8, 6, 1, 1, 1).unwrap();
        assert_eq!(samples(&plain), image);

        // A hostile factor is an error, not a scrambled image.
        let mut hostile = RawData::U16(image);
        assert!(deinterleave(&mut hostile, 8, 6, 1, 1 << 20, 1).is_err());
    }

    #[test]
    fn scaled_active_area_fallback_resets_crop_to_full_replacement_area() {
        use craft_tiff::Entry;
        let raw = Ifd { entries: vec![Entry { tag: t::ACTIVE_AREA, offset: 0, value: Value::Long(vec![63, 63, 64, 64]) }], ..Default::default() };
        let (area, crop, adjusted) = active_area_and_crop(&raw, 8, 8, 64, 64);
        assert_eq!(area, Rect::new(0, 0, 8, 8));
        assert_eq!(crop, Rect::new(0, 0, 8, 8));
        assert!(!adjusted);

        let mut entries = vec![
            Entry { tag: t::ACTIVE_AREA, offset: 0, value: Value::Long(vec![63, 63, 64, 64]) },
            Entry { tag: t::DEFAULT_CROP_ORIGIN, offset: 0, value: Value::Rational(vec![(0, 1), (0, 1)]) },
            Entry { tag: t::DEFAULT_CROP_SIZE, offset: 0, value: Value::Rational(vec![(1, 1), (1, 1)]) },
        ];
        entries.sort_by_key(|e| e.tag);
        let explicit_crop_raw = Ifd { entries, ..Default::default() };
        let (area, crop, adjusted) = active_area_and_crop(&explicit_crop_raw, 8, 8, 64, 64);
        assert_eq!(area, Rect::new(0, 0, 8, 8));
        assert_eq!(crop, Rect::new(0, 0, 8, 8));
        assert!(adjusted);
    }
}

#[cfg(all(test, feature = "hasselblad"))]
#[path = "dng/probe_review_tests.rs"]
mod probe_review_tests;

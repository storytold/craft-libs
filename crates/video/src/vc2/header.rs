//! Parse info blocks (`BBCD`), sequence headers, source parameters, picture headers, and
//! interleaved Exp-Golomb bit I/O (SMPTE ST 2042-1 §10–12, Annex A).

use craft_media::bitstream::{BitReader, BitWriter};

use super::tables::{
    base_video_format, ceil_log2, default_quant_matrix, matrix_from_h273, matrix_to_h273, preset_color_spec, preset_frame_rate,
    preset_pixel_aspect_ratio, primaries_from_h273, primaries_to_h273, transfer_from_h273, transfer_to_h273,
};
use super::{ChromaFormat, ColorSpec, Error, MAX_DIMENSION, Profile, Result, SignalRange, WaveletFilter};

/// 4-byte VC-2 parse info synchronization prefix (`"BBCD"` = `0x42424344`, §10.5.1).
pub const PARSE_INFO_PREFIX: [u8; 4] = *b"BBCD";

/// Length in bytes of a `parse_info()` header block (§10.5.1).
pub const PARSE_INFO_LEN: usize = 13;

/// VC-2 data unit `parse_code` values (SMPTE ST 2042-1 Table 10.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParseCode {
    /// `0x00`: Sequence header (`sequence_header`).
    SequenceHeader,
    /// `0x10`: End of sequence (`end_of_sequence`).
    EndOfSequence,
    /// `0x20`: Auxiliary data (`auxiliary_data`).
    AuxiliaryData,
    /// `0x30`: Padding data (`padding`).
    PaddingData,
    /// `0xC8`: Low Delay Intra picture (`ld_picture`).
    LowDelayPicture,
    /// `0xE8`: High Quality Intra picture (`hq_picture`).
    HighQualityPicture,
    /// Any other parse code byte.
    Other(u8),
}

impl ParseCode {
    pub fn from_byte(b: u8) -> Self {
        match b {
            0x00 => Self::SequenceHeader,
            0x10 => Self::EndOfSequence,
            0x20 => Self::AuxiliaryData,
            0x30 => Self::PaddingData,
            0xC8 => Self::LowDelayPicture,
            0xE8 => Self::HighQualityPicture,
            other => Self::Other(other),
        }
    }

    pub fn byte(self) -> u8 {
        match self {
            Self::SequenceHeader => 0x00,
            Self::EndOfSequence => 0x10,
            Self::AuxiliaryData => 0x20,
            Self::PaddingData => 0x30,
            Self::LowDelayPicture => 0xC8,
            Self::HighQualityPicture => 0xE8,
            Self::Other(b) => b,
        }
    }

    pub fn is_picture(self) -> bool {
        matches!(self, Self::LowDelayPicture | Self::HighQualityPicture)
    }
}

/// One parsed `BBCD` data unit from a VC-2 stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseUnit<'a> {
    pub code: ParseCode,
    pub next_parse_offset: u32,
    pub previous_parse_offset: u32,
    /// Payload bytes immediately following the 13-byte `parse_info` block.
    pub payload: &'a [u8],
}

/// Split a VC-2 bitstream into its `BBCD` data units (§10.5.1).
pub fn split_parse_units(data: &[u8]) -> Result<Vec<ParseUnit<'_>>> {
    if data.len() < PARSE_INFO_LEN {
        return Err(Error::Truncated);
    }
    let mut units = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        if pos + PARSE_INFO_LEN > data.len() {
            return Err(Error::Truncated);
        }
        if data[pos..pos + 4] != PARSE_INFO_PREFIX {
            return Err(Error::Invalid("missing BBCD parse info prefix"));
        }
        let code = ParseCode::from_byte(data[pos + 4]);
        let next_parse_offset = u32::from_be_bytes([data[pos + 5], data[pos + 6], data[pos + 7], data[pos + 8]]);
        let previous_parse_offset = u32::from_be_bytes([data[pos + 9], data[pos + 10], data[pos + 11], data[pos + 12]]);
        let unit_end = if next_parse_offset == 0 {
            if code == ParseCode::EndOfSequence { pos + PARSE_INFO_LEN } else { next_unit_start(data, pos) }
        } else {
            let step = next_parse_offset as usize;
            if step < PARSE_INFO_LEN {
                return Err(Error::Invalid("next_parse_offset smaller than 13-byte parse_info header"));
            }
            pos.checked_add(step).filter(|&end| end <= data.len()).ok_or(Error::Truncated)?
        };
        units.push(ParseUnit { code, next_parse_offset, previous_parse_offset, payload: &data[pos + PARSE_INFO_LEN..unit_end] });
        pos = unit_end;
        if code == ParseCode::EndOfSequence && pos < data.len() && data[pos..].len() < PARSE_INFO_LEN {
            break;
        }
    }
    if units.is_empty() {
        return Err(Error::Truncated);
    }
    Ok(units)
}

/// Start of the unit after the one at `pos` when its length was not known to the encoder (§10.5.1):
/// the next header that points back to `pos`, or the end of `data`.
fn next_unit_start(data: &[u8], pos: usize) -> usize {
    let first = pos + PARSE_INFO_LEN;
    let mut headers = data[first..].windows(PARSE_INFO_LEN).enumerate();
    let next = headers.find(|(i, w)| {
        let previous = u32::from_be_bytes([w[9], w[10], w[11], w[12]]) as usize;
        w[..4] == PARSE_INFO_PREFIX && previous == PARSE_INFO_LEN + i
    });
    next.map_or(data.len(), |(i, _)| first + i)
}

/// Write a 13-byte `parse_info()` block (§10.5.1).
pub fn write_parse_info(out: &mut Vec<u8>, code: ParseCode, next_parse_offset: u32, previous_parse_offset: u32) {
    out.extend_from_slice(&PARSE_INFO_PREFIX);
    out.push(code.byte());
    out.extend_from_slice(&next_parse_offset.to_be_bytes());
    out.extend_from_slice(&previous_parse_offset.to_be_bytes());
}

/// Read an unsigned interleaved Exp-Golomb value (`read_uint()`, SMPTE ST 2042-1 Annex A.3).
pub fn read_uint(r: &mut BitReader<'_>) -> Result<u32> {
    let mut value = 1u64;
    let mut bits_read = 0u32;
    loop {
        if r.bits_left() == 0 {
            return Err(Error::Truncated);
        }
        let stop = r.read_bit().map_err(|_| Error::Truncated)?;
        if stop {
            break;
        }
        bits_read += 1;
        if bits_read > 31 {
            return Err(Error::Invalid("interleaved Exp-Golomb uint exceeds 32 bits"));
        }
        let data_bit = u64::from(r.read_bit().map_err(|_| Error::Truncated)?);
        value = (value << 1) | data_bit;
    }
    u32::try_from(value - 1).map_err(|_| Error::Invalid("interleaved Exp-Golomb uint overflow"))
}

/// Read a signed interleaved Exp-Golomb value (`read_sint()`, SMPTE ST 2042-1 Annex A.4).
pub fn read_sint(r: &mut BitReader<'_>) -> Result<i32> {
    let mag = read_uint(r)?;
    if mag == 0 {
        return Ok(0);
    }
    let m = i32::try_from(mag).map_err(|_| Error::Invalid("interleaved Exp-Golomb sint overflow"))?;
    let sign = r.read_bit().map_err(|_| Error::Truncated)?;
    Ok(if sign { -m } else { m })
}

/// Read a bounded-bit signed interleaved Exp-Golomb value inside a slice component (`read_sintb()`,
/// SMPTE ST 2042-1 Annex A.4): bits beyond `bits_left` read as `1` (termination padding).
pub fn read_sint_bounded(r: &mut BitReader<'_>, bits_left: &mut usize) -> i32 {
    if *bits_left == 0 || r.bits_left() == 0 {
        return 0;
    }
    let mut next_bit = || -> bool {
        if *bits_left == 0 || r.bits_left() == 0 {
            true
        } else {
            *bits_left -= 1;
            r.read_bit().unwrap_or(true)
        }
    };
    let mut value = 1i64;
    let mut count = 0u32;
    while !next_bit() {
        let data_bit = next_bit();
        value = (value << 1) | i64::from(data_bit);
        count += 1;
        if count > 30 {
            break;
        }
    }
    let mag = i32::try_from(value - 1).unwrap_or(i32::MAX);
    if mag == 0 {
        return 0;
    }
    if next_bit() { -mag } else { mag }
}

/// Write an unsigned interleaved Exp-Golomb value (`write_uint()`, SMPTE ST 2042-1 Annex A.3).
pub fn write_uint(w: &mut BitWriter, value: u32) {
    let v = u64::from(value) + 1;
    let nbits = 63 - v.leading_zeros();
    for i in (0..nbits).rev() {
        w.write_bit(false);
        w.write_bit(((v >> i) & 1) != 0);
    }
    w.write_bit(true);
}

/// Write a signed interleaved Exp-Golomb value (`write_sint()`, SMPTE ST 2042-1 Annex A.4).
pub fn write_sint(w: &mut BitWriter, value: i32) {
    let mag = value.unsigned_abs();
    write_uint(w, mag);
    if mag != 0 {
        w.write_bit(value < 0);
    }
}

/// Pad `w` to the next byte boundary with `fill` bits (`0` in headers, `1` at the end of slice
/// coefficient blocks).
pub fn align_writer(w: &mut BitWriter, fill: bool) {
    while !w.is_byte_aligned() {
        w.write_bit(fill);
    }
}

/// Parsed VC-2 `sequence_header()` (SMPTE ST 2042-1 §11.1–11.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceHeader {
    pub version_major: u8,
    pub version_minor: u8,
    pub profile: Profile,
    pub level: u8,
    pub base_video_format: u32,
    pub width: u32,
    pub height: u32,
    pub chroma: ChromaFormat,
    pub interlaced: bool,
    pub top_field_first: bool,
    pub fps_num: u32,
    pub fps_den: u32,
    pub par_num: u32,
    pub par_den: u32,
    pub clean_width: u32,
    pub clean_height: u32,
    pub left_offset: u32,
    pub top_offset: u32,
    pub signal_range: SignalRange,
    pub color: ColorSpec,
    /// `0` = pictures are frames, `1` = pictures are fields (§11.5).
    pub picture_coding_mode: u8,
}

impl SequenceHeader {
    /// Coded picture height (half of `height` when `picture_coding_mode == 1`).
    pub fn picture_height(&self) -> Result<u32> {
        if self.picture_coding_mode == 1 {
            if !self.height.is_multiple_of(2) {
                return Err(Error::Invalid("field-coded VC-2 stream has odd frame height"));
            }
            Ok(self.height / 2)
        } else {
            Ok(self.height)
        }
    }

    /// Parse `sequence_header()` from the payload of a `ParseCode::SequenceHeader` (`0x00`) unit.
    pub fn parse(payload: &[u8]) -> Result<Self> {
        let mut r = BitReader::new(payload);
        let version_major = u8::try_from(read_uint(&mut r)?).map_err(|_| Error::Invalid("invalid major version"))?;
        let version_minor = u8::try_from(read_uint(&mut r)?).map_err(|_| Error::Invalid("invalid minor version"))?;
        if !(1..=3).contains(&version_major) {
            return Err(Error::Unsupported("unsupported VC-2 major version"));
        }
        let prof_code = read_uint(&mut r)?;
        let profile = Profile::from_code(prof_code).ok_or(Error::Unsupported("unsupported VC-2 profile"))?;
        let level = u8::try_from(read_uint(&mut r)?).unwrap_or(u8::MAX);

        let base_idx = read_uint(&mut r)?;
        let base = base_video_format(base_idx).ok_or(Error::Invalid("unknown base_video_format index"))?;

        let mut width = base.width;
        let mut height = base.height;
        if r.read_bit().map_err(|_| Error::Truncated)? {
            width = read_uint(&mut r)?;
            height = read_uint(&mut r)?;
        }
        if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
            return Err(Error::Invalid("invalid VC-2 picture dimensions"));
        }

        let mut chroma = base.chroma;
        if r.read_bit().map_err(|_| Error::Truncated)? {
            let c_idx = read_uint(&mut r)?;
            chroma = ChromaFormat::from_index(c_idx).ok_or(Error::Invalid("invalid color_diff_format_index"))?;
        }
        if matches!(chroma, ChromaFormat::Yuv422 | ChromaFormat::Yuv420) && !width.is_multiple_of(2) {
            return Err(Error::Invalid("subsampled VC-2 picture width must be even"));
        }
        if chroma == ChromaFormat::Yuv420 && !height.is_multiple_of(2) {
            return Err(Error::Invalid("4:2:0 VC-2 picture height must be even"));
        }

        let mut interlaced = base.interlaced;
        // Only the base video format sets the field order (§11.4.5).
        let top_field_first = base.top_field_first;
        if r.read_bit().map_err(|_| Error::Truncated)? {
            let scan = read_uint(&mut r)?;
            match scan {
                0 => interlaced = false,
                1 => interlaced = true,
                _ => return Err(Error::Invalid("invalid source_sampling scan format")),
            }
        }

        let mut fps_num = base.fps_num;
        let mut fps_den = base.fps_den;
        if r.read_bit().map_err(|_| Error::Truncated)? {
            let idx = read_uint(&mut r)?;
            if idx == 0 {
                fps_num = read_uint(&mut r)?;
                fps_den = read_uint(&mut r)?;
                if fps_num == 0 || fps_den == 0 {
                    return Err(Error::Invalid("frame rate numerator and denominator must be non-zero"));
                }
            } else {
                (fps_num, fps_den) = preset_frame_rate(idx).ok_or(Error::Invalid("unknown preset frame rate index"))?;
            }
        }

        let mut par_num = base.par_num;
        let mut par_den = base.par_den;
        if r.read_bit().map_err(|_| Error::Truncated)? {
            let idx = read_uint(&mut r)?;
            if idx == 0 {
                let pn = read_uint(&mut r)?;
                let pd = read_uint(&mut r)?;
                if pn > 0 && pd > 0 {
                    par_num = pn;
                    par_den = pd;
                }
            } else {
                (par_num, par_den) = preset_pixel_aspect_ratio(idx).ok_or(Error::Invalid("unknown preset pixel aspect ratio index"))?;
            }
        }

        let (mut clean_width, mut clean_height, mut left_offset, mut top_offset) = base.clean;
        if r.read_bit().map_err(|_| Error::Truncated)? {
            clean_width = read_uint(&mut r)?;
            clean_height = read_uint(&mut r)?;
            left_offset = read_uint(&mut r)?;
            top_offset = read_uint(&mut r)?;
        }
        // Many streams change the frame size and leave the clean area of the base format.
        let inside = |size: u32, offset: u32, frame: u32| size.checked_add(offset).is_some_and(|end| end <= frame);
        if !inside(clean_width, left_offset, width) || !inside(clean_height, top_offset, height) {
            (clean_width, clean_height, left_offset, top_offset) = (width, height, 0, 0);
        }

        let mut signal_range = SignalRange::from_preset(base.signal_range_preset).ok_or(Error::Invalid("invalid base signal range"))?;
        if r.read_bit().map_err(|_| Error::Truncated)? {
            let idx = read_uint(&mut r)?;
            if idx == 0 {
                let mut bounded = || -> Result<i32> {
                    let v = read_uint(&mut r)?;
                    if v > 0xFFFF { Err(Error::Unsupported("VC-2 signal range above 16 bits")) } else { Ok(v as i32) }
                };
                let (luma_offset, luma_excursion, chroma_offset, chroma_excursion) = (bounded()?, bounded()?, bounded()?, bounded()?);
                if luma_excursion <= 0 || chroma_excursion <= 0 {
                    return Err(Error::Invalid("signal range excursion must be positive"));
                }
                // The excursions alone set the depth of each component (§11.6.3).
                let depth_of = |excursion: i32| ceil_log2(excursion as u64 + 1) as u8;
                let bit_depth = depth_of(luma_excursion);
                if depth_of(chroma_excursion) != bit_depth {
                    return Err(Error::Unsupported("VC-2 luma and colour difference depths differ"));
                }
                if bit_depth < 8 {
                    return Err(Error::Unsupported("VC-2 bit depth below 8"));
                }
                let full_range = luma_offset == 0 && luma_excursion == (1 << bit_depth) - 1;
                signal_range = SignalRange { luma_offset, luma_excursion, chroma_offset, chroma_excursion, bit_depth, full_range };
            } else {
                signal_range = SignalRange::from_preset(idx).ok_or(Error::Invalid("unknown signal_range preset index"))?;
            }
        }

        let mut color = preset_color_spec(base.color_spec_preset, signal_range.full_range).unwrap_or_default();
        if r.read_bit().map_err(|_| Error::Truncated)? {
            let idx = read_uint(&mut r)?;
            color = preset_color_spec(idx, signal_range.full_range).ok_or(Error::Invalid("unknown color_spec preset index"))?;
            if idx == 0 {
                if r.read_bit().map_err(|_| Error::Truncated)? {
                    let p_idx = read_uint(&mut r)?;
                    color.primaries = primaries_to_h273(p_idx).ok_or(Error::Invalid("unknown color_primaries_index"))?;
                }
                if r.read_bit().map_err(|_| Error::Truncated)? {
                    let m_idx = read_uint(&mut r)?;
                    color.matrix = matrix_to_h273(m_idx).ok_or(Error::Invalid("unknown color_matrix_index"))?;
                }
                if r.read_bit().map_err(|_| Error::Truncated)? {
                    let t_idx = read_uint(&mut r)?;
                    color.transfer = transfer_to_h273(t_idx).ok_or(Error::Invalid("unknown transfer_function_index"))?;
                }
            }
        }
        color.full_range = signal_range.full_range;

        let picture_coding_mode = u8::try_from(read_uint(&mut r)?).map_err(|_| Error::Invalid("invalid picture_coding_mode"))?;
        if picture_coding_mode > 1 {
            return Err(Error::Invalid("picture_coding_mode must be 0 or 1"));
        }
        if picture_coding_mode == 1 && !height.is_multiple_of(2) {
            return Err(Error::Invalid("field-coded VC-2 stream has odd frame height"));
        }
        if picture_coding_mode == 1 && chroma == ChromaFormat::Yuv420 && !height.is_multiple_of(4) {
            return Err(Error::Unsupported("4:2:0 fields with an odd number of colour difference lines"));
        }

        Ok(Self {
            version_major,
            version_minor,
            profile,
            level,
            base_video_format: base_idx,
            width,
            height,
            chroma,
            interlaced,
            top_field_first,
            fps_num,
            fps_den,
            par_num,
            par_den,
            clean_width,
            clean_height,
            left_offset,
            top_offset,
            signal_range,
            color,
            picture_coding_mode,
        })
    }

    /// Base video format to write: 0 (custom), or a top-field-first one when the field order matters,
    /// because only the base format can state it (§11.4.5). Every other parameter is overridden.
    pub(super) fn carrier_format(&self) -> u32 {
        if self.top_field_first && (self.interlaced || self.picture_coding_mode == 1) { 8 } else { 0 }
    }

    /// Encode `sequence_header()` payload bytes (§11.1).
    pub fn write(&self) -> Result<Vec<u8>> {
        let mut w = BitWriter::new();
        write_uint(&mut w, u32::from(self.version_major));
        write_uint(&mut w, u32::from(self.version_minor));
        write_uint(&mut w, self.profile.code());
        write_uint(&mut w, u32::from(self.level));
        let base = self.carrier_format();
        write_uint(&mut w, base);

        // 1. custom_dimensions_flag
        w.write_bit(true);
        write_uint(&mut w, self.width);
        write_uint(&mut w, self.height);

        // 2. custom_color_diff_format_flag
        w.write_bit(true);
        write_uint(&mut w, self.chroma.index());

        // 3. custom_scan_format_flag
        w.write_bit(true);
        write_uint(&mut w, u32::from(self.interlaced));

        // 4. custom_frame_rate_flag
        w.write_bit(true);
        write_uint(&mut w, 0);
        write_uint(&mut w, self.fps_num.max(1));
        write_uint(&mut w, self.fps_den.max(1));

        // 5. custom_pixel_aspect_ratio_flag
        w.write_bit(true);
        write_uint(&mut w, 0);
        write_uint(&mut w, self.par_num.max(1));
        write_uint(&mut w, self.par_den.max(1));

        // 6. custom_clean_area_flag
        w.write_bit(true);
        write_uint(&mut w, self.clean_width);
        write_uint(&mut w, self.clean_height);
        write_uint(&mut w, self.left_offset);
        write_uint(&mut w, self.top_offset);

        // 7. custom_signal_range_flag
        w.write_bit(true);
        let preset_idx = self.signal_range.preset_index();
        write_uint(&mut w, preset_idx);
        if preset_idx == 0 {
            write_uint(&mut w, self.signal_range.luma_offset.max(0) as u32);
            write_uint(&mut w, self.signal_range.luma_excursion.max(1) as u32);
            write_uint(&mut w, self.signal_range.chroma_offset.max(0) as u32);
            write_uint(&mut w, self.signal_range.chroma_excursion.max(1) as u32);
        }

        // 8. custom_color_spec_flag
        match resolve_color_spec(self.color, self.signal_range.full_range)? {
            ColorSpecEncoding::Base if base == 0 => {
                w.write_bit(false);
            }
            ColorSpecEncoding::Base => {
                w.write_bit(true);
                write_uint(&mut w, 3); // HDTV, the colours of format 0
            }
            ColorSpecEncoding::Preset(idx) => {
                w.write_bit(true);
                write_uint(&mut w, idx);
            }
            ColorSpecEncoding::Custom { primaries, matrix, transfer } => {
                let custom = ColorSpecEncoding::Custom { primaries, matrix, transfer };
                if custom.requires_v3() && self.version_major < 3 {
                    return Err(Error::Input("VC-2 colour indices above 3 require sequence header major version 3".into()));
                }
                w.write_bit(true);
                write_uint(&mut w, 0);
                w.write_bit(true);
                write_uint(&mut w, primaries);
                w.write_bit(true);
                write_uint(&mut w, matrix);
                w.write_bit(true);
                write_uint(&mut w, transfer);
            }
        }

        // picture_coding_mode
        write_uint(&mut w, u32::from(self.picture_coding_mode));
        align_writer(&mut w, false);
        Ok(w.finish())
    }
}

pub(super) enum ColorSpecEncoding {
    Base,
    Preset(u32),
    Custom { primaries: u32, matrix: u32, transfer: u32 },
}

impl ColorSpecEncoding {
    pub(super) fn requires_v3(&self) -> bool {
        matches!(self, Self::Custom { primaries, matrix, transfer } if *primaries > 3 || *matrix > 3 || *transfer > 3)
    }
}

pub(super) fn resolve_color_spec(color: ColorSpec, full_range: bool) -> Result<ColorSpecEncoding> {
    let base_color = preset_color_spec(0, full_range).ok_or(Error::Input("VC-2 base colour specification is unavailable".into()))?;
    if color == base_color {
        return Ok(ColorSpecEncoding::Base);
    }
    if let Some(idx) = (1..=4).find(|&idx| preset_color_spec(idx, full_range) == Some(color)) {
        return Ok(ColorSpecEncoding::Preset(idx));
    }
    let primaries =
        primaries_from_h273(color.primaries).ok_or_else(|| Error::Input(format!("unsupported VC-2 colour primaries {}", color.primaries)))?;
    let matrix = matrix_from_h273(color.matrix).ok_or_else(|| Error::Input(format!("unsupported VC-2 colour matrix {}", color.matrix)))?;
    let transfer =
        transfer_from_h273(color.transfer).ok_or_else(|| Error::Input(format!("unsupported VC-2 transfer function {}", color.transfer)))?;
    Ok(ColorSpecEncoding::Custom { primaries, matrix, transfer })
}

#[cfg(feature = "vc2-encode")]
pub(super) fn required_major_version(profile: Profile, color: ColorSpec, full_range: bool) -> Result<u8> {
    Ok(if resolve_color_spec(color, full_range)?.requires_v3() {
        3
    } else if profile == Profile::HighQuality {
        2
    } else {
        1
    })
}

/// Picture-level wavelet transform and slice parameters (`transform_parameters()`, §12.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformParams {
    pub picture_number: u32,
    pub wavelet: WaveletFilter,
    pub depth: usize,
    pub slices_x: usize,
    pub slices_y: usize,
    /// `slice_prefix_bytes` in High Quality (`0xE8`) pictures.
    pub slice_prefix_bytes: usize,
    /// `slice_size_scaler` in High Quality (`0xE8`) pictures (at least 1).
    pub slice_size_scaler: usize,
    /// `(slice_bytes_numerator, slice_bytes_denominator)` in Low Delay (`0xC8`) pictures.
    pub ld_slice_bytes: (usize, usize),
    /// Per-subband quantisation matrix offsets (`3 * depth + 1` entries).
    pub quant_matrix: Vec<u8>,
}

impl TransformParams {
    /// Parse `picture_header()` and `transform_parameters()` from a picture unit payload, returning
    /// `(TransformParams, byte_offset_of_first_slice)`.
    pub fn parse(payload: &[u8], code: ParseCode, version_major: u8) -> Result<(Self, usize)> {
        if payload.len() < 5 {
            return Err(Error::Truncated);
        }
        let mut r = BitReader::new(payload);
        let picture_number = r.read_bits(32).map_err(|_| Error::Truncated)?;
        let w_idx = read_uint(&mut r)?;
        let wavelet = WaveletFilter::from_index(w_idx).ok_or(Error::Invalid("unknown wavelet_index"))?;
        let depth = read_uint(&mut r)? as usize;
        if depth == 0 || depth > 5 {
            return Err(Error::Unsupported("VC-2 wavelet depth must be in 1..=5"));
        }

        if version_major >= 3 {
            // Extended transform parameters (SMPTE ST 2042-1:2017 §12.4.4): asymmetric horizontal-only transform
            let asym_filter = r.read_bit().map_err(|_| Error::Truncated)?;
            if asym_filter && read_uint(&mut r)? != w_idx {
                return Err(Error::Unsupported("VC-2 horizontal wavelet different from the vertical one"));
            }
            let asym_depth = r.read_bit().map_err(|_| Error::Truncated)?;
            if asym_depth {
                let d_ho = read_uint(&mut r)?;
                if d_ho > 0 {
                    return Err(Error::Unsupported("VC-2 horizontal-only transform depth > 0"));
                }
            }
        }

        let slices_x = read_uint(&mut r)? as usize;
        let slices_y = read_uint(&mut r)? as usize;
        if slices_x == 0 || slices_y == 0 || slices_x > 4096 || slices_y > 4096 {
            return Err(Error::Unsupported("VC-2 slice grid outside 1..=4096 in either direction"));
        }

        let (slice_prefix_bytes, slice_size_scaler, ld_slice_bytes) = match code {
            ParseCode::HighQualityPicture => {
                let prefix = read_uint(&mut r)? as usize;
                let scaler = read_uint(&mut r)? as usize;
                if scaler == 0 || prefix > 1024 {
                    return Err(Error::Invalid("invalid HQ slice_prefix_bytes or slice_size_scaler"));
                }
                (prefix, scaler, (0, 1))
            }
            ParseCode::LowDelayPicture => {
                let num = read_uint(&mut r)? as usize;
                let den = read_uint(&mut r)? as usize;
                if num == 0 || den == 0 || num < den {
                    return Err(Error::Invalid("invalid Low Delay slice_bytes ratio"));
                }
                (0, 1, (num, den))
            }
            _ => return Err(Error::Invalid("not a picture parse code")),
        };

        let custom_qm = r.read_bit().map_err(|_| Error::Truncated)?;
        let num_subbands = 3 * depth + 1;
        let quant_matrix = if custom_qm {
            let mut qm = Vec::with_capacity(num_subbands);
            for _ in 0..num_subbands {
                let q = u8::try_from(read_uint(&mut r)?).map_err(|_| Error::Invalid("quant_matrix entry exceeds 255"))?;
                qm.push(q);
            }
            qm
        } else if depth > 4 {
            return Err(Error::Invalid("a transform depth above 4 needs a custom quantisation matrix"));
        } else {
            default_quant_matrix(wavelet, depth).ok_or(Error::Invalid("missing default quantisation matrix"))?
        };

        r.byte_align();
        let slice_start = r.position() / 8;
        Ok((
            Self { picture_number, wavelet, depth, slices_x, slices_y, slice_prefix_bytes, slice_size_scaler, ld_slice_bytes, quant_matrix },
            slice_start,
        ))
    }
}

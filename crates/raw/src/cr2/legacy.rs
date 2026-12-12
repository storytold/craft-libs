//! Canon TIFF before CR2. See docs/private-tiff.md for the SOF3 row order,
//! crop, measured CFA and WhiteBalanceTable interpretation.
use super::wb_from_levels;
use crate::shared::{active_rows, white_from_data_sourced};
use crate::{
    BlackLevel, Camera, Cfa, ColorData, Limits, Mode, OpcodeLists, Orientation, RawData, RawError, RawFormat, RawImage, Rect, Result, ljpeg,
};
use craft_tiff::{Ifd, Tiff, Value, makernote, tags as t};

const RAW_OFFSET: u16 = 0x0081;
const RAW_END: u16 = 0x0082;
const WB_TABLE: u16 = 0x00a4;

pub(crate) struct Layout<'a> {
    stream: &'a [u8],
    width: usize,
    height: usize,
    crop: Rect,
    wb: Option<[f32; 3]>,
}

pub(crate) fn layout<'a>(tiff: &Tiff, bytes: &'a [u8]) -> Option<Layout<'a>> {
    let root = tiff.ifds.first()?;
    if root.u16(t::PHOTOMETRIC)? != t::photometric::RGB || root.u16(t::SAMPLES_PER_PIXEL)? != 3 {
        return None;
    }
    let exif = tiff.exif()?;
    let pw = exif.u32(t::PIXEL_X_DIMENSION)?;
    let ph = exif.u32(t::PIXEL_Y_DIMENSION)?;
    if pw <= root.u32(t::IMAGE_WIDTH)? || ph <= root.u32(t::IMAGE_LENGTH)? {
        return None;
    }
    let e = exif.get(t::MAKER_NOTE)?;
    let mn = makernote::parse_makernote(bytes, e.offset, e.count() as u64, tiff.order, "Canon")?;
    let start = usize::try_from(mn.ifd.u64(RAW_OFFSET)?).ok()?;
    // Despite the name RawDataLength, 0082 points to the start of
    // the following JPEG preview. On the older layout it is absent.
    let end = if mn.ifd.contains(RAW_END) { usize::try_from(mn.ifd.u64(RAW_END)?).ok()? } else { bytes.len() };
    let stream = bytes.get(start..end)?;
    let (width, rows, 2, 12) = ljpeg::frame_info(stream).ok()? else { return None };
    let height = rows * 2;
    // At least one Huffman bit per sample, even for a constant frame.
    if (stream.len() as u64) * 8 < width as u64 * height as u64 {
        return None;
    }
    let (pw, ph) = (pw as usize, ph as usize);
    if !width.is_multiple_of(2) || pw > width || ph > height {
        return None;
    }
    // Preserve the GRBG phase at the picture origin.
    let crop = Rect::new(((width - pw) / 2) & !1, ((height - ph) / 2) & !1, pw, ph);
    // First record of the 24 presets is as-shot RGB (unity green).
    let wb = match mn.ifd.value(WB_TABLE) {
        Some(Value::Short(v)) if v.len() == 24 * 24 => wb_from_levels(v[0] as f32, v[1] as f32, v[1] as f32, v[2] as f32),
        _ => None,
    };
    Some(Layout { stream, width, height, crop, wb })
}

impl Layout<'_> {
    pub(super) fn decode(self, root: &Ifd, mode: Mode, limits: &Limits) -> Result<RawImage> {
        let Self { stream, width, height, crop, wb } = self;
        let n = width
            .checked_mul(height)
            .filter(|&n| n <= limits.samples() && n <= isize::MAX as usize / 2)
            .ok_or(RawError::Limit("Canon TIFF too large"))?;
        // Each interleaved JPEG line is two consecutive mosaic rows.
        let data = if mode == Mode::Full {
            let frame = ljpeg::decode_complete(stream, n)?;
            if frame.data.iter().any(|&v| v > 4095) {
                return Err(RawError::Corrupt("Canon TIFF sample outside 12-bit range".into()));
            }
            frame.data
        } else {
            Vec::new()
        };
        let (white, white_source) = white_from_data_sourced(&active_rows(&data, width, crop), 12);
        let img = RawImage {
            format: RawFormat::Cr2,
            width,
            height,
            cpp: 1,
            data: RawData::U16(data),
            cfa: Some(Cfa::bayer_static("GRBG")),
            bits: 12,
            black: BlackLevel::uniform(0.),
            white: vec![white],
            active_area: Rect::new(0, 0, width, height),
            crop,
            orientation: Orientation::from_exif(root.u16(t::ORIENTATION).unwrap_or(1)),
            color: ColorData::default(),
            wb_multipliers: wb,
            linearized: false,
            linearization_table: None,
            pixel_aspect: 1.,
            opcodes: OpcodeLists::default(),
            camera: Camera::from_ifd0(root),
            cinema: Default::default(),
            lens_metadata: Default::default(),
            level_sources: crate::LevelSources { black: crate::LevelSource::Fallback, white: white_source },
            notices: crate::RawNotices { assumed_cfa: true, ..Default::default() },
        };
        img.validate_for(mode)?;
        Ok(img)
    }
}

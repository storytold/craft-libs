//! Canon TIFF before CR2. See docs/private-tiff.md for the SOF3 row order,
//! crop, measured CFA and WhiteBalanceTable interpretation.
use super::wb_from_levels;
use crate::shared::{active_rows, white_from_data_sourced};
use crate::{
    BlackLevel, Camera, Cfa, ColorData, Limits, Mode, OpcodeLists, Orientation, RawData, RawError, RawFormat, RawImage, Rect, Result, ljpeg,
};
use craft_tiff::{ByteOrder, FieldType, Ifd, Tiff, directory_entries, entry_span, tags as t};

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

/// This is a classic TIFF directory with file-relative values. Keep the
/// original base for the WB table, but do not let the directory borrow
/// bytes beyond the Exif field. Only the two LONGs refer outside the note.
fn sensor_note<'a>(bytes: &'a [u8], exif: &Ifd, order: ByteOrder) -> Option<(&'a [u8], Option<[f32; 3]>)> {
    let e = exif.get(t::MAKER_NOTE)?;
    if e.field_type() != FieldType::Undefined {
        return None;
    }
    let limit = usize::try_from(e.offset).ok()?.checked_add(e.count())?;
    let bounded = bytes.get(..limit)?;
    let dir = directory_entries(bounded, e.offset, order, false, usize::MAX).ok()?;
    if dir.declared() != dir.read() as u64 {
        return None;
    }
    let mut start = None;
    let mut end = None;
    let mut wb = None;
    for pos in dir.positions() {
        match order.read_u16(bounded, pos)? {
            tag @ (RAW_OFFSET | RAW_END) => {
                let span = entry_span(bounded, pos, order, false, 0)?;
                if span.field_type != FieldType::Long || span.count != 1 {
                    return None;
                }
                let slot = if tag == RAW_OFFSET { &mut start } else { &mut end };
                if slot.replace(order.read_u32(bounded, pos + 8)? as usize).is_some() {
                    return None;
                }
            }
            WB_TABLE => {
                // The first of the 24 records starts with as-shot RGB.
                if let Some(span) = entry_span(bounded, pos, order, false, 0)
                    && span.field_type == FieldType::Short
                    && span.count == 24 * 24
                    && span.start >= e.offset
                {
                    let at = span.start as usize;
                    let green = f32::from(order.read_u16(bounded, at + 2)?);
                    wb = wb_from_levels(f32::from(order.read_u16(bounded, at)?), green, green, f32::from(order.read_u16(bounded, at + 4)?));
                }
            }
            _ => {}
        }
    }
    // 0082 is the absolute start of the following preview, not a length.
    Some((bytes.get(start?..end.unwrap_or(bytes.len()))?, wb))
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
    let (stream, wb) = sensor_note(bytes, exif, tiff.order)?;
    let (width, rows, 2, 12) = ljpeg::complete_frame_info(stream).ok()? else { return None };
    let height = rows * 2;
    let (pw, ph) = (pw as usize, ph as usize);
    if !width.is_multiple_of(2) || pw > width || ph > height {
        return None;
    }
    // Preserve the GRBG phase at the picture origin.
    let crop = Rect::new(((width - pw) / 2) & !1, ((height - ph) / 2) & !1, pw, ph);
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

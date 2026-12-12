//! Two KDC encodings measured on CC0 raw.pixls.us samples.
//! The private TIFF fields here have absolute offsets, not maker-note-relative ones.
use super::{bad, bayer, colour, count, image, pattern, strip, vendor};
use crate::{LevelSource, Limits, Mode, RawData, RawImage, Rect, Result, shared::white_from_data_sourced, unpack::unpack_msb};
use craft_tiff::{ByteOrder, Entry, Ifd, Tiff, Value, tags as t};

pub(super) fn packed(r: &Ifd) -> bool {
    r.u16(t::COMPRESSION) == Some(1)
        && r.u16(0xfd02) == Some(65484)
        && r.u16(0xfd03) == Some(t::photometric::CFA)
        && r.contains(0xfd04)
        && r.contains(0xfd09)
}

// 2339, 2345, 2969 and 3482. The ordinary JPEG pointer is for the rendered
// image. Both the 0xfd04 directory pointer and its contents are 64
// bytes short. Correcting both places the first 16-row strip after
// metadata and gives a constant stride right through the last entry.
pub(super) fn decode(bytes: &[u8], mode: Mode, limits: &Limits, tiff: &Tiff, root: &Ifd, raw: &Ifd) -> Result<RawImage> {
    let k = vendor(bytes, tiff, root, 0xfe00).ok_or_else(bad)?;
    let dim = |tag| k.u16(tag).map(usize::from).ok_or_else(bad);
    let (w, h) = (dim(0xfa13)?, dim(0xfa14)?);
    let n = count(w, h, limits)?;
    let (cw, ch) = (dim(0xfa31)?, dim(0xfa32)?);
    if !w.is_multiple_of(2) || cw < 2 || ch < 2 || cw > w || ch > h || raw.u32(t::ROWS_PER_STRIP) != Some(16) {
        return Err(bad());
    }
    let entries = raw.get(0xfd04).ok_or_else(bad)?;
    let jpeg = root.u32(t::JPEG_INTERCHANGE_FORMAT).ok_or_else(bad)? as usize;
    let src = packed_bytes(bytes, entries, tiff.order, w, h, jpeg)?;
    let cfa = bayer(raw.bytes(0xfd09).ok_or_else(bad)?)?;
    let mut img = image(root, w, h, cfa, 12);
    img.crop = Rect::new((w - cw) / 2, (h - ch) / 2, cw, ch);
    img.wb_multipliers = colour::gains(&k, 0xfa12, false);
    colour::apply(&mut img, &k, 0xfb01);
    img.level_sources.black = LevelSource::Fallback;
    img.level_sources.white = LevelSource::Fallback;
    if mode == Mode::Full {
        let mut data = vec![0; n];
        unpack_msb(src, 12, &mut data);
        (img.white[0], img.level_sources.white) = white_from_data_sourced(&data, 12);
        img.data = RawData::U16(data);
    }
    img.validate_for(mode)?;
    Ok(img)
}

fn packed_bytes<'a>(bytes: &'a [u8], entry: &Entry, order: ByteOrder, w: usize, h: usize, jpeg: usize) -> Result<&'a [u8]> {
    let Value::Long(entries) = &entry.value else { return Err(bad()) };
    // A padded raster can extend into one more strip (2969).
    let strips = h.div_ceil(16);
    if !(strips..=strips + 1).contains(&entries.len()) {
        return Err(bad());
    }
    let corrected = |off: u64| usize::try_from(off).ok().and_then(|o| o.checked_add(64)).ok_or_else(bad);
    let at = corrected(entry.offset)?;
    let after = at.checked_add(entries.len() * 4).ok_or_else(bad)?;
    let directory = bytes.get(at..after).ok_or_else(bad)?;
    let mut offsets = directory.as_chunks::<4>().0.iter().map(|word| order.u32(*word));
    let mut previous = offsets.next().ok_or_else(bad)?;
    let start = corrected(u64::from(previous))?;
    if start < after {
        return Err(bad());
    }
    for offset in offsets {
        if offset.checked_sub(previous) != Some((w * 24) as u32) {
            return Err(bad());
        }
        previous = offset;
    }
    let end = start.checked_add((w * h / 2).checked_mul(3).ok_or_else(bad)?).ok_or_else(bad)?;
    if end > jpeg {
        return Err(bad());
    }
    bytes.get(start..end).ok_or_else(bad)
}

// DC120 (2338): 1280×960 is the square-pixel output. The uncompressed
// byte strip is 848×976. This is a fixed sensor layout.
const WIDTH: usize = 848;
const HEIGHT: usize = 976;
pub(super) fn shifted(r: &Ifd) -> bool {
    r.u16(t::COMPRESSION) == Some(1)
        && r.u16(t::PHOTOMETRIC) == Some(t::photometric::CFA)
        && r.u16(t::BITS_PER_SAMPLE) == Some(8)
        && r.u32(t::IMAGE_WIDTH) == Some(1280)
        && r.u32(t::IMAGE_LENGTH) == Some(960)
        && r.u32(t::STRIP_BYTE_COUNTS) == Some((WIDTH * HEIGHT) as u32)
}

// Correlating each line with the line four below gives these four
// displacements. Adjacent lines give the initial circular phases.
fn unroll(src: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(src.len());
    for (y, row) in src.as_chunks::<WIDTH>().0.iter().enumerate() {
        let shift = ([0, 20, 50, 360][y % 4] + (y / 4) * [200, 80, 100, 480][y % 4]) % WIDTH;
        let (a, b) = row.split_at(WIDTH - shift);
        out.extend(b.iter().chain(a).copied().map(u16::from));
    }
    out
}

pub(super) fn dc120(bytes: &[u8], mode: Mode, limits: &Limits, tiff: &Tiff, root: &Ifd, raw: &Ifd) -> Result<RawImage> {
    let n = count(WIDTH, HEIGHT, limits)?;
    let src = strip(bytes, raw)?;
    if src.len() != n {
        return Err(bad());
    }
    let mut img = image(root, WIDTH, HEIGHT, pattern(raw)?, 8);
    // Registering against the 80×60 RGB thumbnail places the 820×960
    // picture at (14,8). Preserve the mosaic and describe its aspect.
    img.crop = Rect::new(14, 8, 820, 960);
    img.pixel_aspect = 820. / 1280.;
    img.wb_multipliers = super::kodak_ifd(bytes, tiff, root).and_then(|k| colour::gains(&k, 7, false));
    colour::apply(&mut img, raw, 0x9218);
    img.level_sources.black = LevelSource::Fallback;
    img.level_sources.white = LevelSource::Fallback;
    if mode == Mode::Full {
        img.data = RawData::U16(unroll(src));
    }
    img.validate_for(mode)?;
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_offsets_and_partial_last_strip() {
        let entry = Entry { tag: 0xfd04, offset: 0, value: Value::Long(vec![0; 2]) };
        let mut bytes = vec![0; 80 + 3 * 17];
        bytes[64..68].copy_from_slice(&16u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&64u32.to_le_bytes());
        bytes[80..83].copy_from_slice(&[0xab, 0xcd, 0xef]);
        let read = |src, limit| packed_bytes(src, &entry, ByteOrder::Little, 2, 17, limit);
        let end = bytes.len();
        let mut data = vec![0; 34];
        unpack_msb(read(&bytes, end).unwrap(), 12, &mut data);
        assert_eq!(data[..2], [0xabc, 0xdef]);
        assert!(read(&bytes[..end - 1], end).is_err());
        assert!(read(&bytes, end - 1).is_err());
        assert!(read(&bytes[..71], end).is_err());
        let mut bytes = bytes.clone();
        bytes[68] = 3;
        assert!(read(&bytes, end).is_err());
        let mut bytes = bytes.clone();
        bytes[64..68].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read(&bytes, end).is_err());
    }

    #[test]
    fn circular_shift_includes_wrap_and_four_row_progression() {
        let mut bytes = vec![0; WIDTH * 12];
        for row in bytes.as_chunks_mut::<WIDTH>().0 {
            row[WIDTH - 1] = 127;
        }
        let data = unroll(&bytes);
        for (row, pos) in data.as_chunks::<WIDTH>().0.iter().zip([847, 19, 49, 359, 199, 99, 149, 839, 399, 179, 249, 471]) {
            assert_eq!(row[pos], 127);
        }
    }
}

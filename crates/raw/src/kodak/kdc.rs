//! Two KDC encodings measured on CC0 raw.pixls.us samples.
//! The private TIFF fields here have absolute offsets, not maker-note-relative ones.
use super::{bad, bayer, colour, count, image, pattern, strip, vendor};
use crate::{LevelSource, Limits, Mode, RawData, RawImage, Rect, Result, shared::white_from_data_sourced, unpack::unpack_msb};
use craft_tiff::{ByteOrder, Ifd, Tiff, Value, tags as t};

// The private scalar encoding is visible even without any pointers:
// 0xfd02 is 12 - 64 modulo 2^16, and 0xfd00/01 and 0xfd0e/0f are
// the vendor IFD's output and sensor dimensions minus 64. This is a
// bias on values (including byte counts), not a TIFF base address.
const BIAS: u32 = 64;
const DEPTH: u16 = 12;

pub(super) fn packed(r: &Ifd) -> bool {
    r.u16(t::COMPRESSION) == Some(1)
        && r.u16(0xfd02) == Some(DEPTH.wrapping_sub(BIAS as u16))
        && r.u16(0xfd03) == Some(t::photometric::CFA)
        && r.contains(0xfd04)
        && r.contains(0xfd06)
        && r.contains(0xfd09)
}

fn dimensions(raw: &Ifd, k: &Ifd) -> Result<(usize, usize, usize, usize)> {
    let field = |tag| k.u16(tag).map(usize::from).ok_or_else(bad);
    let biased = |tag| raw.i64(tag).and_then(|x| x.checked_add(i64::from(BIAS))).and_then(|x| usize::try_from(x).ok()).ok_or_else(bad);
    let (w, h) = (biased(0xfd11)?, biased(0xfd12)?);
    let (cw, ch) = (field(0xfa31)?, field(0xfa32)?);
    // The vendor height can stop a row short of the final Bayer pair.
    // The independent strip counts below must cover the entire pair.
    if w != field(0xfa13)?
        || h != field(0xfa14)?.next_multiple_of(2)
        || (cw, ch) != (biased(0xfd00)?, biased(0xfd01)?)
        || !w.is_multiple_of(2)
        || cw < 2
        || ch < 2
        || cw > w
        || ch > h
    {
        return Err(bad());
    }
    Ok((w, h, cw, ch))
}

// Earlier directories declare one SHORT (the side), later ones two.
fn square_bayer(raw: &Ifd) -> bool {
    matches!(raw.value(0xfd08),Some(Value::Short(d)) if matches!(d.as_slice(),[2]|[2,2]))
}

pub(super) fn decode(bytes: &[u8], mode: Mode, limits: &Limits, tiff: &Tiff, root: &Ifd, raw: &Ifd) -> Result<RawImage> {
    let k = vendor(bytes, tiff, root, 0xfe00).ok_or_else(bad)?;
    let (w, h, cw, ch) = dimensions(raw, &k)?;
    let n = count(w, h, limits)?;
    if raw.u32(t::ROWS_PER_STRIP) != Some(16) || !square_bayer(raw) {
        return Err(bad());
    }
    let src = packed_bytes(before_preview(bytes, root)?, raw, tiff.order, w, h)?;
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

fn before_preview<'a>(bytes: &'a [u8], root: &Ifd) -> Result<&'a [u8]> {
    let start = root.u32(t::JPEG_INTERCHANGE_FORMAT).ok_or_else(bad)? as usize;
    let len = root.u32(t::JPEG_INTERCHANGE_FORMAT_LENGTH).ok_or_else(bad)? as usize;
    let (frame, tail) = bytes.split_at_checked(start).ok_or_else(bad)?;
    if len < 2 || len > tail.len() {
        return Err(bad());
    }
    Ok(frame)
}

// The TIFF reader retains the unadjusted address. Its decoded LONGs
// therefore describe unrelated bytes. Read both arrays at the corrected
// addresses, checking the private IFD and the arrays cannot overlap.
fn packed_bytes<'a>(bytes: &'a [u8], raw: &Ifd, order: ByteOrder, w: usize, h: usize) -> Result<&'a [u8]> {
    let strips = h.div_ceil(16);
    let table = |tag| {
        let entry = raw.get(tag).ok_or_else(bad)?;
        let Value::Long(values) = &entry.value else { return Err(bad()) };
        if values.len() < 2 || !(strips..=strips + 1).contains(&values.len()) {
            return Err(bad());
        }
        let start = usize::try_from(entry.offset).ok().and_then(|v| v.checked_add(BIAS as usize)).ok_or_else(bad)?;
        let end = start.checked_add(values.len() * 4).ok_or_else(bad)?;
        Ok((start, end, bytes.get(start..end).ok_or_else(bad)?.as_chunks::<4>().0))
    };
    let (a, b, offsets) = table(0xfd04)?;
    let (c, d, counts) = table(0xfd06)?;
    let ifd_end = raw.offset.checked_add(6 + 12 * raw.entries.len() as u64).ok_or_else(bad)?;
    if offsets.len() != counts.len() || (a.min(c) as u64) < ifd_end || b > c || (offsets.len() > strips && !h.is_multiple_of(16)) {
        return Err(bad());
    }
    let address = |v| order.u32(v).checked_add(BIAS).map(|x| x as usize).ok_or_else(bad);
    let start = address(offsets[0])?;
    if start < d {
        return Err(bad());
    }
    let mut end = start;
    for (j, (&off, &len)) in offsets.iter().zip(counts).enumerate() {
        // A complete final strip may be followed by a zero-length
        // terminator (encoded as -64). Addresses must never wrap.
        let rows = (h - j * 16).min(16);
        let expected = w / 2 * 3 * rows;
        if address(off)? != end || order.u32(len).wrapping_add(BIAS) as usize != expected {
            return Err(bad());
        }
        end = end.checked_add(expected).ok_or_else(bad)?;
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
    use craft_tiff::Entry;

    #[test]
    fn bayer_repeat_may_be_a_side_or_a_pair() {
        for (dims, ok) in [(vec![2], true), (vec![2, 2], true), (vec![2, 1], false), (vec![1], false)] {
            let raw = Ifd { entries: vec![Entry { tag: 0xfd08, offset: 0, value: Value::Short(dims) }], ..Default::default() };
            assert_eq!(square_bayer(&raw), ok);
        }
    }

    #[test]
    fn private_dimensions_include_the_last_complete_bayer_pair() {
        let mut k = Ifd::default();
        for (tag, n) in [(0xfa13, 96), (0xfa14, 81), (0xfa31, 80), (0xfa32, 76)] {
            k.entries.push(Entry { tag, offset: 0, value: Value::Short(vec![n]) });
        }
        let mut r = Ifd::default();
        for (tag, n) in [(0xfd00, 80), (0xfd01, 76), (0xfd11, 96), (0xfd12, 82)] {
            r.entries.push(Entry { tag, offset: 0, value: Value::Long(vec![n - BIAS]) });
        }
        assert_eq!(dimensions(&r, &k).unwrap(), (96, 82, 80, 76));
        for j in 0..4 {
            let mut corrupted = r.clone();
            corrupted.entries[j].value = Value::Long(vec![u32::MAX]);
            assert!(dimensions(&corrupted, &k).is_err());
        }
    }

    #[test]
    fn preview_boundary_must_be_inside_the_file() {
        let mut root = Ifd::default();
        for (tag, v) in [(513, 42), (514, 4)] {
            root.entries.push(Entry { tag, offset: 0, value: Value::Long(vec![v]) });
        }
        assert_eq!(before_preview(&[0; 46], &root).unwrap().len(), 42);
        assert!(before_preview(&[0; 45], &root).is_err());
        root.entries[0].value = Value::Long(vec![u32::MAX]);
        assert!(before_preview(&[0; 46], &root).is_err());
    }

    fn tables(n: usize) -> Ifd {
        let mut f = Ifd::default();
        for (tag, offset) in [(0xfd04, 0), (0xfd06, 16)] {
            f.entries.push(Entry { tag, offset, value: Value::Long(vec![0; n]) });
        }
        f
    }

    #[test]
    fn private_offsets_counts_and_partial_last_strip() {
        let raw = tables(2);
        let mut bytes = vec![0; 96 + 3 * 17];
        let put = |b: &mut [u8], at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.wrapping_sub(BIAS).to_le_bytes());
        for (p, v) in [(64, 96), (68, 144), (80, 48), (84, 3)] {
            put(&mut bytes, p, v)
        }
        bytes[96..99].copy_from_slice(&[0xab, 0xcd, 0xef]);
        let invalid = |src: &[u8]| packed_bytes(src, &raw, ByteOrder::Little, 2, 17).is_err();
        let mut data = [0; 34];
        unpack_msb(packed_bytes(&bytes, &raw, ByteOrder::Little, 2, 17).unwrap(), 12, &mut data);
        assert_eq!(data[..2], [0xabc, 0xdef]);
        for cut in 0..bytes.len() {
            assert!(invalid(&bytes[..cut]));
        }
        for (pos, val) in [(64, 84), (68, 143), (80, 49), (84, 2), (84, 0)] {
            let mut bad = bytes.clone();
            put(&mut bad, pos, val);
            assert!(invalid(&bad));
        }
        bytes[64..68].fill(255);
        assert!(invalid(&bytes));
    }

    #[test]
    fn complete_strips_can_end_with_an_empty_marker() {
        let mut raw = tables(3);
        let mut b = vec![0; 192];
        for (pos, value) in [(64, 96u32), (68, 144), (72, 192), (80, 48), (84, 48), (88, 0)] {
            b[pos..pos + 4].copy_from_slice(&value.wrapping_sub(BIAS).to_be_bytes());
        }
        assert_eq!(packed_bytes(&b, &raw, ByteOrder::Big, 2, 32).unwrap().len(), 96);
        b[91] += 1;
        assert!(packed_bytes(&b, &raw, ByteOrder::Big, 2, 32).is_err());
        b[91] -= 1;
        raw.entries[1].offset = 4;
        assert!(packed_bytes(&b, &raw, ByteOrder::Big, 2, 32).is_err());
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

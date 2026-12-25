//! DCR compression 65000, measured on raw.pixls.us CC0 1347, 2319, 2635, 2970, 5138.
//! Raw IFD 0xfde8 gives the horizontal restart interval, 0xfde9 the cumulative
//! byte ends within the strip. The RGB and YCbCr previews can use the same
//! compression number with different predictors. Only claim the CFA stream.
use super::{bad, colour, curve, strip};
use crate::{LevelSource, Mode, RawData, RawImage, Rect, Result};
use craft_tiff::{Ifd, Value, tags as t};

pub(super) fn matches(r: &Ifd) -> bool {
    r.u16(t::PHOTOMETRIC) == Some(t::photometric::CFA)
        && r.u16(t::COMPRESSION) == Some(65000)
        && r.u16(t::BITS_PER_SAMPLE) == Some(12)
        && r.u32(0xfde8) == Some(256)
        && r.contains(0xfde9)
}

pub(super) fn decode(bytes: &[u8], raw: &Ifd, k: &Ifd, img: &mut RawImage, mode: Mode) -> Result<()> {
    let (w, h) = (img.width, img.height);
    let data = strip(bytes, raw)?;
    let Some(Value::Long(ends)) = raw.value(0xfde9) else { return Err(bad()) };
    let table = curve(k, 0x90d, &[1024, 4096])?;
    let step = w.div_ceil(256);
    if !w.is_multiple_of(4) || ends.len() != step * h || ends.last().copied().map(|e| e as usize) != Some(data.len()) {
        return Err(bad());
    }
    // Check the directory even on probe, before allocating the image.
    let mut start = 0;
    for (i, &end) in ends.iter().enumerate() {
        let end = end as usize;
        let pixels = (w - i % step * 256).min(256);
        let size = end.checked_sub(start).ok_or_else(bad)?;
        if !end.is_multiple_of(4) || size < pixels / 2 || size > pixels * 2 {
            return Err(bad());
        }
        start = end;
    }
    let field = |tag| k.u32(tag).map(|x| x as usize).ok_or_else(bad);
    img.crop = Rect::new(field(0x3eb)?, field(0x3ec)?, field(0x3ed)?, field(0x3ee)?);
    if img.crop.width < 2 || img.crop.height < 2 || img.crop.clipped(w, h) != img.crop {
        return Err(bad());
    }
    img.white[0] = f32::from(*table.last().ok_or_else(bad)?);
    img.level_sources.white = LevelSource::Metadata;
    img.level_sources.black = LevelSource::Fallback;
    colour::apply(img, k, 0x7d0);
    if mode == Mode::Full {
        let mut out = vec![0; w * h];
        let mut start = 0;
        for (dst, &end) in out.chunks_exact_mut(w).flat_map(|row| row.chunks_mut(256)).zip(ends) {
            block(&data[start..end as usize], dst, &table)?;
            start = end as usize;
        }
        img.data = RawData::U16(out);
    }
    Ok(())
}

// The first two categories encode absolute samples. Thereafter each
// parity predicts from two columns back, in the stored (companded) domain.
// Low nibble first, then low bits first within big-endian 16-bit words.
// Both header and payload together are padded to a multiple of four bytes.
fn block(src: &[u8], out: &mut [u16], table: &[u16]) -> Result<()> {
    if out.is_empty() || !out.len().is_multiple_of(4) || !src.len().is_multiple_of(4) {
        return Err(bad());
    }
    let (widths, payload) = src.split_at_checked(out.len() / 2).ok_or_else(bad)?;
    let mut words = payload.as_chunks::<2>().0.iter();
    let mut acc = 0u32;
    let mut left = 0;
    let mut pred = [0i32; 2];
    for (i, pixel) in out.iter_mut().enumerate() {
        let n = (widths[i / 2] >> (4 * (i % 2))) & 15;
        if n > 12 {
            return Err(bad());
        }
        if left < n {
            acc |= u32::from(u16::from_be_bytes(*words.next().ok_or_else(bad)?)) << left;
            left += 16;
        }
        let mask = (1i32 << n) - 1;
        let v = acc as i32 & mask;
        acc >>= n;
        left -= n;
        let code = &mut pred[i % 2];
        *code += if v <= mask / 2 { v - mask } else { v };
        *pixel = *table.get(*code as usize).ok_or_else(bad)?;
    }
    if acc != 0 || words.len() > 1 || words.any(|word| *word != [0; 2]) {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parity_and_negative_differences_precede_expansion() {
        // +5,+10,-1,+2,0,-1,+3,0, packed from the low end.
        let table: Vec<u16> = (0..16).map(|x| x * x).collect();
        let mut dst = [0; 8];
        block(&[0x43, 0x21, 0x10, 0x02, 0x1a, 0x55, 0, 0], &mut dst, &table).unwrap();
        assert_eq!(dst, [25, 100, 16, 144, 16, 121, 49, 121]);
    }

    #[test]
    fn short_last_block_and_bad_data() {
        let mut src = [0; 84];
        src[0] = 0x43;
        src[83] = 0x55;
        let mut dst = [0; 164];
        let table: Vec<_> = (0..16).collect();
        block(&src, &mut dst, &table).unwrap();
        assert!(dst.as_chunks::<2>().0.iter().all(|p| *p == [5, 10]));
        for cut in 0..84 {
            assert!(block(&src[..cut], &mut dst, &table).is_err());
        }
        assert!(block(&src, &mut dst, &table[..10]).is_err());
        src[82] = 1;
        assert!(block(&src, &mut dst, &table).is_err());
        src[82] = 0;
        src[0] = 13;
        assert!(block(&src, &mut dst, &table).is_err());
        src[0] = 1;
        src[83] = 0;
        assert!(block(&src, &mut dst, &table).is_err());
    }
}

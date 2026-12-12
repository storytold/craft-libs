//! Variable-length code tables and scan tables of ISO/IEC 14496-2 Annex B and §7.4.

use std::sync::OnceLock;

use craft_media::bitstream::BitReader;

use crate::mpeg4::DecodeError;

use crate::mpeg4::common::tables::{
    CBPY, DC_SIZE_CHROMA, DC_SIZE_LUMA, ESCAPE, INTER_LMAX, INTER_VLC, INTRA_LMAX, INTRA_VLC, MCBPC_INTER, MCBPC_INTER_H263, MCBPC_INTRA, MVD,
};

pub(crate) fn decode_small_vlc(r: &mut BitReader<'_>, table: &[(u16, u8)], err: &'static str) -> Result<usize, DecodeError> {
    let peek = r.peek(13) as u16;
    let left = r.bits_left();
    for (idx, &(code, len)) in table.iter().enumerate() {
        let len_usize = usize::from(len);
        if len_usize <= left && (peek >> (13 - len)) == code {
            let _ = r.skip(len_usize);
            return Ok(idx);
        }
    }
    Err(DecodeError::Invalid(err.into()))
}

/// Read `mcbpc` in an I-VOP (Table B-6), skipping any preceding stuffing codes (`0000 0000 1`).
/// Returns `(mb_type, cbpc)` where `mb_type` is 3 (intra) or 4 (intra+q).
pub(crate) fn read_mcbpc_intra(r: &mut BitReader<'_>) -> Result<(u8, u8), DecodeError> {
    for _ in 0..64 {
        if r.bits_left() >= 9 && r.peek(9) == 1 {
            let _ = r.skip(9);
            continue;
        }
        let idx = decode_small_vlc(r, &MCBPC_INTRA, "invalid intra mcbpc")?;
        return Ok((3 + (idx as u8 / 4), idx as u8 % 4));
    }
    Err(DecodeError::Invalid("excessive mcbpc stuffing".into()))
}

fn read_mcbpc_inter_from(r: &mut BitReader<'_>, table: &[(u16, u8)]) -> Result<Option<(u8, u8)>, DecodeError> {
    if r.bits_left() >= 9 && r.peek(9) == 1 {
        // Stuffing: the macroblock header restarts at `not_coded` / `COD`.
        let _ = r.skip(9);
        return Ok(None);
    }
    let idx = decode_small_vlc(r, table, "invalid inter mcbpc")?;
    Ok(Some((idx as u8 / 4, idx as u8 % 4)))
}

/// Read `mcbpc` in a P-VOP (Table B-7). Returns `(mb_type, cbpc)` where `mb_type` is 0..=4, or `None`
/// after consuming one stuffing code (`0000 0000 1`); the caller then restarts at `not_coded`.
pub(crate) fn read_mcbpc_inter(r: &mut BitReader<'_>) -> Result<Option<(u8, u8)>, DecodeError> {
    read_mcbpc_inter_from(r, &MCBPC_INTER)
}

/// Read `MCBPC` in an H.263 P-picture (ITU-T H.263 Table 8, `mb_type` 0..=5), or `None` after stuffing.
pub(crate) fn read_mcbpc_inter_h263(r: &mut BitReader<'_>) -> Result<Option<(u8, u8)>, DecodeError> {
    read_mcbpc_inter_from(r, &MCBPC_INTER_H263)
}

/// Read `cbpy` (Table B-8). For inter macroblocks (`!intra`), the 4 bits are inverted.
pub(crate) fn read_cbpy(r: &mut BitReader<'_>, intra: bool) -> Result<u8, DecodeError> {
    let idx = decode_small_vlc(r, &CBPY, "invalid cbpy")? as u8;
    Ok(if intra { idx } else { idx ^ 0xF })
}

/// Read `dct_dc_size_luminance` (Table B-13) or `dct_dc_size_chrominance` (Table B-14),
/// followed by `dct_dc_differential` and the marker bit when `size > 8`.
pub(crate) fn read_dc_diff(r: &mut BitReader<'_>, luma: bool) -> Result<i32, DecodeError> {
    let size = if luma {
        decode_small_vlc(r, &DC_SIZE_LUMA, "invalid luma dc size")?
    } else {
        decode_small_vlc(r, &DC_SIZE_CHROMA, "invalid chroma dc size")?
    } as u32;
    if size == 0 {
        return Ok(0);
    }
    let raw = r.read_bits(size)? as i32;
    let diff = if (raw >> (size - 1)) == 0 { raw - ((1 << size) - 1) } else { raw };
    if size > 8 && !r.read_bit()? {
        return Err(DecodeError::Invalid("missing intra DC marker bit".into()));
    }
    Ok(diff)
}

/// Read one motion vector difference component (`motion_code` from Table B-12 + residual, §7.6.3)
/// and wrap `pred + diff` into the range of `fcode` (`1..=7`).
pub(crate) fn read_mv_component(r: &mut BitReader<'_>, pred: i32, fcode: u8) -> Result<i32, DecodeError> {
    let code = decode_small_vlc(r, &MVD, "invalid motion vector code")? as i32;
    if code == 0 {
        return Ok(pred);
    }
    let neg = r.read_bit()?;
    let r_size = u32::from(fcode.saturating_sub(1));
    let residual = if r_size > 0 { r.read_bits(r_size)? as i32 } else { 0 };
    let mag = ((code - 1) << r_size) + residual + 1;
    let diff = if neg { -mag } else { mag };
    let scale = 1i32 << r_size;
    let low = -32 * scale;
    let high = 32 * scale - 1;
    let range = 64 * scale;
    let mut mv = pred + diff;
    if mv < low {
        mv += range;
    } else if mv > high {
        mv -= range;
    }
    Ok(mv)
}

/// B-VOP macroblock prediction modes (Table B-9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BMbType {
    Direct,
    Interpolate,
    Backward,
    Forward,
}

/// Read B-VOP `mb_type` (Table B-9: `1` Direct, `01` Interpolate, `001` Backward, `0001` Forward).
pub(crate) fn read_b_mb_type(r: &mut BitReader<'_>) -> Result<BMbType, DecodeError> {
    if r.read_bit()? {
        return Ok(BMbType::Direct);
    }
    if r.read_bit()? {
        return Ok(BMbType::Interpolate);
    }
    if r.read_bit()? {
        return Ok(BMbType::Backward);
    }
    if r.read_bit()? {
        return Ok(BMbType::Forward);
    }
    Err(DecodeError::Invalid("invalid B-VOP mb_type".into()))
}

/// Fast 12-bit lookup table for TCOEF VLC decoding (Tables B-16 and B-17).
pub(crate) struct TcoefDecode {
    /// Indexed by 12-bit peek value: `Some((last, run, level, code_len))` or `None`.
    lut: [Option<(bool, u8, u8, u8)>; 4096],
    /// `LMAX[last][run]`
    lmax: [[u8; 64]; 2],
    /// `RMAX[last][level]`
    rmax: [[u8; 28]; 2],
}

impl TcoefDecode {
    fn build(vlc: &[(u16, u8); 102], lmax_table: [&[u8]; 2]) -> Self {
        let mut lut = [None; 4096];
        let mut lmax = [[0u8; 64]; 2];
        let mut rmax = [[0u8; 28]; 2];
        let mut codes = vlc.iter();
        for (last_idx, runs) in lmax_table.iter().enumerate() {
            let last = last_idx == 1;
            for (run, &max_level) in runs.iter().enumerate() {
                lmax[last_idx][run] = max_level;
                for level in 1..=max_level {
                    let (code, len) = codes.next().copied().unwrap_or((0, 0));
                    rmax[last_idx][usize::from(level)] = rmax[last_idx][usize::from(level)].max(run as u8);
                    let shift = 12 - len;
                    let base = usize::from(code) << shift;
                    let count = 1usize << shift;
                    for slot in &mut lut[base..base + count] {
                        *slot = Some((last, run as u8, level, len));
                    }
                }
            }
        }
        Self { lut, lmax, rmax }
    }

    #[inline]
    fn read_vlc(&self, r: &mut BitReader<'_>) -> Result<(bool, usize, i32), DecodeError> {
        let peek = r.peek(12) as usize;
        if let Some((last, run, level, len)) = self.lut[peek]
            && usize::from(len) <= r.bits_left()
        {
            let _ = r.skip(usize::from(len));
            let sign = r.read_bit()?;
            let lv = i32::from(level);
            return Ok((last, usize::from(run), if sign { -lv } else { lv }));
        }
        Err(DecodeError::Invalid("invalid TCOEF VLC code".into()))
    }

    /// Read one `(last, run, level)` event, including the three MPEG-4 escape modes (§7.4.1.3)
    /// or the H.263 short-header fixed escape when `short_header` is set.
    pub(crate) fn read_event(&self, r: &mut BitReader<'_>, short_header: bool) -> Result<(bool, usize, i32), DecodeError> {
        if r.bits_left() >= usize::from(ESCAPE.1) && r.peek(u32::from(ESCAPE.1)) == u32::from(ESCAPE.0) {
            let _ = r.skip(usize::from(ESCAPE.1));
            if short_header {
                let last = r.read_bit()?;
                let run = r.read_bits(6)? as usize;
                let raw = r.read_bits(8)? as u8;
                if raw == 0 {
                    return Err(DecodeError::Invalid("forbidden H.263 escape level 0".into()));
                }
                let level = if raw == 0x80 {
                    // H.263+ Annex T extended escape level (11-bit signed two's complement, cyclic code).
                    let low = r.read_bits(5)?;
                    let high = r.read_bits(6)?;
                    let v11 = ((high << 5) | low) as i32;
                    if v11 & 0x400 != 0 { v11 - 0x800 } else { v11 }
                } else {
                    i32::from(raw as i8)
                };
                return Ok((last, run, level));
            }
            // Escape mode 1: `0` + VLC(last, run, level - LMAX)
            if !r.read_bit()? {
                let (last, run, level) = self.read_vlc(r)?;
                let lmax = i32::from(self.lmax[usize::from(last)].get(run).copied().unwrap_or(0));
                if lmax == 0 {
                    return Err(DecodeError::Invalid("escape mode 1 run out of range".into()));
                }
                let adjusted = if level < 0 { level - lmax } else { level + lmax };
                return Ok((last, run, adjusted));
            }
            // Escape mode 2: `10` + VLC(last, run - (RMAX + 1), level)
            if !r.read_bit()? {
                let (last, run, level) = self.read_vlc(r)?;
                let mag = level.unsigned_abs() as usize;
                let rmax = usize::from(
                    self.rmax[usize::from(last)].get(mag).copied().ok_or_else(|| DecodeError::Invalid("escape mode 2 level out of range".into()))?,
                );
                return Ok((last, run + rmax + 1, level));
            }
            // Escape mode 3: `11` + `last` (1) + `run` (6) + marker (1) + `level` (12 signed) + marker (1)
            let last = r.read_bit()?;
            let run = r.read_bits(6)? as usize;
            if !r.read_bit()? {
                return Err(DecodeError::Invalid("missing escape mode 3 first marker bit".into()));
            }
            let raw_level = r.read_bits(12)? as i32;
            if !r.read_bit()? {
                return Err(DecodeError::Invalid("missing escape mode 3 second marker bit".into()));
            }
            let level = if raw_level & 0x800 != 0 { raw_level - 0x1000 } else { raw_level };
            if level == 0 || level == -2048 {
                return Err(DecodeError::Invalid("forbidden escape mode 3 level".into()));
            }
            return Ok((last, run, level));
        }
        self.read_vlc(r)
    }
}

/// The intra (Table B-16) TCOEF decoder.
pub(crate) fn intra_tcoef() -> &'static TcoefDecode {
    static T: OnceLock<TcoefDecode> = OnceLock::new();
    T.get_or_init(|| TcoefDecode::build(&INTRA_VLC, INTRA_LMAX))
}

/// The inter (Table B-17) TCOEF decoder.
pub(crate) fn inter_tcoef() -> &'static TcoefDecode {
    static T: OnceLock<TcoefDecode> = OnceLock::new();
    T.get_or_init(|| TcoefDecode::build(&INTER_VLC, INTER_LMAX))
}

/// Read the run-length coded coefficients of an 8×8 block from scan index `start` (`0` or `1`)
/// into `levels` (indexed by raster position `0..64` via `scan`).
pub(crate) fn read_block_coeffs(
    r: &mut BitReader<'_>,
    table: &TcoefDecode,
    scan: &[usize; 64],
    start: usize,
    short_header: bool,
    levels: &mut [i32; 64],
) -> Result<(), DecodeError> {
    let mut idx = start;
    loop {
        let (last, run, level) = table.read_event(r, short_header)?;
        idx = idx.checked_add(run).filter(|&i| i < 64).ok_or_else(|| DecodeError::Invalid("DCT coefficient run exceeds 64 coefficients".into()))?;
        levels[scan[idx]] = level;
        idx += 1;
        if last {
            break;
        }
        if idx >= 64 {
            return Err(DecodeError::Invalid("unterminated DCT block after 64 coefficients".into()));
        }
    }
    Ok(())
}

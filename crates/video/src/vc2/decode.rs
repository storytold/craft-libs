//! SMPTE ST 2042-1 (VC-2) decoder: sequence header parsing, High Quality (`0xE8`) and Low Delay
//! (`0xC8`) slice unpacking, subband dequantisation, 2D lifting IDWT synthesis, and frame/field
//! assembly (§11–15).

use craft_media::bitstream::BitReader;

use super::header::{ParseCode, SequenceHeader, TransformParams, read_sint_bounded, split_parse_units};
use super::tables::{dc_predict, dequantize, ld_length_bits, midpoint_offset, padded_dims, slice_subband_bounds};
use super::wavelet::inverse_dwt_2d;
use super::{Error, Frame, Result};

/// Maximum memory budget for one decoded VC-2 picture and its wavelet coefficient grids (512 MiB).
const MAX_PICTURE_BYTES: usize = 512 * 1024 * 1024;

/// Probe the first `sequence_header` (`0x00`) in `data`.
pub fn probe(data: &[u8]) -> Result<SequenceHeader> {
    let units = split_parse_units(data)?;
    for u in units {
        if u.code == ParseCode::SequenceHeader {
            return SequenceHeader::parse(u.payload);
        }
    }
    Err(Error::Invalid("no VC-2 sequence_header found"))
}

/// Decode the first complete VC-2 frame in `data`.
pub fn decode_frame(data: &[u8]) -> Result<Frame> {
    let mut dec = Decoder::new();
    let mut frames = dec.decode(data)?;
    if frames.is_empty() { Err(Error::Invalid("no VC-2 picture found in bitstream")) } else { Ok(frames.remove(0)) }
}

/// Stateful VC-2 stream decoder that retains the active [`SequenceHeader`] across packets and
/// pairs interlaced fields when `picture_coding_mode == 1`.
///
/// # Field pairing and discontinuities
///
/// A first field is held, also across calls and ends of sequence, until its second field arrives.
/// The two make a frame only if their sequence headers are equal and the second field has the next
/// picture number. VC-2 carries nothing else that ties them together, so a field of another sequence
/// that meets both conditions by coincidence cannot be told apart and is paired.
///
/// Callers that know the stream is not continuous (a seek, a splice, lost packets) must therefore
/// call [`reset`](Self::reset) before passing the data that follows. The decoder does so itself for
/// the discontinuities it sees: after an error no earlier field is paired with later data.
#[derive(Debug, Default, Clone)]
pub struct Decoder {
    seq: Option<SequenceHeader>,
    pending_field: Option<Frame>,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget a held first field, before decoding data that does not continue the stream (after a
    /// seek, a splice or lost packets). The sequence header is kept: pictures without one of their
    /// own still decode. For an unrelated stream that may lack its header, use a new decoder.
    pub fn reset(&mut self) {
        self.pending_field = None;
    }

    /// Active sequence header, if one has been parsed.
    pub fn sequence_header(&self) -> Option<&SequenceHeader> {
        self.seq.as_ref()
    }

    /// Decode all complete frames present in `data` (which may contain one or more `BBCD` parse
    /// units: sequence headers, auxiliary/padding data, pictures, and end-of-sequence markers).
    ///
    /// On an error the rest of `data` is not decoded and a field held from before is dropped. Only a
    /// first field that ends `data` and is itself intact is still held, to start the next frame.
    ///
    /// See [`Decoder`] for how fields are paired and when to call [`reset`](Self::reset).
    pub fn decode(&mut self, data: &[u8]) -> Result<Vec<Frame>> {
        let mut restart = None;
        let result = self.decode_units(data, &mut restart);
        if result.is_err() {
            self.pending_field = restart;
        }
        result
    }

    /// [`decode`](Self::decode) without the clean-up; `restart` is the field to hold after an error.
    fn decode_units(&mut self, data: &[u8], restart: &mut Option<Frame>) -> Result<Vec<Frame>> {
        let units = split_parse_units(data)?;
        let mut out = Vec::new();
        for (i, u) in units.iter().enumerate() {
            match u.code {
                ParseCode::SequenceHeader => {
                    let seq = SequenceHeader::parse(u.payload)?;
                    if self.pending_field.is_some() && self.seq.as_ref() != Some(&seq) {
                        self.seq = Some(seq);
                        return Err(Error::Invalid("VC-2 sequence header changed between the two fields of a frame"));
                    }
                    self.seq = Some(seq);
                }
                ParseCode::HighQualityPicture | ParseCode::LowDelayPicture => {
                    let seq = self.seq.as_ref().ok_or(Error::Invalid("VC-2 picture before sequence_header"))?;
                    let pic = decode_picture_unit(seq, u.code, u.payload)?;
                    if seq.picture_coding_mode == 1 {
                        // The first field of a frame has an even picture number and the second the
                        // next one (§12.2). Anything else is a cut: the two fields are unrelated.
                        let number = pic.picture_number;
                        match self.pending_field.take() {
                            Some(first) if first.picture_number + 1 == number => out.push(weave_fields(seq, &first, &pic)),
                            held => {
                                let first = number.is_multiple_of(2).then_some(pic);
                                if held.is_some() || first.is_none() {
                                    // Units after this one are lost, and its second field with them.
                                    let last = units[i + 1..]
                                        .iter()
                                        .all(|u| matches!(u.code, ParseCode::EndOfSequence | ParseCode::AuxiliaryData | ParseCode::PaddingData));
                                    *restart = first.filter(|_| last);
                                    return Err(Error::Invalid("VC-2 field without the other field of its frame"));
                                }
                                self.pending_field = first;
                            }
                        }
                    } else {
                        out.push(pic);
                    }
                }
                // Some encoders end the sequence after every field, so a held field stays: the next
                // picture completes it if its sequence header is the same and its number follows.
                ParseCode::EndOfSequence | ParseCode::AuxiliaryData | ParseCode::PaddingData => {}
                ParseCode::Other(0xCC | 0xEC) => return Err(Error::Unsupported("VC-2 picture fragments")),
                ParseCode::Other(_) => return Err(Error::Unsupported("VC-2 data unit with an unknown parse code")),
            }
        }
        Ok(out)
    }
}

/// Weave two field pictures into a full-height frame when `picture_coding_mode == 1` (§11.5).
fn weave_fields(seq: &SequenceHeader, first: &Frame, second: &Frame) -> Frame {
    let (top, bottom) = if seq.top_field_first { (first, second) } else { (second, first) };
    let w = seq.width as usize;
    let h = seq.height as usize;
    let cw = seq.chroma.chroma_width(seq.width) as usize;
    let ch = seq.chroma.chroma_height(seq.height) as usize;
    let fh = h / 2;
    let fch = ch / 2;

    let mut frame = Frame::new(seq.width, seq.height, seq.chroma, seq.signal_range.bit_depth);
    frame.picture_number = first.picture_number;
    frame.fps_num = seq.fps_num;
    frame.fps_den = seq.fps_den;
    frame.par_num = seq.par_num;
    frame.par_den = seq.par_den;
    frame.interlaced = seq.interlaced;
    frame.top_field_first = seq.top_field_first;
    frame.color = seq.color;
    frame.profile = seq.profile;
    frame.level = seq.level;

    for y in 0..fh {
        frame.y[(2 * y) * w..(2 * y + 1) * w].copy_from_slice(&top.y[y * w..(y + 1) * w]);
        frame.y[(2 * y + 1) * w..(2 * y + 2) * w].copy_from_slice(&bottom.y[y * w..(y + 1) * w]);
    }
    for y in 0..fch {
        frame.cb[(2 * y) * cw..(2 * y + 1) * cw].copy_from_slice(&top.cb[y * cw..(y + 1) * cw]);
        frame.cb[(2 * y + 1) * cw..(2 * y + 2) * cw].copy_from_slice(&bottom.cb[y * cw..(y + 1) * cw]);
        frame.cr[(2 * y) * cw..(2 * y + 1) * cw].copy_from_slice(&top.cr[y * cw..(y + 1) * cw]);
        frame.cr[(2 * y + 1) * cw..(2 * y + 2) * cw].copy_from_slice(&bottom.cr[y * cw..(y + 1) * cw]);
    }
    frame
}

fn decode_picture_unit(seq: &SequenceHeader, code: ParseCode, payload: &[u8]) -> Result<Frame> {
    let (tp, slice_start) = TransformParams::parse(payload, code, seq.version_major)?;
    let pic_w = seq.width as usize;
    let pic_h = seq.picture_height()? as usize;
    let cw = seq.chroma.chroma_width(seq.width) as usize;
    let ch = seq.chroma.chroma_height(seq.picture_height()?) as usize;

    let (py_w, py_h) = padded_dims(pic_w, pic_h, tp.depth);
    let (pc_w, pc_h) = padded_dims(cw, ch, tp.depth);

    let total_coeffs = py_w.checked_mul(py_h).and_then(|y| pc_w.checked_mul(pc_h).and_then(|c| y.checked_add(2 * c))).ok_or(Error::MemoryBudget)?;
    if total_coeffs.saturating_mul(std::mem::size_of::<i32>()) > MAX_PICTURE_BYTES {
        return Err(Error::MemoryBudget);
    }

    let mut grids = [vec![0i32; py_w * py_h], vec![0i32; pc_w * pc_h], vec![0i32; pc_w * pc_h]];
    let dims = [(py_w, py_h), (pc_w, pc_h), (pc_w, pc_h)];

    match code {
        ParseCode::HighQualityPicture => decode_hq_slices(&tp, &payload[slice_start..], &dims, &mut grids)?,
        ParseCode::LowDelayPicture => decode_ld_slices(&tp, &payload[slice_start..], &dims, &mut grids)?,
        _ => return Err(Error::Invalid("not a VC-2 picture parse code")),
    }

    let offset = midpoint_offset(&seq.signal_range);
    let max_sample = (1i32 << seq.signal_range.bit_depth.clamp(8, 16)) - 1;

    for c_idx in 0..3 {
        let (pw, ph) = dims[c_idx];
        inverse_dwt_2d(&mut grids[c_idx], pw, ph, tp.depth, tp.wavelet);
    }

    let mut frame = Frame::new(seq.width, seq.picture_height()?, seq.chroma, seq.signal_range.bit_depth);
    frame.picture_number = tp.picture_number;
    frame.fps_num = seq.fps_num;
    frame.fps_den = seq.fps_den;
    frame.par_num = seq.par_num;
    frame.par_den = seq.par_den;
    frame.interlaced = seq.interlaced;
    frame.top_field_first = seq.top_field_first;
    frame.color = seq.color;
    frame.profile = seq.profile;
    frame.level = seq.level;

    for y in 0..pic_h {
        let src = &grids[0][y * py_w..y * py_w + pic_w];
        let dst = &mut frame.y[y * pic_w..(y + 1) * pic_w];
        for (d, &s) in dst.iter_mut().zip(src) {
            *d = s.saturating_add(offset).clamp(0, max_sample) as u16;
        }
    }
    for y in 0..ch {
        let src_u = &grids[1][y * pc_w..y * pc_w + cw];
        let src_v = &grids[2][y * pc_w..y * pc_w + cw];
        let dst_u = &mut frame.cb[y * cw..(y + 1) * cw];
        let dst_v = &mut frame.cr[y * cw..(y + 1) * cw];
        for (d, &s) in dst_u.iter_mut().zip(src_u) {
            *d = s.saturating_add(offset).clamp(0, max_sample) as u16;
        }
        for (d, &s) in dst_v.iter_mut().zip(src_v) {
            *d = s.saturating_add(offset).clamp(0, max_sample) as u16;
        }
    }

    Ok(frame)
}

/// Decode all High Quality (`hq_slice`, §13.5.4) slices into the 3 component coefficient grids.
fn decode_hq_slices(tp: &TransformParams, slice_data: &[u8], dims: &[(usize, usize); 3], grids: &mut [Vec<i32>; 3]) -> Result<()> {
    let mut off = 0usize;
    for sy in 0..tp.slices_y {
        for sx in 0..tp.slices_x {
            off = off.checked_add(tp.slice_prefix_bytes).filter(|&o| o < slice_data.len()).ok_or(Error::Truncated)?;
            let qindex = slice_data[off];
            off += 1;

            for c_idx in 0..3 {
                if off >= slice_data.len() {
                    return Err(Error::Truncated);
                }
                let comp_bytes =
                    usize::from(slice_data[off]).checked_mul(tp.slice_size_scaler).ok_or(Error::Invalid("HQ slice component length overflow"))?;
                off += 1;
                let end = off.checked_add(comp_bytes).filter(|&e| e <= slice_data.len()).ok_or(Error::Truncated)?;
                let comp_slice = &slice_data[off..end];
                off = end;

                let (pw, ph) = dims[c_idx];
                unpack_hq_component_slice(tp, (sx, sy), qindex, comp_slice, pw, ph, &mut grids[c_idx])?;
            }
        }
    }
    Ok(())
}

fn unpack_hq_component_slice(
    tp: &TransformParams,
    (sx, sy): (usize, usize),
    qindex: u8,
    comp_slice: &[u8],
    pw: usize,
    ph: usize,
    grid: &mut [i32],
) -> Result<()> {
    let mut r = BitReader::new(comp_slice);
    let mut bits_left = comp_slice.len() * 8;
    let depth = tp.depth;

    // 1. DC subband (LL_0)
    let sw0 = pw >> depth;
    let sh0 = ph >> depth;
    let (x0, x1, y0, y1) = slice_subband_bounds(sw0, sh0, sx, sy, tp.slices_x, tp.slices_y);
    let q0 = qindex.saturating_sub(tp.quant_matrix[0]);
    for y in y0..y1 {
        for x in x0..x1 {
            let v = if bits_left == 0 { 0 } else { read_sint_bounded(&mut r, &mut bits_left) };
            grid[y * pw + x] = dequantize(v, q0);
        }
    }

    // 2. AC subbands (HL_l, LH_l, HH_l for l in 1..=depth)
    let mut sb_idx = 1usize;
    for level in 1..=depth {
        let sw = pw >> (depth - level + 1);
        let sh = ph >> (depth - level + 1);
        let (bx0, bx1, by0, by1) = slice_subband_bounds(sw, sh, sx, sy, tp.slices_x, tp.slices_y);
        for (ox, oy) in [(sw, 0), (0, sh), (sw, sh)] {
            let q = qindex.saturating_sub(tp.quant_matrix[sb_idx]);
            sb_idx += 1;
            for y in by0..by1 {
                for x in bx0..bx1 {
                    let v = if bits_left == 0 { 0 } else { read_sint_bounded(&mut r, &mut bits_left) };
                    grid[(oy + y) * pw + (ox + x)] = dequantize(v, q);
                }
            }
        }
    }
    Ok(())
}

/// Exact byte length of Low Delay slice `(sx, sy)` per SMPTE ST 2042-1 §13.5.3.
pub(super) fn ld_slice_byte_count(tp: &TransformParams, sx: usize, sy: usize) -> usize {
    let idx = sy * tp.slices_x + sx;
    let (num, den) = tp.ld_slice_bytes;
    ((idx + 1) * num) / den - (idx * num) / den
}

/// Decode all Low Delay (`ld_slice`, §13.5.3) slices into the 3 component coefficient grids.
fn decode_ld_slices(tp: &TransformParams, slice_data: &[u8], dims: &[(usize, usize); 3], grids: &mut [Vec<i32>; 3]) -> Result<()> {
    let mut off = 0usize;
    let depth = tp.depth;
    let (py_w, py_h) = dims[0];
    let (pc_w, pc_h) = dims[1];

    for sy in 0..tp.slices_y {
        for sx in 0..tp.slices_x {
            let sbytes = ld_slice_byte_count(tp, sx, sy);
            if sbytes == 0 {
                return Err(Error::Invalid("Low Delay slice has 0 bytes"));
            }
            let end = off.checked_add(sbytes).filter(|&e| e <= slice_data.len()).ok_or(Error::Truncated)?;
            let buf = &slice_data[off..end];
            off = end;

            let mut r = BitReader::new(buf);
            let qindex = r.read_bits(7).map_err(|_| Error::Truncated)? as u8;
            let len_bits = ld_length_bits(sbytes);
            let y_bits = r.read_bits(len_bits).map_err(|_| Error::Truncated)? as usize;
            let header_bits = 7 + (len_bits as usize);
            let total_bits = sbytes * 8;
            if header_bits + y_bits > total_bits {
                return Err(Error::Invalid("Low Delay slice_y_length exceeds slice size"));
            }
            let c_bits = total_bits - header_bits - y_bits;

            // 1. Luma transform coefficients (bounded to `y_bits` bits)
            let mut y_rem = y_bits;
            let sw0 = py_w >> depth;
            let sh0 = py_h >> depth;
            let (x0, x1, y0, y1) = slice_subband_bounds(sw0, sh0, sx, sy, tp.slices_x, tp.slices_y);
            let q0 = qindex.saturating_sub(tp.quant_matrix[0]);
            for y in y0..y1 {
                for x in x0..x1 {
                    let v = read_sint_bounded(&mut r, &mut y_rem);
                    grids[0][y * py_w + x] = dequantize(v, q0);
                }
            }
            let mut sb_idx = 1usize;
            for level in 1..=depth {
                let sw = py_w >> (depth - level + 1);
                let sh = py_h >> (depth - level + 1);
                let (bx0, bx1, by0, by1) = slice_subband_bounds(sw, sh, sx, sy, tp.slices_x, tp.slices_y);
                for (ox, oy) in [(sw, 0), (0, sh), (sw, sh)] {
                    let q = qindex.saturating_sub(tp.quant_matrix[sb_idx]);
                    sb_idx += 1;
                    for y in by0..by1 {
                        for x in bx0..bx1 {
                            let v = read_sint_bounded(&mut r, &mut y_rem);
                            grids[0][(oy + y) * py_w + (ox + x)] = dequantize(v, q);
                        }
                    }
                }
            }
            while y_rem > 0 && r.bits_left() > 0 {
                let _ = r.read_bit();
                y_rem -= 1;
            }

            // 2. Color-difference transform coefficients (interleaved C1, C2 within `c_bits` bits)
            let mut c_rem = c_bits;
            let csw0 = pc_w >> depth;
            let csh0 = pc_h >> depth;
            let (cx0, cx1, cy0, cy1) = slice_subband_bounds(csw0, csh0, sx, sy, tp.slices_x, tp.slices_y);
            for y in cy0..cy1 {
                for x in cx0..cx1 {
                    let u_val = read_sint_bounded(&mut r, &mut c_rem);
                    let v_val = read_sint_bounded(&mut r, &mut c_rem);
                    grids[1][y * pc_w + x] = dequantize(u_val, q0);
                    grids[2][y * pc_w + x] = dequantize(v_val, q0);
                }
            }
            let mut csb_idx = 1usize;
            for level in 1..=depth {
                let sw = pc_w >> (depth - level + 1);
                let sh = pc_h >> (depth - level + 1);
                let (bx0, bx1, by0, by1) = slice_subband_bounds(sw, sh, sx, sy, tp.slices_x, tp.slices_y);
                for (ox, oy) in [(sw, 0), (0, sh), (sw, sh)] {
                    let q = qindex.saturating_sub(tp.quant_matrix[csb_idx]);
                    csb_idx += 1;
                    for y in by0..by1 {
                        for x in bx0..bx1 {
                            let u_val = read_sint_bounded(&mut r, &mut c_rem);
                            let v_val = read_sint_bounded(&mut r, &mut c_rem);
                            grids[1][(oy + y) * pc_w + (ox + x)] = dequantize(u_val, q);
                            grids[2][(oy + y) * pc_w + (ox + x)] = dequantize(v_val, q);
                        }
                    }
                }
            }
        }
    }

    // Apply intra DC prediction across each component's full LL_0 subband (SMPTE ST 2042-1 §13.5.5).
    for (grid, &(pw, ph)) in grids.iter_mut().zip(dims) {
        let sw0 = pw >> depth;
        let sh0 = ph >> depth;
        for y in 0..sh0 {
            for x in 0..sw0 {
                let pred = dc_predict(grid, pw, x, y);
                grid[y * pw + x] = grid[y * pw + x].saturating_add(pred);
            }
        }
    }

    Ok(())
}

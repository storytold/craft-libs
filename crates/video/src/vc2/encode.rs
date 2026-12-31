//! SMPTE ST 2042-1 (VC-2) encoder: sequence headers, 2D lifting forward DWT analysis, subband
//! quantisation, High Quality (`0xE8`) and Low Delay (`0xC8`) slice packing, and rate control.

use craft_media::bitstream::BitWriter;

use super::header::{PARSE_INFO_LEN, ParseCode, SequenceHeader, align_writer, required_major_version, write_parse_info, write_sint, write_uint};
use super::tables::{
    MAX_QUANT_INDEX, color_quant_matrix, dc_predict, default_quant_matrix, dequantize, ld_length_bits, midpoint_offset, padded_dims, quantize,
    slice_subband_bounds,
};
use super::wavelet::forward_dwt_2d;
use super::{ChromaFormat, ColorSpec, Error, Frame, MAX_DIMENSION, Profile, Result, SignalRange, WaveletFilter};

struct HqSlice {
    qindex: u8,
    comps: [Vec<u8>; 3],
}

struct LdSlice {
    qindex: u8,
    y_coeffs: Vec<i32>,
    c_coeffs: Vec<i32>,
}

/// Quantisation matrix mode for VC-2 picture encoding.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum QuantMatrixMode {
    /// Standard default quantisation matrix for `(wavelet, depth)` (SMPTE ST 2042-1 Annex D).
    #[default]
    Default,
    /// Colour-preserving custom quantisation matrix (`-qm color`).
    Color,
    /// All-zero flat custom quantisation matrix (`-qm flat`).
    Flat,
    /// User-supplied custom quantisation matrix (`3 * depth + 1` entries).
    Custom(Vec<u8>),
}

/// Rate control strategy for VC-2 encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateControl {
    /// Fixed slice quantisation index (`0..=127`; `0` is lossless with reversible wavelets).
    QuantIndex(u8),
    /// Target compressed frame size in bytes (selects `qindex` per slice to fit the budget).
    TargetFrameBytes(usize),
}

impl Default for RateControl {
    fn default() -> Self {
        Self::QuantIndex(8)
    }
}

/// Configuration for [`Encoder`].
#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub chroma: ChromaFormat,
    /// Bit depth (`8`, `10`, or `12`).
    pub bit_depth: u8,
    pub fps_num: u32,
    pub fps_den: u32,
    pub par_num: u32,
    pub par_den: u32,
    pub profile: Profile,
    pub level: u8,
    pub wavelet: WaveletFilter,
    /// Wavelet decomposition depth (`1..=5`).
    pub depth: usize,
    /// Horizontal slice count (`slices_x`).
    pub slices_x: usize,
    /// Vertical slice count (`slices_y`).
    pub slices_y: usize,
    pub quant_matrix: QuantMatrixMode,
    pub rate: RateControl,
    pub interlaced: bool,
    pub top_field_first: bool,
    pub color: ColorSpec,
}

impl EncoderConfig {
    /// High Quality profile (`0xE8`), Deslauriers-Dubuc (9,7), depth 3, 2×2 slices, quant_index 8.
    pub fn new(width: u32, height: u32, chroma: ChromaFormat, bit_depth: u8) -> Self {
        Self {
            width,
            height,
            chroma,
            bit_depth,
            fps_num: 25,
            fps_den: 1,
            par_num: 1,
            par_den: 1,
            profile: Profile::HighQuality,
            level: 3,
            wavelet: WaveletFilter::DeslauriersDubuc9_7,
            depth: 3,
            slices_x: 2,
            slices_y: 2,
            quant_matrix: QuantMatrixMode::Default,
            rate: RateControl::QuantIndex(8),
            interlaced: false,
            top_field_first: true,
            color: ColorSpec::default(),
        }
    }
}

/// Longest High Quality slice component: a one-byte length in units of a `slice_size_scaler` of at
/// most 255 bytes.
const MAX_HQ_COMPONENT_BYTES: usize = 255 * 255;

/// Stateful SMPTE ST 2042-1 (VC-2) encoder.
#[derive(Debug, Clone)]
pub struct Encoder {
    cfg: EncoderConfig,
    seq: SequenceHeader,
    seq_payload: Vec<u8>,
    qmat: Vec<u8>,
    custom_qmat: bool,
    picture_number: u32,
    prev_parse_offset: u32,
}

impl Encoder {
    pub fn new(cfg: EncoderConfig) -> Result<Self> {
        if cfg.width == 0 || cfg.height == 0 || cfg.width > MAX_DIMENSION || cfg.height > MAX_DIMENSION {
            return Err(Error::Input(format!("invalid VC-2 dimensions {}x{}", cfg.width, cfg.height)));
        }
        if matches!(cfg.chroma, ChromaFormat::Yuv422 | ChromaFormat::Yuv420) && !cfg.width.is_multiple_of(2) {
            return Err(Error::Input("subsampled VC-2 width must be even".into()));
        }
        if cfg.chroma == ChromaFormat::Yuv420 && !cfg.height.is_multiple_of(2) {
            return Err(Error::Input("4:2:0 VC-2 height must be even".into()));
        }
        if !matches!(cfg.bit_depth, 8 | 10 | 12) {
            return Err(Error::Input(format!("unsupported VC-2 bit depth {} (must be 8, 10, or 12)", cfg.bit_depth)));
        }
        if cfg.fps_num == 0 || cfg.fps_den == 0 {
            return Err(Error::Input("frame rate terms must be non-zero".into()));
        }
        if cfg.par_num == 0 || cfg.par_den == 0 {
            return Err(Error::Input("pixel aspect ratio terms must be non-zero".into()));
        }
        if cfg.depth == 0 || cfg.depth > 5 {
            return Err(Error::Input(format!("wavelet depth {} must be in 1..=5", cfg.depth)));
        }
        if cfg.slices_x == 0 || cfg.slices_y == 0 || cfg.slices_x > 1024 || cfg.slices_y > 1024 {
            return Err(Error::Input("slices_x and slices_y must be in 1..=1024".into()));
        }
        let cw = cfg.chroma.chroma_width(cfg.width) as usize;
        let ch = cfg.chroma.chroma_height(cfg.height) as usize;
        let (pc_w, pc_h) = padded_dims(cw, ch, cfg.depth);
        if (pc_w >> cfg.depth) < cfg.slices_x || (pc_h >> cfg.depth) < cfg.slices_y {
            return Err(Error::Input("slice grid is finer than the coarsest wavelet subband".into()));
        }

        let num_subbands = 3 * cfg.depth + 1;
        let (qmat, custom_qmat) = match &cfg.quant_matrix {
            QuantMatrixMode::Default => {
                (default_quant_matrix(cfg.wavelet, cfg.depth).ok_or_else(|| Error::Input("missing default quant matrix".into()))?, cfg.depth > 4)
            }
            QuantMatrixMode::Color => (color_quant_matrix(cfg.depth), true),
            QuantMatrixMode::Flat => (vec![0u8; num_subbands], true),
            QuantMatrixMode::Custom(m) => {
                if m.len() != num_subbands {
                    return Err(Error::Input(format!("custom quant_matrix length {} != {num_subbands}", m.len())));
                }
                (m.clone(), true)
            }
        };

        if let RateControl::QuantIndex(q) = cfg.rate
            && q > MAX_QUANT_INDEX
        {
            return Err(Error::Input(format!("quant_index {q} exceeds {MAX_QUANT_INDEX}")));
        }
        if let RateControl::TargetFrameBytes(b) = cfg.rate
            && b < 64
        {
            return Err(Error::Input("TargetFrameBytes must be at least 64".into()));
        }

        let signal_range = SignalRange::for_bit_depth(cfg.bit_depth, cfg.color.full_range)
            .ok_or_else(|| Error::Input("invalid bit depth for signal range".into()))?;
        let version_major = required_major_version(cfg.profile, cfg.color, signal_range.full_range)?;
        let mut seq = SequenceHeader {
            version_major,
            version_minor: 0,
            profile: cfg.profile,
            level: cfg.level,
            base_video_format: 0,
            width: cfg.width,
            height: cfg.height,
            chroma: cfg.chroma,
            interlaced: cfg.interlaced,
            top_field_first: cfg.top_field_first,
            fps_num: cfg.fps_num,
            fps_den: cfg.fps_den,
            par_num: cfg.par_num,
            par_den: cfg.par_den,
            clean_width: cfg.width,
            clean_height: cfg.height,
            left_offset: 0,
            top_offset: 0,
            signal_range,
            color: cfg.color,
            picture_coding_mode: 0,
        };
        seq.base_video_format = seq.carrier_format();
        let seq_payload = seq.write()?;

        Ok(Self { cfg, seq, seq_payload, qmat, custom_qmat, picture_number: 0, prev_parse_offset: 0 })
    }

    pub fn config(&self) -> &EncoderConfig {
        &self.cfg
    }

    pub fn sequence_header(&self) -> &SequenceHeader {
        &self.seq
    }

    /// Encode one [`Frame`] into a VC-2 access unit containing a `SequenceHeader` (`0x00`) and a
    /// picture unit (`0xE8` or `0xC8`).
    ///
    /// Coefficients are never dropped to fit a slice: when the slice grid and rate leave one more
    /// data than its length field or byte budget holds, this returns [`Error::Input`].
    pub fn encode(&mut self, frame: &Frame) -> Result<Vec<u8>> {
        if frame.width != self.cfg.width || frame.height != self.cfg.height {
            return Err(Error::Input(format!(
                "frame dimensions {}x{} do not match encoder {}x{}",
                frame.width, frame.height, self.cfg.width, self.cfg.height
            )));
        }
        if frame.chroma != self.cfg.chroma {
            return Err(Error::Input("frame chroma format does not match encoder".into()));
        }
        if frame.bit_depth != self.cfg.bit_depth {
            return Err(Error::Input(format!("frame bit_depth {} does not match encoder {}", frame.bit_depth, self.cfg.bit_depth)));
        }
        let w = self.cfg.width as usize;
        let h = self.cfg.height as usize;
        let cw = self.cfg.chroma.chroma_width(self.cfg.width) as usize;
        let ch = self.cfg.chroma.chroma_height(self.cfg.height) as usize;
        if frame.y.len() < w * h || frame.cb.len() < cw * ch || frame.cr.len() < cw * ch {
            return Err(Error::Input("frame sample buffers are smaller than the picture size".into()));
        }

        let depth = self.cfg.depth;
        let (py_w, py_h) = padded_dims(w, h, depth);
        let (pc_w, pc_h) = padded_dims(cw, ch, depth);
        let offset = midpoint_offset(&self.seq.signal_range);

        let mut grids = [
            load_padded_plane(&frame.y, w, h, py_w, py_h, offset),
            load_padded_plane(&frame.cb, cw, ch, pc_w, pc_h, offset),
            load_padded_plane(&frame.cr, cw, ch, pc_w, pc_h, offset),
        ];
        let dims = [(py_w, py_h), (pc_w, pc_h), (pc_w, pc_h)];

        for c_idx in 0..3 {
            let (pw, ph) = dims[c_idx];
            forward_dwt_2d(&mut grids[c_idx], pw, ph, depth, self.cfg.wavelet);
        }

        let (pic_code, pic_payload) = match self.cfg.profile {
            Profile::HighQuality => (ParseCode::HighQualityPicture, self.encode_hq_picture(&dims, &grids)?),
            Profile::LowDelay => (ParseCode::LowDelayPicture, self.encode_ld_picture(&dims, &grids)?),
        };

        let seq_unit_len = (PARSE_INFO_LEN + self.seq_payload.len()) as u32;
        let pic_unit_len = (PARSE_INFO_LEN + pic_payload.len()) as u32;
        let mut out = Vec::with_capacity((seq_unit_len + pic_unit_len) as usize);

        write_parse_info(&mut out, ParseCode::SequenceHeader, seq_unit_len, self.prev_parse_offset);
        out.extend_from_slice(&self.seq_payload);

        write_parse_info(&mut out, pic_code, pic_unit_len, seq_unit_len);
        out.extend_from_slice(&pic_payload);

        self.prev_parse_offset = pic_unit_len;
        self.picture_number = self.picture_number.wrapping_add(1);
        Ok(out)
    }

    /// Emit a 13-byte `EndOfSequence` (`0x10`) parse info unit (§10.5.1).
    pub fn finish(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(PARSE_INFO_LEN);
        write_parse_info(&mut out, ParseCode::EndOfSequence, 0, self.prev_parse_offset);
        self.prev_parse_offset = PARSE_INFO_LEN as u32;
        out
    }

    fn encode_hq_picture(&self, dims: &[(usize, usize); 3], grids: &[Vec<i32>; 3]) -> Result<Vec<u8>> {
        let num_slices = self.cfg.slices_x * self.cfg.slices_y;
        let slice_target = match self.cfg.rate {
            RateControl::QuantIndex(_) => None,
            RateControl::TargetFrameBytes(total) => Some((total / num_slices.max(1)).max(8)),
        };

        // Pack every slice's 3 components, finding the largest component byte length so we can pick
        // a valid `slice_size_scaler` (`1..=255`) such that `ceil(len / scaler) <= 255`.
        let mut raw_slices: Vec<HqSlice> = Vec::with_capacity(num_slices);
        let mut max_comp_len = 0usize;

        for sy in 0..self.cfg.slices_y {
            for sx in 0..self.cfg.slices_x {
                let qindex = match (self.cfg.rate, slice_target) {
                    (RateControl::QuantIndex(q), _) => q,
                    (_, Some(target)) => self.choose_hq_slice_qindex((sx, sy), dims, grids, target),
                    _ => 8,
                };
                let comps = [
                    self.pack_hq_component((sx, sy), qindex, dims[0], &grids[0]),
                    self.pack_hq_component((sx, sy), qindex, dims[1], &grids[1]),
                    self.pack_hq_component((sx, sy), qindex, dims[2], &grids[2]),
                ];
                for c in &comps {
                    max_comp_len = max_comp_len.max(c.len());
                }
                raw_slices.push(HqSlice { qindex, comps });
            }
        }

        // A component's length is one byte counting `scaler` units, so a longer one cannot be written.
        if max_comp_len > MAX_HQ_COMPONENT_BYTES {
            return Err(Error::Input(format!(
                "a slice component codes to {max_comp_len} bytes, more than the {MAX_HQ_COMPONENT_BYTES} a High Quality slice can hold; use a finer slice grid or coarser quantisation"
            )));
        }
        let scaler = max_comp_len.div_ceil(255).max(1);

        let mut w = BitWriter::new();
        w.write_bits(self.picture_number, 32);
        write_uint(&mut w, self.cfg.wavelet.index());
        write_uint(&mut w, self.cfg.depth as u32);
        if self.seq.version_major >= 3 {
            w.write_bit(false); // asym_transform_index_flag (§12.4.4)
            w.write_bit(false); // asym_transform_flag (§12.4.4)
        }
        write_uint(&mut w, self.cfg.slices_x as u32);
        write_uint(&mut w, self.cfg.slices_y as u32);
        write_uint(&mut w, 0); // slice_prefix_bytes = 0
        write_uint(&mut w, scaler as u32);
        w.write_bit(self.custom_qmat);
        if self.custom_qmat {
            for &q in &self.qmat {
                write_uint(&mut w, u32::from(q));
            }
        }
        align_writer(&mut w, false);
        let mut out = w.finish();

        for slice in raw_slices {
            out.push(slice.qindex);
            for mut comp in slice.comps {
                let units = comp.len().div_ceil(scaler);
                let padded_len = units * scaler;
                comp.resize(padded_len, 0xFF);
                out.push(units as u8);
                out.extend_from_slice(&comp);
            }
        }
        Ok(out)
    }

    fn choose_hq_slice_qindex(&self, slice: (usize, usize), dims: &[(usize, usize); 3], grids: &[Vec<i32>; 3], target_bytes: usize) -> u8 {
        let mut low = 0u8;
        let mut high = 64u8;
        while low < high {
            let mid = (low + high) / 2;
            let bytes = self.pack_hq_component(slice, mid, dims[0], &grids[0]).len()
                + self.pack_hq_component(slice, mid, dims[1], &grids[1]).len()
                + self.pack_hq_component(slice, mid, dims[2], &grids[2]).len()
                + 4;
            if bytes <= target_bytes {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        low
    }

    fn pack_hq_component(&self, (sx, sy): (usize, usize), qindex: u8, (pw, ph): (usize, usize), grid: &[i32]) -> Vec<u8> {
        let depth = self.cfg.depth;
        let mut coeffs = Vec::new();

        let sw0 = pw >> depth;
        let sh0 = ph >> depth;
        let (x0, x1, y0, y1) = slice_subband_bounds(sw0, sh0, sx, sy, self.cfg.slices_x, self.cfg.slices_y);
        let q0 = qindex.saturating_sub(self.qmat[0]);
        for y in y0..y1 {
            for x in x0..x1 {
                coeffs.push(quantize(grid[y * pw + x], q0));
            }
        }

        let mut sb_idx = 1usize;
        for level in 1..=depth {
            let sw = pw >> (depth - level + 1);
            let sh = ph >> (depth - level + 1);
            let (bx0, bx1, by0, by1) = slice_subband_bounds(sw, sh, sx, sy, self.cfg.slices_x, self.cfg.slices_y);
            for (ox, oy) in [(sw, 0), (0, sh), (sw, sh)] {
                let q = qindex.saturating_sub(self.qmat[sb_idx]);
                sb_idx += 1;
                for y in by0..by1 {
                    for x in bx0..bx1 {
                        coeffs.push(quantize(grid[(oy + y) * pw + (ox + x)], q));
                    }
                }
            }
        }

        // Skip encoding all-zero components completely (`comp_bytes == 0`); otherwise emit all
        // slice coefficients so decoders never hit slice-end overread edge cases.
        let has_nonzero = coeffs.iter().any(|&c| c != 0);
        if !has_nonzero {
            return Vec::new();
        }
        let mut w = BitWriter::new();
        for &c in &coeffs {
            write_sint(&mut w, c);
        }
        align_writer(&mut w, true);
        w.finish()
    }

    fn encode_ld_picture(&self, dims: &[(usize, usize); 3], grids: &[Vec<i32>; 3]) -> Result<Vec<u8>> {
        let depth = self.cfg.depth;
        let num_slices = self.cfg.slices_x * self.cfg.slices_y;
        let mut ll_recon = [
            vec![0i32; (dims[0].0 >> depth) * (dims[0].1 >> depth)],
            vec![0i32; (dims[1].0 >> depth) * (dims[1].1 >> depth)],
            vec![0i32; (dims[2].0 >> depth) * (dims[2].1 >> depth)],
        ];

        let (slice_bytes, slice_payloads) = match self.cfg.rate {
            RateControl::QuantIndex(fixed_q) => {
                let mut payloads = Vec::with_capacity(num_slices);
                let mut max_slice_bytes = 16usize;
                for sy in 0..self.cfg.slices_y {
                    for sx in 0..self.cfg.slices_x {
                        let (y_coeffs, c_coeffs) = self.collect_ld_slice_coeffs((sx, sy), fixed_q, dims, grids, &mut ll_recon);
                        let y_bits = measure_sint_bits(&y_coeffs);
                        let c_bits = measure_sint_bits(&c_coeffs);
                        let mut needed = (7 + y_bits + c_bits).div_ceil(8).max(8);
                        while 7 + (ld_length_bits(needed) as usize) + y_bits + c_bits > needed * 8 {
                            needed += 1;
                        }
                        max_slice_bytes = max_slice_bytes.max(needed);
                        payloads.push(LdSlice { qindex: fixed_q, y_coeffs, c_coeffs });
                    }
                }
                (max_slice_bytes + usize::from(max_slice_bytes.is_power_of_two()), payloads)
            }
            RateControl::TargetFrameBytes(total) => {
                // Decoders disagree on the width of `slice_y_length` in slices of a power of two bytes
                // (ffmpeg reads one bit more than §13.5.3), so neither rate mode uses such a size.
                let sb = (total / num_slices.max(1)).max(17);
                let sb = sb - usize::from(sb.is_power_of_two());
                let len_bits = ld_length_bits(sb);
                let total_bits = sb * 8;
                let header_bits = 7 + (len_bits as usize);
                let mut payloads = Vec::with_capacity(num_slices);
                for sy in 0..self.cfg.slices_y {
                    for sx in 0..self.cfg.slices_x {
                        let mut low = 0u8;
                        let mut high = MAX_QUANT_INDEX;
                        while low < high {
                            let mid = (low + high) / 2;
                            let (yc, cc) = self.collect_ld_slice_coeffs((sx, sy), mid, dims, grids, &mut ll_recon);
                            if header_bits + measure_sint_bits(&yc) + measure_sint_bits(&cc) <= total_bits {
                                high = mid;
                            } else {
                                low = mid + 1;
                            }
                        }
                        let (y_coeffs, c_coeffs) = self.collect_ld_slice_coeffs((sx, sy), low, dims, grids, &mut ll_recon);
                        payloads.push(LdSlice { qindex: low, y_coeffs, c_coeffs });
                    }
                }
                (sb, payloads)
            }
        };

        let len_bits = ld_length_bits(slice_bytes);
        let total_bits = slice_bytes * 8;
        let header_bits = 7 + (len_bits as usize);

        let mut w = BitWriter::new();
        w.write_bits(self.picture_number, 32);
        write_uint(&mut w, self.cfg.wavelet.index());
        write_uint(&mut w, depth as u32);
        if self.seq.version_major >= 3 {
            w.write_bit(false); // asym_transform_index_flag (§12.4.4)
            w.write_bit(false); // asym_transform_flag (§12.4.4)
        }
        write_uint(&mut w, self.cfg.slices_x as u32);
        write_uint(&mut w, self.cfg.slices_y as u32);
        write_uint(&mut w, slice_bytes as u32);
        write_uint(&mut w, 1); // slice_bytes_denominator = 1
        w.write_bit(self.custom_qmat);
        if self.custom_qmat {
            for &q in &self.qmat {
                write_uint(&mut w, u32::from(q));
            }
        }
        align_writer(&mut w, false);

        for slice in slice_payloads {
            let y_bits = measure_sint_bits(&slice.y_coeffs);
            let c_bits = measure_sint_bits(&slice.c_coeffs);
            let used = header_bits + y_bits + c_bits;
            if used > total_bits {
                return Err(Error::Input(format!(
                    "a Low Delay slice needs {} bytes at the coarsest quantiser, more than its {slice_bytes}; raise the target frame size or lower the quantisation matrix",
                    used.div_ceil(8)
                )));
            }
            w.write_bits(u32::from(slice.qindex), 7);
            w.write_bits(y_bits as u32, len_bits);
            for &c in &slice.y_coeffs {
                write_sint(&mut w, c);
            }
            for &c in &slice.c_coeffs {
                write_sint(&mut w, c);
            }
            for _ in used..total_bits {
                w.write_bit(true);
            }
        }

        Ok(w.finish())
    }

    fn collect_ld_slice_coeffs(
        &self,
        (sx, sy): (usize, usize),
        qindex: u8,
        dims: &[(usize, usize); 3],
        grids: &[Vec<i32>; 3],
        ll_recon: &mut [Vec<i32>; 3],
    ) -> (Vec<i32>, Vec<i32>) {
        let depth = self.cfg.depth;
        let (py_w, py_h) = dims[0];
        let (pc_w, pc_h) = dims[1];

        let mut y_coeffs = Vec::new();
        let sw0 = py_w >> depth;
        let sh0 = py_h >> depth;
        let (x0, x1, y0, y1) = slice_subband_bounds(sw0, sh0, sx, sy, self.cfg.slices_x, self.cfg.slices_y);
        let q0 = qindex.saturating_sub(self.qmat[0]);
        for y in y0..y1 {
            for x in x0..x1 {
                let pred = dc_predict(&ll_recon[0], sw0, x, y);
                let qval = quantize(grids[0][y * py_w + x].saturating_sub(pred), q0);
                y_coeffs.push(qval);
                ll_recon[0][y * sw0 + x] = pred.saturating_add(dequantize(qval, q0));
            }
        }
        let mut sb_idx = 1usize;
        for level in 1..=depth {
            let sw = py_w >> (depth - level + 1);
            let sh = py_h >> (depth - level + 1);
            let (bx0, bx1, by0, by1) = slice_subband_bounds(sw, sh, sx, sy, self.cfg.slices_x, self.cfg.slices_y);
            for (ox, oy) in [(sw, 0), (0, sh), (sw, sh)] {
                let q = qindex.saturating_sub(self.qmat[sb_idx]);
                sb_idx += 1;
                for y in by0..by1 {
                    for x in bx0..bx1 {
                        y_coeffs.push(quantize(grids[0][(oy + y) * py_w + (ox + x)], q));
                    }
                }
            }
        }
        while y_coeffs.last() == Some(&0) {
            y_coeffs.pop();
        }

        let mut c_coeffs = Vec::new();
        let csw0 = pc_w >> depth;
        let csh0 = pc_h >> depth;
        let (cx0, cx1, cy0, cy1) = slice_subband_bounds(csw0, csh0, sx, sy, self.cfg.slices_x, self.cfg.slices_y);
        for y in cy0..cy1 {
            for x in cx0..cx1 {
                let u_pred = dc_predict(&ll_recon[1], csw0, x, y);
                let v_pred = dc_predict(&ll_recon[2], csw0, x, y);
                let u_q = quantize(grids[1][y * pc_w + x].saturating_sub(u_pred), q0);
                let v_q = quantize(grids[2][y * pc_w + x].saturating_sub(v_pred), q0);
                c_coeffs.push(u_q);
                c_coeffs.push(v_q);
                ll_recon[1][y * csw0 + x] = u_pred.saturating_add(dequantize(u_q, q0));
                ll_recon[2][y * csw0 + x] = v_pred.saturating_add(dequantize(v_q, q0));
            }
        }
        let mut csb_idx = 1usize;
        for level in 1..=depth {
            let sw = pc_w >> (depth - level + 1);
            let sh = pc_h >> (depth - level + 1);
            let (bx0, bx1, by0, by1) = slice_subband_bounds(sw, sh, sx, sy, self.cfg.slices_x, self.cfg.slices_y);
            for (ox, oy) in [(sw, 0), (0, sh), (sw, sh)] {
                let q = qindex.saturating_sub(self.qmat[csb_idx]);
                csb_idx += 1;
                for y in by0..by1 {
                    for x in bx0..bx1 {
                        c_coeffs.push(quantize(grids[1][(oy + y) * pc_w + (ox + x)], q));
                        c_coeffs.push(quantize(grids[2][(oy + y) * pc_w + (ox + x)], q));
                    }
                }
            }
        }
        while c_coeffs.last() == Some(&0) {
            c_coeffs.pop();
        }

        (y_coeffs, c_coeffs)
    }
}

fn load_padded_plane(src: &[u16], w: usize, h: usize, pw: usize, ph: usize, offset: i32) -> Vec<i32> {
    let mut out = vec![0i32; pw * ph];
    for y in 0..ph {
        let sy = y.min(h - 1);
        let src_row = &src[sy * w..(sy + 1) * w];
        let dst_row = &mut out[y * pw..(y + 1) * pw];
        for x in 0..w {
            dst_row[x] = i32::from(src_row[x]) - offset;
        }
        let edge = dst_row[w - 1];
        dst_row[w..pw].fill(edge);
    }
    out
}

fn sint_bit_len(value: i32) -> usize {
    let mag = u64::from(value.unsigned_abs());
    if mag == 0 {
        return 1;
    }
    let v = mag + 1;
    let nbits = (63 - v.leading_zeros()) as usize;
    2 * nbits + 2
}

fn measure_sint_bits(coeffs: &[i32]) -> usize {
    coeffs.iter().map(|&c| sint_bit_len(c)).sum()
}

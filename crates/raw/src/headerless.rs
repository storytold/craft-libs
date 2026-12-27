//! A bare sensor frame has neither magic nor a camera ID. Require an exact
//! byte count, packing and independent evidence of a coherent Bayer image.
//! See docs/headerless.md for the CC0 measurements and identification limits.

#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "headerless"), allow(dead_code))]
pub(super) struct Layout {
    width: usize,
    height: usize,
    bits: u32,
    cfa: &'static str,
    black: u16,
    white: u16,
    // Left, top, exclusive right and bottom in sensor coordinates.
    active: [usize; 4],
}

const fn chdk(width: usize, height: usize, bits: u32, cfa: &'static str, black: u16, active: [usize; 4]) -> Layout {
    Layout { width, height, bits, cfa, black, white: (1 << bits) - 1, active }
}

// Shared geometries use the common active rectangle. Do not infer a camera
// model, white balance, rotation or colour profile from a sensor size.
const LAYOUTS: &[Layout] = &[
    chdk(2888, 2136, 10, "RGGB", 31, [44, 8, 2884, 2136]),
    chdk(3152, 2340, 10, "RGGB", 31, [38, 14, 3146, 2338]),
    chdk(3736, 2772, 10, "RGGB", 31, [14, 8, 3682, 2764]),
    chdk(3720, 2772, 12, "RGGB", 127, [6, 12, 3690, 2772]),
    chdk(4104, 3048, 12, "GBRG", 127, [0, 10, 4072, 3040]),
    chdk(4168, 3060, 12, "RGGB", 127, [92, 16, 4164, 3060]),
    chdk(4176, 3060, 12, "RGGB", 127, [96, 24, 4168, 3060]),
    chdk(4704, 3504, 12, "GBRG", 127, [12, 10, 4666, 3490]),
    chdk(4784, 3516, 12, "RGGB", 127, [96, 18, 4776, 3516]),
    chdk(5248, 3920, 12, "RGGB", 127, [8, 16, 5182, 3904]),
    chdk(5344, 3950, 12, "RGGB", 127, [96, 18, 5344, 3950]),
    chdk(5632, 3710, 12, "RGGB", 511, [132, 40, 5604, 3688]),
];

const BANDS: usize = 12;
const COLS: usize = 8;
const PATCH: usize = 64;

impl Layout {
    fn bytes(self, n: usize) -> usize {
        n * self.bits as usize / 8
    }

    // MSB first within little-endian 16-bit words. All rows and probe
    // patches comprise whole packing groups.
    fn read(self, src: &[u8], dst: &mut [u16]) -> bool {
        if src.len() != self.bytes(dst.len()) || !src.len().is_multiple_of(2) {
            return false;
        }
        let mut acc = 0u32;
        let mut left = 0;
        let mut words = src.as_chunks::<2>().0.iter();
        for v in dst {
            if left < self.bits {
                let Some(w) = words.next() else { return false };
                acc = (acc << 16) | u32::from(u16::from_le_bytes(*w));
                left += 16;
            }
            left -= self.bits;
            *v = ((acc >> left) & ((1 << self.bits) - 1)) as u16;
        }
        true
    }

    fn len(self) -> usize {
        self.bytes(self.width * self.height)
    }
    fn stride(self) -> usize {
        self.bytes(self.width)
    }
    fn bands(self) -> impl Iterator<Item = usize> {
        (0..BANDS).map(move |j| ((2 * j + 1) * self.height / (2 * BANDS)) & !1)
    }
    // Keep sparse reads and the detector on the same set of rows.
    fn extra_rows(self) -> [usize; 3] {
        [0, 2, self.height - 1]
    }

    fn matches(self, bytes: &[u8]) -> bool {
        let mut samples = [0; PATCH];
        for y in self.extra_rows() {
            let mut masked = 0;
            let mut live = 0;
            for (j, chunk) in bytes[y * self.stride()..(y + 1) * self.stride()].chunks(self.bytes(PATCH)).enumerate() {
                let row = &mut samples[..chunk.len() * 8 / self.bits as usize];
                if !self.read(chunk, row) {
                    return false;
                }
                let near_black = row.iter().filter(|v| v.abs_diff(self.black) <= self.black / 4).count();
                // A container prefix can leave almost the whole row intact.
                if y == 0 && j == 0 && near_black * 4 < row.len() * 3 {
                    return false;
                }
                masked += near_black;
                live += row.iter().filter(|&&v| v != 0).count();
            }
            if (y < self.active[1] && masked * 4 < self.width * 3) || live * 4 < self.width * 3 {
                return false;
            }
        }
        let mut stats = Evidence::default();
        let stride = self.stride();
        let mut patch = [[0u16; PATCH]; 4];
        for y in self.bands() {
            for col in 0..COLS {
                let x = ((2 * col + 1) * self.width / (2 * COLS)) & !7;
                for (dy, row) in patch.iter_mut().enumerate() {
                    let pos = (y + dy) * stride + self.bytes(x);
                    if !self.read(&bytes[pos..pos + self.bytes(PATCH)], row) {
                        return false;
                    }
                }
                // Zero-filled holes can increase the global spread and
                // make a partially written image score better than a full one.
                if patch.iter().flatten().filter(|&&v| v != 0).count() < 3 * PATCH {
                    return false;
                }
                stats.add(&patch, self.cfa.starts_with('G'));
            }
        }
        stats.coherent()
    }
}

// Compare same-site differences in both directions with the frame-wide
// spread. Integrate each diagonal over sixteen Bayer cells first, so
// detail and noise don't overwhelm the difference between red and blue.
#[derive(Default)]
struct Evidence {
    horizontal: u64,
    vertical: u64,
    green: u64,
    chroma: u64,
    total: u64,
    greens: u64,
    sums: [[u32; COLS]; BANDS],
    count: usize,
    codes: u16,
    varying: usize,
}
impl Evidence {
    fn add(&mut self, p: &[[u16; PATCH]; 4], green_first: bool) {
        let mut sum = 0u64;
        for (y, row) in p.iter().enumerate() {
            for (x, &v) in row.iter().enumerate() {
                self.codes |= 1 << (v % 16);
                if ((x + y) % 2 == 0) == green_first {
                    self.greens += u64::from(v);
                }
                sum += u64::from(v);
                if x >= 2 {
                    self.horizontal += u64::from(v.abs_diff(row[x - 2]));
                }
                if y >= 2 {
                    self.vertical += u64::from(v.abs_diff(p[y - 2][x]));
                }
            }
        }
        for y in [0, 2] {
            for x in [0, 32] {
                let mut a = 0i32;
                let mut b = 0i32;
                for i in (x..x + 32).step_by(2) {
                    a += i32::from(p[y][i]) - i32::from(p[y + 1][i + 1]);
                    b += i32::from(p[y][i + 1]) - i32::from(p[y + 1][i]);
                }
                let (g, c) = if green_first { (a, b) } else { (b, a) };
                self.green += u64::from(g.unsigned_abs());
                self.chroma += u64::from(c.unsigned_abs());
            }
        }
        self.total += sum;
        self.sums[self.count / COLS][self.count % COLS] = sum as u32;
        self.count += 1;
        self.varying += usize::from(p[0] != p[2] && p[0].windows(3).any(|w| w[0] != w[2]));
    }
    fn coherent(&self) -> bool {
        // The four low-bit residues of 10-bit data expanded into 12
        // bits are valid. Require a real checkerboard signal too: a ramp
        // can have equal diagonals without any colour filters.
        let mean = self.total / (COLS * BANDS) as u64;
        let spread: u64 = self.sums.iter().flatten().map(|&v| u64::from(v).abs_diff(mean)).sum();
        self.codes.count_ones() >= 4
            && self.greens * 100 > self.total * 52
            && self.varying >= COLS * BANDS / 2
            && self.green * 5 < self.chroma * 4
            && self.chroma * 100 > spread
            && self.horizontal * 2 < spread
            && self.vertical * 4 < spread
            && self.horizontal < self.vertical * 4
            && self.vertical < self.horizontal * 2
    }
}

fn candidates(len: usize) -> impl Iterator<Item = Layout> {
    LAYOUTS.iter().copied().filter(move |l| l.len() == len)
}

pub(super) fn identify(bytes: &[u8]) -> Option<Layout> {
    let mut layouts = candidates(bytes.len()).peekable();
    layouts.peek()?;
    // A container can itself wrap a plausible mosaic. In particular a
    // graymap with its header padded to a row will pass every scene test.
    if matches!(bytes,[b'P',b'1'..=b'7'|b'F'|b'f',sep,..] if sep.is_ascii_whitespace())
        || [b"\xff\xd8\xff".as_slice(), b"\x89PNG", b"PK\x03\x04", b"BZh", b"GIF8", b"RIFF", b"%PDF", b"\x1f\x8b", b"BM", b"\x7fELF"]
            .iter()
            .any(|m| bytes.starts_with(m))
        || &bytes[4..8] == b"ftyp"
    {
        return None;
    }
    let mut valid = layouts.filter(|l| l.matches(bytes));
    let first = valid.next()?;
    valid.next().is_none().then_some(first)
}

pub(super) fn ranges(len: usize, mut want: impl FnMut(usize, usize)) -> bool {
    let mut found = false;
    for layout in candidates(len) {
        found = true;
        let stride = layout.stride();
        for y in layout.bands() {
            want(y * stride, (y + 4) * stride);
        }
        for y in layout.extra_rows() {
            want(y * stride, (y + 1) * stride);
        }
    }
    found
}

#[cfg(feature = "headerless")]
pub(super) fn decode(l: Layout, bytes: &[u8], mode: crate::Mode, limits: &crate::Limits) -> crate::Result<crate::RawImage> {
    use crate::{BlackLevel, Camera, Cfa, ColorData, LevelSource, LevelSources, Mode, Orientation, RawData, RawError, RawFormat, RawImage, Rect};

    let n = l.width * l.height;
    if n > limits.samples() {
        return Err(RawError::Limit("image too large"));
    }
    let mut data = Vec::new();
    if mode == Mode::Full {
        // Sparse probing cannot see a missing line between sampled bands.
        // Even masked rows have a positive pedestal on these layouts.
        if bytes.chunks_exact(l.stride()).any(|row| row.iter().all(|&b| b == 0)) {
            return Err(RawError::Corrupt("empty sensor row".into()));
        }
        data.resize(n, 0);
        if !l.read(bytes, &mut data) {
            return Err(RawError::Corrupt("invalid sensor strip length".into()));
        }
    }
    let [x, y, right, bottom] = l.active;
    let img = RawImage {
        format: RawFormat::Headerless,
        width: l.width,
        height: l.height,
        cpp: 1,
        data: RawData::U16(data),
        cfa: Some(Cfa::bayer_static(l.cfa)),
        bits: l.bits,
        black: BlackLevel::uniform(f32::from(l.black)),
        white: vec![f32::from(l.white)],
        active_area: Rect::new(x, y, right - x, bottom - y),
        crop: Rect::new(0, 0, right - x, bottom - y),
        orientation: Orientation::Normal,
        color: ColorData::default(),
        wb_multipliers: None,
        linearized: false,
        linearization_table: None,
        pixel_aspect: 1.0,
        opcodes: Default::default(),
        camera: Camera::default(),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        level_sources: LevelSources { black: LevelSource::Fallback, white: LevelSource::Fallback },
        notices: Default::default(),
    };
    img.validate_for(mode)?;
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RawFormat, probe};

    // Independent bit-at-a-time writer. For Canon swap only after filling bytes.
    fn pack(bits: u32, samples: &[u16]) -> Vec<u8> {
        let mut out = vec![0; samples.len() * bits as usize / 8];
        for (j, &sample) in samples.iter().enumerate() {
            for bit in 0..bits as usize {
                let i = j * bits as usize + bit;
                out[(i / 8) ^ 1] |= (((sample >> (bits as usize - 1 - bit)) & 1) as u8) << (7 - i % 8);
            }
        }
        out
    }

    #[test]
    fn crosses_byte_and_word_boundaries() {
        for l in LAYOUTS {
            let values = std::array::from_fn::<_, 32, _>(|i| ((i * 457 + 37) % (1 << l.bits)) as u16);
            let mut out = [0; 32];
            assert!(l.read(&pack(l.bits, &values), &mut out));
            assert_eq!(out, values);
        }
    }

    #[test]
    fn all_sizes_reject_noise_blank_and_other_containers() {
        let mut noise = vec![0; LAYOUTS.iter().map(|l| l.len()).max().unwrap_or_default()];
        let mut seed = 12345u64;
        for b in noise.as_chunks_mut::<8>().0 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            b.copy_from_slice(&seed.to_le_bytes());
        }
        for &l in LAYOUTS {
            let [x, y, r, b] = l.active;
            assert!(x < r && y < b && r <= l.width && b <= l.height && l.black < l.white);
            assert_eq!(l.width % 8, 0);
            let src = &mut noise[..l.len()];
            let head = src[..16].to_vec();
            for sig in [b"".as_slice(), b"\xff\xd8\xff\xe0", b"\x89PNG\r\n\x1a\n", b"II*\0\0\0\0\0", b"PK\x03\x04", b"BZh9"] {
                src[..16].copy_from_slice(&head);
                src[..sig.len()].copy_from_slice(sig);
                assert_ne!(probe(src), Some(RawFormat::Headerless));
            }
            src[..16].copy_from_slice(&head);
            assert_eq!(probe(&vec![0; l.len()]), None);
        }
    }

    // Construct an independent Bayer ramp with a distinct red and blue
    // response, no file header and no camera identity.
    fn ramp(l: Layout) -> Vec<u8> {
        let mut src = vec![0; l.len()];
        let stride = l.stride();
        for y in 0usize..16 {
            let values: Vec<_> = (0..l.width)
                .map(|x| {
                    let phase = (y % 2) * 2 + x % 2;
                    let gain = match l.cfa.as_bytes()[phase] {
                        b'G' => 4,
                        b'R' => 3,
                        _ => 2,
                    };
                    l.black + (((x % 1024).abs_diff(512) / 4 + (y / 2).abs_diff(4)) * gain) as u16
                })
                .collect();
            let row = pack(l.bits, &values);
            for r in src.chunks_exact_mut(stride).skip(y).step_by(16) {
                r.copy_from_slice(&row);
            }
        }
        for row in src.chunks_exact_mut(stride).take(3) {
            row.copy_from_slice(&pack(l.bits, &vec![l.black; l.width]));
        }
        src
    }

    #[test]
    fn portable_graymap_with_bayer_pixels_is_still_a_graymap() {
        let l = LAYOUTS[0];
        let mut b = ramp(l);
        assert_eq!(probe(&b), Some(RawFormat::Headerless));
        // A valid 8-bit PGM with a padded comment before the pixels.
        let head = b"P5\n#";
        let tail = format!("\n{} {}\n255\n", l.stride(), l.height - 1);
        b[..l.stride()].fill(b' ');
        b[..head.len()].copy_from_slice(head);
        b[l.stride() - tail.len()..l.stride()].copy_from_slice(tail.as_bytes());
        assert_eq!(probe(&b), None);
    }

    #[test]
    fn monochrome_gradient_and_aligned_noise_are_not_bayer() {
        let l = LAYOUTS[0];
        let mut image = ramp(l);
        for (y, row) in image.chunks_exact_mut(l.stride()).enumerate().skip(3) {
            let gradient: Vec<_> = (0..l.width).map(|x| ((x + y) / 8) as u16).collect();
            row.copy_from_slice(&pack(l.bits, &gradient));
        }
        assert_eq!(probe(&image), None);
        let mut seed = 1u32;
        for byte in &mut image[3 * l.stride()..] {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = (seed >> 24) as u8;
        }
        assert_eq!(probe(&image), None);
    }

    #[test]
    fn same_dimensions_but_wrong_green_diagonal() {
        let mut l = LAYOUTS[0];
        l.cfa = "GBRG";
        assert_eq!(probe(&ramp(l)), None);
    }

    #[test]
    fn reject_foreign_header_and_zero_filled_regions() {
        let l = LAYOUTS[0];
        let mut b = ramp(l);
        assert_eq!(probe(&b), Some(RawFormat::Headerless));
        // Replacing the masked prefix with an unrecognised file header
        // must invalidate the frame even when row 2 survives.
        b[..512].fill(0);
        b[..7].copy_from_slice(b"payload");
        assert_eq!(probe(&b), None);
    }

    #[test]
    fn reject_interrupted_capture_even_at_exact_length() {
        let l = LAYOUTS[0];
        let mut b = ramp(l);
        let n = b.len();
        b[n / 2..].fill(0);
        assert_eq!(probe(&b), None);
    }

    #[test]
    fn reject_interior_hole_between_good_edges() {
        let l = LAYOUTS[0];
        let mut b = ramp(l);
        let n = b.len();
        b[n / 4..n / 2].fill(0);
        assert_eq!(probe(&b), None);
    }

    #[test]
    fn reject_unverified_sensor_layout() {
        let l = chdk(4464, 3276, 12, "GBRG", 127, [24, 10, 4392, 3264]);
        assert_eq!(probe(&ramp(l)), None);
    }

    #[test]
    fn canon_needs_masked_row_and_exact_length() {
        let l = LAYOUTS[0];
        let mut b = ramp(l);
        assert_eq!(probe(&b), Some(RawFormat::Headerless));
        assert_eq!(probe(&b[1..]), None);
        #[cfg(feature = "headerless")]
        {
            let decoded = crate::decode(&b);
            assert!(decoded.is_ok_and(|img| img.active_area == crate::Rect::new(44, 8, 2840, 2128)
                && img.bits == 10
                && img.black.values == [31.0]
                && img.white == [1023.0]
                && img.cfa.is_some_and(|c| c.name() == "RGGB")
                && matches!(img.data, crate::RawData::U16(d) if d.len() == 2888 * 2136 && d[0] == 31 && d[2 * 2888] == 31)));
        }
        b.push(0);
        assert_eq!(probe(&b), None);
        b.pop();
        b[2 * l.stride()..3 * l.stride()].fill(0);
        assert_eq!(probe(&b), None);
    }

    #[cfg(feature = "headerless")]
    #[test]
    fn limits_and_sparse_reads() -> crate::Result<()> {
        use crate::sparse::{HeaderPlan, Ranges, header_plan};
        let l = *LAYOUTS.last().unwrap();
        let mut b = ramp(l);
        let info = crate::probe_info(&b)?;
        assert_eq!(info.format, RawFormat::Headerless);
        assert!(matches!(crate::decode_with(&b, &crate::Limits { max_samples: 1, ..Default::default() }), Err(crate::RawError::Limit(_))));
        let mut loaded = Ranges::new();
        let mut sparse = vec![0; b.len()];
        for _ in 0..2 {
            let plan = header_plan(&sparse, &loaded);
            if let HeaderPlan::Need(r) = plan {
                for &(a, z) in r.spans() {
                    let span = a as usize..z as usize;
                    sparse[span.clone()].copy_from_slice(&b[span]);
                    loaded.insert(a, z);
                }
            }
        }
        assert_eq!(header_plan(&sparse, &loaded), HeaderPlan::Ready);
        assert!(loaded.spans().iter().map(|(a, b)| b - a).sum::<u64>() < 500_000);
        assert_eq!(crate::probe_info(&sparse)?, info);
        b[400 * l.stride()..401 * l.stride()].fill(0);
        assert!(matches!(crate::decode(&b), Err(crate::RawError::Corrupt(_))));
        b[0..3].copy_from_slice(b"\xff\xd8\xff");
        assert_eq!(probe(&b), None);
        Ok(())
    }

    #[test]
    fn container_signatures_win_at_registered_lengths() {
        use crate::sparse::{HeaderPlan, Ranges, header_plan};
        let mut loaded = Ranges::new();
        loaded.insert(0, 16);
        let l = LAYOUTS[0];
        let mut bytes = vec![0; l.stride() * l.height];
        for head in [b"\0MRM".as_slice(), b"FOVb", b"II\x1a\0\0\0HEAPCCDR"] {
            bytes[..head.len()].copy_from_slice(head);
            assert!(matches!(header_plan(&bytes, &loaded), HeaderPlan::Whole(_)));
        }
    }
}

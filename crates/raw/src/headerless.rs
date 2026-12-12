//! A bare sensor frame has neither magic nor a camera ID. Require an exact
//! byte count, packing and independent evidence of a coherent Bayer image.
//! See docs/headerless.md for the CC0 measurements and identification limits.

use crate::unpack;

#[derive(Clone, Copy)]
enum Packing {
    // Samples from the most significant end of little-endian 16-bit words.
    Canon(u32),
    // Continuous low-bit-first stream, including plain bytes.
    Lsb(u32),
    // Twelve significant bits in a little-endian word with this many low zeros.
    Word(u32),
}

#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "headerless"), allow(dead_code))]
pub(super) struct Layout {
    width: usize,
    height: usize,
    packing: Packing,
    cfa: &'static str,
    black: u16,
    white: u16,
    // Left, top, exclusive right and bottom in sensor coordinates.
    active: [usize; 4],
}

use Packing::{Canon, Lsb, Word};

const fn chdk(width: usize, height: usize, bits: u32, cfa: &'static str, black: u16, active: [usize; 4]) -> Layout {
    Layout { width, height, packing: Canon(bits), cfa, black, white: (1 << bits) - 1, active }
}

const fn frame(width: usize, height: usize, packing: Packing, cfa: &'static str, black: u16, white: u16) -> Layout {
    Layout { width, height, packing, cfa, black, white, active: [0, 0, width, height] }
}

// Shared geometries use the common active rectangle. Do not infer a camera
// model, white balance, rotation or colour profile from a sensor size.
const LAYOUTS: &[Layout] = &[
    chdk(2888, 2136, 10, "RGGB", 31, [44, 8, 2884, 2136]),
    chdk(3152, 2340, 10, "RGGB", 31, [38, 14, 3146, 2338]),
    chdk(3336, 2480, 10, "GBRG", 31, [10, 8, 3302, 2474]),
    chdk(3736, 2772, 10, "RGGB", 31, [14, 8, 3682, 2764]),
    chdk(3720, 2772, 12, "RGGB", 127, [8, 12, 3690, 2772]),
    chdk(4080, 3048, 12, "RGGB", 127, [24, 12, 4032, 3024]),
    chdk(4104, 3048, 12, "GBRG", 127, [0, 10, 4072, 3040]),
    chdk(4160, 3124, 12, "GBRG", 127, [104, 12, 4152, 3058]),
    chdk(4168, 3060, 12, "RGGB", 127, [92, 16, 4164, 3060]),
    chdk(4176, 3060, 12, "RGGB", 127, [96, 24, 4168, 3060]),
    chdk(4464, 3276, 12, "GBRG", 127, [24, 10, 4392, 3264]),
    chdk(4704, 3504, 12, "GBRG", 127, [12, 10, 4666, 3490]),
    chdk(4784, 3516, 12, "RGGB", 127, [96, 18, 4776, 3516]),
    chdk(5248, 3920, 12, "RGGB", 127, [8, 16, 5182, 3904]),
    chdk(5344, 3950, 12, "RGGB", 127, [96, 18, 5344, 3950]),
    chdk(5632, 3710, 12, "RGGB", 511, [132, 40, 5604, 3688]),
    frame(4608, 3456, Word(4), "RGGB", 200, 4094),
    frame(4608, 2592, Word(4), "RGGB", 200, 4094),
    frame(4608, 3456, Word(2), "RGGB", 200, 4094),
    frame(3840, 2160, Word(2), "RGGB", 200, 4094),
    frame(4000, 3000, Word(4), "RGGB", 0, 3947),
    frame(4608, 3456, Lsb(12), "RGGB", 200, 4094),
    frame(4624, 3488, Lsb(12), "RGGB", 0, 3839),
    frame(4024, 3036, Lsb(12), "RGGB", 0, 3839),
    frame(3760, 2832, Lsb(12), "RGGB", 0, 3839),
    frame(4320, 3240, Lsb(10), "RGGB", 0, 1023),
    frame(4608, 3328, Lsb(8), "GRBG", 0, 255),
    // Two firmware versions, exactly 200 codes apart.
    frame(4000, 3000, Lsb(12), "RGGB", 200, 4094),
    frame(4000, 3000, Lsb(12), "RGGB", 0, 3894),
];

impl Packing {
    fn bytes(self, n: usize) -> usize {
        match self {
            Canon(b) | Lsb(b) => n * b as usize / 8,
            Word(_) => n * 2,
        }
    }

    // All callers start at multiples of eight sites, including row starts.
    fn read(self, src: &[u8], dst: &mut [u16]) -> bool {
        if src.len() != self.bytes(dst.len()) {
            return false;
        }
        match self {
            Canon(bits) => {
                let mut acc = 0u32;
                let mut left = 0;
                let mut words = src.as_chunks::<2>().0.iter();
                for v in dst {
                    if left < bits {
                        let Some(w) = words.next() else { return false };
                        acc = (acc << 16) | u32::from(u16::from_le_bytes(*w));
                        left += 16;
                    }
                    left -= bits;
                    *v = ((acc >> left) & ((1 << bits) - 1)) as u16;
                }
            }
            Lsb(bits) => unpack::unpack_lsb(src, bits, dst),
            Word(shift) => {
                for (v, w) in dst.iter_mut().zip(src.as_chunks::<2>().0) {
                    let code = u16::from_le_bytes(*w);
                    if code & !(4095 << shift) != 0 {
                        return false;
                    }
                    *v = code >> shift;
                }
            }
        }
        true
    }
}

const BANDS: usize = 12;
const COLS: usize = 8;
const PATCH: usize = 64;

impl Layout {
    fn len(self) -> usize {
        self.packing.bytes(self.width * self.height)
    }
    fn stride(self) -> usize {
        self.packing.bytes(self.width)
    }
    fn bands(self) -> impl Iterator<Item = usize> {
        (0..BANDS).map(move |j| ((2 * j + 1) * self.height / (2 * BANDS)) & !1)
    }
    fn firmware_pair(self) -> bool {
        matches!(self.packing, Lsb(12)) && (self.width, self.height) == (4000, 3000)
    }
    fn extra_rows(self) -> impl Iterator<Item = usize> {
        // A masked row on Canon. For the two firmware variants, look for
        // codes outside the other version's range on widely spaced rows.
        let end = if self.firmware_pair() { self.height } else { 0 };
        (32..end).step_by(64).chain(matches!(self.packing, Canon(_)).then_some(2))
    }

    fn matches(self, bytes: &[u8]) -> bool {
        let mut stats = Evidence::default();
        let stride = self.stride();
        let mut patch = [[0u16; PATCH]; 4];
        for y in self.bands() {
            for col in 0..COLS {
                let x = ((2 * col + 1) * self.width / (2 * COLS)) & !7;
                for (dy, row) in patch.iter_mut().enumerate() {
                    let pos = (y + dy) * stride + self.packing.bytes(x);
                    if !self.packing.read(&bytes[pos..pos + self.packing.bytes(PATCH)], row) {
                        return false;
                    }
                }
                stats.add(&patch, self.cfa.starts_with('G'));
            }
        }
        if !stats.coherent() {
            return false;
        }
        let mut low = 0;
        let mut high = 0;
        for y in self.extra_rows() {
            let mut masked = 0;
            for chunk in bytes[y * stride..(y + 1) * stride].chunks(self.packing.bytes(PATCH)) {
                let count = chunk.len() * 8 / self.packing.bytes(8);
                let row = &mut patch[0][..count];
                if !self.packing.read(chunk, row) {
                    return false;
                }
                for &v in row.iter() {
                    masked += usize::from(v.abs_diff(self.black) <= self.black / 4);
                    low += usize::from(v < 128);
                    high += usize::from(v > 3894);
                }
            }
            if matches!(self.packing, Canon(_)) && masked * 4 < self.width * 3 {
                return false;
            }
        }
        if self.firmware_pair() {
            return if self.black == 0 { low >= 16 && high == 0 } else { high >= 16 && low == 0 };
        }
        true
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
        data.resize(n, 0);
        if !l.packing.read(bytes, &mut data) {
            return Err(RawError::Corrupt("sensor word padding".into()));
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
        bits: match l.packing {
            Canon(b) | Lsb(b) => b,
            Word(_) => 12,
        },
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
    fn pack(packing: Packing, samples: &[u16]) -> Vec<u8> {
        if let Word(shift) = packing {
            return samples.iter().flat_map(|v| (v << shift).to_le_bytes()).collect();
        }
        let mut out = vec![0; packing.bytes(samples.len())];
        let bits = packing.bytes(8);
        for (j, &s) in samples.iter().enumerate() {
            for bit in 0..bits {
                let i = j * bits + bit;
                if matches!(packing, Canon(_)) {
                    out[(i / 8) ^ 1] |= (((s >> (bits - 1 - bit)) & 1) as u8) << (7 - i % 8);
                } else {
                    out[i / 8] |= (((s >> bit) & 1) as u8) << (i % 8);
                }
            }
        }
        out
    }

    #[test]
    fn crosses_byte_and_word_boundaries() {
        for p in [Canon(10), Canon(12), Lsb(8), Lsb(10), Lsb(12), Word(2), Word(4)] {
            let bits = if matches!(p, Word(_)) { 12 } else { p.bytes(8) };
            let values = std::array::from_fn::<_, 32, _>(|i| ((i * 457 + 37) % (1 << bits)) as u16);
            let mut out = [0; 32];
            assert!(p.read(&pack(p, &values), &mut out));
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
            let row = pack(l.packing, &values);
            for r in src.chunks_exact_mut(stride).skip(y).step_by(16) {
                r.copy_from_slice(&row);
            }
        }
        if matches!(l.packing, Canon(_)) {
            src[2 * stride..3 * stride].copy_from_slice(&pack(l.packing, &vec![l.black; l.width]));
        }
        src
    }

    #[test]
    fn portable_graymap_with_bayer_pixels_is_still_a_graymap() {
        let l = frame(4608, 3328, Lsb(8), "GRBG", 0, 255);
        let mut b = ramp(l);
        assert_eq!(probe(&b), Some(RawFormat::Headerless));
        // A complete PGM whose header occupies exactly one row.
        let head = b"P5\n#";
        let tail = b"\n4608 3327\n255\n";
        b[..l.width].fill(b' ');
        b[..head.len()].copy_from_slice(head);
        b[l.width - tail.len()..l.width].copy_from_slice(tail);
        assert_eq!(probe(&b), None);
    }

    #[test]
    fn monochrome_gradient_and_aligned_noise_are_not_bayer() {
        let mut image = vec![0u8; 4608 * 3328];
        for (y, row) in image.as_chunks_mut::<4608>().0.iter_mut().enumerate() {
            for (x, v) in row.iter_mut().enumerate() {
                *v = ((x + y) / 32) as u8;
            }
        }
        assert_eq!(probe(&image), None);
        let mut seed = 1u32;
        let mut bytes = vec![0; 3840 * 2160 * 2];
        for word in bytes.as_chunks_mut::<2>().0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            word.copy_from_slice(&(((seed >> 20) as u16) << 2).to_le_bytes());
        }
        assert_eq!(probe(&bytes), None);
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
                && matches!(img.data, crate::RawData::U16(d) if d.len() == 2888 * 2136 && d[0] == 427 && d[2 * 2888] == 31)));
        }
        b.push(0);
        assert_eq!(probe(&b), None);
        b.pop();
        b[2 * l.stride()..3 * l.stride()].fill(0);
        assert_eq!(probe(&b), None);
    }

    #[test]
    fn same_geometry_requires_distinct_firmware_evidence() {
        let l = frame(4000, 3000, Lsb(12), "RGGB", 200, 4094);
        let mut b = ramp(l);
        assert_eq!(probe(&b), None);
        let pos = 32 * l.stride();
        b[pos..pos + 48].copy_from_slice(&pack(l.packing, &[4094; 32]));
        assert_eq!(identify(&b).map(|l| l.black), Some(200));
        b[pos + 48..pos + 96].fill(0);
        assert_eq!(probe(&b), None);
        b[pos..pos + 48].fill(0);
        assert_eq!(identify(&b).map(|l| l.black), Some(0));
    }

    #[cfg(feature = "headerless")]
    #[test]
    fn limits_sparse_reads_and_full_padding_check() -> crate::Result<()> {
        use crate::sparse::{HeaderPlan, Ranges, header_plan};
        let l = frame(4608, 3456, Word(2), "RGGB", 200, 4094);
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
        b[100] |= 1;
        assert!(matches!(crate::decode(&b), Err(crate::RawError::Corrupt(_))));
        b[0..3].copy_from_slice(b"\xff\xd8\xff");
        assert_eq!(probe(&b), None);
        Ok(())
    }
}

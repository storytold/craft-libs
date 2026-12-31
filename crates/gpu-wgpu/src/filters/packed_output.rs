use super::{bits, packed_bytes};
use craft_texture::{Image, Kind, Limits, filters::NormalOutput};

pub(super) struct PackedOutput {
    width: u32,
    height: u32,
    kind: Kind,
    samples: u64,
    bits: u32,
    normal: Option<NormalOutput>,
    output_bytes: u64,
    pub delivery: u64,
}

impl PackedOutput {
    pub fn new(w: u32, h: u32, normal: Option<NormalOutput>, height_bits: u32, limits: &Limits) -> Option<Self> {
        let pixels = u64::from(w) * u64::from(h);
        let output_bits = normal.map_or(height_bits, |n| bits(n.precision));
        let kind = if normal.is_some() { Kind::Color } else { Kind::Gray };
        let samples = limits.check(w, h, kind).ok()? as u64;
        let output_bytes = packed_bytes(samples, output_bits);
        let extra_heights = normal.is_some() && height_bits > output_bits;
        let delivery = output_bytes + if extra_heights { packed_bytes(pixels, height_bits) } else { 0 };
        Some(Self { width: w, height: h, kind, samples, bits: output_bits, normal, output_bytes, delivery })
    }

    pub fn decode(&self, mapped: &[u8], limits: &Limits) -> Option<(Image, u64)> {
        let (w, h) = (self.width, self.height);
        let mut corrected = 0;
        let (data, extra) = mapped.split_at(self.output_bytes as usize);
        let heights = bytemuck::try_cast_slice::<u8, u16>(extra).ok()?;
        let image = if self.bits == 8 {
            let mut codes = data.get(..self.samples as usize)?.to_vec();
            if let Some(n) = self.normal {
                corrected = correct_normals(&mut codes, n, w, h, heights, |v| v as u8);
            }
            Image::from_unorm8(w, h, self.kind, codes, limits).ok()?
        } else {
            let mut codes = bytemuck::try_cast_slice::<u8, u16>(data).ok()?.get(..self.samples as usize)?.to_vec();
            if let Some(n) = self.normal {
                corrected = correct_normals(&mut codes, n, w, h, heights, |v| v as u16);
            }
            Image::from_unorm16(w, h, self.kind, codes, limits).ok()?
        };
        Some((image, corrected))
    }
}

fn correct_normals<T: Copy + Into<u32>>(codes: &mut [T], normal: NormalOutput, w: u32, h: u32, heights: &[u16], encode: impl Fn(f32) -> T) -> u64 {
    let maximum = normal.precision.maximum() as f32;
    let w = w as usize;
    let mut corrected = 0;
    for (i, pixel) in codes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if pixel[2].into() != 0 {
            continue;
        }
        let [center, left, above] = if heights.is_empty() {
            [pixel[0], pixel[1], pixel[3]].map(|v| v.into() as f32 / maximum)
        } else {
            let x = i % w;
            let left = if x > 0 {
                i - 1
            } else if normal.repeat[0] {
                i + w - 1
            } else {
                i
            };
            let above = if i >= w {
                i - w
            } else if normal.repeat[1] {
                (h as usize - 1) * w + x
            } else {
                i
            };
            [i, left, above].map(|at| f32::from(heights[at]) / 65535.0)
        };
        *pixel = normal.stored(center, left, above).map(|v| encode((v * maximum).round()));
        corrected += 1;
    }
    corrected
}

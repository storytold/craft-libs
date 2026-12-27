use craft_material_document::OutputFormat;

pub(crate) struct UniformSample {
    texels: [[u32; 2]; 4],
    fraction: [f32; 2],
    bilinear: bool,
}

impl UniformSample {
    pub(crate) fn new(size: [u32; 2], uv: [f32; 2], bilinear: bool, repeat: bool) -> Option<Self> {
        if !uv.iter().all(|v| v.is_finite()) {
            return None;
        }

        let offset = if bilinear { 0.5 } else { 0.0 };
        let axis = |v: f32, size: u32| {
            let extent = size as f32;
            let scaled = v * extent;
            if !repeat {
                // Clamp the tap indices while keeping the original filter weights at corners
                let texel = if scaled.is_finite() { scaled - offset } else { scaled.signum() * extent };
                let first = texel.floor();
                return (first.clamp(-1.0, extent) as i64, texel - first);
            }

            // At extreme magnitudes the UV represents a whole number of repeats
            let texel = if scaled.is_finite() { scaled - offset } else { -offset };
            let first = texel.floor();

            // A nearest read on a negative texel boundary belongs to the preceding texel
            let previous = !bilinear && texel < 0.0 && texel == first;
            ((first % extent) as i64 - i64::from(previous), texel - first)
        };
        let (x, dx) = axis(uv[0], size[0]);
        let (y, dy) = axis(uv[1], size[1]);
        let address = |coordinate: i64, size: u32| {
            if repeat { coordinate.rem_euclid(i64::from(size)) as u32 } else { coordinate.clamp(0, i64::from(size) - 1) as u32 }
        };
        let [x0, x1] = [x, x + 1].map(|x| address(x, size[0]));
        let [y0, y1] = [y, y + 1].map(|y| address(y, size[1]));
        Some(Self { texels: [[x0, y0], [x1, y0], [x0, y1], [x1, y1]], fraction: [dx, dy], bilinear })
    }

    pub(crate) fn texels(&self) -> &[[u32; 2]] {
        &self.texels[..if self.bilinear { 4 } else { 1 }]
    }

    pub(crate) fn filter(&self, pixels: [[f32; 4]; 4], format: OutputFormat) -> [f32; 4] {
        let [dx, dy] = self.fraction;
        let levels = match format {
            OutputFormat::U8 => Some(255.0_f32),
            OutputFormat::U16 => Some(65535.0_f32),
            _ => None,
        };
        let to_levels = |pixel: [f32; 4]| levels.map_or(pixel, |maximum| pixel.map(|v| (v * maximum).round()));
        let filtered = if self.bilinear {
            let [a, b, c, d] = pixels.map(to_levels);
            std::array::from_fn(|i| {
                let top = a[i] * (1.0 - dx) + b[i] * dx;
                let bottom = c[i] * (1.0 - dx) + d[i] * dx;
                top * (1.0 - dy) + bottom * dy
            })
        } else {
            to_levels(pixels[0])
        };
        levels.map_or(filtered, |maximum| filtered.map(|v| v * maximum.recip()))
    }
}

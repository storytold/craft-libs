//! Write a new Workbench project icon. See
//! [DiskObject fields](https://fileformats.org/image/icon/info/diskobject/)
//! and [OS 3.5 extension](https://en.wikibooks.org/wiki/Aros/Developer/Docs/Libraries/Icon#OS3.5_extension).
use super::{CodecError, invalid};
use std::collections::BTreeMap;

struct Indexed {
    indices: Vec<u8>,
    palette: Vec<u8>,
    transparent: bool,
}

fn index(rgba: &[u8], pixels: usize) -> Result<Indexed, CodecError> {
    if rgba.len() != pixels * 4 {
        return Err(invalid("expected one RGBA8 pixel per position"));
    }
    // Reserve index zero when needed. One transparent palette entry can
    // preserve just one hidden RGB triplet. Never silently discard another.
    let mut colors = BTreeMap::new();
    let mut palette = Vec::new();
    let mut indices = Vec::with_capacity(pixels);
    let (samples, _) = rgba.as_chunks::<4>();
    let transparent = samples.iter().find(|p| p[3] == 0);
    if let Some(p) = transparent {
        colors.insert(p, 0u8);
        palette.extend(&p[..3]);
    }
    for pixel in samples {
        if let Some(&index) = colors.get(pixel) {
            indices.push(index);
            continue;
        }
        match pixel[3] {
            0 => return Err(invalid("transparent pixels must share a single hidden RGB color")),
            255 => {}
            _ => return Err(invalid("partial transparency cannot be stored")),
        }
        let next = u8::try_from(colors.len()).map_err(|_| invalid("each state can use at most 256 colors including transparency"))?;
        palette.extend(&pixel[..3]);
        colors.insert(pixel, next);
        indices.push(next);
    }
    if palette.len() == 3 {
        palette.extend([0; 3]);
    }
    Ok(Indexed { indices, palette, transparent: transparent.is_some() })
}

fn chunk(dst: &mut Vec<u8>, id: &[u8; 4], bytes: &[u8]) {
    dst.extend(id);
    dst.extend((bytes.len() as u32).to_be_bytes());
    dst.extend(bytes);
    if bytes.len() % 2 == 1 {
        dst.push(0);
    }
}

impl Indexed {
    // A classic Workbench fallback has external screen colors. Reserve pen
    // zero for the background and approximate the other three pens using
    // dark, light and blue. Planes are low bit first, rows word aligned.
    fn fallback(&self, out: &mut Vec<u8>, width: u16, height: u16) {
        out.extend([0; 4]);
        out.extend(width.to_be_bytes());
        out.extend(height.to_be_bytes());
        out.extend([0, 2, 0, 0, 0, 1, 3, 0, 0, 0, 0, 0]);
        let stride = usize::from(width).div_ceil(16) * 2;
        let plane = stride * usize::from(height);
        let base = out.len();
        out.resize(base + 2 * plane, 0);
        for (pos, &index) in self.indices.iter().enumerate() {
            if self.transparent && index == 0 {
                continue;
            }
            let start = usize::from(index) * 3;
            let r = u32::from(self.palette[start]);
            let g = u32::from(self.palette[start + 1]);
            let b = u32::from(self.palette[start + 2]);
            let pen = if b > r + 36 && b > g + 16 {
                3
            } else if r * 3 + g * 6 + b >= 1280 {
                2
            } else {
                1
            };
            let x = pos % usize::from(width);
            let target = base + pos / usize::from(width) * stride + x / 8;
            for p in 0..2 {
                if pen & (1 << p) != 0 {
                    out[target + p * plane] |= 0x80 >> (x % 8);
                }
            }
        }
    }

    fn append(&self, body: &mut Vec<u8>) {
        // Independent, uncompressed byte indices and RGB palette in each
        // IMAG keep both states usable without palette inheritance or RLE.
        let flags = 2 | u8::from(self.transparent);
        let mut data = vec![0, (self.palette.len() / 3 - 1) as u8, flags, 0, 0, 8];
        data.extend(((self.indices.len() - 1) as u16).to_be_bytes());
        data.extend(((self.palette.len() - 1) as u16).to_be_bytes());
        data.extend(&self.indices);
        data.extend(&self.palette);
        chunk(body, b"IMAG", &data);
    }
}

/// Encode a **new** Workbench project icon from one or two equally sized,
/// tightly packed RGBA8 images. No tool, execution settings or source metadata
/// are included. Each axis must be 1–256. Each state supports 256 RGBA colors
/// with binary alpha and at most one transparent color. Reject any loss in
/// the enhanced images. Classic fallback colors are approximate.
pub fn encode_project(width: u32, height: u32, normal: &[u8], selected: Option<&[u8]>) -> Result<Vec<u8>, CodecError> {
    if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
        return Err(invalid("width and height must each be 1 to 256 pixels"));
    }
    let pixels = (width * height) as usize;
    let normal = index(normal, pixels)?;
    let selected = selected.map(|rgba| index(rgba, pixels)).transpose()?;
    let mut out = vec![0; 78];
    out[..4].copy_from_slice(&[0xe3, 0x10, 0, 1]);
    out[12..14].copy_from_slice(&(width as u16).to_be_bytes());
    out[14..16].copy_from_slice(&(height as u16).to_be_bytes());
    out[17] = if selected.is_some() { 6 } else { 5 };
    out[19] = 3;
    out[21] = 1;
    out[25] = 1;
    out[29] = u8::from(selected.is_some());
    out[47] = 1;
    out[48] = 4; // WBPROJECT
    out[58] = 0x80;
    out[62] = 0x80; // NO_ICON_POSITION on both axes
    let images = std::iter::once(&normal).chain(selected.as_ref());
    let mut max_bytes = 0;
    for image in images.clone() {
        image.fallback(&mut out, width as u16, height as u16);
        max_bytes = max_bytes.max(image.palette.len());
    }
    let mut body = b"ICON".to_vec();
    let mut face = vec![(width - 1) as u8, (height - 1) as u8, 1, 0x11];
    face.extend(((max_bytes - 1) as u16).to_be_bytes());
    chunk(&mut body, b"FACE", &face);
    for image in images {
        image.append(&mut body);
    }
    chunk(&mut out, b"FORM", &body);
    Ok(out)
}

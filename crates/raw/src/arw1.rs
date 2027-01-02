//! Sony DSLR-A100 ARW1. The TIFF SubIFDs entry points directly to the MSB-first
//! difference stream. DNGPrivateData points to a Minolta MRI block directory.
//! Layout and predictions verified against LibRaw's command-line output on
//! raw.pixls.us sample 2346 (CC0) and a second local A100 capture.
//! Format overview: <https://github.com/ybouane/flashraw/blob/main/docs/formats/sony.md>

use crate::{BlackLevel, Camera, Cfa, LevelSource, LevelSources, Limits, Mode, Orientation, RawData, RawError, RawFormat, RawImage, Rect, Result};
use craft_tiff::{Ifd, tags as t};

fn corrupt(message: &str) -> RawError {
    RawError::Corrupt(format!("A100 ARW: {message}"))
}

struct Sensor {
    width: usize,
    height: usize,
    crop: Rect,
    wb_multipliers: Option<[f32; 3]>,
}

fn read_mri(bytes: &[u8]) -> Result<Sensor> {
    let header = bytes.get(..8).filter(|header| header.starts_with(b"\0MRI")).ok_or_else(|| corrupt("missing MRI header"))?;
    let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let mut blocks = bytes.get(8..).and_then(|body| body.get(..size)).ok_or_else(|| corrupt("truncated MRI directory"))?;
    let mut geometry = None;
    let mut wb = None;
    for _ in 0..64 {
        let Some(header) = blocks.get(..8) else { break };
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let (block, rest) = blocks[8..].split_at_checked(len).ok_or_else(|| corrupt("truncated MRI block"))?;
        blocks = rest;
        match &header[..4] {
            b"\0PRD" if block.len() >= 24 => {
                let word = |i| usize::from(u16::from_le_bytes([block[i], block[i + 1]]));
                let (sensor_height, sensor_width, image_height, image_width) = (word(8), word(10), word(12), word(14));
                // The DSLR-A100 records at most 3880 × 2608 samples in PRD, plus one coded column.
                if sensor_width > 3880 || sensor_height > 2608 {
                    return Err(RawError::Limit("A100 sensor dimensions"));
                }
                if image_width == 0 || image_height == 0 || image_width > sensor_width || image_height > sensor_height || sensor_height % 2 != 0 {
                    return Err(corrupt("invalid sensor dimensions"));
                }
                // The coded frame includes one extra edge column.
                geometry = Some((sensor_width + 1, sensor_height, Rect::new(0, 0, image_width, image_height)));
            }
            b"\0WBG" if block.len() >= 12 => {
                let gain = |i| f32::from(u16::from_le_bytes([block[i], block[i + 1]]));
                let (r, g, b) = (gain(4), (gain(6) + gain(8)) / 2.0, gain(10));
                if r > 0.0 && g > 0.0 && b > 0.0 {
                    wb = Some([r / g, 1.0, b / g]);
                }
            }
            _ => {}
        }
    }
    let (width, height, crop) = geometry.ok_or_else(|| corrupt("missing MRI sensor dimensions"))?;
    Ok(Sensor { width, height, crop, wb_multipliers: wb })
}

fn read_samples(src: &[u8], width: usize, height: usize, samples: usize) -> Result<Vec<u16>> {
    let mut bits = crate::huffman::Bits::new(src);
    let mut data = Vec::new();
    data.try_reserve_exact(samples).map_err(|_| RawError::Limit("A100 sensor buffer allocation"))?;
    data.resize(samples, 0);
    let mut value = 0i32;
    for x in (0..width).rev() {
        for parity in 0..2 {
            for y in (parity..height).step_by(2) {
                let category = match bits.get(2) {
                    0 => {
                        let mut category = 4;
                        while bits.get(1) == 0 {
                            category += 1;
                            if category > 12 {
                                return Err(corrupt("invalid difference prefix"));
                            }
                        }
                        category
                    }
                    1 => {
                        if bits.get(1) == 0 {
                            3
                        } else {
                            0
                        }
                    }
                    2 => 2,
                    _ => 1,
                };
                if category != 0 {
                    let code = bits.get(category) as i32;
                    value += if code < 1 << (category - 1) { code - (1 << category) + 1 } else { code };
                }
                if !(0..=4095).contains(&value) {
                    return Err(corrupt("sensor sample outside 12-bit range"));
                }
                data[y * width + x] = value as u16;
            }
        }
    }
    if bits.overrun() {
        return Err(corrupt("truncated sensor stream"));
    }
    Ok(data)
}

pub(crate) fn decode_a100(bytes: &[u8], ifd: &Ifd, mode: Mode, limits: &Limits) -> Result<RawImage> {
    let offset = |tag| ifd.u64(tag).and_then(|n| usize::try_from(n).ok()).filter(|&n| n < bytes.len());
    let raw_offset = offset(t::SUB_IFDS).ok_or_else(|| corrupt("missing sensor offset"))?;
    let private = ifd
        .bytes(t::DNG_PRIVATE_DATA)
        .and_then(|value| <[u8; 4]>::try_from(value).ok())
        .and_then(|pointer| bytes.get(u32::from_le_bytes(pointer) as usize..raw_offset))
        .ok_or_else(|| corrupt("missing MRI offset"))?;
    let Sensor { width, height, crop, wb_multipliers } = read_mri(private)?;
    let samples = width.checked_mul(height).filter(|&count| count <= limits.samples()).ok_or(RawError::Limit("image too large"))?;
    let src = &bytes[raw_offset..];
    // Every difference occupies at least three bits.
    if src.len() < (samples * 3).div_ceil(8) {
        return Err(corrupt("truncated sensor stream"));
    }
    let data = if mode == Mode::Full { read_samples(src, width, height, samples)? } else { Vec::new() };
    let image = RawImage {
        format: RawFormat::Arw,
        width,
        height,
        cpp: 1,
        data: RawData::U16(data),
        cfa: Some(Cfa::bayer_static("GRBG")),
        bits: 12,
        black: BlackLevel::uniform(0.0),
        white: vec![4075.0],
        active_area: Rect::new(0, 0, width, height - 1),
        crop,
        orientation: Orientation::from_exif(ifd.u16(t::ORIENTATION).unwrap_or(1)),
        color: Default::default(),
        wb_multipliers,
        linearized: false,
        linearization_table: None,
        pixel_aspect: 1.0,
        opcodes: Default::default(),
        camera: Camera::from_ifd0(ifd),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        level_sources: if mode == Mode::Full {
            LevelSources { black: LevelSource::Fallback, white: LevelSource::Fallback }
        } else {
            LevelSources::default()
        },
        notices: Default::default(),
    };
    image.validate_for(mode)?;
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arw1_predicts_across_columns_and_interleaves_rows() {
        // Two columns read right to left, four rows per column in order 0, 2, 1, 3.
        // Differences +1, +2, -1, 0, +4, -3, +1, -4.
        let stream = [0b1111_0101, 0b1001_1010, 0b1001_0001, 0b1101_0011];
        assert_eq!(read_samples(&stream, 2, 4, 8).unwrap(), [6, 1, 4, 2, 3, 3, 0, 2]);
        assert!(read_samples(&stream[..2], 2, 4, 8).is_err());
    }
}

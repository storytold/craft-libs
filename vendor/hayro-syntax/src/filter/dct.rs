use crate::filter::guarded;
use crate::object::Dict;
use crate::object::dict::keys::COLOR_TRANSFORM;
use crate::object::stream::{FilterResult, ImageColorSpace, ImageData, ImageDecodeParams};
use alloc::borrow::Cow;
use core::num::NonZeroU32;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::colorspace::ColorSpace::CMYK;
use zune_jpeg::zune_core::options::DecoderOptions;

pub(crate) fn decode(
    data: &[u8],
    params: &Dict<'_>,
    image_params: &ImageDecodeParams,
) -> Option<FilterResult<'static>> {
    if image_params.width > u16::MAX as u32 || image_params.height > u16::MAX as u32 {
        return None;
    }

    // Some PDFs have weird JPEGs where the JPEG metadata is completely wrong
    // (for example indicating that one of the dimensions is u16::MAX), but the
    // metadata in the PDF image dictionary is correct. Therefore, we first
    // validate the JPEG metadata and patch the data if any of the dimensions
    // are too large (if they are too small, they will just be padded later on).
    let data = maybe_patch_jpeg_dimensions(data, image_params)?;

    let options = DecoderOptions::default()
        .set_max_width(u16::MAX as usize)
        .set_max_height(u16::MAX as usize);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&*data), options);
    decoder.decode_headers().ok()?;

    let color_transform = params.get::<u8>(COLOR_TRANSFORM);
    let input_color_space = decoder.input_colorspace().unwrap();

    let mut out_colorspace = if let Some(num_components) = image_params.num_components
        && !matches!(num_components, 1 | 3 | 4)
    {
        ColorSpace::MultiBand(NonZeroU32::new(num_components as u32)?)
    } else {
        match input_color_space {
            ColorSpace::YCbCr => {
                if color_transform.is_none_or(|c| c == 1) {
                    ColorSpace::RGB
                } else {
                    ColorSpace::YCbCr
                }
            }
            ColorSpace::RGB | ColorSpace::RGBA => ColorSpace::RGB,
            ColorSpace::Luma | ColorSpace::LumaA => ColorSpace::Luma,
            // TODO: Find test case with color transform on cmyk
            CMYK => CMYK,
            ColorSpace::YCCK => ColorSpace::YCCK,
            _ => ColorSpace::RGB,
        }
    };

    // In case image had APP14 marker, we might have to override the colorspace.
    if input_color_space == CMYK && decoder.info().unwrap().components == 3 {
        out_colorspace = ColorSpace::RGB;
    }

    decoder.set_options(DecoderOptions::default().jpeg_set_out_colorspace(out_colorspace));
    // Craft patch: an image that makes the decoder panic is refused, as one that it cannot read is.
    let mut decoded = guarded(|| decoder.decode())?.ok()?;

    if out_colorspace == ColorSpace::YCCK {
        // See <https://github.com/mozilla/pdf.js/blob/69595a29192b7704733404a42a2ebb537601117b/src/core/jpg.js#L1331>
        for c in decoded.chunks_mut(4) {
            let y = c[0] as f32;
            let cb = c[1] as f32;
            let cr = c[2] as f32;
            c[0] = (434.456 - y - 1.402 * cr) as u8;
            c[1] = (119.541 - y + 0.344 * cb + 0.714 * cr) as u8;
            c[2] = (481.816 - y - 1.772 * cb) as u8;
        }
    }

    let width = decoder.dimensions().unwrap().0 as u32;
    let height = decoder.dimensions().unwrap().1 as u32;

    let image_data = ImageData {
        alpha: None,
        color_space: match out_colorspace {
            ColorSpace::RGB | ColorSpace::YCbCr => Some(ImageColorSpace::Rgb),
            ColorSpace::Luma => Some(ImageColorSpace::Gray),
            ColorSpace::YCCK | CMYK => Some(ImageColorSpace::Cmyk),
            ColorSpace::MultiBand(_) => None,
            _ => None,
        },
        bits_per_component: 8,
        width,
        height,
    };

    Some(FilterResult {
        data: Cow::Owned(decoded),
        image_data: Some(image_data),
    })
}

fn maybe_patch_jpeg_dimensions<'a>(
    data: &'a [u8],
    image_params: &ImageDecodeParams,
) -> Option<Cow<'a, [u8]>> {
    let sof_offset = find_sof_marker(data)?;

    let height_offset = sof_offset.checked_add(5)?;
    let width_offset = sof_offset.checked_add(7)?;

    let jpeg_height = u16::from_be_bytes([
        *data.get(height_offset)?,
        *data.get(height_offset.checked_add(1)?)?,
    ]);
    let jpeg_width = u16::from_be_bytes([
        *data.get(width_offset)?,
        *data.get(width_offset.checked_add(1)?)?,
    ]);

    let jpeg_area = (jpeg_width as usize).checked_mul(jpeg_height as usize)?;
    let image_area = (image_params.width as usize).checked_mul(image_params.height as usize)?;
    let need_patch = jpeg_area > image_area;

    if !need_patch {
        return Some(Cow::Borrowed(data));
    }

    let target_w = (image_params.width as u16).to_be_bytes();
    let target_h = (image_params.height as u16).to_be_bytes();

    let mut patched = data.to_vec();
    patched[height_offset..height_offset.checked_add(2)?].copy_from_slice(&target_h);
    patched[width_offset..width_offset.checked_add(2)?].copy_from_slice(&target_w);

    Some(Cow::Owned(patched))
}

fn find_sof_marker(data: &[u8]) -> Option<usize> {
    let mut i = 0_usize;

    while i.checked_add(1).is_some_and(|next| next < data.len()) {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }

        let marker = data[i + 1];

        // Note: Not sure if 100% correct/robust, is AI-generated.
        match marker {
            // All SOF markers carry dimensions: SOF0–SOF15, excluding
            // 0xC4 (DHT), 0xC8 (JPG), 0xCC (DAC) which are not frame markers.
            0xC0..=0xCF if marker != 0xC4 && marker != 0xC8 && marker != 0xCC => {
                return Some(i);
            }
            // Skip padding bytes (0xFF followed by 0xFF).
            0xFF => {
                i += 1;

                continue;
            }
            // SOI (0xD8), EOI (0xD9), TEM (0x01) and stuffed byte (0x00)
            // are standalone markers with no payload.
            0xD8 | 0xD9 | 0x01 | 0x00 => {
                i += 2;

                continue;
            }
            // All other markers have a 2-byte length field — skip over them.
            _ => {
                let len_start = i.checked_add(2)?;
                let len_end = i.checked_add(3)?;
                let seg_len =
                    u16::from_be_bytes([*data.get(len_start)?, *data.get(len_end)?]) as usize;

                i = i.checked_add(2)?.checked_add(seg_len)?;
            }
        }
    }

    None
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::{ZCursor, decode};
    use crate::object::stream::ImageDecodeParams;
    use crate::object::{Dict, FromBytes};
    use std::vec;
    use std::vec::Vec;

    /// A JPEG of 8 x 8 pixels with three components whose samples are all 128. The frame is baseline
    /// for the marker 0xc0 and progressive for 0xc2. `factors` has the sampling factors of each
    /// component, and `scans` the numbers of the components in each scan.
    fn gray_jpeg(frame: u8, factors: [u8; 3], scans: &[&[u8]]) -> Vec<u8> {
        let segment = |marker: u8, body: &[u8]| {
            let length = (body.len() as u16 + 2).to_be_bytes();
            [&[0xff, marker][..], &length, body].concat()
        };
        // The only code of each Huffman table is one zero bit, for the symbol 0. It stands for a
        // difference of zero from the DC coefficient before it, and for the end of a block.
        let huffman = |class: u8| segment(0xc4, &[&[class << 4, 1][..], &[0; 16]].concat());
        let [first, second, third] = factors;
        let mut file = [
            vec![0xff, 0xd8],
            segment(0xdb, &[&[0][..], &[1; 64]].concat()),
            segment(frame, &[8, 0, 8, 0, 8, 3, 1, first, 0, 2, second, 0, 3, third, 0]),
            huffman(0),
            huffman(1),
        ]
        .concat();
        let last_coefficient = if frame == 0xc2 { 0 } else { 63 };
        for scan in scans {
            let mut header = vec![scan.len() as u8];
            header.extend(scan.iter().flat_map(|&component| [component, 0]));
            header.extend([0, last_coefficient, 0]);
            file.extend(segment(0xda, &header));
            // One block for a scan of one component, or as many of each component as its sampling
            // factors say. A block has one zero bit, and another one for its end when the scan has all
            // coefficients. Ones fill the last byte.
            let blocks: usize = if scan.len() == 1 {
                1
            } else {
                let factors = scan.iter().map(|&component| factors[usize::from(component) - 1]);
                factors.map(|factor| usize::from(factor >> 4) * usize::from(factor & 15)).sum()
            };
            let bits = if last_coefficient == 0 { blocks } else { 2 * blocks };
            file.extend(vec![0; bits / 8]);
            if bits % 8 > 0 {
                file.push(0xff >> (bits % 8));
            }
        }
        file.extend([0xff, 0xd9]);
        file
    }

    /// The samples that the filter gives for an image whose color space has `components` components.
    fn samples(jpeg: &[u8], components: u8) -> Option<Vec<u8>> {
        let params = ImageDecodeParams {
            width: 8,
            height: 8,
            num_components: Some(components),
            ..Default::default()
        };
        let image = decode(jpeg, &Dict::from_bytes(b"<<>>").unwrap(), &params)?;
        Some(image.data.into_owned())
    }

    /// zune-jpeg 0.5.15 panics on a frame with more components than the color space, and on some
    /// frames whose first component has smaller sampling factors than another one.
    #[test]
    fn an_image_that_makes_the_decoder_panic_is_refused() {
        let ordinary = gray_jpeg(0xc0, [0x22, 0x11, 0x11], &[&[1, 2, 3]]);
        assert_eq!(samples(&ordinary, 3), Some(vec![128; 8 * 8 * 3]));
        assert_eq!(samples(&ordinary, 2), None);

        let small_first = |frame, scans: &[&[u8]]| gray_jpeg(frame, [0x11, 0x22, 0x11], scans);
        for jpeg in [small_first(0xc0, &[&[1], &[2], &[3]]), small_first(0xc2, &[&[1, 2, 3]])] {
            // A release of the decoder that reads the frame gives its samples here.
            let read = || zune_jpeg::JpegDecoder::new(ZCursor::new(&jpeg[..])).decode();
            let expected = std::panic::catch_unwind(read).ok().map(Result::unwrap);
            assert_eq!(samples(&jpeg, 3), expected);
        }
    }
}

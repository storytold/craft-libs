use crate::blend::BlendMode;
use crate::compression::{Compression, inflate_buffer_len};
use crate::header::{ColorMode, Header};
use crate::image_data::ImageData;
use crate::layer::MaskData;
use crate::pixels::RgbaImage;
use crate::{resources, tiff};

const MAX_OPTIONAL_TAG_BYTES: usize = 16 << 20;

/// Recovers straight RGBA8 from a single plain Photoshop raster layer when its white-matted
/// pixels exactly match the decoded RGB8 TIFF composite. Inputs come from the same TIFF IFD:
/// tightly packed row-major RGB, ImageSourceData (37724), and optional image resources (34377).
///
/// Returns `None` for unsupported, malformed or ambiguous layer data. In that case, keep the
/// TIFF composite. `allowance` bounds the estimated combined pixel and temporary tag storage.
/// This uses the existing PSD parsers and codecs; it does not guarantee recovery from every
/// process-wide allocation failure. The output canvas reservation itself is fallible.
pub fn recover_single_layer_alpha(
    width: u32,
    height: u32,
    flat_rgb: &[u8],
    layers: &[u8],
    image_resources: Option<&[u8]>,
    allowance: u64,
) -> Option<Vec<u8>> {
    let pixels = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
    if pixels == 0 || pixels.checked_mul(3)? != flat_rgb.len() {
        return None;
    }
    let resource_len = image_resources.map_or(0, <[u8]>::len);
    // Include the existing RGB buffer and output, and leave room for copies, parsed records and
    // endian conversion of the optional tags.
    let used = (pixels as u64)
        .saturating_mul(7)
        .saturating_add((layers.len() as u64).saturating_mul(32))
        .saturating_add((resource_len as u64).saturating_mul(32));
    if layers.len() > MAX_OPTIONAL_TAG_BYTES || resource_len > MAX_OPTIONAL_TAG_BYTES || used > allowance {
        return None;
    }
    if let Some(blocks) = image_resources.filter(|blocks| !blocks.is_empty()) {
        let (resources, warnings) = tiff::resources_from_bytes(blocks).ok()?;
        if !warnings.is_empty() || resources.iter().any(|resource| resource.id == resources::ids::CLIPPING_PATH) {
            return None;
        }
    }
    let (source, warnings) = tiff::ImageSourceData::from_bytes(layers).ok()?;
    let info = source.layer_info.as_ref()?;
    if !warnings.is_empty()
        || source.trailing.iter().any(|&byte| byte != 0)
        || info.padding.as_ref().is_some_and(|padding| padding.iter().any(|&byte| byte != 0))
    {
        return None;
    }
    let [record] = info.layers.as_slice() else { return None };
    let (layer_width, layer_height) = record.rect.size().ok()?;
    // Layer::rgba8 keeps the decoded color and alpha planes alongside its RGBA output.
    let layer_pixels = u64::try_from(layer_width.checked_mul(layer_height)?).ok()?;
    let zip_buffer = if record.channels.iter().any(|channel| matches!(channel.compression, Some(Compression::Zip | Compression::ZipPrediction))) {
        inflate_buffer_len(layer_pixels)
    } else {
        0
    };
    let layer_bytes = layer_pixels.checked_mul(9)?.checked_add(zip_buffer)?;
    let (blend, remainder) = record.blending_ranges.data.as_chunks::<8>();
    if used.saturating_add(layer_bytes) > allowance
        || !record.is_visible()
        || record.blend_mode != BlendMode::Normal
        || record.opacity != 255
        || record.clipping != 0
        || record.flags.pixel_data_irrelevant()
        || !matches!(&record.mask, MaskData::None)
        || !remainder.is_empty()
        || blend.iter().any(|range| *range != [0, 0, 255, 255, 0, 0, 255, 255])
        || record.channels.len() != 4
        || [-1, 0, 1, 2].iter().any(|&id| record.channel(id).is_none())
        || record.extra_trailing.iter().any(|&byte| byte != 0)
        || record
            .blocks
            .iter()
            .any(|block| !matches!(&block.key, b"luni" | b"lnsr" | b"lyid" | b"clbl" | b"infx" | b"knko" | b"lspf" | b"lclr" | b"shmd" | b"fxrp"))
        || source.layer_info_key != *b"Layr"
        || source.global_blocks.iter().any(|block| matches!(&block.key, b"Layr" | b"Lr16" | b"Lr32"))
    {
        return None;
    }
    let header = Header { version: source.version, reserved: [0; 6], channels: 3, height, width, depth: 8, color_mode: ColorMode::Rgb };
    let file = source.into_psd(header, Vec::new(), ImageData::new(Compression::Raw, Vec::new()));
    let layer = file.layer(0)?.rgba8().ok()?;
    let rgba_len = pixels.checked_mul(4)?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(rgba_len).ok()?;
    rgba.resize(rgba_len, 0);
    copy_layer(width, height, &mut rgba, &layer);

    let mut transparent = false;
    for (layer_pixel, flat_pixel) in rgba.as_chunks::<4>().0.iter().zip(flat_rgb.as_chunks::<3>().0) {
        let alpha = u16::from(layer_pixel[3]);
        transparent |= alpha < 255;
        for channel in 0..3 {
            let on_white = (u16::from(layer_pixel[channel]) * alpha + 255 * (255 - alpha) + 127) / 255;
            if on_white != u16::from(flat_pixel[channel]) {
                return None;
            }
        }
    }
    transparent.then_some(rgba)
}

/// Copies only the intersection with the TIFF canvas. The size checks and PSD decoder guarantee
/// that each row and the result fit in memory.
fn copy_layer(width: u32, height: u32, rgba: &mut [u8], layer: &RgbaImage) {
    let left = i64::from(layer.left);
    let top = i64::from(layer.top);
    let x = left.max(0);
    let y = top.max(0);
    let right = (left + i64::from(layer.width)).min(i64::from(width));
    let bottom = (top + i64::from(layer.height)).min(i64::from(height));
    if right <= x || bottom <= y {
        return;
    }
    let pixels_per_row = (right - x) as usize;
    let src_x = (x - left) as usize;
    for row in y..bottom {
        let dst = (row as usize * width as usize + x as usize) * 4;
        let src = ((row - top) as usize * layer.width as usize + src_x) * 4;
        rgba[dst..dst + pixels_per_row * 4].copy_from_slice(&layer.data[src..src + pixels_per_row * 4]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, PixelData, PsdBuilder};

    #[test]
    fn recovery_rejects_nonzero_tails_and_layer_padding_in_either_byte_order() {
        let rgba = [1, 3, 5, 128];
        let flat = [128, 129, 130];
        let mut builder = PsdBuilder::new(1, 1).compression(Compression::Raw);
        builder.push_layer(LayerSpec::new("Raster layer", 0, 0, 1, 1, PixelData::Rgba8(rgba.to_vec())));
        builder.composite(PixelData::Rgba8(vec![255; 4]));
        let source = tiff::ImageSourceData::take_from_psd(&mut builder.build().unwrap());
        let mut body = Vec::new();
        source.layer_info.as_ref().unwrap().write_unpadded(&mut body, source.version).unwrap();
        for order in [tiff::ByteOrder::Big, tiff::ByteOrder::Little] {
            let (layers, warnings) = source.to_bytes(order).unwrap();
            assert!(warnings.is_empty());
            let recover = |layers: &[u8]| recover_single_layer_alpha(1, 1, &flat, layers, None, u64::MAX);
            assert_eq!(recover(&layers).as_deref(), Some(rgba.as_slice()));

            let mut zero_tail = layers.clone();
            zero_tail.extend_from_slice(&[0; 8]);
            let (parsed, warnings) = tiff::ImageSourceData::from_bytes(&zero_tail).unwrap();
            assert!(warnings.is_empty());
            assert_eq!(parsed.trailing, [0; 8]);
            assert_eq!(recover(&zero_tail).as_deref(), Some(rgba.as_slice()), "zero source tails allow recovery: {order:?}");

            let mut incomplete = layers.clone();
            incomplete.extend_from_slice(match order {
                tiff::ByteOrder::Big => b"8BIMLayr",
                tiff::ByteOrder::Little => b"MIB8ryaL",
            });
            let (parsed, warnings) = tiff::ImageSourceData::from_bytes(&incomplete).unwrap();
            assert!(warnings.is_empty());
            assert_eq!(parsed.trailing.len(), 8);
            assert!(parsed.trailing.iter().any(|&byte| byte != 0));
            assert!(recover(&incomplete).is_none(), "an incomplete additional layer block keeps the composite: {order:?}");

            // Write the body directly: ImageSourceData::to_bytes replaces model padding with zeros.
            for pad_len in 1..=3 {
                for nonzero in [false, true] {
                    let mut padded = body.clone();
                    padded.resize(padded.len() + pad_len, 0);
                    if nonzero {
                        *padded.last_mut().unwrap() = 1;
                    }
                    let mut big = tiff::SIGNATURE.to_vec();
                    crate::tagged::TaggedBlock::new(*b"Layr", padded).write(&mut big, source.version, 4).unwrap();
                    let layers = match order {
                        tiff::ByteOrder::Big => big,
                        tiff::ByteOrder::Little => {
                            let (blocks, warnings) =
                                tiff::transcode::transcode_blocks(&big[tiff::SIGNATURE.len()..], source.version, tiff::ByteOrder::Big, order)
                                    .unwrap();
                            assert!(warnings.is_empty());
                            [tiff::SIGNATURE.as_slice(), blocks.as_slice()].concat()
                        }
                    };
                    let (parsed, warnings) = tiff::ImageSourceData::from_bytes(&layers).unwrap();
                    assert!(warnings.is_empty());
                    let padding = parsed.layer_info.unwrap().padding.unwrap_or_default();
                    assert_eq!(padding.iter().any(|&byte| byte != 0), nonzero);
                    if nonzero {
                        assert!(recover(&layers).is_none(), "nonzero layer padding keeps the composite: {order:?}, {pad_len}");
                    } else {
                        assert_eq!(recover(&layers).as_deref(), Some(rgba.as_slice()), "zero layer padding allows recovery: {order:?}, {pad_len}");
                    }
                }
            }

            if order == tiff::ByteOrder::Little {
                let mut warned = layers;
                // A complete global block with a truncated Unicode payload is kept with a warning.
                warned.extend_from_slice(b"MIB8inul\x01\0\0\0\x01\0\0\0");
                let (parsed, warnings) = tiff::ImageSourceData::from_bytes(&warned).unwrap();
                assert!(!warnings.is_empty());
                assert!(parsed.trailing.is_empty());
                assert!(recover(&warned).is_none(), "parse warnings keep the composite");
            }
        }
    }

    #[test]
    fn recovery_requires_the_matching_white_composite_and_no_clipping_path() {
        let layer = vec![12, 200, 70, 255, 1, 3, 5, 128];
        let mut builder = PsdBuilder::new(2, 2).compression(Compression::Zip);
        builder.push_layer(LayerSpec::new("Raster layer", -1, 1, 2, 1, PixelData::Rgba8(layer)));
        builder.composite(PixelData::Rgba8(vec![255; 16]));
        let source = tiff::ImageSourceData::take_from_psd(&mut builder.build().unwrap());
        let (layers, warnings) = source.into_bytes(tiff::ByteOrder::Little).unwrap();
        assert!(warnings.is_empty());

        let mut flat = [255; 12];
        flat[6..9].copy_from_slice(&[128, 129, 130]);
        let recover = |flat: &[u8], resources, limit| recover_single_layer_alpha(2, 2, flat, &layers, resources, limit);
        let rgba = recover(&flat, None, u64::MAX).expect("the clipped layer matches the white composite");
        assert_eq!(rgba, [0, 0, 0, 0, 0, 0, 0, 0, 1, 3, 5, 128, 0, 0, 0, 0]);
        assert!(recover(&flat, None, 1).is_none(), "over-budget tags are ignored");
        let without_zip_buffer = 4 * 7 + layers.len() as u64 * 32 + 2 * 9;
        assert!(recover(&flat, None, without_zip_buffer).is_none(), "ZIP scratch space counts toward the allowance");
        assert!(recover(&flat[..11], None, u64::MAX).is_none(), "RGB data must match dimensions");

        let clip = resources::ImageResource::new(resources::ids::CLIPPING_PATH, vec![1, b'P']);
        let tags = tiff::resources_to_bytes(&[clip]).unwrap();
        assert!(recover(&flat, Some(&tags), u64::MAX).is_none(), "a named clipping path keeps the original composite");
        // A little-endian resource's ID and length are reversed too. Walk past an odd-length
        // preceding block rather than only checking the first resource's signature or ID.
        let metadata = resources::ImageResource::new(resources::ids::XMP, b"own".to_vec());
        for clipped in [false, true] {
            let mut records = vec![metadata.clone()];
            if clipped {
                records.push(resources::ImageResource::new(resources::ids::CLIPPING_PATH, vec![1, b'P']));
            }
            let big = tiff::resources_to_bytes(&records).unwrap();
            let (little, warnings) = tiff::transcode::transcode_resources(&big, tiff::ByteOrder::Big, tiff::ByteOrder::Little).unwrap();
            assert!(warnings.is_empty());
            assert!(little.starts_with(b"MIB8"));
            for tags in [&big, &little] {
                let recovered = recover_single_layer_alpha(2, 2, &flat, &layers, Some(tags), u64::MAX);
                if clipped {
                    assert!(recovered.is_none(), "a later named clipping path keeps the composite in either byte order");
                } else {
                    assert_eq!(recovered.as_deref(), Some(rgba.as_slice()), "ordinary metadata allows matching alpha recovery in either byte order");
                }
            }
        }
        flat[6] = 129;
        assert!(recover(&flat, None, u64::MAX).is_none(), "different stored colors forbid recovery");
    }
}

use craft_image_codecs::{exr_stream::Decoder, *};
use std::io::Cursor;

fn fixture(layout: ChannelLayout, sample: SampleType, compression: ExrCompression) -> Vec<u8> {
    let n = 31 * 35 * layout.channels();
    let values: Vec<f32> = (0..n)
        .map(|i| match i % 5 {
            0 => -0.25,
            1 => 3.5,
            2 => 0.0,
            3 => 0.0001,
            _ => 0.5,
        })
        .collect();
    let image = Image::from_f32(31, 35, layout, &values).unwrap().convert(layout, sample);
    encode(&image, Format::OpenExr, &EncodeOptions { exr_compression: compression, ..Default::default() }).unwrap()
}

#[test]
fn scanline_blocks_match_whole_decoder_at_each_layout_depth_and_compression() {
    for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
        for sample in [SampleType::F16, SampleType::F32] {
            for compression in [ExrCompression::None, ExrCompression::Rle, ExrCompression::Zip1, ExrCompression::Zip16, ExrCompression::Piz] {
                let bytes = fixture(layout, sample, compression);
                let reference = decode(&bytes).unwrap();
                let target = if layout.is_gray() { ChannelLayout::GrayA } else { ChannelLayout::Rgba };
                let reference = reference.convert(target, SampleType::F32);
                let mut stream = Decoder::new(Cursor::new(&bytes), &|| false).unwrap();
                assert_eq!(stream.info().all_half, sample == SampleType::F16);
                let row = 31 * target.channels() * 4;
                let mut actual = vec![0; reference.data().len()];
                let mut blocks = 0;
                while let Some(band) = stream.next_band(&|| false).unwrap() {
                    actual[band.y as usize * row..(band.y + band.height) as usize * row].copy_from_slice(&band.data);
                    blocks += 1;
                }
                assert_eq!(blocks, stream.info().blocks);
                assert_eq!(actual, reference.data(), "{layout:?}/{sample:?}/{compression:?}");
            }
        }
    }
}

fn change_window(bytes: &mut [u8], width: i32, height: i32) {
    let needle = b"dataWindow\0box2i\0\x10\0\0\0";
    let at = bytes.windows(needle.len()).position(|v| v == needle).unwrap() + needle.len();
    bytes[at + 8..at + 12].copy_from_slice(&(width - 1).to_le_bytes());
    bytes[at + 12..at + 16].copy_from_slice(&(height - 1).to_le_bytes());
}

/// A 2 x 2 half-float picture at `origin` in a square display window of side `display_size`, with
/// an alpha channel when `alpha` is set.
pub(crate) fn cropped_exr(display_size: usize, origin: (i32, i32), alpha: bool) -> Vec<u8> {
    let channels = [("R", 0.25), ("G", 0.5), ("B", 0.75), ("A", 1.0)];
    cropped_channels(display_size, origin, &channels[..if alpha { 4 } else { 3 }])
}

/// As [`cropped_exr`], with the half-float channels `channels`, each of one value.
fn cropped_channels(display_size: usize, origin: (i32, i32), channels: &[(&str, f32)]) -> Vec<u8> {
    use exr::prelude::{
        AnyChannel, AnyChannels, Blocks, Compression, Encoding, FlatSamples, ImageAttributes, IntegerBounds, Layer, LayerAttributes, LineOrder,
        WritableImage,
    };
    let channels = channels.iter().map(|(name, value)| AnyChannel::new(*name, FlatSamples::F16(vec![f16::from_f32(*value); 4])));
    let channels = AnyChannels::sort(channels.collect());
    let layer = Layer::new(
        (2, 2),
        LayerAttributes { layer_position: exr::math::Vec2(origin.0, origin.1), ..Default::default() },
        Encoding { compression: Compression::Uncompressed, blocks: Blocks::ScanLines, line_order: LineOrder::Increasing },
        channels,
    );
    let image = exr::image::Image::from_layers(ImageAttributes::new(IntegerBounds::new((0, 0), (display_size, display_size))), vec![layer]);
    let mut out = Cursor::new(Vec::new());
    image.write().to_buffered(&mut out).unwrap();
    out.into_inner()
}

/// Tiles, three sample types, a channel that is not shown and a display window larger than the data:
/// every sample is written to its own place, and the rest of the window stays 0.
#[test]
fn a_tiled_part_with_mixed_samples_lands_at_its_offset_on_the_display_window() {
    use exr::prelude::{
        AnyChannel, AnyChannels, Blocks, Compression, Encoding, FlatSamples, ImageAttributes, IntegerBounds, Layer, LayerAttributes, LineOrder,
        WritableImage,
    };
    const W: usize = 5;
    const H: usize = 3;
    let channels = vec![
        AnyChannel::new("R", FlatSamples::F16((0..W * H).map(|i| f16::from_f32(i as f32)).collect())),
        AnyChannel::new("G", FlatSamples::F32((0..W * H).map(|i| i as f32 + 0.5).collect())),
        AnyChannel::new("B", FlatSamples::U32((0..W * H).map(|i| i as u32 + 100).collect())),
        AnyChannel::new("Y", FlatSamples::F16((0..W * H).map(|i| f16::from_f32(-(i as f32))).collect())),
    ];
    let pixel = |i: usize| [i as f32, i as f32 + 0.5, i as f32 + 100.0];
    let layer = Layer::new(
        (W, H),
        LayerAttributes { layer_position: exr::math::Vec2(1, 3), ..Default::default() },
        Encoding { compression: Compression::ZIP1, blocks: Blocks::Tiles(exr::math::Vec2(2, 2)), line_order: LineOrder::Increasing },
        AnyChannels::sort(channels.into_iter().collect()),
    );
    let image = exr::image::Image::from_layers(ImageAttributes::new(IntegerBounds::new((-1, 2), (8, 6))), vec![layer]);
    let mut out = Cursor::new(Vec::new());
    image.write().to_buffered(&mut out).unwrap();
    let file = out.into_inner();

    let mut expected = vec![0.0; 8 * 6 * 3];
    for i in 0..W * H {
        let at = ((i / W + 1) * 8 + i % W + 2) * 3;
        expected[at..at + 3].copy_from_slice(&pixel(i));
    }
    let staged = Image::from_f32(8, 6, ChannelLayout::Rgb, &expected).unwrap();
    for image in [decode(&file).unwrap(), decode_exr_part(&file, 0, &DecodeOptions::default()).unwrap()] {
        assert_eq!((image.dimensions(), image.layout(), image.sample_type()), ((8, 6), ChannelLayout::Rgb, SampleType::F32));
        assert_eq!(image.data(), staged.data());
        assert_eq!(image.warnings, [DecodeWarning::DisplayWindowStage { stage: (8, 6), origin: (2, 1) }]);
    }
    // Named channels keep the data window's size, whatever the order of the names.
    let named = decode_exr_channels(&file, 0, &["B", "R", "G"], &DecodeOptions::default()).unwrap();
    let samples: Vec<f32> = (0..W * H).flat_map(pixel).collect();
    assert_eq!((named.dimensions(), named.layout(), named.sample_type()), ((5, 3), ChannelLayout::Rgb, SampleType::F32));
    assert_eq!(named.data(), Image::from_f32(5, 3, ChannelLayout::Rgb, &samples).unwrap().data());
    // One half-float channel stays half, unless a wider one is named with it.
    let luminance: Vec<f32> = (0..W * H).map(|i| -(i as f32)).collect();
    let gray = Image::from_f32(5, 3, ChannelLayout::Gray, &luminance).unwrap();
    for (names, sample) in [(&["Y"][..], SampleType::F16), (&["Y", "G"][..], SampleType::F32)] {
        let named = decode_exr_channels(&file, 0, names, &DecodeOptions::default()).unwrap();
        assert_eq!((named.layout(), named.sample_type()), (ChannelLayout::Gray, sample), "{names:?}");
        assert_eq!(named.data(), gray.convert(ChannelLayout::Gray, sample).data(), "{names:?}");
    }
}

#[test]
fn contained_display_stage_matches_whole_decode_and_preserves_half_samples() {
    let bytes = cropped_exr(4, (1, 1), true);
    let whole = decode(&bytes).unwrap();
    assert_eq!(whole.dimensions(), (4, 4));
    assert_eq!(whole.sample_type(), SampleType::F16);
    assert!(matches!(whole.warnings.first(), Some(DecodeWarning::DisplayWindowStage { stage: (4, 4), origin: (1, 1) })));
    let mut stream = Decoder::new(Cursor::new(&bytes), &|| false).unwrap();
    let expected = whole.convert(ChannelLayout::Rgba, SampleType::F32);
    let mut actual = vec![0; expected.data().len()];
    while let Some(band) = stream.next_band(&|| false).unwrap() {
        assert_eq!((band.x, band.width), (0, 4));
        let start = band.y as usize * 4 * 16;
        actual[start..start + band.data.len()].copy_from_slice(&band.data);
    }
    // Stream API emits F32 RGBA; compare values after widening the whole-file half samples.
    assert_eq!(actual, expected.data());
    for p in actual[..4 * 16].as_chunks::<16>().0 {
        assert_eq!(f32::from_le_bytes(p[12..16].try_into().unwrap()), 0.0);
    }
}

#[test]
fn oversized_contained_display_stage_is_rejected_by_both_decoders() {
    let bytes = cropped_exr(262_145, (0, 0), true);
    assert!(matches!(decode(&bytes), Err(CodecError::LimitExceeded(_))));
    assert!(matches!(Decoder::new(Cursor::new(bytes), &|| false), Err(CodecError::LimitExceeded(_))));
}

/// The default `max_alloc` has room for 12 bytes a pixel of this stage: enough for the 8 of gray and
/// alpha, and too little for the 16 of RGBA.
#[test]
fn a_streamed_display_stage_is_limited_by_the_size_of_its_bands() {
    let stream = |bytes: Vec<u8>| Decoder::new(Cursor::new(bytes), &|| false).map(|decoder| decoder.info().width as usize);
    let side = (Limits::default().max_alloc / 12).isqrt() as usize;
    assert_eq!(stream(cropped_channels(side, (1, 1), &[("Y", 0.5)])).unwrap(), side);
    assert!(matches!(stream(cropped_exr(side, (1, 1), true)), Err(CodecError::LimitExceeded(_))));
}

#[test]
fn opaque_display_padding_does_not_overwrite_rgb_channels() {
    let image = decode(&cropped_exr(4, (1, 1), false)).unwrap();
    assert_eq!(image.layout(), ChannelLayout::Rgb);
    let samples = image.to_f16_samples().unwrap();
    assert!(samples[..3].iter().all(|sample| *sample == f16::ZERO));
    assert_eq!(samples[15..18], [f16::from_f32(0.25), f16::from_f32(0.5), f16::from_f32(0.75)]);
}

#[test]
fn enormous_header_is_not_a_whole_image_allocation() {
    let mut bytes = fixture(ChannelLayout::Rgb, SampleType::F16, ExrCompression::Zip16);
    change_window(&mut bytes, 65536, 32768);
    assert!(matches!(decode(&bytes), Err(CodecError::LimitExceeded(ref message)) if message.contains("2147483648 pixels")));
    // Streaming gets as far as the now-truncated offset table, without a pixel allocation.
    assert!(matches!(Decoder::new(Cursor::new(bytes), &|| false), Err(CodecError::Malformed { .. })));
}

#[test]
fn cancellation_truncation_duplicate_offsets_and_forged_lengths_fail() {
    let bytes = fixture(ChannelLayout::Rgb, SampleType::F16, ExrCompression::Zip16);
    assert!(Decoder::new(Cursor::new(&bytes), &|| true).is_err());
    let mut decoder = Decoder::new(Cursor::new(&bytes), &|| false).unwrap();
    assert!(decoder.next_band(&|| true).is_err());
    for end in [0, 8, bytes.len() / 2] {
        assert!(Decoder::new(Cursor::new(&bytes[..end]), &|| false).and_then(|mut r| r.next_band(&|| false)).is_err());
    }
    // Locate the offset table by finding the validated header end.
    let mut input = Cursor::new(&bytes);
    let _ = exr::meta::MetaData::read_from_buffered(&mut input, false).unwrap();
    let at = input.position() as usize;
    let offset = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) as usize;
    let mut corrupt = bytes.clone();
    corrupt[offset + 4..offset + 8].copy_from_slice(&i32::MAX.to_le_bytes());
    assert!(Decoder::new(Cursor::new(corrupt), &|| false).unwrap().next_band(&|| false).is_err());
    let mut duplicate = bytes.clone();
    duplicate[at + 8..at + 16].copy_from_slice(&bytes[at..at + 8]);
    let mut decoder = Decoder::new(Cursor::new(duplicate), &|| false).unwrap();
    assert!(decoder.next_band(&|| false).unwrap().is_some());
    assert!(decoder.next_band(&|| false).is_err());
}

#[test]
fn hostile_metadata_is_bounded_and_mutated_inputs_never_panic() {
    let bytes = fixture(ChannelLayout::Rgb, SampleType::F16, ExrCompression::Zip16);
    let mut large = bytes.clone();
    let needle = b"channels\0chlist\0";
    let length = bytes.windows(needle.len()).position(|v| v == needle).unwrap() + needle.len();
    large[length..length + 4].copy_from_slice(&i32::MAX.to_le_bytes());
    assert!(matches!(Decoder::new(Cursor::new(large), &|| false), Err(CodecError::LimitExceeded(_))));
    let mut many = bytes[..8].to_vec();
    for _ in 0..4097 {
        many.extend_from_slice(b"z\0string\0\0\0\0\0");
    }
    many.push(0);
    assert!(matches!(Decoder::new(Cursor::new(many), &|| false), Err(CodecError::LimitExceeded(_))));
    // Small deterministic mutations cover headers, offsets and compressed payloads.
    for i in 0..256 {
        let mut corrupt = bytes.clone();
        let at = i * (bytes.len() - 1) / 255;
        corrupt[at] ^= 0xff;
        assert!(
            std::panic::catch_unwind(|| {
                if let Ok(mut decoder) = Decoder::new(Cursor::new(corrupt), &|| false) {
                    while let Ok(Some(_)) = decoder.next_band(&|| false) {}
                }
            })
            .is_ok(),
            "mutation at byte {at}"
        );
    }
}

#[test]
fn mixed_samples_and_offset_data_window_keep_coordinates_and_values() {
    use exr::prelude::{AnyChannel, AnyChannels, Blocks, Compression, Encoding, FlatSamples, Layer, LayerAttributes, LineOrder, WritableImage};
    let channels = AnyChannels::sort(
        vec![
            AnyChannel::new("R", FlatSamples::F16(vec![f16::from_f32(-0.25); 31 * 35])),
            AnyChannel::new("G", FlatSamples::F32(vec![3.5; 31 * 35])),
            AnyChannel::new("B", FlatSamples::U32(vec![42; 31 * 35])),
        ]
        .into_iter()
        .collect(),
    );
    let attributes = LayerAttributes { layer_position: exr::math::Vec2(-15, 40), ..Default::default() };
    let layer = Layer::new(
        (31, 35),
        attributes,
        Encoding { compression: Compression::ZIP16, blocks: Blocks::ScanLines, line_order: LineOrder::Decreasing },
        channels,
    );
    let mut bytes = Cursor::new(Vec::new());
    exr::image::Image::from_layer(layer).write().to_buffered(&mut bytes).unwrap();
    let mut decoder = Decoder::new(bytes, &|| false).unwrap();
    assert!(!decoder.info().all_half);
    let mut rows = 0;
    while let Some(band) = decoder.next_band(&|| false).unwrap() {
        assert_eq!(band.y, rows);
        rows += band.height;
        for p in band.data.as_chunks::<16>().0 {
            let v: Vec<f32> = p.as_chunks::<4>().0.iter().map(|s| f32::from_le_bytes(*s)).collect();
            assert_eq!(v, [-0.25, 3.5, 42.0, 1.0]);
        }
    }
    assert_eq!(rows, 35);
}

#[test]
fn unsupported_variants_stay_on_the_guarded_legacy_path() {
    let bytes = fixture(ChannelLayout::Rgb, SampleType::F16, ExrCompression::Zip16);
    for flag in [0x200_u32, 0x800, 0x1000] {
        let mut changed = bytes.clone();
        changed[4..8].copy_from_slice(&(2 | flag).to_le_bytes());
        assert!(matches!(Decoder::new(Cursor::new(changed), &|| false), Err(CodecError::Unsupported { .. })));
    }
    let mut custom = bytes[..8].to_vec();
    custom.extend_from_slice(b"chromaticities\0chromaticities\0\x20\0\0\0");
    for v in [0.64_f32, 0.33, 0.3, 0.6, 0.15, 0.06, 0.3127, 0.329] {
        custom.extend_from_slice(&v.to_le_bytes());
    }
    custom.extend_from_slice(&bytes[8..]);
    assert!(matches!(Decoder::new(Cursor::new(custom), &|| false), Err(CodecError::Unsupported { .. })));
}

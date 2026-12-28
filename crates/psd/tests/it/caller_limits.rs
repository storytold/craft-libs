//! Decoding within limits that the caller gives, above and below the defaults.

use craft_psd::filter_effects::{EffectsPlane, FilterEffectsItem};
use craft_psd::{
    ChannelData, ColorMode, Compression, FloatLimits, LayerMask, LayerRecord, LayerSpec, MaskData, MaskSpec, PixelData, PsdBuilder, PsdError,
    PsdFile, ReadAt, Rect, Source, Version,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The bytes a decode of a 4 × 4 gray plane of 8 bits gives.
const PLANE: u64 = 16;

fn over<T>(r: Result<T, PsdError>) -> bool {
    matches!(r, Err(PsdError::LimitExceeded(_)))
}

fn limits(pixels: u64, memory: u64, decoded_bytes: u64) -> FloatLimits {
    let mut l = FloatLimits::default();
    (l.pixels, l.memory, l.decoded_bytes) = (pixels, memory, decoded_bytes);
    l
}

/// A 4 × 4 file with one layer of the same size.
fn small() -> PsdFile {
    let mut b = PsdBuilder::new(4, 4);
    b.push_layer(LayerSpec::new("l", 0, 0, 4, 4, PixelData::Rgba8(vec![9; 64])));
    PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap()
}

/// Sizes past the default limit with only a few bytes behind them. The default limit refuses them;
/// a higher one gets as far as the missing data, so nothing of that size is allocated.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_higher_limit_admits_a_plane_past_the_default() {
    use craft_psd::compression::decode_planes_within;
    use craft_psd::pixels::{plane_to_u8_within, unpack_bits_within};
    use craft_psd::{ImageData, PlaneLayout};

    const SIDE: usize = 300_000;
    const HIGH: u64 = u64::MAX;
    let v = Version::Psb;
    let missing = |r: Result<Vec<u8>, PsdError>| {
        matches!(r, Err(PsdError::UnexpectedEof { .. } | PsdError::Decompress(_))) || panic!("{:?}", r.map(|v| v.len()))
    };
    let layout = PlaneLayout { planes: 1, width: SIDE, height: SIDE, depth: 8, version: v };
    assert!(over(layout.decoded_len()));
    assert_eq!(layout.decoded_len_within(HIGH).unwrap(), SIDE * SIDE);
    for c in [Compression::Raw, Compression::Zip] {
        assert!(missing(decode_planes_within(c, &[0; 4], &layout, HIGH)));
        let ch = ChannelData::new(0, Some(c), vec![0; 4]);
        assert!(over(ch.decode(SIDE, SIDE, 8, v)));
        assert!(missing(ch.decode_within(SIDE, SIDE, 8, v, HIGH)));
    }
    let zip = ChannelData::new(0, Some(Compression::Zip), vec![0; 4]);
    assert!(over(zip.row_decoder(SIDE, SIDE, 8, v)));
    assert!(missing(zip.row_decoder_within(SIDE, SIDE, 8, v, HIGH).map(|_| Vec::new())));
    assert!(over(unpack_bits_within(&[0], SIDE, SIDE, 1 << 33)));
    assert!(matches!(unpack_bits_within(&[0], SIDE, SIDE, HIGH), Err(PsdError::Invalid(_))));
    assert!(matches!(plane_to_u8_within(&[0], 1, SIDE, SIDE, HIGH), Err(PsdError::Invalid(_))));

    let mut file = small();
    file.header.version = v;
    (file.header.width, file.header.height) = (SIDE as u32, SIDE as u32);
    file.image_data = ImageData::new(Compression::Zip, vec![0; 4]);
    assert!(over(file.decode_merged()));
    assert!(missing(file.decode_merged_within(HIGH)));
    assert!(over(file.image_data.row_decoder(&file.header)));
    assert!(missing(file.image_data.row_decoder_within(&file.header, HIGH).map(|_| Vec::new())));
    assert!(over(file.composite_rgba8()));
    assert!(missing(file.composite_rgba8_within(HIGH).map(|i| i.data)));
    let default = FloatLimits::default();
    assert!(over(file.composite_f32_with_limits(&limits(default.pixels, HIGH, HIGH))));
    assert!(over(file.composite_f32_with_limits(&limits(HIGH, default.memory, HIGH))));
    assert!(over(file.composite_f32_with_limits(&limits(HIGH, HIGH, default.decoded_bytes))));
    assert!(missing(file.composite_f32_with_limits(&limits(HIGH, HIGH, HIGH)).map(|_| Vec::new())));

    let channels = [0, 1, 2, -2].map(|id| ChannelData::new(id, Some(Compression::Raw), vec![0; 4])).to_vec();
    file.layers_mut().push(LayerRecord { rect: Rect::from_xywh(0, 0, SIDE as u32, SIDE as u32), channels, ..Default::default() });
    let layer = file.layer(file.layers().len() - 1).unwrap();
    assert!(over(layer.channel_bytes(0)));
    assert!(missing(layer.channel_bytes_within(0, HIGH)));
    assert!(over(layer.rgba8()));
    assert!(missing(layer.rgba8_within(HIGH).map(|i| i.data)));
    assert!(over(layer.user_mask().unwrap()));
    assert!(missing(layer.user_mask_within(HIGH).unwrap().map(|i| i.data)));
}

#[test]
fn a_lower_limit_holds_at_its_boundary() {
    let file = small();
    let planes = PLANE * u64::from(file.header.channels);
    assert!(file.decode_merged_within(planes).is_ok());
    assert!(over(file.decode_merged_within(planes - 1)));
    // The RGBA output is 4 bytes a pixel.
    let rgba = planes.max(4 * PLANE);
    assert_eq!(file.composite_rgba8_within(rgba).unwrap(), file.composite_rgba8().unwrap());
    assert!(over(file.composite_rgba8_within(rgba - 1)));

    let layer = file.layer(0).unwrap();
    // The RGBA output and the planes count as 9 bytes a pixel in RGB.
    assert_eq!(layer.rgba8_within(9 * PLANE).unwrap(), layer.rgba8().unwrap());
    assert!(over(layer.rgba8_within(9 * PLANE - 1)));

    let ch = layer.record.channel(0).unwrap();
    let v = file.header.version;
    assert_eq!(ch.decode_within(4, 4, 8, v, PLANE).unwrap(), ch.decode(4, 4, 8, v).unwrap());
    assert!(over(ch.decode_within(4, 4, 8, v, PLANE - 1)));

    let plane = EffectsPlane::encode(Compression::Raw, &[7; 16], 4, 4, 8).unwrap();
    assert!(plane.decode_within(4, 4, 8, PLANE).is_ok());
    assert!(over(plane.decode_within(4, 4, 8, PLANE - 1)));
    let rect = Rect::from_xywh(0, 0, 4, 4);
    let mut item = FilterEffectsItem { id: "x".into(), version: 1, rect, depth: 8, max_channels: 0, slots: vec![], mask: None };
    assert!(item.decoded_mask_within(PLANE).is_none());
    item.mask = Some((rect, plane));
    assert_eq!(item.decoded_mask_within(PLANE).unwrap().unwrap(), item.decoded_mask().unwrap());
    assert!(over(item.decoded_mask_within(PLANE - 1).unwrap()));

    for depth in [12, 1 << 16] {
        item.depth = depth;
        assert!(matches!(item.decoded_mask_within(PLANE), Some(Err(PsdError::Unsupported(_)))));
    }
    item.depth = 8;
    item.mask.as_mut().unwrap().0.right = -1;
    assert!(matches!(item.decoded_mask_within(PLANE), Some(Err(PsdError::Invalid(_)))));
    let (mask_rect, plane) = item.mask.as_mut().unwrap();
    *mask_rect = rect;
    plane.data.clear();
    assert!(item.decoded_mask_within(PLANE).unwrap().is_err());
    assert!(item.decoded_mask().is_none());
}

#[test]
fn plane_to_u8_limits_the_output_at_each_depth() {
    use craft_psd::pixels::{f32_to_bytes, plane_to_u8_within};

    for (depth, bytes) in [(1, vec![0b1000_0000]), (8, vec![0, 255]), (16, vec![0, 0, 255, 255]), (32, f32_to_bytes(&[0.0, 1.0]))] {
        assert_eq!(plane_to_u8_within(&bytes, depth, 2, 1, 2).unwrap(), [0, 255], "depth {depth}");
        assert!(over(plane_to_u8_within(&bytes, depth, 2, 1, 1)), "depth {depth}");
    }
}

#[test]
fn a_16_bit_composite_counts_the_larger_decoded_planes() {
    let mut b = PsdBuilder::new(2, 1).depth(16);
    b.composite(PixelData::Rgba16([u16::MAX, 0, u16::MAX, u16::MAX].repeat(2)));
    let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
    let exact = 2 * 6;
    assert_eq!(file.composite_rgba8_within(exact).unwrap().data, [255, 0, 255, 255].repeat(2));
    assert!(over(file.composite_rgba8_within(exact - 1)));
}

#[test]
fn a_user_mask_counts_the_decoded_channel_and_output_together() {
    let mut b = PsdBuilder::new(2, 2).depth(16);
    let mut layer = LayerSpec::new("l", 0, 0, 2, 2, PixelData::Rgba16(vec![u16::MAX; 16]));
    layer.mask = Some(MaskSpec { rect: Rect::from_xywh(0, 1, 2, 1), data: vec![9, 250], default_color: 0, disabled: false });
    b.push_layer(layer);
    let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
    let layer = file.layer(0).unwrap();
    let exact = 2 * (2 + 1);
    assert_eq!(layer.user_mask_within(exact).unwrap().unwrap().data, [9, 250]);
    assert!(over(layer.user_mask_within(exact - 1).unwrap()));
}

/// Rows are read a band at a time: the limit is on each band, and the plane may be larger.
#[test]
fn a_row_decoder_limits_each_band() {
    let ch = ChannelData::encode(0, Compression::Rle, &[3; 16], 4, 4, 8, Version::Psd).unwrap();
    let dec = ch.row_decoder_within(4, 4, 8, Version::Psd, 8).unwrap();
    assert_eq!(dec.rows(2, 4).unwrap(), [3; 8]);
    assert!(over(dec.rows(1, 4)));
}

/// File bytes that count what is read from them.
struct Counted {
    bytes: Vec<u8>,
    read: AtomicU64,
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), PsdError> {
        self.read.fetch_add(buf.len() as u64, Ordering::Relaxed);
        self.bytes.read_at(offset, buf)
    }
}

#[test]
fn raw_merged_decode_reads_only_the_planes() {
    let mut bytes = PsdBuilder::new(4, 4).compression(Compression::Raw).to_bytes().unwrap();
    let trailing = [42; 7];
    bytes.extend(trailing);
    let counted = Arc::new(Counted { bytes, read: AtomicU64::new(0) });
    let mut file = PsdFile::from_source(Source::new(counted.clone())).unwrap();
    let total = PLANE * u64::from(file.header.channels);
    assert_eq!(file.image_data.stored.as_ref().unwrap().len, total + trailing.len() as u64);
    let before = counted.read.load(Ordering::Relaxed);
    let decoded = file.decode_merged_within(total).unwrap();
    assert_eq!(decoded, [255; 48]);
    assert_eq!(counted.read.load(Ordering::Relaxed) - before, total);

    // One byte short of the planes: nothing more is read.
    file.image_data.stored.as_mut().unwrap().len = total - 1;
    assert!(matches!(file.decode_merged_within(total), Err(PsdError::UnexpectedEof { needed: 1, .. })));
    assert_eq!(counted.read.load(Ordering::Relaxed) - before, total);
}

#[test]
fn raw_merged_row_decoder_limits_source_reads_by_band() {
    let bytes = PsdBuilder::new(4, 4).compression(Compression::Raw).to_bytes().unwrap();
    let counted = Arc::new(Counted { bytes, read: AtomicU64::new(0) });
    let file = PsdFile::from_source(Source::new(counted.clone())).unwrap();
    assert!(file.image_data.stored.is_some());
    assert!(file.image_data.encoded_len() > 8);
    let before = counted.read.load(Ordering::Relaxed);
    let decoder = file.image_data.row_decoder_within(&file.header, 8).unwrap();
    assert_eq!(counted.read.load(Ordering::Relaxed), before);
    assert_eq!(decoder.rows(1, 3).unwrap(), [255; 8]);
    assert_eq!(counted.read.load(Ordering::Relaxed) - before, 8);
    assert!(over(decoder.rows(1, 4)));
    assert_eq!(counted.read.load(Ordering::Relaxed) - before, 8);
}

/// A plane over the limit is refused before its bytes are read from the source.
#[test]
fn an_over_limit_plane_left_in_the_source_is_not_read() {
    for c in [Compression::Raw, Compression::Rle, Compression::Zip] {
        let mut b = PsdBuilder::new(4, 4).compression(c);
        b.push_layer(LayerSpec::new("l", 0, 0, 4, 4, PixelData::Rgba8(vec![9; 64])));
        let counted = Arc::new(Counted { bytes: b.to_bytes().unwrap(), read: AtomicU64::new(0) });
        let file = PsdFile::from_source(Source::new(counted.clone())).unwrap();
        let ch = &file.layers()[0].channels[0];
        assert!(ch.stored.is_some() && file.image_data.stored.is_some(), "{c:?}");
        let merged = PLANE * u64::from(file.header.channels);
        let before = counted.read.load(Ordering::Relaxed);
        assert!(over(ch.decode_within(4, 4, 8, file.header.version, PLANE - 1)));
        assert!(over(file.decode_merged_within(merged - 1)));
        if c == Compression::Zip {
            assert!(over(ch.row_decoder_within(4, 4, 8, file.header.version, PLANE - 1)));
            assert!(over(file.image_data.row_decoder_within(&file.header, merged - 1)));
        }
        assert_eq!(counted.read.load(Ordering::Relaxed), before, "{c:?}");
        assert_eq!(ch.decode_within(4, 4, 8, file.header.version, PLANE).unwrap(), [9; 16], "{c:?}");
        assert_eq!(file.decode_merged_within(merged).unwrap(), [255; 48], "{c:?}");
    }
}

#[test]
fn every_float_limit_is_used_for_layers() {
    let file = small();
    let whole = file.layer_f32(0, false).unwrap();
    let memory = 16 * 16 + 5 * 16;
    assert_eq!(file.layer_f32_with_limits(0, false, &limits(16, memory, PLANE)).unwrap(), whole);
    for less in [limits(15, memory, PLANE), limits(16, memory - 1, PLANE), limits(16, memory, PLANE - 1)] {
        assert!(over(file.layer_f32_with_limits(0, false, &less)), "{less:?}");
    }
}

#[test]
fn canvas_decode_checks_the_larger_layer_pixel_count() {
    let mut b = PsdBuilder::new(2, 2);
    b.push_layer(LayerSpec::new("l", 0, 0, 4, 4, PixelData::Rgba8(vec![255; 64])));
    let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
    assert!(file.layer_f32_with_limits(0, true, &limits(16, 256, PLANE)).is_ok());
    assert!(over(file.layer_f32_with_limits(0, true, &limits(8, 256, PLANE))));
}

#[test]
fn solid_color_fill_does_not_count_the_transparency_channel() {
    use craft_psd::descriptor::Value;
    use craft_psd::{Descriptor, TaggedBlock, VersionedDescriptor};

    let mut file = small();
    let layer = &mut file.layers_mut()[0];
    layer.channels.retain(|c| c.id == -1);
    assert_eq!(layer.channels.len(), 1);
    let color = Descriptor::new("RGBC").with("Rd  ", Value::Double(255.0)).with("Grn ", Value::Double(0.0)).with("Bl  ", Value::Double(0.0));
    let fill = VersionedDescriptor::new(Descriptor::new("null").with("Clr ", Value::Descriptor(color)));
    layer.blocks.push(TaggedBlock::new(*b"SoCo", fill.to_bytes()));

    let image = file.layer_f32_with_limits(0, false, &limits(16, 16 * 16, 0)).unwrap();
    assert_eq!(image.data, [[1.0, 0.0, 0.0, 1.0]; 16]);
}

fn masked_layer_bytes(disabled: bool) -> Vec<u8> {
    let mut b = PsdBuilder::new(4, 4).compression(Compression::Raw);
    let mut layer = LayerSpec::new("l", 0, 0, 4, 4, PixelData::Rgba8([255, 0, 0, 255].repeat(16)));
    layer.mask = Some(MaskSpec { rect: Rect::from_xywh(0, 0, 8, 8), data: vec![0; 64], default_color: 0, disabled });
    b.push_layer(layer);
    b.to_bytes().unwrap()
}

#[test]
fn a_disabled_mask_does_not_count_toward_layer_limits() {
    let file = PsdFile::from_bytes(&masked_layer_bytes(true)).unwrap();
    let image = file.layer_f32_with_limits(0, false, &limits(16, 16 * (16 + 5), PLANE)).unwrap();
    assert_eq!(image.data, [[1.0, 0.0, 0.0, 1.0]; 16]);
}

#[test]
fn an_oversized_source_mask_is_refused_before_any_channel_read() {
    let counted = Arc::new(Counted { bytes: masked_layer_bytes(false), read: AtomicU64::new(0) });
    let file = PsdFile::from_source(Source::new(counted.clone())).unwrap();
    let layer = &file.layers()[0];
    assert_eq!(layer.channel(0).unwrap().stored.as_ref().unwrap().len, PLANE);
    assert_eq!(layer.channel(-2).unwrap().stored.as_ref().unwrap().len, 64);
    let before = counted.read.load(Ordering::Relaxed);
    assert!(over(file.layer_f32_with_limits(0, false, &limits(64, 512, PLANE))));
    assert_eq!(counted.read.load(Ordering::Relaxed), before);
}

#[test]
fn a_pat_file_keeps_charges_when_a_later_pattern_fails() {
    use craft_psd::patterns::{PatternBudget, PsdPattern, parse_pat_file_with, write_pat_file};

    let pattern = PsdPattern {
        mode: 1,
        width: 2,
        height: 2,
        name: "Gray".into(),
        id: "gray".into(),
        palette: None,
        depth: 8,
        channels: vec![vec![7; 4]],
        alpha: None,
    };
    let bytes = write_pat_file(&[pattern.clone(), pattern]).unwrap();
    let mut budget = PatternBudget::with_limits(5, 0);
    assert!(over(parse_pat_file_with(&bytes, &mut budget)));
    assert_eq!(budget.decoded_left(), 1);
}

#[test]
fn a_cmyk_layer_counts_the_black_plane() {
    let mut b = PsdBuilder::new(2, 1).color_mode(ColorMode::Cmyk);
    b.push_layer(LayerSpec::new("l", 0, 0, 2, 1, PixelData::Cmyka8([0, 255, 0, 0, 255].repeat(2))));
    let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
    // Per pixel: RGBA output, one decoded byte, one float sample, and the float black plane.
    let exact = 2 * (16 + 1 + 4 + 4);
    assert_eq!(file.layer_f32_within(0, false, exact).unwrap().data, [[1.0, 0.0, 1.0, 1.0]; 2]);
    assert!(over(file.layer_f32_within(0, false, exact - 1)));
}

/// The limits count the channels that are decoded: transparency alone is, an extra channel isn't.
#[test]
fn a_layer_counts_the_channels_it_decodes() {
    let mut file = small();
    file.layers_mut()[0].channels.retain(|c| c.id == -1);
    let exact = 16 * 16 + 5 * 16;
    assert!(file.layer_f32_within(0, false, exact).is_ok());
    assert!(over(file.layer_f32_within(0, false, exact - 1)));

    file.layers_mut()[0].channels[0].id = 3;
    assert!(file.layer_f32_with_limits(0, false, &limits(16, 16 * 16, 0)).is_ok());
}

/// A mask is held as its plane and one row of floats.
#[test]
fn a_mask_counts_its_row_of_floats() {
    let mut file = small();
    let channels = vec![ChannelData::new(-2, Some(Compression::Raw), vec![0; 64])];
    let mask = MaskData::Mask(LayerMask::new(Rect::from_xywh(0, 0, 8, 8), 0, 0));
    file.layers_mut()[0] = LayerRecord { rect: Rect::from_xywh(0, 0, 4, 4), channels, mask, ..Default::default() };
    let exact = 16 * 16 + 64 + 4 * 8;
    assert!(file.layer_f32_within(0, false, exact).is_ok());
    assert!(over(file.layer_f32_within(0, false, exact - 1)));
}

/// The size of the mask is checked before any channel is decoded: the damaged color channel is
/// not reached.
#[test]
fn a_mask_over_a_limit_is_refused_before_the_layer_is_decoded() {
    let mut file = small();
    let channels = [0, -2].map(|id| ChannelData::new(id, Some(Compression::Raw), vec![0; 4])).to_vec();
    let mask = MaskData::Mask(LayerMask::new(Rect::from_xywh(0, 0, 8, 8), 0, 0));
    file.layers_mut()[0] = LayerRecord { rect: Rect::from_xywh(0, 0, 4, 4), channels, mask, ..Default::default() };
    assert!(matches!(file.layer_f32_with_limits(0, false, &limits(64, 1 << 20, 64)), Err(PsdError::UnexpectedEof { .. })));
    assert!(over(file.layer_f32_with_limits(0, false, &limits(63, 1 << 20, 64))));
    assert!(over(file.layer_f32_with_limits(0, false, &limits(64, 1 << 20, 63))));
}

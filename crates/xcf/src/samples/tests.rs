//! Independently chosen precision codes, component widths and byte orders.
use super::*;
use crate::Compression;
use crate::tests::{W, hierarchy};

fn f32_source_tile(data: &[u8], order: SampleOrder) -> SourceTile<'_> {
    SourceTile {
        x: 0,
        y: 0,
        width: 2,
        height: 1,
        drawable: SourceDrawable {
            width: 2,
            height: 1,
            channels: 4,
            indexed: false,
            precision: SourcePrecision { storage: Precision { bytes: 4, float: true, linear: true }, transfer: Transfer::Linear },
            sample_order: order,
        },
        data,
    }
}

#[test]
fn bulk_f32_delivery_preserves_every_source_bit_in_either_order() {
    // Includes signed zero, signed HDR, infinities, a subnormal and a NaN payload.
    let bits = [0x0000_0000u32, 0x8000_0000, 0xc020_0000, 0x4080_0000, 0x7f80_0000, 0xff80_0000, 0x0000_0001, 0x7fc1_2345];
    for order in [SampleOrder::BigEndian, SampleOrder::LittleEndian] {
        let bytes: Vec<_> =
            bits.iter().flat_map(|word| if order == SampleOrder::LittleEndian { word.to_le_bytes() } else { word.to_be_bytes() }).collect();
        let tile = f32_source_tile(&bytes, order);
        let mut samples = tile.f32_samples().unwrap().unwrap();
        assert_eq!(samples.len(), bits.len());
        assert_eq!(samples.next().unwrap().to_bits(), bits[0]);
        assert_eq!(samples.len(), bits.len() - 1);
        assert_eq!(samples.map(f32::to_bits).collect::<Vec<_>>(), bits[1..]);
        for (index, expected) in bits.into_iter().enumerate() {
            let SourceSample::F32(scalar) = tile.sample(index).unwrap() else { panic!("F32") };
            assert_eq!(scalar.to_bits(), expected, "bulk and scalar retain source bits");
        }
    }
}

#[test]
fn bulk_f32_delivery_requires_exact_checked_layout_and_does_not_reinterpret_other_storage() {
    for size in [0, 1, 28, 31, 33, 36] {
        let bytes = vec![0; size];
        assert!(f32_source_tile(&bytes, SampleOrder::BigEndian).f32_samples().is_err(), "size {size}");
    }
    let bytes = [0; 32];
    assert_eq!(f32_source_tile(&bytes, SampleOrder::BigEndian).f32_samples().unwrap().unwrap().len(), 8);
    let mut overflow = f32_source_tile(&[], SampleOrder::BigEndian);
    overflow.width = u32::MAX;
    overflow.height = u32::MAX;
    overflow.drawable.channels = usize::MAX;
    assert!(overflow.f32_samples().is_err());
    for storage in [
        Precision::GAMMA8,
        Precision { bytes: 4, float: false, linear: false },
        Precision { bytes: 2, float: true, linear: false },
        Precision { bytes: 8, float: true, linear: false },
    ] {
        let mut tile = f32_source_tile(&[], SampleOrder::LittleEndian);
        tile.drawable.precision.storage = storage;
        assert!(tile.f32_samples().unwrap().is_none());
    }
}

struct Source {
    version: u32,
    code: u32,
    bytes: usize,
    width: u32,
    height: u32,
    base: u32,
    kind: u32,
    channels: usize,
    compression: Compression,
    data: Vec<u8>,
    floating: bool,
    own_mask: bool,
    duplicate_attachment: Option<bool>,
    mask: Option<Vec<u8>>,
    channel: Option<Vec<u8>>,
}
impl Source {
    fn gray(code: u32, bytes: usize, data: Vec<u8>) -> Self {
        Self {
            version: 26,
            code,
            bytes,
            width: 1,
            height: 1,
            base: 1,
            kind: 2,
            channels: 1,
            compression: Compression::None,
            data,
            floating: false,
            own_mask: false,
            duplicate_attachment: None,
            mask: None,
            channel: None,
        }
    }
    fn write(&self) -> Vec<u8> {
        let mut w = W::new(self.version);
        for word in [self.width, self.height, self.base] {
            w.u32(word);
        }
        if self.version >= 4 {
            w.u32(self.code);
        }
        let compression = match self.compression {
            Compression::None => 0,
            Compression::Rle => 1,
            Compression::Zlib => 2,
        };
        w.prop(17, &[compression]);
        w.end();
        let layer = w.slot();
        let owner = (self.floating && self.mask.is_some() && !self.own_mask).then(|| w.slot());
        w.ptr(0);
        let channel = self.channel.as_ref().map(|_| w.slot());
        w.ptr(0);
        if self.version >= 18 {
            w.ptr(0);
        }
        let at = w.out.len();
        w.patch(layer, at);
        for word in [self.width, self.height, self.kind] {
            w.u32(word);
        }
        w.string("Source");
        let attachment = self.floating.then(|| {
            let zero: &[u8] = if w.wide { &[0; 8] } else { &[0; 4] };
            if self.duplicate_attachment == Some(true) {
                w.prop(5, zero);
            }
            let slot = w.out.len() + 8;
            w.prop(5, zero);
            if self.duplicate_attachment == Some(false) {
                w.prop(5, zero);
            }
            slot
        });
        w.end();
        let pixels = w.slot();
        let mut mask = w.slot();
        if self.version >= 20 {
            w.ptr(0);
        }
        let at = hierarchy(&mut w, self.width, self.height, self.channels * self.bytes, &self.data, self.compression);
        w.patch(pixels, at);
        if let Some(owner) = owner {
            w.patch(owner, w.out.len());
            let indexed = self.base == 2;
            for word in [self.width, self.height, if indexed { 4 } else { 0 }] {
                w.u32(word);
            }
            w.string("Mask owner");
            w.end();
            let pixels = w.slot();
            mask = w.slot();
            if self.version >= 20 {
                w.ptr(0);
            }
            let bpp = self.bytes * if indexed { 1 } else { 3 };
            let data = vec![0; self.width as usize * self.height as usize * bpp];
            let at = hierarchy(&mut w, self.width, self.height, bpp, &data, self.compression);
            w.patch(pixels, at);
        }
        for (slot, name, data, selection) in self
            .mask
            .as_ref()
            .map(|data| (mask, "Mask", data, false))
            .into_iter()
            .chain(channel.zip(self.channel.as_ref()).map(|(slot, data)| (slot, "Selection", data, true)))
        {
            let at = w.out.len();
            w.patch(slot, at);
            if let Some(target) = attachment {
                w.patch(target, at);
            }
            w.u32(self.width);
            w.u32(self.height);
            w.string(name);
            if selection {
                w.prop(4, &[]);
            }
            w.end();
            let pixels = w.slot();
            let at = hierarchy(&mut w, self.width, self.height, self.bytes, data, self.compression);
            w.patch(pixels, at);
        }
        w.out
    }
}
const GO: &dyn Fn() -> bool = &|| true;
fn options(order: SampleOrder) -> SampleOptions {
    SampleOptions { historical_order: HistoricalOrder::Explicit(order) }
}

#[test]
fn historical_sample_choice_is_independent_of_structural_pointer_width() {
    for (version, code) in [(4, 1), (5, 250), (6, 250), (7, 250), (10, 250), (11, 250)] {
        for order in [SampleOrder::BigEndian, SampleOrder::LittleEndian] {
            let expected = [0x1234u16, 0xabcd];
            let data =
                expected.into_iter().flat_map(|v| if order == SampleOrder::LittleEndian { v.to_le_bytes() } else { v.to_be_bytes() }).collect();
            let mut source = Source::gray(code, 2, data);
            source.width = 2;
            source.version = version;
            let bytes = source.write();
            let reader = Xcf::parse(&bytes).unwrap();
            assert_eq!(reader.historical_sample_order_request().unwrap().version, version);
            let mut budget = 4;
            let mut visited = false;
            let missing = SampleOptions { historical_order: HistoricalOrder::RequireExplicit };
            assert!(
                reader
                    .visit_layer_tiles(0, missing, &mut budget, GO, |_| {
                        visited = true;
                        Ok(())
                    })
                    .is_err()
            );
            assert!(!visited);
            assert_eq!(budget, 4);
            let mut actual = Vec::new();
            reader
                .visit_layer_tiles(0, options(order), &mut budget, GO, |tile| {
                    for i in 0..2 {
                        actual.push(tile.sample(i)?);
                    }
                    Ok(())
                })
                .unwrap();
            assert_eq!(actual, expected.map(SourceSample::U16));
            assert_eq!(budget, 0);
            // Additive defaults retain the old BE-normalized f32 API exactly.
            let mut legacy_budget = usize::MAX;
            let legacy = reader.layer_pixels(0, &mut legacy_budget, GO).unwrap().unwrap();
            let mut default = Vec::new();
            let mut default_budget = usize::MAX;
            reader
                .visit_layer_tiles(0, SampleOptions::default(), &mut default_budget, GO, |tile| {
                    for i in 0..2 {
                        default.push(tile.sample(i)?.normalized_f64() as f32);
                    }
                    Ok(())
                })
                .unwrap();
            assert_eq!(default, legacy.data);
        }
    }
}

#[test]
fn legacy_parsers_reject_perceptual_float_but_accept_profile_float() {
    for code in [650, 675] {
        let mut source = Source::gray(code, 4, 0.375_f32.to_be_bytes().to_vec());
        source.version = 12;
        let bytes = source.write();
        assert_eq!(Xcf::parse(&bytes).is_ok(), code == 650);
        assert_eq!(Xcf::parse_with(&bytes, GO).is_ok(), code == 650);
    }
}

#[test]
fn legacy_float_samples_need_the_header_transfer_to_distinguish_perceptual_values() {
    let value = 0.375_f32;
    let mut previous = None;
    for (code, transfer) in [(650, Transfer::Nonlinear), (675, Transfer::Perceptual)] {
        let mut source = Source::gray(code, 4, value.to_be_bytes().to_vec());
        source.version = 12;
        let bytes = source.write();
        let reader = Xcf::parse_with_source_precision(&bytes, GO).unwrap();
        let stored = reader.image().precision;
        assert!(!stored.linear);
        if let Some(other) = previous {
            assert_eq!(stored, other);
        }
        previous = Some(stored);
        assert_eq!(reader.source_precision().transfer, transfer);
        assert_eq!(reader.layer_pixels(0, &mut 4, GO).unwrap().unwrap().data, [value]);
    }
}

#[test]
fn modern_samples_ignore_historical_overrides_and_keep_perceptual_transfer() {
    for (code, data, expected, transfer) in [
        (250, 0x1234u16.to_be_bytes().to_vec(), SourceSample::U16(0x1234), Transfer::Nonlinear),
        (675, 0.375f32.to_be_bytes().to_vec(), SourceSample::F32(0.375), Transfer::Perceptual),
    ] {
        let mut budget = data.len();
        let mut source = Source::gray(code, budget, data);
        source.version = 12;
        let bytes = source.write();
        let reader = Xcf::parse_with_source_precision(&bytes, GO).unwrap();
        assert!(reader.historical_sample_order_request().is_none());
        let info = reader
            .visit_layer_tiles(0, options(SampleOrder::LittleEndian), &mut budget, GO, |tile| {
                assert_eq!(tile.drawable.sample_order, SampleOrder::BigEndian);
                assert_eq!(tile.sample(0)?, expected);
                Ok(())
            })
            .unwrap()
            .unwrap();
        assert_eq!(info.precision.transfer, transfer);
        assert_eq!(budget, 0);
    }
}

#[test]
fn typed_samples_keep_uint32_endpoints_f64_precision_and_signed_hdr() {
    let cases = [
        (350, 4, [0u32, u32::MAX].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>()),
        (550, 2, [0x8000u16, 0x4200].into_iter().flat_map(u16::to_be_bytes).collect()),
        (650, 4, [-2.5f32, 4.25].into_iter().flat_map(f32::to_be_bytes).collect()),
        (750, 8, [-0.0f64, 1.0 + f64::EPSILON].into_iter().flat_map(f64::to_be_bytes).collect()),
    ];
    for (code, width, data) in cases {
        let mut source = Source::gray(code, width, data.clone());
        source.width = 2;
        let bytes = source.write();
        let reader = Xcf::parse(&bytes).unwrap();
        let mut budget = data.len();
        let mut actual = Vec::new();
        reader
            .visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
                assert_eq!(tile.data, data);
                for i in 0..2 {
                    actual.push(tile.sample(i)?);
                }
                assert!(tile.sample(2).is_err());
                assert!(tile.sample(usize::MAX).is_err());
                Ok(())
            })
            .unwrap();
        match code {
            350 => assert_eq!(actual, [SourceSample::U32(0), SourceSample::U32(u32::MAX)]),
            550 => assert_eq!(actual, [SourceSample::F16(0x8000), SourceSample::F16(0x4200)]),
            650 => assert_eq!(actual, [SourceSample::F32(-2.5), SourceSample::F32(4.25)]),
            750 => {
                assert_eq!(actual[0].normalized_f64().to_bits(), (-0.0f64).to_bits());
                assert_eq!(actual[1], SourceSample::F64(1.0 + f64::EPSILON));
            }
            _ => panic!("unexpected precision test case"),
        }
        assert_eq!(budget, 0);
    }
}

#[test]
fn layer_masks_and_channels_share_order_and_exact_source_budget() {
    let mut source = Source::gray(650, 4, (-2.5f32).to_be_bytes().to_vec());
    source.mask = Some(1.25f32.to_be_bytes().to_vec());
    source.channel = Some((-0.25f32).to_be_bytes().to_vec());
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    let mut budget = 12;
    reader
        .visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
            assert_eq!(tile.sample(0)?, SourceSample::F32(-2.5));
            Ok(())
        })
        .unwrap();
    let (mask, _) = reader
        .visit_layer_mask_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
            assert_eq!(tile.sample(0)?, SourceSample::F32(1.25));
            Ok(())
        })
        .unwrap()
        .unwrap();
    assert_eq!(mask.name, "Mask");
    let (channel, _) = reader
        .visit_channel_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
            assert_eq!(tile.sample(0)?, SourceSample::F32(-0.25));
            Ok(())
        })
        .unwrap();
    assert!(channel.selection);
    assert_eq!(budget, 0);
}

#[test]
fn edge_tiles_have_bounded_scratch_and_budget_refusal_precedes_callbacks() {
    let mut source = Source::gray(150, 1, (0..65 * 2).map(|i| (i % 251) as u8).collect());
    source.width = 65;
    source.height = 2;
    for compression in [Compression::None, Compression::Rle, Compression::Zlib] {
        source.compression = compression;
        let bytes = source.write();
        let reader = Xcf::parse(&bytes).unwrap();
        let mut seen = Vec::new();
        let mut budget = 129;
        assert!(
            reader.visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |_| { panic!("budget refusal precedes publication") }).is_err()
        );
        assert_eq!(budget, 129);
        budget = 130;
        reader
            .visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
                seen.push((tile.x, tile.y, tile.width, tile.height, tile.data.len()));
                assert!(tile.data.len() <= 64 * 64);
                Ok(())
            })
            .unwrap();
        assert_eq!(seen, [(0, 0, 64, 2, 128), (64, 0, 1, 2, 2)]);
        assert_eq!(budget, 0);
        let mut callbacks = 0;
        let mut budget = 130;
        assert!(matches!(
            reader.visit_layer_tiles(0, SampleOptions::default(), &mut budget, &|| false, |_| {
                callbacks += 1;
                Ok(())
            }),
            Err(Error::Cancelled)
        ));
        assert_eq!(callbacks, 0);
        assert_eq!(budget, 130);
        let go = std::cell::Cell::new(true);
        let mut callbacks = 0;
        let mut budget = 130;
        assert!(matches!(
            reader.visit_layer_tiles(0, SampleOptions::default(), &mut budget, &|| go.get(), |_| {
                callbacks += 1;
                go.set(false);
                Ok(())
            }),
            Err(Error::Cancelled)
        ));
        assert_eq!(callbacks, 1, "cancellation between tiles stops later publication");
        assert_eq!(budget, 0, "admitted work stays spent after cancellation");
        let mut budget = 130;
        assert!(matches!(reader.visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |_| Err(Error::Cancelled)), Err(Error::Cancelled)));
        assert_eq!(budget, 0, "already admitted work is not refunded");
    }
}

#[test]
fn opaque_rgb_and_indexed_source_components_are_not_synthesized_or_expanded() {
    let mut source = Source::gray(650, 4, [-2.0f32, 3.0, 0.5].into_iter().flat_map(f32::to_be_bytes).collect());
    source.base = 0;
    source.kind = 0;
    source.channels = 3;
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    let mut budget = 12;
    reader
        .visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
            assert_eq!(tile.drawable.channels, 3);
            assert_eq!(tile.sample(0)?, SourceSample::F32(-2.0));
            assert_eq!(tile.sample(1)?, SourceSample::F32(3.0));
            Ok(())
        })
        .unwrap();
    let mut source = Source::gray(150, 1, vec![7, 128]);
    source.base = 2;
    source.kind = 5;
    source.channels = 2;
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    let mut budget = 2;
    reader
        .visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
            assert!(tile.drawable.indexed);
            assert_eq!(tile.drawable.channels, 2);
            assert_eq!(tile.data, [7, 128]);
            Ok(())
        })
        .unwrap();
    let mut legacy_budget = 16;
    let legacy = reader.layer_pixels(0, &mut legacy_budget, GO).unwrap().unwrap();
    assert_eq!(legacy.channels, 4);
    assert_eq!(legacy.data, [7. / 255., 7. / 255., 7. / 255., 128. / 255.]);
}

#[test]
fn zero_first_tile_delivers_bounded_zero_source_tiles_without_following_later_bytes() {
    let mut source = Source::gray(150, 1, vec![7; 65]);
    source.width = 65;
    let mut bytes = source.write();
    let parsed = Xcf::parse(&bytes).unwrap();
    let mut hierarchy = parsed.c.at(parsed.image.layers[0].hierarchy);
    hierarchy.take(12).unwrap();
    let level = hierarchy.ptr().unwrap();
    let first = level + 8;
    let mut stored = Vec::new();
    parsed
        .visit_layer_tiles(0, SampleOptions::default(), &mut 65, GO, |tile| {
            stored.extend_from_slice(tile.data);
            Ok(())
        })
        .unwrap();
    assert_eq!(stored, [7; 65]);
    bytes[first..first + 8].fill(0);
    let reader = Xcf::parse(&bytes).unwrap();
    let mut budget = 65;
    let mut seen = Vec::new();
    reader
        .visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
            assert!(tile.data.iter().all(|v| *v == 0));
            seen.push((tile.x, tile.width, tile.data.len()));
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, [(0, 64, 64), (64, 1, 1)]);
    assert_eq!(budget, 0);
    let mut legacy_budget = 260;
    assert!(reader.layer_pixels(0, &mut legacy_budget, GO).is_err(), "legacy compatibility keeps its previous zero-first rejection");
}

#[test]
fn historical_float_layers_masks_and_channels_use_one_explicit_order() {
    for (version, code, sample_bytes) in [(4, 3, 2), (5, 400, 2), (11, 550, 2), (4, 4, 4), (5, 500, 4), (11, 650, 4)] {
        for order in [SampleOrder::BigEndian, SampleOrder::LittleEndian] {
            let little = order == SampleOrder::LittleEndian;
            let encode = |half: u16, single: f32| {
                if sample_bytes == 2 {
                    if little { half.to_le_bytes().to_vec() } else { half.to_be_bytes().to_vec() }
                } else if little {
                    single.to_le_bytes().to_vec()
                } else {
                    single.to_be_bytes().to_vec()
                }
            };
            let mut source = Source::gray(code, sample_bytes, encode(0xc000, -2.0));
            source.version = version;
            source.mask = Some(encode(0x3d00, 1.25));
            source.channel = Some(encode(0xb400, -0.25));
            let bytes = source.write();
            let reader = Xcf::parse(&bytes).unwrap();
            let mut budget = sample_bytes * 3;
            reader
                .visit_layer_tiles(0, options(order), &mut budget, GO, |tile| {
                    assert_eq!(tile.sample(0)?.normalized_f64(), -2.0);
                    Ok(())
                })
                .unwrap();
            reader
                .visit_layer_mask_tiles(0, options(order), &mut budget, GO, |tile| {
                    assert_eq!(tile.sample(0)?.normalized_f64(), 1.25);
                    Ok(())
                })
                .unwrap();
            reader
                .visit_channel_tiles(0, options(order), &mut budget, GO, |tile| {
                    assert_eq!(tile.sample(0)?.normalized_f64(), -0.25);
                    Ok(())
                })
                .unwrap();
            assert_eq!(budget, 0);
        }
    }
}

#[test]
fn oversized_caller_budget_cannot_lift_the_source_drawable_limit() {
    let source = Source::gray(150, 1, vec![1]);
    let mut bytes = source.write();
    let hierarchy = Xcf::parse(&bytes).unwrap().image.layers[0].hierarchy;
    // Exceed 1 GiB without overflowing a 32-bit usize before the limit check.
    let (width, height) = (65_536u32, 16_385u32);
    bytes[hierarchy..hierarchy + 4].copy_from_slice(&width.to_be_bytes());
    bytes[hierarchy + 4..hierarchy + 8].copy_from_slice(&height.to_be_bytes());
    let mut reader = Xcf::parse(&bytes).unwrap();
    reader.image.layers[0].width = width;
    reader.image.layers[0].height = height;
    let mut budget = usize::MAX;
    let error = reader.visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |_| panic!("refuse before following the level")).unwrap_err();
    assert!(error.to_string().contains("source pixel limit"));
    assert_eq!(budget, usize::MAX);
}

#[test]
fn source_tiles_before_the_level_table_cannot_consume_its_dimensions() {
    for complete in [false, true] {
        let source = Source::gray(150, 1, vec![0]);
        let mut file = W { out: source.write(), wide: true };
        let hierarchy = file.out.len();
        for value in [2, 1, 1] {
            file.u32(value);
        }
        let level_slot = file.slot();
        file.ptr(0);
        let pixels_at = file.out.len();
        file.out.push(22);
        if complete {
            file.out.push(44);
        }
        let level = file.out.len();
        file.patch(level_slot, level);
        file.u32(2);
        file.u32(1);
        file.ptr(pixels_at);
        file.ptr(0);
        let xcf = Xcf::parse(&file.out).unwrap();
        let mut visited = Vec::new();
        let result = xcf.visit_hierarchy(
            VisitTarget { pointer: hierarchy, channels: 1, indexed: false, dimensions: Some((2, 1)) },
            SampleOrder::BigEndian,
            &mut 2,
            &|| true,
            |tile| {
                visited.extend_from_slice(tile.data);
                Ok(())
            },
        );
        if complete {
            result.unwrap();
            assert_eq!(visited, [22, 44]);
        } else {
            assert!(result.is_err());
            assert!(visited.is_empty());
        }
    }
}

#[test]
fn opt_in_parser_rejects_unverified_perceptual_headers() {
    for (version, code, bytes) in [(13, 675, 4), (26, 675, 4), (12, 175, 1), (12, 275, 2), (12, 375, 4), (12, 575, 2), (12, 775, 8)] {
        let mut source = Source::gray(code, bytes, vec![0; bytes]);
        source.version = version;
        let file = source.write();
        let result = Xcf::parse_with_source_precision(&file, GO);
        assert!(matches!(result, Err(Error::Invalid(message)) if message.contains("unknown precision")), "v{version} code {code}");
    }
}

#[test]
fn undocumented_perceptual_headers_are_not_inferred_from_the_suffix() {
    for code in [175, 275, 375, 575, 775] {
        assert!(Precision::from_header(12, code).is_err(), "unverified code {code}");
    }
    for version in [7, 11, 13, 26] {
        assert!(Precision::from_header(version, 675).is_err(), "unverified XCF {version}");
    }
}

#[test]
fn visitor_rejects_a_tile_pointer_into_the_hierarchy_before_delivery() {
    let mut bytes = Source::gray(150, 1, vec![7]).write();
    let parsed = Xcf::parse(&bytes).unwrap();
    let header = parsed.image.layers[0].hierarchy;
    let mut hierarchy = parsed.c.at(header);
    hierarchy.take(12).unwrap();
    let first = hierarchy.ptr().unwrap() + 8;
    bytes[first..first + 8].copy_from_slice(&(header as u64).to_be_bytes());
    let reader = Xcf::parse(&bytes).unwrap();
    let result = reader.visit_layer_tiles(0, SampleOptions::default(), &mut 1, GO, |_| panic!("metadata must never reach the visitor"));
    assert!(result.is_err());
}

#[test]
fn scalar_sample_respects_the_declared_component_count() {
    let mut tile = f32_source_tile(&[7, 8], SampleOrder::BigEndian);
    tile.width = 1;
    tile.drawable.channels = 1;
    tile.drawable.precision.storage = Precision::GAMMA8;
    assert_eq!(tile.sample(0).unwrap(), SourceSample::U8(7));
    assert!(tile.sample(1).is_err());
    tile.height = 0;
    assert!(tile.sample(0).is_err());
    tile.height = 2;
    tile.drawable.channels = usize::MAX;
    assert!(tile.sample(0).is_err());
}

#[test]
fn refused_order_does_not_charge_channel_or_mask_metadata() {
    let mut src = Source::gray(250, 2, vec![0, 1]);
    src.version = 11;
    src.channel = Some(vec![0, 2]);
    src.mask = Some(vec![0, 3]);
    let bytes = src.write();
    let retry = Xcf::parse(&bytes).unwrap();
    let direct = Xcf::parse(&bytes).unwrap();
    let start = retry.meta_budget.get();
    let mut budget = 4;
    let ask = SampleOptions { historical_order: HistoricalOrder::RequireExplicit };
    assert!(retry.visit_channel_tiles(0, ask, &mut budget, GO, |_| panic!()).is_err());
    assert!(retry.visit_layer_mask_tiles(0, ask, &mut budget, GO, |_| panic!()).is_err());
    assert_eq!(retry.meta_budget.get(), start);
    assert_eq!(budget, 4);
    for reader in [&retry, &direct] {
        let explicit = options(SampleOrder::BigEndian);
        let mut remaining = budget;
        reader.visit_channel_tiles(0, explicit, &mut remaining, GO, |_| Ok(())).unwrap();
        reader.visit_layer_mask_tiles(0, explicit, &mut remaining, GO, |_| Ok(())).unwrap().unwrap();
        assert_eq!(remaining, 0);
        assert_eq!(reader.meta_budget.get(), start - "SelectionMask".len());
    }
}

#[test]
fn hierarchy_terminator_cannot_be_a_tile() {
    let mut bytes = Source::gray(150, 1, vec![7]).write();
    let parsed = Xcf::parse(&bytes).unwrap();
    let mut h = parsed.c.at(parsed.image.layers[0].hierarchy);
    h.take(12).unwrap();
    let first = h.ptr().unwrap() + 8;
    let terminator = h.pos as u64;
    bytes[first..first + 8].copy_from_slice(&terminator.to_be_bytes());
    let reader = Xcf::parse(&bytes).unwrap();
    assert!(reader.visit_layer_tiles(0, SampleOptions::default(), &mut 1, GO, |_| panic!("metadata delivered")).is_err());
    assert!(reader.layer_pixels(0, &mut 4, GO).is_err());
}

#[test]
fn empty_level_sentinel_cannot_overlap_the_hierarchy() {
    let mut source = Source::gray(150, 1, vec![7]);
    source.version = 0;
    let mut file = W { out: source.write(), wide: false };
    let level = file.out.len();
    file.u32(1);
    file.u32(1);
    file.out.push(0);
    let pointer = file.out.len();
    for value in [1, 1, 1] {
        file.u32(value);
    }
    file.ptr(level);
    file.ptr(0);
    let reader = Xcf::parse(&file.out).unwrap();
    let target = VisitTarget { pointer, channels: 1, indexed: false, dimensions: Some((1, 1)) };
    assert!(reader.visit_hierarchy(target, SampleOrder::BigEndian, &mut 1, GO, |_| panic!("overlapping level")).is_err());
}

#[test]
fn gray_alpha_requires_a_floating_attachment_in_rgb_and_indexed_images() {
    for base in [0, 2] {
        let mut src = Source::gray(150, 1, vec![64, 192]);
        src.base = base;
        src.kind = 3;
        src.channels = 2;
        assert!(Xcf::parse(&src.write()).is_err());
        src.floating = true;
        assert!(Xcf::parse(&src.write()).is_err());
        for version in [10, 26] {
            src.version = version;
            for channel in [true, false] {
                src.channel = channel.then(|| vec![42]);
                src.mask = (!channel).then(|| vec![42]);
                let bytes = src.write();
                let reader = Xcf::parse(&bytes).unwrap();
                let mut data = Vec::new();
                let info = reader
                    .visit_layer_tiles(0, SampleOptions::default(), &mut 2, GO, |tile| {
                        data.extend_from_slice(tile.data);
                        Ok(())
                    })
                    .unwrap()
                    .unwrap();
                assert_eq!(data, [64, 192]);
                assert_eq!(info.channels, 2);
                assert!(!info.indexed);
                let pixels = reader.layer_pixels(0, &mut 8, GO).unwrap().unwrap();
                assert_eq!(pixels.channels, 2);
                let mut invalid = bytes;
                let property = invalid.windows(7).position(|w| w == b"Source\0").unwrap() + 7 + 8;
                let width = if version >= 11 { 8 } else { 4 };
                invalid[property..property + width].fill(0);
                invalid[property + width - 1] = 1;
                assert!(Xcf::parse(&invalid).is_err(), "unrelated nonzero attachment");
            }
        }
    }
}

#[test]
fn hierarchy_pointer_scan_is_bounded_and_requires_a_terminator() {
    for version in [0, 26] {
        for (count, terminated, valid) in [(1, false, false), (0, true, false), (3, true, true), (32, true, true), (33, true, false)] {
            let mut file = W::new(version);
            let start = file.out.len();
            for offset in 1..=count {
                file.ptr(offset);
            }
            if terminated {
                file.ptr(0);
            }
            let mut cursor = crate::Cursor { b: &file.out, pos: start, wide: file.wide };
            let result = cursor.first_level();
            if valid {
                assert_eq!(result.unwrap(), 1);
                assert_eq!(cursor.pos, file.out.len());
            } else {
                assert!(result.is_err());
            }
        }
    }
}

#[test]
fn floating_selection_cannot_own_its_mask() {
    let mut src = Source::gray(150, 1, vec![64, 192]);
    src.base = 0;
    src.kind = 3;
    src.channels = 2;
    src.floating = true;
    src.own_mask = true;
    src.mask = Some(vec![42]);
    assert!(Xcf::parse(&src.write()).is_err());
}

#[test]
fn conflicting_attachments_are_rejected_in_either_order() {
    let mut src = Source::gray(150, 1, vec![64, 192]);
    src.base = 0;
    src.kind = 3;
    src.channels = 2;
    src.floating = true;
    src.channel = Some(vec![42]);
    for zero_first in [false, true] {
        src.duplicate_attachment = Some(zero_first);
        assert!(Xcf::parse(&src.write()).is_err());
    }
}

#[test]
fn indexed_floating_selection_cannot_have_a_null_target() {
    let mut src = Source::gray(150, 1, vec![64, 192]);
    src.base = 2;
    src.kind = 3;
    src.channels = 2;
    src.floating = true;
    assert!(Xcf::parse(&src.write()).is_err());
}

#[test]
fn channel_must_match_canvas_but_mask_matches_layer() {
    let mut src = Source::gray(150, 1, vec![7]);
    src.channel = Some(vec![1]);
    src.mask = Some(vec![2]);
    let mut bytes = src.write();
    bytes[14..18].copy_from_slice(&2u32.to_be_bytes());
    bytes[18..22].copy_from_slice(&2u32.to_be_bytes());
    let reader = Xcf::parse(&bytes).unwrap();
    let mut budget = 1;
    let error = reader.visit_channel_tiles(0, SampleOptions::default(), &mut budget, GO, |_| panic!("wrong canvas")).unwrap_err();
    assert!(error.to_string().contains("canvas"));
    assert_eq!(budget, 1);
    reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut budget, GO, |_| Ok(())).unwrap().unwrap();
    assert_eq!(budget, 0);
}

#[test]
fn neither_decoder_reads_pixels_from_the_image_header() {
    for version in [10, 26] {
        let mut src = Source::gray(150, 1, vec![7]);
        src.version = version;
        let mut bytes = src.write();
        let reader = Xcf::parse(&bytes).unwrap();
        let first = reader.c.at(reader.image.layers[0].hierarchy + 12).ptr().unwrap() + 8;
        let width = if version >= 11 { 8 } else { 4 };
        bytes[first..first + width].fill(0);
        bytes[first + width - 1] = 1;
        let reader = Xcf::parse(&bytes).unwrap();
        assert!(reader.layer_pixels(0, &mut 4, GO).is_err());
        assert!(reader.visit_layer_tiles(0, SampleOptions::default(), &mut 1, GO, |_| panic!("header delivered")).is_err());
    }
}

#[test]
fn tile_can_start_immediately_after_the_image_header() {
    let mut file = W::new(0);
    for word in [1, 1, 1] {
        file.u32(word);
    }
    file.prop(17, &[0]);
    file.end();
    file.ptr(0);
    file.ptr(0);
    let start = file.out.len();
    file.out.push(73);
    let pointer = hierarchy(&mut file, 1, 1, 1, &[0], Compression::None);
    let reader = Xcf::parse(&file.out).unwrap();
    let level = reader.c.at(pointer + 12).ptr().unwrap();
    file.patch(level + 8, start);
    let reader = Xcf::parse(&file.out).unwrap();
    let target = VisitTarget { pointer, channels: 1, indexed: false, dimensions: Some((1, 1)) };
    let mut data = Vec::new();
    reader
        .visit_hierarchy(target, SampleOrder::BigEndian, &mut 1, GO, |tile| {
            data.extend_from_slice(tile.data);
            Ok(())
        })
        .unwrap();
    assert_eq!(data, [73]);
    assert_eq!(reader.hierarchy(pointer, 1, false, &mut 4, GO).unwrap().data.len(), 1);
}

#[test]
fn a_pixel_budget_refusal_leaves_enough_metadata_for_channel_and_mask_retries() {
    let mut source = Source::gray(150, 1, vec![7]);
    source.channel = Some(vec![11]);
    source.mask = Some(vec![13]);
    let bytes = source.write();
    for (legacy, mask, expected) in [(false, false, "Selection"), (false, true, "Mask"), (true, false, "Selection"), (true, true, "Mask")] {
        let reader = Xcf::parse(&bytes).unwrap();
        reader.meta_budget.set(expected.len());
        let read = |pixels: &mut usize| -> Result<String> {
            let get_name = |(channel, _): (Channel, SourceDrawable)| channel.name;
            match (legacy, mask) {
                (false, false) => reader.visit_channel_tiles(0, SampleOptions::default(), pixels, GO, |_| Ok(())).map(get_name),
                (false, true) => {
                    reader.visit_layer_mask_tiles(0, SampleOptions::default(), pixels, GO, |_| Ok(())).map(|result| get_name(result.unwrap()))
                }
                (true, false) => reader.channel(0, pixels, GO).map(|(channel, _)| channel.name),
                (true, true) => reader.layer_mask(0, pixels, GO).map(|result| result.unwrap().0.name),
            }
        };
        let need = if legacy { 4 } else { 1 };
        let mut too_small = need - 1;
        let error = read(&mut too_small).unwrap_err();
        assert!(error.to_string().contains("pixel limit"), "{legacy} {mask}: {error}");
        assert_eq!(too_small, need - 1);
        let mut enough = need;
        assert_eq!(read(&mut enough).unwrap(), expected);
        assert_eq!(enough, 0);
        assert_eq!(reader.meta_budget.get(), 0);
    }
}

#[test]
fn a_failed_outer_visit_keeps_the_successful_nested_name_and_both_pixel_charges() {
    let mut source = Source::gray(150, 1, vec![7]);
    source.channel = Some(vec![11]);
    source.mask = Some(vec![13]);
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    reader.meta_budget.set("SelectionMask".len());
    let mut outer_pixels = 1;
    let mut nested_pixels = 1;
    let error = reader
        .visit_channel_tiles(0, SampleOptions::default(), &mut outer_pixels, GO, |_| {
            let (mask, _) = reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut nested_pixels, GO, |_| Ok(())).unwrap().unwrap();
            assert_eq!(mask.name, "Mask");
            Err(invalid("caller stopped the visit"))
        })
        .unwrap_err();
    assert!(error.to_string().contains("caller stopped"));
    assert_eq!((outer_pixels, nested_pixels), (0, 0));
    assert_eq!(reader.meta_budget.get(), "Selection".len(), "only the outer name was refunded");
    let (channel, _) = reader.visit_channel_tiles(0, SampleOptions::default(), &mut 1, GO, |_| Ok(())).unwrap();
    assert_eq!(channel.name, "Selection");
    assert_eq!(reader.meta_budget.get(), 0);
}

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
            transfer_is_assumed: false,
        },
        origin: TileOrigin::Stored,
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
    channel_selection: bool,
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
            channel_selection: true,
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
            .chain(channel.zip(self.channel.as_ref()).map(|(slot, data)| (slot, "Selection", data, self.channel_selection)))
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
            if self.version >= 26 {
                w.ptr(0); // Channel/mask effects-list terminator precedes the hierarchy.
            }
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
            assert_eq!(tile.drawable.precision.transfer, Transfer::Nonlinear);
            assert!(!tile.drawable.precision.storage.linear);
            assert!(tile.drawable.transfer_is_assumed);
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
fn historical_mask_question_preserves_the_metadata_for_an_explicit_retry() {
    let mut source = Source::gray(250, 2, 0x1234u16.to_be_bytes().to_vec());
    source.version = 11;
    source.mask = Some(0xabcd_u16.to_be_bytes().to_vec());
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    reader.meta_budget.set("Mask".len());
    let mut budget = 2;
    let missing = SampleOptions { historical_order: HistoricalOrder::RequireExplicit };
    let error = reader.visit_layer_mask_tiles(0, missing, &mut budget, GO, |_| panic!("no samples before a choice")).unwrap_err();
    assert!(error.to_string().contains("explicit byte order"));
    assert_eq!(reader.meta_budget.get(), "Mask".len());
    assert_eq!(budget, 2);
    let (mask, _) = reader
        .visit_layer_mask_tiles(0, options(SampleOrder::BigEndian), &mut budget, GO, |tile| {
            assert_eq!(tile.sample(0)?, SourceSample::U16(0xabcd));
            Ok(())
        })
        .unwrap()
        .unwrap();
    assert_eq!(mask.name, "Mask");
    assert_eq!(reader.meta_budget.get(), 0);
    assert_eq!(budget, 0);
}

#[test]
fn every_saved_channel_must_match_canvas_before_any_callback() {
    for selection in [true, false] {
        let mut source = Source::gray(150, 1, vec![10]);
        source.channel = Some(vec![128]);
        source.channel_selection = selection;
        let mut bytes = source.write();
        // The record and hierarchy both declare 1x1; only the canvas is 2x2.
        bytes[14..18].copy_from_slice(&2u32.to_be_bytes());
        bytes[18..22].copy_from_slice(&2u32.to_be_bytes());
        let reader = Xcf::parse(&bytes).unwrap();
        let mut budget = 1;
        let mut delivered = false;
        let result = reader.visit_channel_tiles(0, SampleOptions::default(), &mut budget, GO, |_| {
            delivered = true;
            Ok(())
        });
        assert!(result.unwrap_err().to_string().contains("dimensions do not match the canvas"));
        assert!(!delivered);
        assert_eq!(budget, 1);
    }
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
                if tile.x == 64 {
                    assert_eq!(tile.data, [64, 129], "{compression:?}: right-edge samples");
                } else {
                    assert!(tile.data.iter().eq(source.data[..64].iter().chain(&source.data[65..129])), "{compression:?}: both full rows");
                }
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
    let mut source = Source::gray(150, 1, vec![0; 65]);
    source.width = 65;
    let stored = source.write();
    Xcf::parse(&stored)
        .unwrap()
        .visit_layer_tiles(0, SampleOptions::default(), &mut 65, GO, |tile| {
            assert_eq!(tile.origin, TileOrigin::Stored);
            assert!(tile.data.iter().all(|v| *v == 0));
            Ok(())
        })
        .unwrap();
    source.data.fill(7);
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
            assert_eq!(tile.origin, TileOrigin::SynthesizedZero);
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
    // Fits usize even on wasm32, but exceeds the 1 GiB source pixel limit.
    bytes[hierarchy..hierarchy + 4].copy_from_slice(&32_769u32.to_be_bytes());
    bytes[hierarchy + 4..hierarchy + 8].copy_from_slice(&32_768u32.to_be_bytes());
    let mut reader = Xcf::parse(&bytes).unwrap();
    reader.image.layers[0].width = 32_769;
    reader.image.layers[0].height = 32_768;
    let mut budget = usize::MAX;
    let error = reader.visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |_| panic!("refuse before following the level")).unwrap_err();
    assert!(error.to_string().contains("source pixel limit"));
    assert_eq!(budget, usize::MAX);
}

#[test]
fn indexed_floating_gray_alpha_samples_are_not_palette_indices() {
    for floating in [false, true] {
        let mut source = Source::gray(150, 1, vec![64, 192]);
        source.base = 2;
        source.kind = 3;
        source.channels = 2;
        source.floating = floating;
        source.channel = Some(vec![128]);
        let bytes = source.write();
        if !floating {
            assert!(Xcf::parse(&bytes).is_err());
            continue;
        }
        let xcf = Xcf::parse(&bytes).unwrap();
        let mut visited = Vec::new();
        let mut budget = 2;
        let result = xcf.visit_layer_tiles(0, SampleOptions::default(), &mut budget, &|| true, |tile| {
            assert!(!tile.drawable.indexed);
            visited.extend_from_slice(tile.data);
            Ok(())
        });
        let drawable = result.unwrap().unwrap();
        assert_eq!(drawable.channels, 2);
        assert!(!drawable.indexed);
        assert_eq!(visited, [64, 192]);
        assert_eq!(budget, 0);
    }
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
        file.ptr(0); // Mandatory hierarchy pointer-list terminator.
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
            VisitTarget {
                pointer: hierarchy,
                channels: 1,
                indexed: false,
                dimensions: Some((2, 1)),
                coverage: false,
                transfer_is_assumed: false,
                excluded_source: &[],
            },
            SampleOptions::default(),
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
fn rgb_floating_gray_alpha_attached_to_a_channel_keeps_two_raw_components() {
    for floating in [false, true] {
        let mut source = Source::gray(650, 4, [0.25f32, 0.75].into_iter().flat_map(f32::to_be_bytes).collect());
        source.base = 0;
        source.kind = 3;
        source.channels = 2;
        source.floating = floating;
        source.channel = Some(0.5f32.to_be_bytes().to_vec());
        let bytes = source.write();
        if !floating {
            assert!(Xcf::parse(&bytes).is_err(), "ordinary GrayAlpha is still invalid on RGB");
            continue;
        }
        let xcf = Xcf::parse(&bytes).unwrap();
        assert!(xcf.image.layers[0].floating_selection);
        let mut visited = 0;
        let mut budget = 8;
        let info = xcf
            .visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
                assert_eq!(tile.drawable.channels, 2);
                assert!(!tile.drawable.indexed);
                assert_eq!(tile.data, source.data);
                assert_eq!(tile.sample(0)?, SourceSample::F32(0.25));
                assert_eq!(tile.sample(1)?, SourceSample::F32(0.75));
                visited += 1;
                Ok(())
            })
            .unwrap()
            .unwrap();
        assert_eq!(info.channels, 2);
        assert_eq!(visited, 1);
        assert_eq!(budget, 0);
    }
}

#[test]
fn saved_channels_and_selections_preserve_header_precision_without_converting_samples() {
    for selection in [false, true] {
        for (code, width, data, stored_transfer) in [
            (675, 4, 0.5f32.to_be_bytes().to_vec(), Transfer::Perceptual),
            (650, 4, 0.5f32.to_be_bytes().to_vec(), Transfer::Nonlinear),
            (600, 4, 0.5f32.to_be_bytes().to_vec(), Transfer::Linear),
            (250, 2, 0x8000u16.to_be_bytes().to_vec(), Transfer::Nonlinear),
            (150, 1, vec![128], Transfer::Nonlinear),
            (100, 1, vec![128], Transfer::Linear),
        ] {
            let transfer = stored_transfer;
            let mut source = Source::gray(code, width, data.clone());
            if code == 675 {
                source.version = 12;
            }
            source.channel = Some(data.clone());
            source.channel_selection = selection;
            let bytes = source.write();
            let xcf = Xcf::parse_with_source_precision(&bytes, GO).unwrap();
            let mut budget = width;
            let (channel, info) = xcf
                .visit_channel_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
                    assert_eq!(tile.data, data);
                    assert_eq!(tile.drawable.precision.transfer, transfer);
                    assert!(tile.drawable.transfer_is_assumed);
                    assert_eq!(tile.drawable.precision.storage.linear, transfer == Transfer::Linear);
                    if matches!(code, 600 | 650 | 675) {
                        assert_eq!(tile.sample(0)?, SourceSample::F32(0.5));
                    }
                    Ok(())
                })
                .unwrap();
            assert_eq!(channel.selection, selection);
            assert_eq!(info.precision.transfer, transfer);
            assert!(info.transfer_is_assumed);
            assert_eq!(budget, 0);
            // A color layer keeps the image transfer, independently of channel role.
            let color_transfer = if code == 675 {
                Transfer::Perceptual
            } else if code == 600 || code == 100 {
                Transfer::Linear
            } else {
                Transfer::Nonlinear
            };
            let mut color_budget = width;
            let layer = xcf
                .visit_layer_tiles(0, SampleOptions::default(), &mut color_budget, GO, |tile| {
                    assert_eq!(tile.data, data);
                    assert_eq!(tile.drawable.precision.transfer, color_transfer);
                    Ok(())
                })
                .unwrap()
                .unwrap();
            assert_eq!(layer.precision.transfer, color_transfer);
            assert!(!layer.transfer_is_assumed);
            assert_eq!(color_budget, 0);
        }
    }
}

#[test]
fn failed_channel_visits_release_only_their_name_reservation() {
    let mut source = Source::gray(150, 1, vec![1, 2]);
    source.width = 2;
    source.mask = Some(vec![3, 4]);
    source.channel = Some(vec![5, 6]);
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    reader.meta_budget.set("Mask".len());
    let mut short = 1;
    assert!(reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut short, GO, |_| panic!("unadmitted pixels")).is_err());
    assert_eq!(short, 1);
    assert_eq!(reader.meta_budget.get(), "Mask".len());
    let mut exact = 2;
    let (mask, _) = reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut exact, GO, |_| Ok(())).unwrap().unwrap();
    assert_eq!(mask.name, "Mask");
    assert_eq!(reader.meta_budget.get(), 0, "returned names remain retained");
    assert_eq!(exact, 0);

    reader.meta_budget.set("Mask".len() + "Selection".len());
    let mut outer_pixels = 2;
    let result = reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut outer_pixels, GO, |_| {
        let mut nested_pixels = 2;
        let (nested, _) = reader.visit_channel_tiles(0, SampleOptions::default(), &mut nested_pixels, GO, |_| Ok(()))?;
        assert_eq!(nested.name, "Selection");
        assert_eq!(nested_pixels, 0);
        Err(Error::Cancelled)
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(outer_pixels, 0, "decoded pixel work is never refunded");
    assert_eq!(reader.meta_budget.get(), "Mask".len(), "only the failed outer name is released");
}

struct FloatingSlots {
    payload: usize,
    length: usize,
    owner: usize,
    owner_mask_slot: usize,
    mask: usize,
    channel: usize,
}

// Locate the patch sites in a two-layer TestImage before the attachment is valid.
fn floating_slots(file: &W) -> FloatingSlots {
    // Signature/version, width, height, base type and precision (v10+).
    let mut c = crate::Cursor { b: &file.out, pos: 14 + 4 * 4, wide: file.wide };
    props(&mut c).unwrap();
    let start = c.ptr().unwrap();
    let mut first = c.at(start);
    let owner = c.ptr().unwrap();
    assert_eq!(c.ptr().unwrap(), 0);
    let channel = c.ptr().unwrap();
    let mut second = c.at(owner);
    second.take(12).unwrap();
    second.string_bytes().unwrap();
    props(&mut second).unwrap();
    second.ptr().unwrap();
    let owner_mask_slot = second.pos;
    let mask = second.ptr().unwrap();
    first.take(12).unwrap();
    first.string_bytes().unwrap();
    loop {
        let kind = first.u32().unwrap();
        let length = first.u32().unwrap() as usize;
        assert_ne!(kind, 0);
        if kind == 5 {
            return FloatingSlots { payload: first.pos, length, owner, owner_mask_slot, mask, channel };
        }
        first.take(length).unwrap();
    }
}

#[test]
fn legacy_pixels_use_the_same_stored_layout_as_source_tiles() {
    use crate::tests::{TestImage, TestLayer};
    for base in [0, 2] {
        let mut image = TestImage::rgb8(1, 1);
        image.version = 22;
        image.base_type = base;
        let mut floating = TestLayer::rgba("Floating", 1, 1, vec![64, 192]);
        floating.kind = 3;
        floating.props.push((5, vec![0; 8]));
        image.layers.push(floating);
        let ordinary = if base == 0 { vec![20, 40, 60, 128] } else { vec![20, 128] };
        let mut layer = TestLayer::rgba("Ordinary", 1, 1, ordinary.clone());
        if base == 2 {
            layer.kind = 5;
        }
        image.layers.push(layer);
        image.channels.push(("Target", vec![128], false));
        let mut file = W { out: image.write(), wide: true };
        let slots = floating_slots(&file);
        file.patch(slots.payload, slots.channel);
        let xcf = Xcf::parse(&file.out).unwrap();
        let mut budget = 24;
        let floating = xcf.layer_pixels(0, &mut budget, GO).unwrap().unwrap();
        assert_eq!(floating.channels, 2);
        assert_eq!(floating.data, [64u8, 192].map(|v| f32::from(v) / 255.0));
        let regular = xcf.layer_pixels(1, &mut budget, GO).unwrap().unwrap();
        assert_eq!(regular.channels, 4);
        let expected = if base == 0 { ordinary } else { vec![20, 20, 20, 128] };
        assert_eq!(regular.data, expected.into_iter().map(|v| f32::from(v) / 255.0).collect::<Vec<_>>());
        assert_eq!(budget, 0);
        let mut source_budget = 2;
        xcf.visit_layer_tiles(0, SampleOptions::default(), &mut source_budget, GO, |tile| {
            assert_eq!(tile.drawable.channels, 2);
            assert!(!tile.drawable.indexed);
            assert_eq!(tile.data, [64, 192]);
            Ok(())
        })
        .unwrap();
        assert_eq!(source_budget, 0);
    }
}

#[test]
fn hierarchy_headers_are_never_tile_payload_for_either_pixel_api() {
    for version in [10, 11] {
        for placement in ["before", "short-before", "inside", "between", "after"] {
            let mut source = Source::gray(150, 1, vec![0]);
            source.version = version;
            let mut file = W { out: source.write(), wide: version >= 11 };
            let before = file.out.len();
            file.out.push(22);
            if placement != "short-before" {
                file.out.push(44);
            }
            let hierarchy = file.out.len();
            for value in [2, 1, 1] {
                file.u32(value);
            }
            let level_slot = file.slot();
            file.ptr(0); // Mandatory hierarchy pointer-list terminator.
            let between = file.out.len();
            file.out.extend([22, 44]);
            let level = file.out.len();
            file.patch(level_slot, level);
            file.u32(2);
            file.u32(1);
            let tile_slot = file.slot();
            file.ptr(0);
            let after = file.out.len();
            file.out.extend([22, 44]);
            let tile = match placement {
                "before" | "short-before" => before,
                "inside" => hierarchy,
                "between" => between,
                _ => after,
            };
            file.patch(tile_slot, tile);
            let reader = Xcf::parse(&file.out).unwrap();
            let valid = !matches!(placement, "short-before" | "inside");
            let legacy = reader.hierarchy(hierarchy, 1, false, &mut 8, GO);
            let mut seen = Vec::new();
            let raw = reader.visit_hierarchy(
                VisitTarget {
                    pointer: hierarchy,
                    channels: 1,
                    indexed: false,
                    dimensions: Some((2, 1)),
                    coverage: false,
                    transfer_is_assumed: false,
                    excluded_source: &[],
                },
                SampleOptions::default(),
                &mut 2,
                GO,
                |tile| {
                    seen.extend_from_slice(tile.data);
                    Ok(())
                },
            );
            if valid {
                assert_eq!(legacy.unwrap().data, [22u8, 44].map(|v| f32::from(v) / 255.0), "v{version} {placement}");
                raw.unwrap();
                assert_eq!(seen, [22, 44]);
            } else {
                assert!(legacy.is_err(), "v{version} {placement}: legacy samples overlap a header");
                assert!(raw.is_err(), "v{version} {placement}: source samples overlap a header");
                assert!(seen.is_empty());
            }
        }
    }
}

#[test]
fn fixed_first_level_validation_accepts_zero_tiles_but_rejects_short_or_overlapping_headers() {
    for version in [10, 11] {
        let mut source = Source::gray(150, 1, vec![22]);
        source.version = version;
        let mut file = W { out: source.write(), wide: version >= 11 };
        let reader = Xcf::parse(&file.out).unwrap();
        let hierarchy = reader.image.layers[0].hierarchy;
        let head = reader.hierarchy_head(hierarchy, 1).unwrap();
        let level = head.level;
        let pointer_bytes = if version >= 11 { 8 } else { 4 };
        file.patch(level + 8, 0);
        let reader = Xcf::parse(&file.out).unwrap();
        let head = reader.hierarchy_head(hierarchy, 1).unwrap();
        reader.validate_first_level(&head).unwrap();
        let mut short = file.out.clone();
        short.truncate(level + 8 + pointer_bytes - 1);
        let reader = Xcf::parse(&short).unwrap();
        let head = reader.hierarchy_head(hierarchy, 1).unwrap();
        assert!(reader.validate_first_level(&head).is_err());
        let mut mismatch = file.out.clone();
        mismatch[level..level + 4].copy_from_slice(&2u32.to_be_bytes());
        let reader = Xcf::parse(&mismatch).unwrap();
        let head = reader.hierarchy_head(hierarchy, 1).unwrap();
        assert!(reader.validate_first_level(&head).is_err());
        file.patch(hierarchy + 12, hierarchy + 4);
        let reader = Xcf::parse(&file.out).unwrap();
        let head = reader.hierarchy_head(hierarchy, 1).unwrap();
        assert!(reader.validate_first_level(&head).is_err());
    }
}

#[test]
fn complete_hierarchy_pointer_lists_are_framing_not_pixel_payload() {
    for version in [10, 11] {
        for dummy_count in [0, 1, 31] {
            for location in ["terminator", "dummy", "payload"] {
                if dummy_count == 0 && location == "dummy" {
                    continue;
                }
                let mut source = Source::gray(150, 1, vec![0]);
                source.version = version;
                let mut file = W { out: source.write(), wide: version >= 11 };
                let hierarchy = file.out.len();
                for value in [2, 1, 1] {
                    file.u32(value);
                }
                let level_slot = file.slot();
                let dummy = file.out.len();
                for _ in 0..dummy_count {
                    // Unused offsets remain wire words, never dereferenced or
                    // narrowed to usize (even on a 32-bit caller).
                    if file.wide {
                        file.out.extend(u64::MAX.to_be_bytes());
                    } else {
                        file.u32(u32::MAX);
                    }
                }
                let terminator = file.out.len();
                file.ptr(0);
                let payload = file.out.len();
                file.out.extend([22, 44]);
                let level = file.out.len();
                file.patch(level_slot, level);
                file.u32(2);
                file.u32(1);
                file.ptr(match location {
                    "terminator" => terminator,
                    "dummy" => dummy,
                    _ => payload,
                });
                file.ptr(0);
                let reader = Xcf::parse(&file.out).unwrap();
                let legacy = reader.hierarchy(hierarchy, 1, false, &mut 8, GO);
                let mut seen = Vec::new();
                let source = reader.visit_hierarchy(
                    VisitTarget {
                        pointer: hierarchy,
                        channels: 1,
                        indexed: false,
                        dimensions: Some((2, 1)),
                        coverage: false,
                        transfer_is_assumed: false,
                        excluded_source: &[],
                    },
                    SampleOptions::default(),
                    &mut 2,
                    GO,
                    |tile| {
                        seen.extend_from_slice(tile.data);
                        Ok(())
                    },
                );
                if location == "payload" {
                    assert_eq!(legacy.unwrap().data, [22u8, 44].map(|v| f32::from(v) / 255.0));
                    source.unwrap();
                    assert_eq!(seen, [22, 44]);
                } else {
                    assert!(legacy.is_err(), "v{version}, {dummy_count} dummy levels, {location}");
                    assert!(source.is_err());
                    assert!(seen.is_empty());
                }
            }
        }
    }
}

#[test]
fn unterminated_or_excessive_hierarchy_lists_stop_before_pixel_admission() {
    for version in [10, 11] {
        for excessive in [false, true] {
            let mut source = Source::gray(150, 1, vec![22]);
            source.version = version;
            let mut file = W { out: source.write(), wide: version >= 11 };
            let hierarchy = file.out.len();
            for value in [1, 1, 1] {
                file.u32(value);
            }
            file.ptr(1);
            for _ in 0..if excessive { 32 } else { 1 } {
                file.ptr(1);
            }
            if excessive {
                file.ptr(0);
            }
            let reader = Xcf::parse(&file.out).unwrap();
            let mut budget = 1;
            assert!(
                reader
                    .visit_hierarchy(
                        VisitTarget {
                            pointer: hierarchy,
                            channels: 1,
                            indexed: false,
                            dimensions: Some((1, 1)),
                            coverage: false,
                            transfer_is_assumed: false,
                            excluded_source: &[],
                        },
                        SampleOptions::default(),
                        &mut budget,
                        GO,
                        |_| panic!("unadmitted hierarchy"),
                    )
                    .is_err()
            );
            assert_eq!(budget, 1);
        }
    }
}

#[test]
fn corroborated_dummy_level_headers_bound_tile_payloads() {
    for version in [10, 11] {
        for complete in [false, true] {
            let mut source = Source::gray(150, 1, vec![0]);
            source.version = version;
            let mut file = W { out: source.write(), wide: version >= 11 };
            let hierarchy = file.out.len();
            for value in [2, 2, 1] {
                file.u32(value);
            }
            let level_slot = file.slot();
            let dummy_slot = file.slot();
            file.ptr(0);
            let level = file.out.len();
            file.patch(level_slot, level);
            file.u32(2);
            file.u32(2);
            let tile_slot = file.slot();
            file.ptr(0);
            let tile = file.out.len();
            file.patch(tile_slot, tile);
            file.out.extend([11, 22, 33]);
            if complete {
                file.out.push(44);
            }
            let dummy = file.out.len();
            file.patch(dummy_slot, dummy);
            file.u32(1);
            file.u32(1);
            file.u32(0); // Dummy levels end with a WORD, even with wide hierarchy pointers.
            let reader = Xcf::parse(&file.out).unwrap();
            let legacy = reader.hierarchy(hierarchy, 1, false, &mut 16, GO);
            let mut seen = Vec::new();
            let raw = reader.visit_hierarchy(
                VisitTarget {
                    pointer: hierarchy,
                    channels: 1,
                    indexed: false,
                    dimensions: Some((2, 2)),
                    coverage: false,
                    transfer_is_assumed: false,
                    excluded_source: &[],
                },
                SampleOptions::default(),
                &mut 4,
                GO,
                |tile| {
                    seen.extend_from_slice(tile.data);
                    Ok(())
                },
            );
            if complete {
                assert_eq!(legacy.unwrap().data, [11u8, 22, 33, 44].map(|v| f32::from(v) / 255.0));
                raw.unwrap();
                assert_eq!(seen, [11, 22, 33, 44]);
            } else {
                assert!(legacy.is_err());
                assert!(raw.is_err());
                assert!(seen.is_empty());
            }
        }
    }
}

#[test]
fn unused_mip_pointer_into_primary_terminator_does_not_hide_complete_tiles() {
    let mut source = Source::gray(150, 1, vec![0]);
    source.version = 11;
    let mut file = W { out: source.write(), wide: true };
    let hierarchy = file.out.len();
    for word in [1, 65, 1] {
        file.u32(word);
    }
    let level_slot = file.slot();
    let dummy_slot = file.slot();
    file.ptr(0);
    let level = file.out.len();
    file.patch(level_slot, level);
    file.u32(1);
    file.u32(65);
    let first_slot = file.slot();
    let second_slot = file.slot();
    file.ptr(0);
    let first = file.out.len();
    // The terminator suffix and the first eight pixels resemble a 0x32 dummy.
    file.patch(dummy_slot, first - 4);
    file.patch(first_slot, first);
    let mut expected = [0; 65];
    expected[3] = 32;
    expected[64] = 74;
    file.patch(second_slot, first + 64);
    file.out.extend(expected);
    let reader = Xcf::parse(&file.out).unwrap();
    assert_eq!(reader.hierarchy(hierarchy, 1, false, &mut (65 * 4), GO).unwrap().data, expected.map(|value| f32::from(value) / 255.));
    let mut raw = Vec::new();
    reader
        .visit_hierarchy(
            VisitTarget {
                pointer: hierarchy,
                channels: 1,
                indexed: false,
                dimensions: Some((1, 65)),
                coverage: false,
                transfer_is_assumed: false,
                excluded_source: &[],
            },
            SampleOptions::default(),
            &mut 65,
            GO,
            |tile| {
                raw.extend_from_slice(tile.data);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(raw, expected);
}

#[test]
fn full_first_level_tables_must_not_overlap_the_hierarchy() {
    for version in [10, 11] {
        for overlap in [0, 1] {
            let mut source = Source::gray(150, 1, vec![0]);
            source.version = version;
            let mut file = W { out: source.write(), wide: version >= 11 };
            let level = file.out.len();
            file.u32(2);
            file.u32(1);
            let tile_slot = file.slot();
            file.ptr(0);
            file.out.truncate(file.out.len() - overlap);
            let hierarchy = file.out.len();
            for value in [2, 1, 1] {
                file.u32(value);
            }
            file.ptr(level);
            file.ptr(0);
            let tile = file.out.len();
            file.patch(tile_slot, tile);
            file.out.extend([22, 44]);
            let reader = Xcf::parse(&file.out).unwrap();
            let legacy = reader.hierarchy(hierarchy, 1, false, &mut 8, GO);
            let mut seen = Vec::new();
            let raw = reader.visit_hierarchy(
                VisitTarget {
                    pointer: hierarchy,
                    channels: 1,
                    indexed: false,
                    dimensions: Some((2, 1)),
                    coverage: false,
                    transfer_is_assumed: false,
                    excluded_source: &[],
                },
                SampleOptions::default(),
                &mut 2,
                GO,
                |tile| {
                    seen.extend_from_slice(tile.data);
                    Ok(())
                },
            );
            if overlap == 0 {
                assert_eq!(legacy.unwrap().data, [22u8, 44].map(|v| f32::from(v) / 255.0));
                raw.unwrap();
                assert_eq!(seen, [22, 44]);
            } else {
                assert!(legacy.is_err());
                assert!(raw.is_err());
                assert!(seen.is_empty());
            }
        }
    }
}

#[test]
fn zero_axis_dummy_levels_at_eof_still_bound_the_right_edge_tile() {
    for version in [10, 11] {
        for complete in [false, true] {
            let mut source = Source::gray(150, 1, vec![0]);
            source.version = version;
            let mut file = W { out: source.write(), wide: version >= 11 };
            let hierarchy = file.out.len();
            for value in [65, 1, 1] {
                file.u32(value);
            }
            let level_slot = file.slot();
            let dummy_slot = file.slot();
            file.ptr(0);
            let level = file.out.len();
            file.patch(level_slot, level);
            file.u32(65);
            file.u32(1);
            let first_slot = file.slot();
            let last_slot = file.slot();
            file.ptr(0);
            let first = file.out.len();
            file.patch(first_slot, first);
            file.out.extend([33; 64]);
            let last = file.out.len();
            file.patch(last_slot, last);
            if complete {
                file.out.push(77);
            }
            let dummy = file.out.len();
            file.patch(dummy_slot, dummy);
            for value in [32, 0, 0] {
                file.u32(value);
            }
            assert_eq!(file.out.len() - dummy, 12);
            let reader = Xcf::parse(&file.out).unwrap();
            let legacy = reader.hierarchy(hierarchy, 1, false, &mut (65 * 4), GO);
            let mut seen = Vec::new();
            let raw = reader.visit_hierarchy(
                VisitTarget {
                    pointer: hierarchy,
                    channels: 1,
                    indexed: false,
                    dimensions: Some((65, 1)),
                    coverage: false,
                    transfer_is_assumed: false,
                    excluded_source: &[],
                },
                SampleOptions::default(),
                &mut 65,
                GO,
                |tile| {
                    seen.extend_from_slice(tile.data);
                    Ok(())
                },
            );
            if complete {
                legacy.unwrap();
                raw.unwrap();
                assert_eq!(seen, [[33; 64].as_slice(), &[77]].concat());
            } else {
                assert!(legacy.is_err());
                assert!(raw.is_err());
                assert_eq!(seen, [33; 64], "only the earlier complete tile was published");
            }
        }
    }
}

#[test]
fn floating_gray_alpha_targets_never_override_header_transfer_or_stored_samples() {
    use crate::tests::{TestImage, TestLayer};
    for code in [150, 650] {
        for role in ["mask", "layer", "channel", "unknown", "absent"] {
            let f32 = code == 650;
            let encode = |values: &[f32]| -> Vec<u8> {
                if f32 { values.iter().flat_map(|v| v.to_be_bytes()).collect() } else { values.iter().map(|v| (v * 255.0).round() as u8).collect() }
            };
            let mut image = TestImage::rgb8(1, 1);
            image.version = 22;
            image.precision = code;
            if role == "layer" {
                image.base_type = 1;
            }
            let samples = encode(&[0.25, 0.75]);
            let mut floating = TestLayer::rgba("Floating", 1, 1, samples.clone());
            floating.kind = 3;
            floating.props.push((5, vec![0; 8]));
            image.layers.push(floating);
            let mut owner = TestLayer::rgba("Owner", 1, 1, encode(if role == "layer" { &[0.4, 1.0] } else { &[0.2, 0.3, 0.4, 1.0] }));
            if role == "layer" {
                owner.kind = 3;
            }
            owner.mask = Some(encode(&[0.5]));
            image.layers.push(owner);
            image.channels.push(("Saved", encode(&[0.5]), false));
            let mut file = W { out: image.write(), wide: true };
            let slots = floating_slots(&file);
            let target = match role {
                "mask" => slots.mask as u64,
                "layer" => slots.owner as u64,
                "channel" => slots.channel as u64,
                "unknown" => u64::MAX,
                _ => 0,
            };
            file.out[slots.payload..slots.payload + 8].copy_from_slice(&target.to_be_bytes());
            if matches!(role, "unknown" | "absent") {
                assert!(Xcf::parse(&file.out).is_err());
                continue;
            }
            let reader = Xcf::parse(&file.out).unwrap();
            let mut budget = samples.len();
            let info = reader
                .visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |tile| {
                    assert_eq!(tile.data, samples);
                    assert_eq!(tile.drawable.channels, 2);
                    assert_eq!(tile.drawable.precision.transfer, Transfer::Nonlinear, "{code} {role}");
                    assert_eq!(tile.drawable.precision.storage, reader.image().precision);
                    assert!(tile.drawable.transfer_is_assumed, "{code} {role}");
                    Ok(())
                })
                .unwrap()
                .unwrap();
            assert!(info.transfer_is_assumed);
            assert_eq!(budget, 0);
        }
    }
}

#[test]
fn excluded_source_records_cannot_supply_tile_or_table_bytes() {
    let mut source = Source::gray(150, 1, vec![22, 44]);
    source.width = 2;
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    let hierarchy = reader.image.layers[0].hierarchy;
    let head = reader.hierarchy_head(hierarchy, 1).unwrap();
    let mut level = reader.c.at(head.level + 8);
    let tile = level.ptr().unwrap();
    for excluded in [tile..tile + 1, tile + 1..tile + 2, hierarchy..hierarchy + 1, head.level..head.level + 1, level.pos..level.pos + 1] {
        let mut called = false;
        let result = reader.visit_hierarchy(
            VisitTarget {
                pointer: hierarchy,
                channels: 1,
                indexed: false,
                dimensions: Some((2, 1)),
                coverage: false,
                transfer_is_assumed: false,
                excluded_source: std::slice::from_ref(&excluded),
            },
            SampleOptions::default(),
            &mut 2,
            GO,
            |_| {
                called = true;
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(!called);
    }
    let mut actual = Vec::new();
    reader
        .visit_hierarchy(
            VisitTarget {
                pointer: hierarchy,
                channels: 1,
                indexed: false,
                dimensions: Some((2, 1)),
                coverage: false,
                transfer_is_assumed: false,
                excluded_source: std::slice::from_ref(&(tile + 2..tile + 3)),
            },
            SampleOptions::default(),
            &mut 2,
            GO,
            |tile| {
                actual.extend_from_slice(tile.data);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(actual, [22, 44]);
}

#[test]
fn public_drawable_visitors_exclude_their_complete_source_records_and_preserve_adjacency() {
    for version in [10, 11, 26] {
        for role in ["layer", "mask", "channel"] {
            for placement in ["inside", "tail", "crossing", "adjacent"] {
                let mut source = Source::gray(150, 1, vec![22, 44]);
                source.width = 2;
                source.version = version;
                source.mask = Some(vec![22, 44]);
                source.channel = Some(vec![22, 44]);
                let mut file = W { out: source.write(), wide: version >= 11 };
                let reader = Xcf::parse(&file.out).unwrap();
                let mut master = reader.c.at(14 + 12 + if version >= 4 { 4 } else { 0 });
                props(&mut master).unwrap();
                let layer_slot = master.pos;
                master.ptr().unwrap();
                master.ptr().unwrap();
                let channel_slot = master.pos;
                let layer = &reader.image.layers[0];
                let mut layer_cursor = reader.c.at(reader.layer_sources[0]);
                layer_cursor.take(12).unwrap();
                layer_cursor.string().unwrap();
                props(&mut layer_cursor).unwrap();
                layer_cursor.ptr().unwrap();
                let mask_slot = layer_cursor.pos;
                let (start, slot) = match role {
                    "layer" => (reader.layer_sources[0], layer_slot),
                    "mask" => (layer.mask, mask_slot),
                    _ => (reader.channels[0], channel_slot),
                };
                let (end, hierarchy) = if role == "layer" {
                    (layer.source_record.end, layer.hierarchy)
                } else {
                    let mut cursor = reader.c.at(start);
                    cursor.take(8).unwrap();
                    cursor.string().unwrap();
                    props(&mut cursor).unwrap();
                    let hierarchy = cursor.ptr().unwrap();
                    reader.channel_effects_tail(&mut cursor, hierarchy, GO, None).unwrap();
                    (cursor.pos, hierarchy)
                };
                let record = file.out[start..end].to_vec();
                let head = reader.hierarchy_head(hierarchy, 1).unwrap();
                let level = head.level;
                // Relocate only the source record, retaining its already validated
                // hierarchy. This lets a real tile end exactly at its record.
                let payload = file.out.len();
                file.out.extend([22, 44]);
                let relocated = file.out.len();
                file.out.extend(record);
                file.patch(slot, relocated);
                file.patch(
                    level + 8,
                    match placement {
                        "inside" => relocated,
                        "tail" => file.out.len() - if file.wide { 8 } else { 4 },
                        "crossing" => relocated - 1,
                        _ => payload,
                    },
                );
                let reader = Xcf::parse(&file.out).unwrap();
                let mut seen = Vec::new();
                let mut budget = 2;
                let visit = |tile: SourceTile<'_>| {
                    seen.extend_from_slice(tile.data);
                    Ok(())
                };
                let raw = match role {
                    "layer" => reader.visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, visit).map(|_| ()),
                    "mask" => reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut budget, GO, visit).map(|_| ()),
                    _ => reader.visit_channel_tiles(0, SampleOptions::default(), &mut budget, GO, visit).map(|_| ()),
                };
                let legacy = match role {
                    "layer" => reader.layer_pixels(0, &mut 8, GO).map(|_| ()),
                    "mask" => reader.layer_mask(0, &mut 8, GO).map(|_| ()),
                    _ => reader.channel(0, &mut 8, GO).map(|_| ()),
                };
                if placement == "adjacent" {
                    raw.unwrap();
                    legacy.unwrap();
                    assert_eq!(seen, [22, 44]);
                } else {
                    assert!(raw.is_err(), "{version} {role} {placement}");
                    assert!(legacy.is_err(), "legacy {version} {role} {placement}");
                    assert!(seen.is_empty());
                }
                assert!(matches!(
                    reader.visit_channel_tiles(0, SampleOptions::default(), &mut 2, &|| false, |_| panic!("cancelled")),
                    Err(Error::Cancelled)
                ));
            }
        }
    }
}

#[test]
fn inert_dummy_pointer_is_ignored_only_inside_a_complete_contiguous_raw_tile() {
    for version in [10, 11] {
        let mut source = Source::gray(150, 1, vec![0]);
        source.version = version;
        let mut file = W { out: source.write(), wide: version >= 11 };
        let hierarchy = file.out.len();
        for word in [65, 1, 1] {
            file.u32(word);
        }
        let level_slot = file.slot();
        let dummy_slot = file.slot();
        file.ptr(0);
        let level = file.out.len();
        file.patch(level_slot, level);
        file.u32(65);
        file.u32(1);
        let first_slot = file.slot();
        let last_slot = file.slot();
        file.ptr(0);
        let first = file.out.len();
        file.patch(first_slot, first);
        let mut expected = vec![33; 64];
        expected[12..24].copy_from_slice(&[32u32.to_be_bytes(), 0u32.to_be_bytes(), 0u32.to_be_bytes()].concat());
        file.out.extend(&expected);
        file.patch(dummy_slot, first + 12);
        let last = file.out.len();
        file.patch(last_slot, last);
        file.out.push(77);
        expected.push(77);
        let reader = Xcf::parse(&file.out).unwrap();
        let legacy = reader.hierarchy(hierarchy, 1, false, &mut (65 * 4), GO).unwrap();
        assert_eq!(legacy.data, expected.iter().map(|v| f32::from(*v) / 255.0).collect::<Vec<_>>());
        let target = || VisitTarget {
            pointer: hierarchy,
            channels: 1,
            indexed: false,
            dimensions: Some((65, 1)),
            coverage: false,
            transfer_is_assumed: false,
            excluded_source: &[],
        };
        let mut seen = Vec::new();
        reader
            .visit_hierarchy(target(), SampleOptions::default(), &mut 65, GO, |tile| {
                seen.extend_from_slice(tile.data);
                Ok(())
            })
            .unwrap();
        assert_eq!(seen, expected);

        // A short tile followed by genuine dummy framing must fail before
        // delivery. The next primary tile starts after that header.
        file.out.truncate(first + 63);
        file.out[first + 12..first + 24].fill(33);
        let dummy = file.out.len();
        file.patch(dummy_slot, dummy);
        for word in [32, 0, 0] {
            file.u32(word);
        }
        let last = file.out.len();
        file.patch(last_slot, last);
        file.out.push(77);
        let reader = Xcf::parse(&file.out).unwrap();
        assert!(reader.hierarchy(hierarchy, 1, false, &mut (65 * 4), GO).is_err());
        let mut callbacks = 0;
        assert!(
            reader
                .visit_hierarchy(target(), SampleOptions::default(), &mut 65, GO, |_| {
                    callbacks += 1;
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(callbacks, 0);
    }
}

#[test]
fn floating_mask_transfer_stays_unresolved_even_with_an_exact_target_and_matching_header() {
    use crate::tests::{TestImage, TestLayer};
    for version in [10, 11, 26] {
        for state in [
            "valid",
            "oversized",
            "short",
            "dangling",
            "mismatched",
            "short-name",
            "short-properties",
            "short-hierarchy",
            "short-tail",
            "bad-end",
            "bad-name-end",
            "hierarchy-width",
            "hierarchy-height",
            "hierarchy-bpp",
        ] {
            if state == "short-tail" && version < 26 {
                continue;
            }
            let width = if version >= 11 { 8 } else { 4 };
            let mut image = TestImage::rgb8(1, 1);
            image.version = version;
            image.precision = 650;
            let mut floating = TestLayer::rgba("Floating", 1, 1, [0.25f32, 0.75].into_iter().flat_map(f32::to_be_bytes).collect());
            floating.kind = 3;
            floating.props.push((
                5,
                vec![
                    0;
                    if state == "oversized" {
                        width + 1
                    } else if state == "short" {
                        width - 1
                    } else {
                        width
                    }
                ],
            ));
            image.layers.push(floating);
            let mut owner = TestLayer::rgba("Owner", 1, 1, [0.2f32, 0.3, 0.4, 1.0].into_iter().flat_map(f32::to_be_bytes).collect());
            owner.mask = Some(0.5f32.to_be_bytes().to_vec());
            image.layers.push(owner);
            let mut file = W { out: image.write(), wide: version >= 11 };
            let slots = floating_slots(&file);
            let mask = slots.mask;
            let mut mask_cursor = crate::Cursor { b: &file.out, pos: mask, wide: file.wide };
            mask_cursor.take(8).unwrap();
            mask_cursor.string_bytes().unwrap();
            let properties = mask_cursor.pos;
            props(&mut mask_cursor).unwrap();
            let hierarchy_slot = mask_cursor.pos;
            let mask_hierarchy = mask_cursor.ptr().unwrap();
            let tail = mask_cursor.pos;
            let (length, slot) = (slots.length, slots.payload);
            let target = if file.wide { (mask as u64).to_be_bytes().to_vec() } else { (mask as u32).to_be_bytes().to_vec() };
            let copied = length.min(target.len());
            file.out[slot..slot + copied].copy_from_slice(&target[..copied]);
            if state == "dangling" {
                file.out.truncate(mask);
            }
            if state == "mismatched" {
                file.out[mask..mask + 4].copy_from_slice(&2u32.to_be_bytes());
            }
            match state {
                "short-name" => file.out.truncate(mask + 12),
                "short-properties" => file.out.truncate(properties + 4),
                "short-hierarchy" => file.out.truncate(hierarchy_slot + width - 1),
                "short-tail" => file.out.truncate(tail + width - 1),
                "bad-end" => file.out[properties + 4..properties + 8].copy_from_slice(&4u32.to_be_bytes()),
                "bad-name-end" => file.out[properties - 1] = 1,
                "hierarchy-width" => file.out[mask_hierarchy..mask_hierarchy + 4].copy_from_slice(&2u32.to_be_bytes()),
                "hierarchy-height" => file.out[mask_hierarchy + 4..mask_hierarchy + 8].copy_from_slice(&2u32.to_be_bytes()),
                "hierarchy-bpp" => file.out[mask_hierarchy + 8..mask_hierarchy + 12].copy_from_slice(&8u32.to_be_bytes()),
                _ => {}
            }
            if matches!(state, "short" | "oversized" | "dangling") {
                assert!(Xcf::parse(&file.out).is_err());
                continue;
            }
            let mut reader = Xcf::parse(&file.out).unwrap();
            if state == "valid" {
                let mask = reader
                    .visit_layer_mask_tiles(1, SampleOptions::default(), &mut 4, GO, |tile| {
                        assert_eq!(tile.sample(0)?, SourceSample::F32(0.5));
                        Ok(())
                    })
                    .unwrap()
                    .unwrap();
                assert_eq!(mask.1.precision.transfer, Transfer::Nonlinear);
                assert!(mask.1.transfer_is_assumed);
            } else if matches!(state, "hierarchy-width" | "hierarchy-height" | "hierarchy-bpp") {
                let mut budget = 4;
                let result = reader
                    .visit_layer_mask_tiles(1, SampleOptions::default(), &mut budget, GO, |_| panic!("v{version} {state} reached the mask visitor"));
                assert!(result.is_err(), "v{version} {state}");
                assert_eq!(budget, 4, "reject the header before pixel admission");
            }
            let metadata_before = reader.meta_budget.get();
            let info = reader
                .visit_layer_tiles(0, SampleOptions::default(), &mut 8, GO, |tile| {
                    assert_eq!(tile.sample(0)?, SourceSample::F32(0.25));
                    Ok(())
                })
                .unwrap()
                .unwrap();
            assert_eq!(reader.meta_budget.get(), metadata_before, "role checks retain no channel metadata");
            assert!(info.transfer_is_assumed, "v{version} {state}");
            assert_eq!(info.precision.transfer, Transfer::Nonlinear);
            assert_eq!(info.precision.storage, reader.image().precision);
            if state == "valid" {
                // A complete channel frame cannot resolve a conflicting saved-channel role.
                reader.channels.push(mask);
                let aliased = reader.visit_layer_tiles(0, SampleOptions::default(), &mut 8, GO, |_| Ok(())).unwrap().unwrap();
                assert!(aliased.transfer_is_assumed, "v{version} saved channel and mask share the target");
            }
        }
    }
}

#[test]
fn channel_effect_tail_is_bounded_metered_and_cancellable_including_the_terminator() {
    let bytes = Source::gray(150, 1, vec![22]).write();
    let reader = Xcf::parse(&bytes).unwrap();
    let data = [1u64.to_be_bytes(), 0u64.to_be_bytes()].concat();
    let cursor = crate::Cursor { b: &data, pos: 0, wide: true };
    let mut work = crate::records::Budget::new(16, 0);
    reader.channel_effects_tail(&mut cursor.at(0), 0, GO, Some(&mut work)).unwrap();
    assert_eq!(work.work_remaining(), 0);
    assert!(matches!(
        reader.channel_effects_tail(&mut cursor.at(0), 0, GO, Some(&mut work)),
        Err(ChannelTailError::Metadata(crate::records::StopReason::WorkLimit))
    ));
    assert!(matches!(reader.channel_effects_tail(&mut cursor.at(0), 0, &|| false, Some(&mut work)), Err(ChannelTailError::Source(Error::Cancelled))));
    let mut short = crate::records::Budget::new(15, 0);
    let mut position = cursor.at(0);
    assert!(matches!(
        reader.channel_effects_tail(&mut position, 0, GO, Some(&mut short)),
        Err(ChannelTailError::Metadata(crate::records::StopReason::WorkLimit))
    ));
    assert_eq!(position.pos, 8, "the terminator is not read before admission");
    assert_eq!(short.work_remaining(), 7);
    assert!(reader.channel_effects_tail(&mut crate::Cursor { b: &data[..15], pos: 0, wide: true }, 0, GO, None).is_err());
}

#[test]
fn channel_effect_tail_count_limit_is_independent_of_eof() {
    let bytes = Source::gray(150, 1, vec![22]).write();
    let reader = Xcf::parse(&bytes).unwrap();
    let mut maximum = vec![1; 1024 * 8];
    maximum.extend([0; 8]);
    let mut cursor = crate::Cursor { b: &maximum, pos: 0, wide: true };
    reader.channel_effects_tail(&mut cursor, 0, GO, None).unwrap();
    assert_eq!(cursor.pos, maximum.len());

    let mut too_many = vec![1; 1025 * 8];
    too_many.extend([0; 8]);
    let mut cursor = crate::Cursor { b: &too_many, pos: 0, wide: true };
    assert!(matches!(
        reader.channel_effects_tail(&mut cursor, 0, GO, None),
        Err(ChannelTailError::Source(Error::Invalid(ref problem))) if problem == "too many channel effects"
    ));
}

#[test]
fn failed_legacy_channel_tail_releases_its_name_for_another_channel_on_the_same_reader() {
    let mut source = Source::gray(150, 1, vec![1, 2]);
    source.width = 2;
    source.mask = Some(vec![3, 4]);
    source.channel = Some(vec![5, 6]);
    let mut file = W { out: source.write(), wide: true };
    let reader = Xcf::parse(&file.out).unwrap();
    let mut mask = reader.c.at(reader.image.layers[0].mask);
    mask.take(8).unwrap();
    mask.string().unwrap();
    props(&mut mask).unwrap();
    let hierarchy = mask.ptr().unwrap();
    let failed = file.out.len();
    file.u32(2);
    file.u32(1);
    file.string("Bad!");
    file.end();
    file.ptr(hierarchy);
    // No v26 tail follows. The complete pixels are elsewhere in the file.
    let mut reader = Xcf::parse(&file.out).unwrap();
    reader.channels.push(failed);
    reader.meta_budget.set(4);
    let mut pixels = 8;
    assert!(reader.channel(1, &mut pixels, GO).is_err());
    assert_eq!(pixels, 8, "tail refusal precedes pixel admission");
    assert_eq!(reader.meta_budget.get(), 4);
    let (channel, image) = reader.layer_mask(0, &mut pixels, GO).unwrap().unwrap();
    assert_eq!(channel.name, "Mask");
    assert_eq!(image.data, [3. / 255., 4. / 255.]);
    assert_eq!(pixels, 0);
    assert_eq!(reader.meta_budget.get(), 0, "successful name storage remains retained");
}

#[test]
fn failed_legacy_channel_refunds_only_name_storage_after_pixel_admission() {
    let mut source = Source::gray(150, 1, vec![1, 2]);
    source.width = 2;
    source.mask = Some(vec![3, 4]);
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    reader.meta_budget.set(4);
    let polls = std::cell::Cell::new(0);
    let mut pixels = 8;
    assert!(matches!(
        reader.layer_mask(0, &mut pixels, &|| {
            polls.set(polls.get() + 1);
            polls.get() < 3
        }),
        Err(Error::Cancelled)
    ));
    assert_eq!(pixels, 0, "admitted pixel work must not be refunded");
    assert_eq!(reader.meta_budget.get(), 4);
    reader.layer_mask(0, &mut 8, GO).unwrap().unwrap();
    assert_eq!(reader.meta_budget.get(), 0);
}

#[test]
fn an_aliased_mask_pointer_cannot_confirm_floating_transfer() {
    use crate::tests::{TestImage, TestLayer};
    for base in [0, 1] {
        let mut image = TestImage::rgb8(1, 1);
        image.version = 26;
        image.precision = 650;
        image.base_type = base;
        let mut floating = TestLayer::rgba("Floating", 1, 1, [0.25f32, 0.75].into_iter().flat_map(f32::to_be_bytes).collect());
        floating.kind = 3;
        floating.props.push((5, vec![0; 8]));
        image.layers.push(floating);
        let mut target = TestLayer::rgba(
            "Target",
            1,
            1,
            if base == 0 { [0.2f32, 0.3, 0.4, 1.0].into_iter().flat_map(f32::to_be_bytes).collect() } else { 0.5f32.to_be_bytes().to_vec() },
        );
        if base == 1 {
            target.kind = 2;
        }
        image.layers.push(target);
        let mut file = W { out: image.write(), wide: true };
        let slots = floating_slots(&file);
        file.patch(slots.payload, slots.owner);
        file.patch(slots.owner_mask_slot, slots.owner);
        let reader = Xcf::parse(&file.out).unwrap();
        let info = reader
            .visit_layer_tiles(0, SampleOptions::default(), &mut 8, GO, |tile| {
                assert_eq!(tile.sample(0)?, SourceSample::F32(0.25));
                Ok(())
            })
            .unwrap()
            .unwrap();
        assert_eq!(info.precision.transfer, Transfer::Nonlinear);
        assert!(info.transfer_is_assumed);
    }
}

#[test]
fn mask_role_framing_polls_cancellation_without_retaining_metadata() {
    let mut source = Source::gray(650, 4, 0.25f32.to_be_bytes().to_vec());
    source.mask = Some(0.5f32.to_be_bytes().to_vec());
    let bytes = source.write();
    let reader = Xcf::parse(&bytes).unwrap();
    let owner = &reader.image.layers[0];
    let metadata = reader.meta_budget.get();
    let calls = std::cell::Cell::new(0);
    let keep = || {
        calls.set(calls.get() + 1);
        calls.get() < 2
    };
    assert!(matches!(reader.confirm_mask_record(owner, &keep), Err(Error::Cancelled)));
    assert_eq!(reader.meta_budget.get(), metadata);
}

mod selection_roles;

#[test]
fn mask_pixels_require_a_disjoint_addressable_hierarchy_and_a_complete_tail() {
    for placement in ["forward", "backward", "overlap", "eof", "no-tail", "wrong-width", "wrong-bpp"] {
        let mut source = Source::gray(650, 4, [0.25f32, 0.75].into_iter().flat_map(f32::to_be_bytes).collect());
        source.kind = 3;
        source.channels = 2;
        let extent = if placement == "overlap" { 4 } else { 1 };
        source.width = extent;
        source.height = extent;
        source.data = source.data.repeat((extent * extent) as usize);
        let mut file = W { out: source.write(), wide: true };
        let reader = Xcf::parse(&file.out).unwrap();
        let layer = reader.layer_sources[0];
        let mut cursor = reader.c.at(layer);
        cursor.take(12).unwrap();
        cursor.string_bytes().unwrap();
        props(&mut cursor).unwrap();
        cursor.ptr().unwrap();
        let mask_slot = cursor.pos;
        let backward = if placement == "backward" {
            hierarchy(&mut file, 1, 1, 4, &0f32.to_be_bytes(), Compression::None)
        } else {
            // Reserve a prefix for a fixed header that would cross the mask start.
            file.u32(extent);
            file.out.len() - 4
        };
        let mask = file.out.len();
        file.patch(mask_slot, mask);
        file.u32(extent);
        file.u32(extent);
        file.u32(0);
        file.end();
        let hierarchy_slot = file.slot();
        if placement != "no-tail" {
            file.ptr(0);
        }
        let hierarchy = match placement {
            "backward" | "overlap" => backward,
            "eof" => file.out.len(),
            "wrong-width" => hierarchy(&mut file, 2, 1, 4, &[0; 8], Compression::None),
            "wrong-bpp" => hierarchy(&mut file, 1, 1, 1, &[0], Compression::None),
            _ => hierarchy(&mut file, 1, 1, 4, &0f32.to_be_bytes(), Compression::None),
        };
        let confirmed = matches!(placement, "forward" | "backward");
        file.patch(hierarchy_slot, hierarchy);
        let reader = Xcf::parse(&file.out).unwrap();
        let info = reader
            .visit_layer_tiles(0, SampleOptions::default(), &mut (source.data.len()), GO, |tile| {
                assert_eq!(tile.sample(0)?, SourceSample::F32(0.25));
                Ok(())
            })
            .unwrap()
            .unwrap();
        assert!(!info.transfer_is_assumed, "{placement}");
        assert_eq!(info.precision.transfer, Transfer::Nonlinear);
        let visit = reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut ((extent * extent * 4) as usize), GO, |tile| {
            assert_eq!(tile.sample(0)?, SourceSample::F32(0.0));
            Ok(())
        });
        if confirmed {
            assert!(visit.unwrap().is_some());
            let owner = &reader.image.layers[0];
            assert!(reader.confirm_mask_record(owner, GO).is_ok());
            let mut overlapping_owner = owner.clone();
            overlapping_owner.source_record = hierarchy..hierarchy + 20;
            assert!(matches!(reader.confirm_mask_record(&overlapping_owner, GO),
                Err(Error::Invalid(message)) if message.contains("owner record")));
            // The fixed prefix is disjoint. Its pointer-list terminator also
            // belongs to the hierarchy and may not overlap the owner.
            let fixed_end = hierarchy + if reader.c.wide { 20 } else { 16 };
            let full_end = reader.hierarchy_head(hierarchy, 1).unwrap().header.end;
            assert!(fixed_end < full_end);
            overlapping_owner.source_record = fixed_end..full_end;
            assert!(matches!(reader.confirm_mask_record(&overlapping_owner, GO),
                Err(Error::Invalid(message)) if message.contains("owner record")));
        } else {
            assert!(visit.is_err(), "{placement}");
        }
    }
}

#[test]
fn channel_tail_forward_boundary_is_checked_before_work_and_keeps_typed_work_refusals() {
    let bytes = Source::gray(150, 1, vec![22]).write();
    let reader = Xcf::parse(&bytes).unwrap();
    let data = [1u64.to_be_bytes(), 0u64.to_be_bytes()].concat();
    for (hierarchy, expected_spent) in [(4, 0), (8, 8), (16, 16)] {
        let mut cursor = crate::Cursor { b: &data, pos: 0, wide: true };
        let mut budget = crate::records::Budget::new(16, 0);
        let result = reader.channel_effects_tail(&mut cursor, hierarchy, GO, Some(&mut budget));
        assert_eq!(16 - budget.work_remaining(), expected_spent);
        if hierarchy == 16 {
            result.unwrap();
        } else {
            assert!(matches!(result, Err(ChannelTailError::Source(_))));
        }
        assert!(cursor.pos <= hierarchy);
    }
    let mut cursor = crate::Cursor { b: &data, pos: 0, wide: true };
    let mut budget = crate::records::Budget::new(7, 0);
    assert!(matches!(
        reader.channel_effects_tail(&mut cursor, 16, GO, Some(&mut budget)),
        Err(ChannelTailError::Metadata(crate::records::StopReason::WorkLimit))
    ));
    assert_eq!(cursor.pos, 0);
}

#[test]
fn pre26_public_channel_visitors_follow_tiles_in_gaps_including_adjacent_zeros() {
    for version in [10, 11, 22] {
        for (gap, zero) in [(0, true), (1, true), (1, false), (2, true)] {
            for points_to_gap in [false, true] {
                if gap == 0 && points_to_gap {
                    continue;
                }
                let mut source = Source::gray(150, 1, vec![22, 44]);
                source.width = 2;
                source.version = version;
                source.channel = Some(vec![22, 44]);
                source.mask = Some(vec![22, 44]);
                for role in ["channel", "mask"] {
                    let mut file = W { out: source.write(), wide: version >= 11 };
                    let reader = Xcf::parse(&file.out).unwrap();
                    let pointer = if role == "channel" { reader.channels[0] } else { reader.image.layers[0].mask };
                    let mut cursor = reader.c.at(pointer);
                    cursor.take(8).unwrap();
                    cursor.string_bytes().unwrap();
                    props(&mut cursor).unwrap();
                    let hierarchy_slot = cursor.pos;
                    let hierarchy = cursor.ptr().unwrap();
                    let old_end = cursor.pos;
                    let width = if version >= 11 { 8 } else { 4 };
                    // Insert only this record's local gap and relocate its hierarchy
                    // pointers; other recorded source offsets all precede the insertion.
                    file.out.splice(old_end..old_end, std::iter::repeat_n(if zero { 0 } else { 77 }, gap * width));
                    let new_hierarchy = hierarchy + gap * width;
                    file.patch(hierarchy_slot, new_hierarchy);
                    let reader = Xcf::parse(&file.out).unwrap();
                    let mut head_cursor = reader.c.at(new_hierarchy + 12);
                    let old_level = head_cursor.ptr().unwrap();
                    let new_level = old_level + gap * width;
                    file.patch(new_hierarchy + 12, new_level);
                    let reader = Xcf::parse(&file.out).unwrap();
                    let mut tile_cursor = reader.c.at(new_level + 8);
                    let old_tile = tile_cursor.ptr().unwrap();
                    file.patch(new_level + 8, if points_to_gap { old_end } else { old_tile + gap * width });
                    let reader = Xcf::parse(&file.out).unwrap();
                    let mut seen = Vec::new();
                    let visit = |tile: SourceTile<'_>| {
                        seen.extend_from_slice(tile.data);
                        Ok(())
                    };
                    let result = if role == "channel" {
                        reader.visit_channel_tiles(0, SampleOptions::default(), &mut 2, GO, visit).map(|_| ())
                    } else {
                        reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut 2, GO, visit).map(|_| ())
                    };
                    let legacy = if role == "channel" {
                        reader.channel(0, &mut 8, GO).unwrap().1
                    } else {
                        reader.layer_mask(0, &mut 8, GO).unwrap().unwrap().1
                    };
                    result.unwrap();
                    let expected = if points_to_gap { [if zero { 0 } else { 77 }; 2] } else { [22, 44] };
                    assert_eq!(seen, expected, "v{version} {role}, {gap} gap words");
                    assert_eq!(legacy.data, expected.map(|value| f32::from(value) / 255.));
                }
            }
        }
    }
}

#[test]
fn layer_mask_pixels_exclude_the_owner_record_but_allow_adjacent_tiles() {
    for version in [10, 11, 26] {
        for adjacent in [false, true] {
            let mut source = Source::gray(150, 1, vec![22, 44]);
            source.width = 2;
            source.version = version;
            source.mask = Some(vec![22, 44]);
            let mut file = W { out: source.write(), wide: version >= 11 };
            let reader = Xcf::parse(&file.out).unwrap();
            let owner = &reader.image.layers[0];
            let record = file.out[owner.source_record.clone()].to_vec();
            let mut master = reader.c.at(14 + 12 + 4);
            props(&mut master).unwrap();
            let layer_slot = master.pos;
            let mut mask = reader.c.at(owner.mask);
            mask.take(8).unwrap();
            mask.string_bytes().unwrap();
            props(&mut mask).unwrap();
            let hierarchy = mask.ptr().unwrap();
            let head = reader.hierarchy_head(hierarchy, 1).unwrap();
            let payload = file.out.len();
            file.out.extend([22, 44]);
            let relocated = file.out.len();
            file.out.extend(record);
            file.patch(layer_slot, relocated);
            file.patch(head.level + 8, if adjacent { payload } else { relocated });
            let reader = Xcf::parse(&file.out).unwrap();
            let mut samples = Vec::new();
            let visited = reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut 2, GO, |tile| {
                samples.extend_from_slice(tile.data);
                Ok(())
            });
            let pixels = reader.layer_mask(0, &mut 8, GO);
            if adjacent {
                visited.unwrap().unwrap();
                assert_eq!(samples, [22, 44]);
                assert_eq!(pixels.unwrap().unwrap().1.data, [22.0 / 255.0, 44.0 / 255.0]);
            } else {
                assert!(visited.is_err(), "v{version}: owner framing is not mask samples");
                assert!(samples.is_empty());
                assert!(pixels.is_err(), "v{version}: both mask entry points exclude their owner");
            }
        }
    }
}

#[test]
fn raw_tile_suffix_does_not_define_framing_for_the_next_primary_tile() {
    let version = 11;
    let mut source = Source::gray(150, 1, vec![0]);
    source.version = version;
    let mut file = W { out: source.write(), wide: true };
    let hierarchy = file.out.len();
    for word in [128, 1, 1] {
        file.u32(word);
    }
    let level_slot = file.slot();
    let dummy_slot = file.slot();
    file.ptr(0);
    let level = file.out.len();
    file.patch(level_slot, level);
    file.u32(128);
    file.u32(1);
    let first_slot = file.slot();
    let second_slot = file.slot();
    file.ptr(0);
    let first = file.out.len();
    file.patch(first_slot, first);
    file.patch(second_slot, first + 64);
    file.patch(dummy_slot, first + 60);
    let mut expected = [33u8; 128];
    expected[60..64].copy_from_slice(&64u32.to_be_bytes());
    expected[64..72].fill(0);
    file.out.extend(expected);
    let reader = Xcf::parse(&file.out).unwrap();
    let legacy = reader.hierarchy(hierarchy, 1, false, &mut 512, GO).unwrap();
    assert_eq!(legacy.data, expected.map(|v| f32::from(v) / 255.0));
    let target = VisitTarget {
        pointer: hierarchy,
        channels: 1,
        indexed: false,
        dimensions: Some((128, 1)),
        coverage: false,
        transfer_is_assumed: false,
        excluded_source: &[],
    };
    let mut delivered = Vec::new();
    reader
        .visit_hierarchy(target, SampleOptions::default(), &mut 128, GO, |tile| {
            delivered.extend_from_slice(tile.data);
            Ok(())
        })
        .unwrap();
    assert_eq!(delivered, expected);
}

#[test]
fn perceptual_precision_requires_an_evidenced_header_even_on_saved_channels() {
    for version in [4, 5, 6, 7, 10, 11, 12, 13, 26] {
        for (code, bytes) in [(175, 1), (275, 2), (375, 4), (575, 2), (675, 4), (775, 8)] {
            for selection in [true, false] {
                let data = vec![0x3c; bytes];
                let mut source = Source::gray(code, bytes, data.clone());
                source.version = version;
                source.channel = Some(data.clone());
                source.channel_selection = selection;
                let file = source.write();
                let result = Xcf::parse_with_source_precision(&file, GO);
                if (version, code) == (12, 675) {
                    let reader = result.unwrap();
                    let (channel, drawable) = reader
                        .visit_channel_tiles(0, SampleOptions::default(), &mut 4, GO, |tile| {
                            assert_eq!(tile.data, data);
                            assert!(tile.drawable.transfer_is_assumed);
                            assert_eq!(tile.drawable.precision.transfer, Transfer::Perceptual);
                            Ok(())
                        })
                        .unwrap();
                    assert_eq!(channel.selection, selection);
                    assert!(drawable.transfer_is_assumed);
                    assert_eq!(drawable.precision.storage, reader.image().precision);
                } else {
                    assert!(matches!(result, Err(Error::Invalid(message)) if message.contains("unknown precision")), "v{version} code {code}");
                }
            }
        }
    }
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
    let target = VisitTarget {
        pointer,
        channels: 1,
        indexed: false,
        dimensions: Some((1, 1)),
        coverage: false,
        transfer_is_assumed: false,
        excluded_source: &[],
    };
    let mut data = Vec::new();
    reader
        .visit_hierarchy(target, SampleOptions::default(), &mut 1, GO, |tile| {
            data.extend_from_slice(tile.data);
            Ok(())
        })
        .unwrap();
    assert_eq!(data, [73]);
    assert_eq!(reader.hierarchy(pointer, 1, false, &mut 4, GO).unwrap().data, [73.0 / 255.0]);
}

#[test]
fn legacy_layer_rejects_mismatched_dimensions_before_charging_pixels() {
    use crate::tests::{TestImage, TestLayer};
    for version in [10, 26] {
        let mut image = TestImage::rgb8(1, 1);
        image.version = version;
        image.layers.push(TestLayer::rgba("Wrong", 1, 1, vec![0; 4]));
        image.layers.push(TestLayer::rgba("Valid", 1, 1, vec![255; 4]));
        for offset in [0, 4] {
            let mut bytes = image.write();
            let field = Xcf::parse(&bytes).unwrap().layer_sources[0] + offset;
            bytes[field..field + 4].copy_from_slice(&2u32.to_be_bytes());
            let reader = Xcf::parse(&bytes).unwrap();
            let mut budget = 16;
            assert!(matches!(reader.layer_pixels(0, &mut budget, GO), Err(Error::Invalid(message)) if message.contains("were declared")));
            assert_eq!(budget, 16);
            assert_eq!(reader.layer_pixels(1, &mut budget, GO).unwrap().unwrap().data, [1.0; 4]);
            assert_eq!(budget, 0);
        }
    }
}

#[test]
fn legacy_mask_and_channel_reject_hierarchy_dimension_mismatches_without_charging_pixels() {
    for version in [10, 26] {
        let mut source = Source::gray(150, 1, vec![0; 4]);
        source.version = version;
        source.width = 2;
        source.height = 2;
        source.mask = Some(vec![128; 4]);
        source.channel = Some(vec![64; 4]);
        let baseline = source.write();

        // The ordinary, matching hierarchies still decode with the expected size and pixel charge.
        let reader = Xcf::parse(&baseline).unwrap();
        let mut budget = 32;
        let (_, mask) = reader.layer_mask(0, &mut budget, GO).unwrap().unwrap();
        let (_, channel) = reader.channel(0, &mut budget, GO).unwrap();
        assert_eq!((mask.width, mask.height, channel.width, channel.height, budget), (2, 2, 2, 2, 0));

        for (width, height) in [(1, 2), (2, 1)] {
            let mut fixture = W { out: baseline.clone(), wide: version >= 11 };
            let wrong = hierarchy(&mut fixture, width, height, 1, &[255; 2], Compression::None);
            let reader = Xcf::parse(&fixture.out).unwrap();
            let slots = [reader.image.layers[0].mask, reader.channels[0]].map(|offset| {
                let mut cursor = reader.c.at(offset);
                cursor.take(8).unwrap();
                cursor.string_bytes().unwrap();
                props(&mut cursor).unwrap();
                cursor.pos
            });
            for slot in slots {
                // See the metadata record's original dimensions while following a different hierarchy.
                if fixture.wide {
                    fixture.out[slot..slot + 8].copy_from_slice(&(wrong as u64).to_be_bytes());
                } else {
                    fixture.out[slot..slot + 4].copy_from_slice(&(wrong as u32).to_be_bytes());
                }
            }
            let reader = Xcf::parse(&fixture.out).unwrap();
            for mask in [false, true] {
                let before = reader.meta_budget.get();
                let mut budget = 32;
                let result = if mask { reader.layer_mask(0, &mut budget, GO) } else { reader.channel(0, &mut budget, GO).map(Some) };
                assert!(
                    matches!(result, Err(Error::Invalid(ref message)) if message.contains("hierarchy dimensions do not match")),
                    "version {version}, mask={mask}, wrong dimensions {width}x{height}: {result:?}"
                );
                assert_eq!(reader.meta_budget.get(), before, "failed reads must refund the channel name");
                assert_eq!(budget, 32, "mismatched pixels must be refused before the budget charge");
            }
        }
    }
}

#[test]
fn a_dummy_overlapping_the_image_header_does_not_bound_a_stored_zero_tile() {
    let mut file = W::new(10);
    for word in [1, 1, 1, 150] {
        file.u32(word);
    }
    file.prop(17, &[0]);
    file.end();
    file.ptr(0); // Layers.
    let channel_end = file.out.len();
    file.ptr(0);
    let start = file.out.len();
    file.out.extend_from_slice(&[0; 8]);
    let pointer = file.out.len();
    for word in [1, 1, 1] {
        file.u32(word);
    }
    let level_slot = file.slot();
    file.ptr(channel_end); // Terminator plus stored bytes look like a dummy.
    file.ptr(0);
    let level = file.out.len();
    file.patch(level_slot, level);
    file.u32(1);
    file.u32(1);
    file.ptr(start);
    file.ptr(0);

    let reader = Xcf::parse(&file.out).unwrap();
    let target = VisitTarget {
        pointer,
        channels: 1,
        indexed: false,
        dimensions: Some((1, 1)),
        coverage: false,
        transfer_is_assumed: false,
        excluded_source: &[],
    };
    reader
        .visit_hierarchy(target, SampleOptions::default(), &mut 1, GO, |tile| {
            assert_eq!(tile.origin, TileOrigin::Stored);
            assert_eq!(tile.data, [0]);
            Ok(())
        })
        .unwrap();
    assert_eq!(reader.hierarchy(pointer, 1, false, &mut 4, GO).unwrap().data, [0.0]);
}

#[test]
fn a_missing_path_table_terminator_does_not_claim_the_next_tile() {
    for pointer_shaped_tile in [false, true] {
        check_path_table_pixel_boundary(false, false, pointer_shaped_tile, false);
    }
}

#[test]
fn a_terminated_path_table_protects_its_boundary_after_a_backward_pointer() {
    for backward in [false, true] {
        check_path_table_pixel_boundary(true, backward, false, false);
    }
}

#[test]
fn transparent_tile_after_the_path_terminator_remains_readable() {
    check_path_table_pixel_boundary(true, false, false, true);
}

fn check_path_table_pixel_boundary(terminated: bool, backward: bool, pointer_shaped_tile: bool, transparent: bool) {
    use crate::records::{Budget, Limits, StopReason};
    let mut expected = if transparent { [0; 8] } else { [17, 34, 51, 68, 85, 102, 119, 136] };
    let mut file = W::new(18);
    for word in [2, 1, 0, 150] {
        file.u32(word);
    }
    file.prop(17, &[0]);
    file.end();
    file.ptr(0); // Layers.
    file.ptr(0); // Channels.
    if backward {
        file.ptr(1);
    }
    let path_slot = file.slot();
    if terminated {
        file.ptr(0);
    }
    let tile = file.out.len();
    file.out.extend_from_slice(&expected);
    let path = file.out.len();
    file.patch(path_slot, path);
    if pointer_shaped_tile {
        expected = (path as u64).to_be_bytes();
        file.out[tile..path].copy_from_slice(&expected);
    }
    file.string("Path");
    file.u32(16);
    file.end();
    file.u32(1); // Path format version.
    file.u32(0); // Strokes.
    let pointer = hierarchy(&mut file, 2, 1, 4, &[0; 8], Compression::None);
    let reader = Xcf::parse(&file.out).unwrap();
    let level = reader.c.at(pointer + 12).ptr().unwrap();
    file.patch(level + 8, tile);
    let reader = Xcf::parse(&file.out).unwrap();

    let paths = reader.path_offsets(Limits::default(), &mut Budget::default(), GO).unwrap();
    assert_eq!(
        paths.records,
        if backward {
            vec![]
        } else if pointer_shaped_tile {
            vec![path, path]
        } else {
            vec![path]
        }
    );
    assert_eq!(paths.stopped.map(|d| d.reason), (!terminated || backward).then_some(StopReason::Malformed));
    let target = || VisitTarget {
        pointer,
        channels: 4,
        indexed: false,
        dimensions: Some((2, 1)),
        coverage: false,
        transfer_is_assumed: false,
        excluded_source: &[],
    };
    let mut actual = Vec::new();
    reader
        .visit_hierarchy(target(), SampleOptions::default(), &mut 8, GO, |tile| {
            actual.extend_from_slice(tile.data);
            Ok(())
        })
        .unwrap();
    assert_eq!(actual, expected);
    assert_eq!(reader.hierarchy(pointer, 4, false, &mut 32, GO).unwrap().data, expected.map(|v| f32::from(v) / 255.0));
    if terminated {
        // The recognized table's terminal slot is protected from both readers.
        file.patch(level + 8, tile - 8);
        let reader = Xcf::parse(&file.out).unwrap();
        assert!(reader.hierarchy(pointer, 4, false, &mut 32, GO).is_err());
        assert!(reader.visit_hierarchy(target(), SampleOptions::default(), &mut 8, GO, |_| panic!("table bytes delivered")).is_err());
    }
}

#[test]
fn path_slots_and_pointer_shaped_tiles_have_explicit_recovery_boundaries() {
    use crate::records::{Budget, Limits, StopReason};
    let data = [17, 34, 51, 68, 85, 102, 119, 136];
    for (terminated, pointer_delta) in [(false, None), (false, Some(0)), (false, Some(8)), (true, None), (true, Some(8))] {
        let mut file = W::new(18);
        for word in [2, 1, 0, 150] {
            file.u32(word);
        }
        file.prop(17, &[0]);
        file.end();
        file.ptr(0); // Layers.
        file.ptr(0); // Channels.
        let path_slot = file.slot();
        if terminated {
            file.ptr(0);
        }
        let tile = file.out.len();
        file.out.extend_from_slice(&data);
        let path = file.out.len();
        let expected = pointer_delta.map_or(data, |delta: u64| (path as u64 + delta).to_be_bytes());
        file.out[tile..path].copy_from_slice(&expected);
        file.patch(path_slot, path);
        file.string("Path");
        file.u32(16);
        file.end();
        file.u32(1); // Path format version.
        file.u32(0); // Strokes.
        let pointer = hierarchy(&mut file, 2, 1, 4, &[0; 8], Compression::None);
        let reader = Xcf::parse(&file.out).unwrap();
        let level = reader.c.at(pointer + 12).ptr().unwrap();
        file.patch(level + 8, tile);
        let reader = Xcf::parse(&file.out).unwrap();

        let paths = reader.path_offsets(Limits::default(), &mut Budget::default(), GO).unwrap();
        assert_eq!(paths.records.first(), Some(&path));
        assert_eq!(paths.stopped.map(|d| d.reason), (!terminated).then_some(StopReason::Malformed));
        let target = || VisitTarget {
            pointer,
            channels: 4,
            indexed: false,
            dimensions: Some((2, 1)),
            coverage: false,
            transfer_is_assumed: false,
            excluded_source: &[],
        };
        // A distinct in-bounds target extends the recovered prefix. A duplicate
        // target does not. A confirmed zero ends the table in either case.
        if !terminated && pointer_delta == Some(8) {
            assert_eq!(paths.records, [path, path + 8]);
            assert!(reader.hierarchy(pointer, 4, false, &mut 32, GO).is_err());
            assert!(reader.visit_hierarchy(target(), SampleOptions::default(), &mut 8, GO, |_| panic!("second slot delivered")).is_err());
            continue;
        }
        let mut actual = Vec::new();
        reader
            .visit_hierarchy(target(), SampleOptions::default(), &mut 8, GO, |tile| {
                actual.extend_from_slice(tile.data);
                Ok(())
            })
            .unwrap();
        assert_eq!(actual, expected);
        assert_eq!(reader.hierarchy(pointer, 4, false, &mut 32, GO).unwrap().data, expected.map(|v| f32::from(v) / 255.0));
        for slot in (path_slot..tile).step_by(8) {
            file.patch(level + 8, slot);
            let reader = Xcf::parse(&file.out).unwrap();
            assert!(reader.hierarchy(pointer, 4, false, &mut 32, GO).is_err());
            assert!(reader.visit_hierarchy(target(), SampleOptions::default(), &mut 8, GO, |_| panic!("table bytes delivered")).is_err());
        }
    }
}

#[test]
fn both_pixel_readers_exclude_a_path_terminator_after_an_invalid_pointer() {
    use crate::records::{Budget, Limits, StopReason};
    for bad_pointer in [1, usize::MAX] {
        let mut file = W::new(18);
        for word in [1, 1, 1, 150] {
            file.u32(word);
        }
        file.prop(17, &[0]);
        file.end();
        let layer_slot = file.slot();
        file.ptr(0); // End of layer table.
        file.ptr(0); // Channels.
        file.ptr(bad_pointer);
        let terminator = file.out.len();
        file.ptr(0);
        let layer = file.out.len();
        file.patch(layer_slot, layer);
        for word in [1, 1, 2] {
            file.u32(word);
        }
        file.string("Gray");
        file.end();
        let hierarchy_slot = file.slot();
        file.ptr(0); // No mask.
        let pointer = hierarchy(&mut file, 1, 1, 1, &[73], Compression::None);
        file.patch(hierarchy_slot, pointer);
        let reader = Xcf::parse(&file.out).unwrap();
        let level = reader.c.at(pointer + 12).ptr().unwrap();
        file.patch(level + 8, terminator);
        let reader = Xcf::parse(&file.out).unwrap();

        let paths = reader.path_offsets(Limits::default(), &mut Budget::default(), GO).unwrap();
        assert_eq!(paths.stopped.unwrap().reason, StopReason::Malformed);
        assert!(reader.layer_pixels(0, &mut 4, GO).is_err());
        assert!(reader.visit_layer_tiles(0, SampleOptions::default(), &mut 1, GO, |_| panic!("table bytes delivered")).is_err());
    }
}

#[test]
fn floating_layer_equality_ignores_a_relocated_saved_channel_record() {
    use crate::records::{Budget, Limits};
    let mut source = Source::gray(150, 1, vec![7]);
    source.floating = true;
    source.channel = Some(vec![128]);
    let bytes = source.write();
    let before = Xcf::parse(&bytes).unwrap();
    let original = before.channels[0];
    let properties = before.layer_properties(0, Limits::default(), &mut Budget::default(), GO).unwrap();
    let property = properties.records.iter().find(|p| p.kind == 5).unwrap();
    assert_eq!(property.payload, (original as u64).to_be_bytes());

    let mut moved = W { out: bytes.clone(), wide: true };
    let relocated = moved.out.len();
    moved.out.extend_from_slice(&bytes[original..]);
    let channel_slot = before.path_sources.unwrap().start - 16; // The saved channel pointer and its terminator.
    moved.patch(channel_slot, relocated);
    moved.patch(property.offset + 8, relocated);
    let after = Xcf::parse(&moved.out).unwrap();
    assert_eq!(after.channels, [relocated]);
    let properties = after.layer_properties(0, Limits::default(), &mut Budget::default(), GO).unwrap();
    assert_eq!(properties.records.iter().find(|p| p.kind == 5).unwrap().payload, (relocated as u64).to_be_bytes());
    assert_eq!(before.image(), after.image());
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
    let target = VisitTarget {
        pointer,
        channels: 1,
        indexed: false,
        dimensions: Some((1, 1)),
        coverage: false,
        excluded_source: &[],
        transfer_is_assumed: false,
    };
    assert!(reader.visit_hierarchy(target, options(SampleOrder::BigEndian), &mut 1, GO, |_| panic!("overlapping level")).is_err());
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

fn salvage_fixture(version: u32, case: &str) -> (W, usize, usize) {
    use crate::tests::{TestImage, TestLayer};
    let width = if version >= 11 { 8 } else { 4 };
    let mut image = TestImage::rgb8(1, 1);
    image.version = version;
    let mut first = TestLayer::rgba("Floating", 1, 1, vec![64, 192]);
    first.kind = 3;
    let len = match case {
        "short" => width - 1,
        "long" => width + 1,
        _ => width,
    };
    first.props.push((5, vec![0; len]));
    if matches!(case, "duplicate" | "conflict") {
        first.props.push((5, vec![0; width]));
    }
    if case == "own-mask" {
        first.mask = Some(vec![45]);
    }
    image.layers.push(first);
    let mut healthy = TestLayer::rgba("Healthy", 1, 1, vec![255; 4]);
    healthy.mask = Some(vec![73]);
    image.layers.push(healthy);
    image.channels.push(("Saved", vec![55], false));
    let mut file = W { out: image.write(), wide: version >= 11 };
    let slots = floating_slots(&file);
    let slot = slots.payload;
    match case {
        "past-end" => file.out[slot..slot + width].fill(255),
        "unknown" => file.patch(slot, 1),
        "ordinary-layer" => file.patch(slot, slots.owner),
        "valid" | "own-mask" => file.patch(slot, slots.mask),
        "duplicate" | "conflict" => {
            file.patch(slot, slots.mask);
            file.patch(slot + width + 8, if case == "duplicate" { slots.mask } else { slots.channel });
        }
        _ => {}
    }
    (file, slot, len)
}

#[test]
fn salvage_preserves_metadata_and_reserves_pixels_for_healthy_layers() {
    use crate::records::{Budget, Limits};
    for version in [10, 26] {
        for case in ["null", "past-end", "unknown", "ordinary-layer", "short", "long", "duplicate", "conflict", "own-mask", "valid"] {
            let (file, slot, len) = salvage_fixture(version, case);
            let bytes = &file.out;
            let reader = Xcf::parse_salvaging_attachments(bytes, GO).unwrap();
            if case == "valid" {
                let strict = Xcf::parse(bytes).unwrap();
                assert_eq!(strict.image(), reader.image());
                assert!(reader.unresolved_floating_layers().is_empty());
                let info = reader.visit_layer_tiles(0, SampleOptions::default(), &mut 2, GO, |_| Ok(())).unwrap().unwrap();
                assert!(info.transfer_is_assumed);
                continue;
            }
            assert!(Xcf::parse(bytes).is_err(), "{case}");
            assert_eq!(reader.unresolved_floating_layers(), &[0], "{case}");
            assert!(reader.image().layers[0].floating_selection);
            let limited = reader.layer_properties(0, Limits::default(), &mut Budget::new(0, 0), GO).unwrap();
            assert!(limited.stopped.is_some() && limited.records.is_empty());
            let props = reader.layer_properties(0, Limits::default(), &mut Budget::default(), GO).unwrap();
            let raw: Vec<_> = props.records.iter().filter(|p| p.kind == 5).map(|p| p.payload).collect();
            assert_eq!(raw[0], &bytes[slot..slot + len]);
            assert_eq!(raw.len(), if matches!(case, "duplicate" | "conflict") { 2 } else { 1 });
            let metadata = reader.meta_budget.get();
            let mut budget = 25;
            assert!(reader.layer_pixels(0, &mut budget, GO).is_err());
            assert!(reader.layer_mask(0, &mut budget, GO).is_err());
            assert!(reader.visit_layer_tiles(0, SampleOptions::default(), &mut budget, GO, |_| panic!("damaged layer")).is_err());
            assert!(reader.visit_layer_mask_tiles(0, SampleOptions::default(), &mut budget, GO, |_| panic!("damaged mask")).is_err());
            assert_eq!(budget, 25);
            assert_eq!(reader.meta_budget.get(), metadata);
            assert_eq!(reader.image().layers[1].name, "Healthy");
            assert_eq!(reader.layer_pixels(1, &mut budget, GO).unwrap().unwrap().data, [1.0; 4]);
            assert_eq!(reader.layer_mask(1, &mut budget, GO).unwrap().unwrap().1.data, [73.0 / 255.0]);
            reader
                .visit_layer_tiles(1, SampleOptions::default(), &mut budget, GO, |tile| {
                    assert_eq!(tile.data, [255; 4]);
                    Ok(())
                })
                .unwrap()
                .unwrap();
            reader
                .visit_layer_mask_tiles(1, SampleOptions::default(), &mut budget, GO, |tile| {
                    assert_eq!(tile.data, [73]);
                    Ok(())
                })
                .unwrap()
                .unwrap();
            assert_eq!(budget, 0);
            assert!(Xcf::parse_salvaging_attachments(&bytes[..slot + len - 1], GO).is_err());
            assert!(matches!(Xcf::parse_salvaging_attachments(bytes, &|| false), Err(Error::Cancelled)));
        }
    }
}

#[test]
fn salvage_reports_multiple_unresolved_layers_in_file_order() {
    use crate::tests::{TestImage, TestLayer};
    let mut image = TestImage::rgb8(1, 1);
    image.version = 26;
    for name in ["First", "Second"] {
        let mut layer = TestLayer::rgba(name, 1, 1, vec![255; 4]);
        layer.props.push((5, vec![0; 8]));
        image.layers.push(layer);
    }
    let bytes = image.write();
    let reader = Xcf::parse_salvaging_attachments(&bytes, GO).unwrap();
    assert_eq!(reader.unresolved_floating_layers(), &[0, 1]);
    let mut budget = 32;
    for index in 0..2 {
        assert!(reader.layer_pixels(index, &mut budget, GO).is_err());
    }
    assert_eq!(budget, 32);
}

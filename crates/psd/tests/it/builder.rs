//! Builder and pixel extraction tests.

use craft_psd::*;

fn rgba_pattern(w: usize, h: usize, seed: u8) -> Vec<u8> {
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            v.extend_from_slice(&[
                (x * 10) as u8 ^ seed,
                (y * 20) as u8,
                (x + y) as u8 ^ seed,
                if (x + y) % 3 == 0 { 0 } else { 200 + (x % 50) as u8 },
            ]);
        }
    }
    v
}

fn built(b: &PsdBuilder) -> PsdFile {
    let bytes = b.to_bytes().unwrap();
    let f = PsdFile::from_bytes(&bytes).unwrap();
    assert_eq!(f.to_bytes().unwrap(), bytes, "byte stable");
    assert_eq!(f, b.build().unwrap(), "model stable");
    f
}

macro_rules! rgba8_case {
    ($name:ident, $ver:expr, $comp:expr) => {
        #[test]
        fn $name() {
            let px = rgba_pattern(7, 5, 3);
            let mut b = PsdBuilder::new(10, 8).version($ver).compression($comp);
            b.push_layer(LayerSpec::new("L", -2, 1, 7, 5, PixelData::Rgba8(px.clone())));
            let f = built(&b);
            let img = f.layer(0).unwrap().rgba8().unwrap();
            assert_eq!((img.left, img.top, img.width, img.height), (-2, 1, 7, 5));
            assert_eq!(img.data, px);
        }
    };
}

rgba8_case!(rgba8_psd_raw, Version::Psd, Compression::Raw);
rgba8_case!(rgba8_psd_rle, Version::Psd, Compression::Rle);
rgba8_case!(rgba8_psd_zip, Version::Psd, Compression::Zip);
rgba8_case!(rgba8_psd_zipp, Version::Psd, Compression::ZipPrediction);
rgba8_case!(rgba8_psb_raw, Version::Psb, Compression::Raw);
rgba8_case!(rgba8_psb_rle, Version::Psb, Compression::Rle);
rgba8_case!(rgba8_psb_zip, Version::Psb, Compression::Zip);
rgba8_case!(rgba8_psb_zipp, Version::Psb, Compression::ZipPrediction);

#[test]
fn rgba16_layers_scale_to_8bit() {
    let n = 4 * 3;
    let px: Vec<u16> = (0..n * 4).map(|i| (i as u16).wrapping_mul(5003)).collect();
    for comp in Compression::ALL {
        let mut b = PsdBuilder::new(4, 3).depth(16).compression(comp);
        b.push_layer(LayerSpec::new("x", 0, 0, 4, 3, PixelData::Rgba16(px.clone())));
        let f = built(&b);
        assert!(matches!(f.layer_info_placement, LayerInfoPlacement::GlobalBlock { key: [b'L', b'r', b'1', b'6'], .. }));
        let l = f.layer(0).unwrap();
        let img = l.rgba8().unwrap();
        let expect: Vec<u8> = px.iter().map(|&v| ((u32::from(v) * 255 + 32767) / 65535) as u8).collect();
        assert_eq!(img.data, expect);
        // Raw 16-bit samples are exact.
        let red = pixels::samples_u16(&l.channel_bytes(0).unwrap());
        assert_eq!(red, px.iter().step_by(4).copied().collect::<Vec<_>>());
    }
}

#[test]
fn grayscale_builder() {
    let px: Vec<u8> = (0..6).flat_map(|i| [i * 40, 255 - i]).collect();
    let mut b = PsdBuilder::new(3, 2).color_mode(ColorMode::Grayscale);
    b.push_layer(LayerSpec::new("g", 0, 0, 3, 2, PixelData::GrayA8(px.clone())));
    b.composite(PixelData::GrayA8(px.clone()));
    let f = built(&b);
    assert_eq!(f.header.color_mode, ColorMode::Grayscale);
    let img = f.layer(0).unwrap().rgba8().unwrap();
    for i in 0..6 {
        assert_eq!(&img.data[i * 4..i * 4 + 4], &[px[i * 2], px[i * 2], px[i * 2], px[i * 2 + 1]]);
    }
    let c = f.composite_rgba8().unwrap();
    assert_eq!(c.data, img.data);
    assert_eq!(f.header.channels, 2);
}

#[test]
fn grayscale16_builder() {
    let px: Vec<u16> = vec![0, 65535, 32768, 65535];
    let mut b = PsdBuilder::new(2, 1).color_mode(ColorMode::Grayscale).depth(16);
    b.push_layer(LayerSpec::new("g", 0, 0, 2, 1, PixelData::GrayA16(px)));
    let f = built(&b);
    assert_eq!(f.layer(0).unwrap().rgba8().unwrap().data, vec![0, 0, 0, 255, 128, 128, 128, 255]);
}

#[test]
fn cmyk_builder_inverts_ink() {
    // One pixel: C=0 M=0 Y=0 K=0 ink (white), one: K=255 (black).
    let px = vec![0, 0, 0, 0, 255, 0, 0, 0, 255, 255];
    let mut b = PsdBuilder::new(2, 1).color_mode(ColorMode::Cmyk);
    b.push_layer(LayerSpec::new("c", 0, 0, 2, 1, PixelData::Cmyka8(px.clone())));
    b.composite(PixelData::Cmyka8(px));
    let f = built(&b);
    assert_eq!(f.header.channels, 4);
    let l = f.layer(0).unwrap();
    assert_eq!(l.channel_bytes(0).unwrap(), vec![255, 255]); // stored inverted
    assert_eq!(l.channel_bytes(3).unwrap(), vec![255, 0]);
    assert_eq!(l.rgba8().unwrap().data, vec![255, 255, 255, 255, 0, 0, 0, 255]);
    assert_eq!(f.composite_rgba8().unwrap().data, vec![255, 255, 255, 255, 0, 0, 0, 255]);
}

#[test]
fn gray_and_cmyk_composites_are_matted_on_white() {
    // Gray: black at half coverage, then fully transparent black.
    let gray = vec![0, 128, 0, 0];
    let mut b = PsdBuilder::new(2, 1).color_mode(ColorMode::Grayscale);
    b.push_layer(LayerSpec::new("g", 0, 0, 2, 1, PixelData::GrayA8(gray.clone())));
    b.composite(PixelData::GrayA8(gray));
    let f = built(&b);
    // Stored over white: a middle gray where half covered, the color kept where transparent.
    assert_eq!(&f.decode_merged().unwrap()[..2], &[127, 0]);
    assert_eq!(f.composite_rgba8().unwrap().data, [0, 0, 0, 128, 0, 0, 0, 0], "the matte comes off");
    let p = f.composite_f32().unwrap().data[0];
    assert!(p[..3].iter().all(|c| c.abs() < 0.01) && (p[3] - 128.0 / 255.0).abs() < 1e-6, "{p:?}");

    // CMYK: black ink at half coverage, as ink on white paper (stored inverted).
    let ink = vec![0, 0, 0, 255, 128];
    let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Cmyk);
    b.push_layer(LayerSpec::new("c", 0, 0, 1, 1, PixelData::Cmyka8(ink.clone())));
    b.composite(PixelData::Cmyka8(ink));
    let f = built(&b);
    assert_eq!(&f.decode_merged().unwrap()[..4], &[255, 255, 255, 127], "half the ink");
    assert_eq!(f.composite_rgba8().unwrap().data, [0, 0, 0, 128], "full black under half alpha");
    let p = f.composite_f32().unwrap().data[0];
    assert!(p[..3].iter().all(|c| c.abs() < 0.01), "{p:?}");

    // 16-bit gray is matted at its own depth.
    let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Grayscale).depth(16);
    b.push_layer(LayerSpec::new("g", 0, 0, 1, 1, PixelData::GrayA16(vec![0, 32768])));
    b.composite(PixelData::GrayA16(vec![0, 32768]));
    let f = built(&b);
    assert_eq!(&f.decode_merged().unwrap()[..2], &32767u16.to_be_bytes());
    assert_eq!(f.composite_rgba8().unwrap().data, [0, 0, 0, 128]);
}

#[test]
fn a_transparent_composite_without_layers_drops_its_alpha_and_keeps_the_white_matte() {
    // Black at half coverage, then a transparent pixel.
    let px = vec![0, 0, 0, 128, 0, 0, 0, 0];
    let mut b = PsdBuilder::new(2, 1);
    b.composite(PixelData::Rgba8(px.clone()));
    let f = built(&b);
    assert_eq!(f.header.channels, 3, "no alpha plane");
    assert!(!f.merged_has_alpha());
    assert_eq!(f.composite_rgba8().unwrap().data, [127, 127, 127, 255, 255, 255, 255, 255], "the colors on white");
    // Gray and CMYK the same way.
    let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Grayscale);
    b.composite(PixelData::GrayA8(vec![0, 128]));
    let f = built(&b);
    assert_eq!((f.header.channels, f.decode_merged().unwrap()), (1, vec![127]));
    let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Cmyk);
    b.composite(PixelData::Cmyka8(vec![0, 0, 0, 255, 128]));
    let f = built(&b);
    assert_eq!((f.header.channels, f.decode_merged().unwrap()), (4, vec![255, 255, 255, 127]));
    // With a layer the alpha plane stays.
    let mut b = PsdBuilder::new(2, 1);
    b.push_layer(LayerSpec::new("l", 0, 0, 2, 1, PixelData::Rgba8(px.clone())));
    b.composite(PixelData::Rgba8(px));
    let f = built(&b);
    assert_eq!(f.header.channels, 4);
    assert!(f.merged_has_alpha());
}

#[test]
fn cmyk16_builder() {
    let px = vec![0u16, 0, 0, 0, 65535];
    let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Cmyk).depth(16);
    b.push_layer(LayerSpec::new("c", 0, 0, 1, 1, PixelData::Cmyka16(px)));
    let f = built(&b);
    assert_eq!(f.layer(0).unwrap().rgba8().unwrap().data, vec![255, 255, 255, 255]);
}

#[test]
fn layer_properties_roundtrip() {
    let mut b = PsdBuilder::new(4, 4);
    let mut spec = LayerSpec::new("Props \u{1F3A8}", 1, 1, 2, 2, PixelData::Rgba8(vec![9; 16]));
    spec.blend_mode = BlendMode::SoftLight;
    spec.opacity = 128;
    spec.fill_opacity = Some(64);
    spec.visible = false;
    spec.clipping = true;
    spec.extra_blocks.push(TaggedBlock::sheet_color(4));
    b.push_layer(spec);
    let f = built(&b);
    let r = &f.layers()[0];
    assert_eq!(r.name(), "Props \u{1F3A8}");
    assert_eq!(r.name, b"Props ?");
    assert_eq!(r.blend_mode, BlendMode::SoftLight);
    assert_eq!(r.opacity, 128);
    assert_eq!(r.fill_opacity(), 64);
    assert!(!r.is_visible());
    assert_eq!(r.clipping, 1);
    assert_eq!(r.layer_id(), Some(1));
    assert_eq!(r.block(b"lclr").unwrap().parsed(), Some(Ok(BlockData::SheetColor(4))));
}

#[test]
fn all_blend_modes_via_builder() {
    let mut b = PsdBuilder::new(1, 1);
    for m in BlendMode::ALL {
        let mut s = LayerSpec::new(format!("{m:?}"), 0, 0, 1, 1, PixelData::Rgba8(vec![1, 2, 3, 4]));
        s.blend_mode = m;
        b.push_layer(s);
    }
    let f = built(&b);
    let modes: Vec<_> = f.layers().iter().map(|l| l.blend_mode).collect();
    assert_eq!(modes, BlendMode::ALL.to_vec());
}

#[test]
fn masks_roundtrip() {
    let mask_px: Vec<u8> = (0..12).map(|i| i * 20).collect();
    let mut s = LayerSpec::new("m", 0, 0, 3, 3, PixelData::Rgba8(vec![100; 36]));
    s.mask = Some(MaskSpec { rect: Rect::from_xywh(-1, 0, 4, 3), data: mask_px.clone(), default_color: 255, disabled: true });
    for depth in [8u16, 16] {
        let mut b = PsdBuilder::new(3, 3).depth(depth);
        let mut s = s.clone();
        if depth == 16 {
            s.pixels = PixelData::Rgba16(vec![25700; 36]);
        }
        b.push_layer(s);
        let f = built(&b);
        let l = f.layer(0).unwrap();
        let m = l.user_mask().unwrap().unwrap();
        assert_eq!((m.left, m.top, m.width, m.height), (-1, 0, 4, 3));
        assert_eq!(m.data, mask_px);
        assert_eq!(m.default_value, 255);
        assert!(l.record.layer_mask().unwrap().disabled());
        // Mask is not applied to rgba8.
        assert!(l.rgba8().unwrap().data.chunks(4).all(|p| p == [100, 100, 100, 100]));
    }
}

#[test]
fn no_mask_returns_none() {
    let mut b = PsdBuilder::new(1, 1);
    b.push_layer(LayerSpec::new("x", 0, 0, 1, 1, PixelData::Rgba8(vec![0; 4])));
    let f = built(&b);
    assert!(f.layer(0).unwrap().user_mask().is_none());
}

#[test]
fn empty_layer() {
    let mut b = PsdBuilder::new(2, 2);
    b.push_layer(LayerSpec::new("empty", 0, 0, 0, 0, PixelData::Rgba8(vec![])));
    let f = built(&b);
    let img = f.layer(0).unwrap().rgba8().unwrap();
    assert_eq!((img.width, img.height), (0, 0));
    assert!(img.data.is_empty());
}

#[test]
fn composite_supplied_with_alpha() {
    let px = vec![255, 0, 0, 128, 17, 89, 203, 0];
    let mut b = PsdBuilder::new(2, 1);
    b.push_layer(LayerSpec::new("x", 0, 0, 2, 1, PixelData::Rgba8(px.clone())));
    b.composite(PixelData::Rgba8(px.clone()));
    let f = built(&b);
    assert_eq!(f.header.channels, 4);
    assert!(f.layer_info.as_ref().unwrap().merged_alpha);
    assert!(f.merged_has_alpha());
    assert_eq!(f.has_real_merged_data(), Some(true));
    assert_eq!(f.decode_merged().unwrap(), [255, 17, 127, 89, 127, 203, 128, 0]);
    assert_eq!(f.composite_rgba8().unwrap().data, px);
}

#[test]
fn composite_opaque_drops_alpha() {
    let px: Vec<u8> = (0..6).flat_map(|i| [i, i, i, 255]).collect();
    let mut b = PsdBuilder::new(3, 2);
    b.composite(PixelData::Rgba8(px.clone()));
    let f = built(&b);
    assert_eq!(f.header.channels, 3);
    assert!(f.layer_info.is_none());
    assert_eq!(f.composite_rgba8().unwrap().data, px);
}

#[test]
fn composite_16bit() {
    let px: Vec<u16> = vec![65535, 0, 0, 65535, 0, 65535, 0, 32768];
    let mut b = PsdBuilder::new(2, 1).depth(16);
    // A layer, so the composite keeps its alpha plane.
    b.push_layer(LayerSpec::new("l", 0, 0, 2, 1, PixelData::Rgba16(px.clone())));
    b.composite(PixelData::Rgba16(px));
    let f = built(&b);
    assert_eq!(f.composite_rgba8().unwrap().data, vec![255, 0, 0, 255, 0, 255, 0, 128]);
}

#[test]
fn placeholder_composite_is_flagged() {
    let mut b = PsdBuilder::new(2, 2);
    b.push_layer(LayerSpec::new("x", 0, 0, 1, 1, PixelData::Rgba8(vec![0; 4])));
    let f = built(&b);
    assert_eq!(f.has_real_merged_data(), Some(false));
    assert!(f.composite_rgba8().unwrap().data.iter().all(|&v| v == 255));
}

#[test]
fn builder_resources() {
    let b = PsdBuilder::new(1, 1).resolution(300.0).icc_profile(vec![1, 2, 3]);
    let f = built(&b);
    assert!((f.resolution().unwrap().v_res() - 300.0).abs() < 1e-9);
    assert_eq!(f.icc_profile(), Some(&[1u8, 2, 3][..]));
}

#[test]
fn builder_errors() {
    let mut b = PsdBuilder::new(2, 2);
    b.push_layer(LayerSpec::new("bad", 0, 0, 2, 2, PixelData::Rgba8(vec![0; 3])));
    assert!(b.build().is_err());
    let mut b = PsdBuilder::new(2, 2);
    b.push_layer(LayerSpec::new("wrong fmt", 0, 0, 1, 1, PixelData::GrayA8(vec![0; 2])));
    assert!(b.build().is_err());
    let mut b = PsdBuilder::new(2, 2);
    b.begin_group(GroupSpec::new("open"));
    assert!(b.build().is_err());
    let mut b = PsdBuilder::new(2, 2);
    assert!(b.end_group().is_err());
    assert!(PsdBuilder::new(1, 1).depth(32).build().is_err());
    assert!(PsdBuilder::new(1, 1).color_mode(ColorMode::Lab).build().is_err());
    let mut b = PsdBuilder::new(2, 2);
    b.composite(PixelData::Rgba8(vec![0; 4]));
    assert!(b.build().is_err());
    let mut b = PsdBuilder::new(2, 2);
    let mut s = LayerSpec::new("m", 0, 0, 1, 1, PixelData::Rgba8(vec![0; 4]));
    s.mask = Some(MaskSpec { rect: Rect::from_xywh(0, 0, 2, 2), data: vec![0; 3], default_color: 0, disabled: false });
    b.push_layer(s);
    assert!(b.build().is_err());
}

#[test]
fn group_properties() {
    let mut b = PsdBuilder::new(1, 1);
    b.begin_group(GroupSpec { blend_mode: BlendMode::Multiply, opacity: 77, visible: false, ..GroupSpec::new("G") });
    b.push_layer(LayerSpec::new("x", 0, 0, 1, 1, PixelData::Rgba8(vec![0; 4])));
    b.end_group().unwrap();
    let f = built(&b);
    let g = &f.layers()[2];
    assert_eq!(g.name(), "G");
    assert_eq!(g.opacity, 77);
    assert!(!g.is_visible());
    let sd = g.section_divider().unwrap();
    assert_eq!(sd.kind, SectionType::OpenFolder);
    assert_eq!(sd.blend_mode, Some(BlendMode::Multiply));
    assert_eq!(f.layers()[0].section_type(), SectionType::BoundingDivider);
}

#[test]
fn group_dividers_mark_their_pixels_irrelevant() {
    let mut b = PsdBuilder::new(1, 1);
    b.begin_group(GroupSpec { visible: false, ..GroupSpec::new("G") });
    b.push_layer(LayerSpec::new("x", 0, 0, 1, 1, PixelData::Rgba8(vec![0; 4])));
    b.end_group().unwrap();
    let f = built(&b);
    for i in [0, 2] {
        let flags = f.layers()[i].flags;
        assert!(flags.bit4_useful() && flags.pixel_data_irrelevant(), "divider {i}");
    }
    assert!(f.layers()[2].flags.hidden());
    assert!(!f.layers()[1].flags.pixel_data_irrelevant());
}

#[test]
fn a_resolution_a_file_cant_hold_is_an_error() {
    for dpi in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -300.0, 0.000_001, 65_536.0] {
        assert!(PsdBuilder::new(1, 1).resolution(dpi).build().is_err(), "{dpi}");
    }
    for dpi in [1.0 / 65536.0, 30_001.0, 65_535.0] {
        let f = built(&PsdBuilder::new(1, 1).resolution(dpi));
        assert!((f.resolution().unwrap().v_res() - dpi).abs() < 1e-9, "{dpi}");
    }
}

#[test]
fn psb_builder_large_canvas_header() {
    let b = PsdBuilder::new(40_000, 1).version(Version::Psb).compression(Compression::Rle);
    let f = built(&b);
    assert_eq!(f.header.width, 40_000);
    assert!(f.validate().is_ok());
}

#[test]
fn iter_layers_indices() {
    let mut b = PsdBuilder::new(1, 1);
    for i in 0..3 {
        b.push_layer(LayerSpec::new(format!("l{i}"), 0, 0, 1, 1, PixelData::Rgba8(vec![0; 4])));
    }
    let f = built(&b);
    let v: Vec<_> = f.iter_layers().map(|l| (l.index, l.name())).collect();
    assert_eq!(v, vec![(0, "l0".into()), (1, "l1".into()), (2, "l2".into())]);
    assert!(f.layer(3).is_none());
    assert_eq!(f.layer(0).unwrap().version(), Version::Psd);
}

#[test]
fn a_huge_default_composite_is_an_error_not_an_allocation() {
    // 300000 x 300000 x 3 bytes is 270 GB: refused before any buffer is made.
    assert!(PsdBuilder::new(300_000, 300_000).build().is_err());
    // Unsupported dimensions get the validation error.
    assert!(PsdBuilder::new(u32::MAX, u32::MAX).build().is_err());
    assert!(PsdBuilder::new(0, 5).build().is_err());
}

#[test]
fn the_default_composite_follows_the_decoded_size_limit() {
    // 40000 x 40000 CMYK at 16-bit is 12.8 GB: over the encoder's limit, refused before the buffer.
    // A 40000 px canvas needs PSB.
    let e = PsdBuilder::new(40_000, 40_000).version(Version::Psb).color_mode(ColorMode::Cmyk).depth(16).build().unwrap_err();
    // The early refusal, not the encoder's later one.
    assert!(matches!(e, PsdError::LimitExceeded("default composite exceeds MAX_DECODED_BYTES")), "{e:?}");
}

#[test]
fn long_unicode_name_is_cut_on_a_character_boundary() {
    // 254 units, then a character of two: the pair would pass 255 units and is left out whole.
    let name = "a".repeat(254) + "\u{1F600}";
    let mut b = PsdBuilder::new(4, 4);
    b.push_layer(LayerSpec::new(name.clone(), 0, 0, 1, 1, PixelData::Rgba8(vec![0, 0, 0, 255])));
    b.begin_group(GroupSpec::new(name));
    b.end_group().unwrap();
    let f = built(&b);
    let names: Vec<String> = f.iter_layers().map(|l| l.name()).collect();
    assert_eq!(names[0], "a".repeat(254));
    assert_eq!(names[2], "a".repeat(254), "the group's name");
    // The legacy name is cut at the same place: 127 emoji (254 units), then "AB".
    let name = "\u{1F600}".repeat(127) + "AB";
    let mut b = PsdBuilder::new(4, 4);
    b.push_layer(LayerSpec::new(name, 0, 0, 1, 1, PixelData::Rgba8(vec![0, 0, 0, 255])));
    let f = built(&b);
    assert_eq!(f.layer(0).unwrap().record.name, [b"?".repeat(127), b"A".to_vec()].concat());
    // A name of exactly 255 units is kept whole.
    let full = "b".repeat(253) + "\u{1F600}";
    let mut b = PsdBuilder::new(4, 4);
    b.push_layer(LayerSpec::new(full.clone(), 0, 0, 1, 1, PixelData::Rgba8(vec![0, 0, 0, 255])));
    assert_eq!(built(&b).layer(0).unwrap().name(), full);
}

#[test]
fn a_solid_layer_writes_the_same_file_as_its_pixels() {
    let (w, h) = (300u32, 7u32);
    let n = (w * h) as usize;
    let cases: [(ColorMode, u16, PixelData, PixelData); 3] = [
        (ColorMode::Rgb, 8, PixelData::Rgba8(vec![10, 20, 30, 200]), PixelData::Rgba8([10, 20, 30, 200].repeat(n))),
        (ColorMode::Cmyk, 8, PixelData::Cmyka8(vec![0, 50, 100, 255, 255]), PixelData::Cmyka8([0, 50, 100, 255, 255].repeat(n))),
        (ColorMode::Grayscale, 16, PixelData::GrayA16(vec![1234, 65535]), PixelData::GrayA16([1234, 65535].repeat(n))),
    ];
    for (mode, depth, one, all) in cases {
        for version in [Version::Psd, Version::Psb] {
            for compression in [Compression::Rle, Compression::Raw, Compression::Zip, Compression::ZipPrediction] {
                let file = |pixels: PixelData| {
                    let mut b = PsdBuilder::new(w, h).color_mode(mode).depth(depth).version(version).compression(compression);
                    b.push_layer(LayerSpec::new("Background", 0, 0, w, h, pixels));
                    b.to_bytes().unwrap()
                };
                let solid = file(PixelData::Solid(Box::new(one.clone())));
                assert_eq!(solid, file(all.clone()), "{mode:?} {depth} {version:?} {compression:?}");
                PsdFile::from_bytes(&solid).unwrap();
            }
        }
    }
    // Not the composite.
    let mut b = PsdBuilder::new(2, 2);
    b.composite(PixelData::Solid(Box::new(PixelData::Rgba8(vec![0, 0, 0, 255]))));
    assert!(b.build().is_err());
    // A solid fill holds exactly one pixel.
    for bad in [PixelData::Rgba8(vec![0; 8]), PixelData::Solid(Box::new(PixelData::Rgba8(vec![0; 4])))] {
        let mut b = PsdBuilder::new(2, 2);
        b.push_layer(LayerSpec::new("x", 0, 0, 2, 2, PixelData::Solid(Box::new(bad))));
        assert!(b.build().is_err());
    }
}

#[test]
fn layer_geometry_is_validated_before_pixels() {
    for (version, left, top, width, height) in [
        (Version::Psb, 0, 0, 300_001, 1),
        (Version::Psb, 0, 0, 1, 300_001),
        (Version::Psd, 0, 0, 300_001, 1),
        (Version::Psd, 0, 0, 1, 300_001),
        (Version::Psb, i32::MAX - 1, 0, 2, 1),
        (Version::Psb, 0, i32::MAX - 1, 1, 2),
    ] {
        for pixels in [PixelData::Solid(Box::new(PixelData::Rgba8(vec![0; 4]))), PixelData::Rgba8(Vec::new())] {
            let mut b = PsdBuilder::new(1, 1).version(version);
            b.push_layer(LayerSpec::new("x", left, top, width, height, pixels));
            assert!(matches!(b.build().unwrap_err(), PsdError::LimitExceeded(_)), "{version:?} {left} {top} {width} {height}");
        }
    }
}

/// The 30,000 px PSD limit is the canvas's: a layer may reach past a PSD canvas.
#[test]
fn a_psd_layer_wider_than_30000_px_is_written_and_read_back() {
    for (width, height) in [(30_001u32, 1u32), (1, 30_001)] {
        for pixels in [PixelData::Solid(Box::new(PixelData::Rgba8(vec![1, 2, 3, 255]))), PixelData::Rgba8([1, 2, 3, 255].repeat(30_001))] {
            let mut b = PsdBuilder::new(10, 10).version(Version::Psd);
            b.push_layer(LayerSpec::new("Wide", -5, -5, width, height, pixels));
            let bytes = b.to_bytes().unwrap_or_else(|e| panic!("{width}x{height}: {e:?}"));
            let f = PsdFile::from_bytes(&bytes).unwrap();
            assert_eq!(f.layers()[0].rect.size().unwrap(), (width as usize, height as usize));
        }
    }
}

#[test]
fn a_solid_layer_past_the_decoded_size_limit_is_written_from_one_row() {
    // 300,000 x 30,000 gray is 9 GB a plane, past MAX_DECODED_BYTES: the layer is never drawn.
    let (w, h) = (300_000u32, 30_000u32);
    let layer = || LayerSpec::new("Background", 0, 0, w, h, PixelData::Solid(Box::new(PixelData::GrayA8(vec![200, 255]))));
    let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Grayscale).version(Version::Psb);
    b.push_layer(layer());
    let f = b.build().unwrap();
    assert_eq!(f.layers()[0].channels.len(), 2);
    // Raw and ZIP hold the whole plane, so they are refused before the allocation.
    for compression in [Compression::Raw, Compression::Zip] {
        let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Grayscale).version(Version::Psb).compression(compression);
        b.push_layer(layer());
        assert!(matches!(b.build().unwrap_err(), PsdError::LimitExceeded(_)), "{compression:?}");
    }
}

//! Tests for the one-plane-at-a-time float decode, with the decoder as it was before (every plane
//! of the merged image inflated and decoded at once, every layer channel copied into a plane of
//! floats first) kept as the reference the streaming one must reproduce bit for bit.

use super::*;
use crate::builder::{LayerSpec, MaskSpec, PixelData, PsdBuilder};
use crate::source::{ReadAt, Source};
use crate::testgen::{MODES, merged_only, mode_depths};

/// The decoder as it was before it streamed: copied unchanged except for the names and the budget.
impl PsdFile {
    fn ref_composite_f32(&self) -> Result<FloatImage> {
        let h = &self.header;
        h.validate()?;
        let (w, hh) = (h.width as usize, h.height as usize);
        let n = pixel_count(w, hh)?;
        let to_rgb = ToRgb::of(self);
        let cc = to_rgb.color_channels();
        let nch = usize::from(h.channels);
        let alpha = self.merged_has_alpha();
        let want = (cc + usize::from(alpha)).min(nch);
        let plane = h.row_bytes().checked_mul(hh).ok_or(PsdError::LimitExceeded("plane size overflow"))?;
        let cmyk = h.color_mode == ColorMode::Cmyk && want > 3;
        let all = self.decode_merged()?;
        let mut data = filled(n, [0.0f32, 0.0, 0.0, 1.0])?;
        let mut black = if cmyk { filled(n, 0.0f32)? } else { Vec::new() };
        for c in 0..want {
            let Some(raw) = all.get(c * plane..(c + 1) * plane) else { break };
            let slot = if c < cc.min(3) {
                c
            } else if c == cc && alpha {
                3
            } else {
                for_each_sample(h.depth, raw, w, hh, |i, v| {
                    if let Some(k) = black.get_mut(i) {
                        *k = v;
                    }
                });
                continue;
            };
            for_each_sample(h.depth, raw, w, hh, |i, v| {
                if let Some(p) = data.get_mut(i) {
                    p[slot] = v;
                }
            });
        }
        let unmatte = alpha && matches!(h.color_mode, ColorMode::Rgb | ColorMode::Grayscale | ColorMode::Cmyk);
        let straight = |c: f32, a: f32| ((c - 1.0 + a) / a).clamp(0.0, 1.0);
        for (i, p) in data.iter_mut().enumerate() {
            let a = p[3];
            if unmatte && a > 0.0 && a < 1.0 {
                for c in p.iter_mut().take(cc.min(3)) {
                    *c = straight(*c, a);
                }
                if let Some(k) = black.get_mut(i) {
                    *k = straight(*k, a);
                }
            }
            let [r, g, b] = to_rgb.rgb([p[0], p[1], p[2], black.get(i).copied().unwrap_or(0.0)]);
            *p = [r, g, b, a];
        }
        Ok(FloatImage { width: h.width, height: h.height, data })
    }

    /// One layer as the previous decoder read it. The raster mask is the shared one: it was
    /// already read a row at a time, and only borrows an uncompressed channel now.
    fn ref_layer_f32(&self, index: usize, canvas: bool) -> Result<FloatImage> {
        let l = self.layers().get(index).ok_or_else(|| PsdError::invalid(format!("no layer {index}")))?;
        let h = &self.header;
        let doc = Rect::from_xywh(0, 0, h.width, h.height);
        let has_pixels = !l.rect.is_empty() && l.channels.iter().any(|c| c.id >= 0);
        let fill = l.solid_color().filter(|_| !has_pixels);
        let mask = l.layer_mask().filter(|m| !m.disabled());
        let src = if fill.is_some() { l.layer_mask().filter(|m| !m.rect.is_empty() && m.default_color == 0).map_or(doc, |m| m.rect) } else { l.rect };
        let out_rect = if canvas {
            doc
        } else if src.is_empty() {
            Rect::from_xywh(0, 0, 1, 1)
        } else {
            src
        };
        let (ow, oh) = out_rect.size()?;
        let n = pixel_count(ow, oh)?;
        let (sw, sh) = size_of(src)?;
        let place = Placement { ow, oh, out_rect, src, sw, sh };
        let cmyk = h.color_mode == ColorMode::Cmyk;
        pixel_count(sw, sh)?;
        let mut out = filled(n, [0.0f32; 4])?;
        match fill {
            Some(f) => place.for_each(|d, _| {
                if let Some(p) = out.get_mut(d) {
                    *p = [f[0] as f32, f[1] as f32, f[2] as f32, 1.0];
                }
            }),
            None => self.ref_layer_channels(l, &place, cmyk, &mut out)?,
        }
        if let Some(m) = mask {
            self.apply_layer_mask(l, m, out_rect, &mut out)?;
        }
        Ok(FloatImage { width: ow as u32, height: oh as u32, data: out })
    }

    fn ref_layer_channels(&self, l: &LayerRecord, place: &Placement, cmyk: bool, out: &mut [[f32; 4]]) -> Result<()> {
        let h = &self.header;
        let to_rgb = ToRgb::of(self);
        let cc = to_rgb.color_channels();
        place.for_each(|d, _| {
            if let Some(p) = out.get_mut(d) {
                p[3] = 1.0;
            }
        });
        let mut black: Vec<f32> = Vec::new();
        if place.sw > 0 && place.sh > 0 {
            for c in &l.channels {
                let to_black = cmyk && c.id == 3;
                let slot = match c.id {
                    CHANNEL_TRANSPARENCY => 3,
                    id if id >= 0 && (id as usize) < cc.min(3) => id as usize,
                    _ if to_black => 0,
                    _ => continue,
                };
                let raw = c.decode(place.sw, place.sh, h.depth, h.version)?;
                if to_black && black.is_empty() {
                    black = filled(out.len(), 0.0f32)?;
                }
                let mut plane = filled(place.sw * place.sh, 0.0f32)?;
                for_each_sample(h.depth, &raw, place.sw, place.sh, |i, v| {
                    if let Some(o) = plane.get_mut(i) {
                        *o = v;
                    }
                });
                drop(raw);
                place.for_each(|d, s| {
                    let Some(&v) = plane.get(s) else { return };
                    if to_black {
                        if let Some(k) = black.get_mut(d) {
                            *k = v;
                        }
                    } else if let Some(p) = out.get_mut(d) {
                        p[slot] = v;
                    }
                });
            }
        }
        place.for_each(|d, _| {
            if let Some(p) = out.get_mut(d) {
                let [r, g, b] = to_rgb.rgb([p[0], p[1], p[2], black.get(d).copied().unwrap_or(0.0)]);
                *p = [r, g, b, p[3]];
            }
        });
        Ok(())
    }
}

/// `w × h` pixels of `mode` at `depth` (with alpha) holding values over the whole range.
fn pixels(mode: ColorMode, depth: u16, w: usize, h: usize, seed: usize) -> PixelData {
    let spp = match mode {
        ColorMode::Rgb => 4,
        ColorMode::Grayscale => 2,
        _ => 5,
    };
    let value = |i: usize| (i * 37 + seed * 91) % 251;
    let bytes = || (0..w * h * spp).map(|i| value(i) as u8).collect::<Vec<u8>>();
    let words = || (0..w * h * spp).map(|i| (value(i) * 257) as u16).collect::<Vec<u16>>();
    match (mode, depth) {
        (ColorMode::Rgb, 8) => PixelData::Rgba8(bytes()),
        (ColorMode::Rgb, _) => PixelData::Rgba16(words()),
        (ColorMode::Grayscale, 8) => PixelData::GrayA8(bytes()),
        (ColorMode::Grayscale, _) => PixelData::GrayA16(words()),
        (_, 8) => PixelData::Cmyka8(bytes()),
        _ => PixelData::Cmyka16(words()),
    }
}

/// A document with a canvas-sized layer, a partly off-canvas one, a solid one, and one with a
/// mask that is smaller than the layer and reaches beyond it.
fn document(mode: ColorMode, depth: u16, compression: Compression) -> PsdFile {
    PsdFile::from_bytes(&document_bytes(mode, depth, compression)).unwrap()
}

/// The file [`document`] reads.
fn document_bytes(mode: ColorMode, depth: u16, compression: Compression) -> Vec<u8> {
    let (w, h) = (40u32, 30u32);
    let mut b = PsdBuilder::new(w, h).color_mode(mode).depth(depth).compression(compression);
    b.push_layer(LayerSpec::new("bg", 0, 0, w, h, pixels(mode, depth, 40, 30, 1)));
    b.push_layer(LayerSpec::new("off", -5, -4, 18, 13, pixels(mode, depth, 18, 13, 2)));
    let one = match mode {
        ColorMode::Rgb => PixelData::Rgba8(vec![50, 150, 230, 255]),
        ColorMode::Grayscale => PixelData::GrayA8(vec![90, 255]),
        _ => PixelData::Cmyka8(vec![10, 20, 30, 40, 255]),
    };
    let one = if depth == 8 {
        one
    } else {
        match one {
            PixelData::Rgba8(v) => PixelData::Rgba16(v.iter().map(|&x| u16::from(x) * 257).collect()),
            PixelData::GrayA8(v) => PixelData::GrayA16(v.iter().map(|&x| u16::from(x) * 257).collect()),
            PixelData::Cmyka8(v) => PixelData::Cmyka16(v.iter().map(|&x| u16::from(x) * 257).collect()),
            other => other,
        }
    };
    b.push_layer(LayerSpec::new("solid", 30, 20, 15, 15, PixelData::Solid(Box::new(one))));
    let mut masked = LayerSpec::new("masked", 10, 8, 12, 12, pixels(mode, depth, 12, 12, 3));
    let data = (0..144).map(|i| (i % 12 * 23) as u8).collect();
    masked.mask = Some(MaskSpec { rect: Rect::from_xywh(12, 10, 12, 12), data, default_color: 255, disabled: false });
    b.push_layer(masked);
    b.composite(pixels(mode, depth, 40, 30, 4));
    b.to_bytes().unwrap()
}

/// `a` and `b` agree: the same pixels, or both an error.
fn assert_same(a: Result<FloatImage>, b: Result<FloatImage>, what: &str) {
    match (a, b) {
        (Ok(a), Ok(b)) => assert!(a == b, "{what}: the pixels differ"),
        (Err(_), Err(_)) => {}
        (a, b) => panic!("{what}: one decodes and the other does not: {:?} / {:?}", a.map(|i| i.width), b.map(|i| i.width)),
    }
}

/// The merged image of a flat file with one more plane, an alpha channel, appended.
fn with_alpha(mut file: PsdFile) -> PsdFile {
    let mut planes = file.decode_merged().unwrap();
    let samples = planes.len() / usize::from(file.header.channels) / usize::from(file.header.depth / 8);
    for i in 0..samples {
        let t = (i * 53 % 251) as f32 / 250.0;
        match file.header.depth {
            8 => planes.push((t * 255.0) as u8),
            16 => planes.extend_from_slice(&((t * 65535.0) as u16).to_be_bytes()),
            _ => planes.extend_from_slice(&t.to_be_bytes()),
        }
    }
    file.header.channels += 1;
    file.image_data = ImageData::encode(file.image_data.compression, &planes, &file.header).unwrap();
    file
}

#[test]
fn a_flat_composite_matches_the_all_planes_at_once_reference_in_every_mode_depth_and_compression() {
    for mode in MODES {
        for &depth in mode_depths(mode) {
            for compression in Compression::ALL {
                let file = merged_only(Version::Psd, mode, depth, compression, 7, 5);
                assert_same(file.composite_f32(), file.ref_composite_f32(), &format!("{mode:?} {depth} {compression:?}"));
            }
        }
    }
}

#[test]
fn a_composite_with_alpha_matches_the_reference_including_the_matte_removal() {
    for mode in [ColorMode::Grayscale, ColorMode::Rgb, ColorMode::Cmyk] {
        for &depth in mode_depths(mode) {
            for compression in Compression::ALL {
                let file = with_alpha(merged_only(Version::Psd, mode, depth, compression, 7, 5));
                assert!(file.merged_has_alpha());
                assert_same(file.composite_f32(), file.ref_composite_f32(), &format!("{mode:?} {depth} {compression:?}"));
            }
        }
    }
}

#[test]
fn built_composites_and_layers_match_the_reference_in_every_mode_depth_and_compression() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk] {
        for depth in [8u16, 16] {
            for compression in Compression::ALL {
                let file = document(mode, depth, compression);
                let what = format!("{mode:?} {depth} {compression:?}");
                assert_same(file.composite_f32(), file.ref_composite_f32(), &format!("composite {what}"));
                assert_eq!(file.layers().len(), 4);
                for i in 0..file.layers().len() {
                    for canvas in [false, true] {
                        assert_same(file.layer_f32(i, canvas), file.ref_layer_f32(i, canvas), &format!("layer {i} canvas={canvas} {what}"));
                    }
                }
            }
        }
    }
}

#[test]
fn a_clipped_32_bit_layer_matches_the_reference_and_keeps_hdr_highlights() {
    use crate::file::LayerInfoPlacement;
    use crate::pixels::f32_to_bytes;

    let mut file = merged_only(Version::Psd, ColorMode::Rgb, 32, Compression::Raw, 2, 2);
    file.resources.clear();
    file.color_mode_data = crate::hdr::default_toning_data();
    file.layer_info_placement = LayerInfoPlacement::GlobalBlock { index: 0, signature: *b"8BIM", key: *b"Lr32", padding: None };

    // The top row and left column fall outside the canvas. Each visible row has a highlight.
    let mut layer = LayerRecord { rect: Rect::from_xywh(-1, -1, 3, 3), name: b"Highlights".to_vec(), ..Default::default() };
    let mut merged = Vec::new();
    for (id, visible) in [(0, [2.0, 0.25, 0.5, 0.75]), (1, [0.5, 0.75, 0.25, 4.0]), (2, [0.125; 4])] {
        let [a, b, c, d] = visible;
        let samples = [0.0, 0.0, 0.0, 0.0, a, b, 0.0, c, d];
        layer.channels.push(ChannelData::encode(id, Compression::Raw, &f32_to_bytes(&samples), 3, 3, 32, Version::Psd).unwrap());
        merged.extend(f32_to_bytes(&visible));
    }
    file.layers_mut().push(layer);
    file.image_data = ImageData::encode(Compression::Raw, &merged, &file.header).unwrap();

    let reopened = PsdFile::from_bytes(&file.to_bytes().unwrap()).unwrap();
    let clipped = reopened.layer_f32(0, true).unwrap();
    assert_eq!(clipped, reopened.ref_layer_f32(0, true).unwrap());
    assert!(clipped.data[0][0] > 1.0 && clipped.data[3][1] > 1.0);
}

#[test]
fn an_uncompressed_mask_reads_like_a_decoded_one() {
    let raw = document(ColorMode::Rgb, 8, Compression::Raw);
    let packed = document(ColorMode::Rgb, 8, Compression::Rle);
    for canvas in [false, true] {
        assert!(raw.layer_f32(3, canvas).unwrap() == packed.layer_f32(3, canvas).unwrap(), "canvas={canvas}");
    }
}

/// A file opened from a source leaves the merged image and the layer channels there: they are
/// read from it (an uncompressed plane or channel at a time) and decode like the reference. A
/// PackBits merged image or layer channel is read whole, so its stream is charged on top of the
/// plane and its row counts.
#[test]
fn a_file_left_in_its_source_matches_the_reference_and_is_charged_for_what_it_reads() {
    let n = 40 * 30u64;
    let count = std::mem::size_of::<usize>() as u64;
    for compression in [Compression::Raw, Compression::Rle] {
        let lazy = PsdFile::from_source(Source::new(document_bytes(ColorMode::Rgb, 8, compression))).unwrap();
        assert!(lazy.image_data.stored.is_some());
        assert!(lazy.layers()[0].channels.iter().all(|c| c.stored.is_some()));
        let what = format!("{compression:?}");
        assert_same(lazy.composite_f32(), lazy.ref_composite_f32(), &format!("composite {what}"));
        for i in 0..lazy.layers().len() {
            assert_same(lazy.layer_f32(i, true), lazy.ref_layer_f32(i, true), &format!("layer {i} {what}"));
        }
        let (stream, counts) = match compression {
            Compression::Raw => (0, 0),
            _ => (lazy.image_data.encoded_len(), u64::from(lazy.header.channels) * 30 * count),
        };
        let peak = 16 * n + n + counts + stream;
        assert!(lazy.composite_f32_within(peak).is_ok(), "{what}");
        assert!(matches!(lazy.composite_f32_within(peak - 1), Err(PsdError::LimitExceeded(_))), "{what}");
        // The canvas-sized layer: the result, then one channel with its row counts and the
        // largest stored stream of its channels.
        let (stream, counts) = match compression {
            Compression::Raw => (0, 0),
            _ => (lazy.layers()[0].channels.iter().map(|c| c.encoded_len()).max().unwrap(), 30 * count),
        };
        let peak = 16 * n + n + counts + stream;
        assert!(lazy.layer_f32_within(0, true, peak).is_ok(), "{what}");
        assert!(matches!(lazy.layer_f32_within(0, true, peak - 1), Err(PsdError::LimitExceeded(_))), "{what}");
    }
}

/// File bytes that keep the size of the largest single read from them.
struct LargestRead {
    bytes: Vec<u8>,
    largest: std::sync::atomic::AtomicU64,
}

impl ReadAt for LargestRead {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.largest.fetch_max(buf.len() as u64, std::sync::atomic::Ordering::Relaxed);
        self.bytes.read_at(offset, buf)
    }
}

/// An uncompressed layer channel left in the source that says it holds more bytes than its plane
/// reads only its plane: the layer fits the budget that charges no stream for it and decodes as
/// before.
#[test]
fn an_uncompressed_channel_that_declares_too_many_bytes_reads_only_its_plane() {
    use std::sync::atomic::Ordering;
    let (n, extra) = (40 * 30u64, 1u64 << 16);
    let bytes = document_bytes(ColorMode::Rgb, 8, Compression::Raw);
    let expected = PsdFile::from_source(Source::new(bytes.clone())).unwrap().layer_f32(0, true).unwrap();
    // The canvas-sized layer's channels each declare `extra` bytes past their plane.
    let mut file = PsdFile::from_bytes(&bytes).unwrap();
    for c in &mut file.layers_mut()[0].channels {
        c.data.resize(c.data.len() + extra as usize, 0);
    }
    let bytes = file.to_bytes().unwrap();
    let source = std::sync::Arc::new(LargestRead { bytes, largest: std::sync::atomic::AtomicU64::new(0) });
    let lazy = PsdFile::from_source(Source::from_arc(source.clone())).unwrap();
    assert!(lazy.layers()[0].channels.iter().all(|c| c.stored.as_ref().is_some_and(|s| s.len == n + extra)));
    source.largest.store(0, Ordering::Relaxed);
    assert!(lazy.layer_f32_within(0, true, 16 * n + n).unwrap() == expected);
    assert_eq!(source.largest.load(Ordering::Relaxed), n);
}

/// The decode holds the result and one plane (and the PackBits row counts of every plane), so an
/// uncompressed or PackBits image with several planes fits where decoding every plane at once
/// did not.
#[test]
fn a_composite_holds_one_plane_not_every_plane() {
    let n = 64 * 64u64;
    let count = std::mem::size_of::<usize>() as u64;
    for compression in [Compression::Raw, Compression::Rle] {
        let mut b = PsdBuilder::new(64, 64).compression(compression);
        b.composite(pixels(ColorMode::Rgb, 8, 64, 64, 1));
        let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
        assert!(file.header.channels > 1);
        let counts = if compression == Compression::Rle { u64::from(file.header.channels) * 64 * count } else { 0 };
        let peak = 16 * n + n + counts;
        let img = file.composite_f32_within(peak).unwrap();
        assert!(matches!(file.composite_f32_within(peak - 1), Err(PsdError::LimitExceeded(_))), "{compression:?}");
        assert!(img == file.composite_f32().unwrap(), "{compression:?}");
    }
    // CMYK adds the black plane (4 bytes a pixel); the builder writes PackBits.
    let mut b = PsdBuilder::new(64, 64).color_mode(ColorMode::Cmyk);
    b.composite(pixels(ColorMode::Cmyk, 8, 64, 64, 1));
    let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
    let peak = 16 * n + 4 * n + n + u64::from(file.header.channels) * 64 * count;
    assert!(file.composite_f32_within(peak).is_ok());
    assert!(matches!(file.composite_f32_within(peak - 1), Err(PsdError::LimitExceeded(_))));
}

#[test]
fn the_merged_packbits_size_check_only_considers_requested_planes() {
    for version in [Version::Psd, Version::Psb] {
        // One valid 128-pixel row and an empty second channel.
        let mut file = merged_only(version, ColorMode::Multichannel, 8, Compression::Rle, 128, 1);
        file.header.channels = 2;
        file.image_data.data = if version.is_psb() { vec![0, 0, 0, 2, 0, 0, 0, 0] } else { vec![0, 2, 0, 0] };
        file.image_data.data.extend([0x81, 255]);
        let image = file.composite_f32().unwrap();
        assert!(image.data.iter().all(|pixel| *pixel == [1.0; 4]));

        // The extra channel is alpha in a flat grayscale image, so it must be readable.
        file.header.color_mode = ColorMode::Grayscale;
        let bytes = file.to_bytes().unwrap();
        for parsed in [PsdFile::from_bytes(&bytes).unwrap(), PsdFile::from_source(Source::new(bytes)).unwrap()] {
            assert!(matches!(parsed.composite_f32(), Err(PsdError::Decompress(message)) if message == "RLE data too short for declared size"));
        }
    }
}

/// A ZIP image is one compressed stream of all its planes, so it is inflated whole, before the
/// result is allocated: its planes are held with either the inflater's buffer or the result,
/// whichever is larger.
#[test]
fn a_zip_composite_is_charged_for_every_plane() {
    for compression in [Compression::Zip, Compression::ZipPrediction] {
        // 64×64: the result (16 bytes a pixel) is larger than the inflater's buffer.
        let n = 64 * 64u64;
        let mut b = PsdBuilder::new(64, 64).compression(compression);
        b.composite(pixels(ColorMode::Rgb, 8, 64, 64, 1));
        let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
        assert!(crate::compression::inflate_buffer_len(u64::from(file.header.channels) * n) < 16 * n);
        let peak = 16 * n + u64::from(file.header.channels) * n;
        assert!(file.composite_f32_within(peak).is_ok(), "{compression:?}");
        assert!(matches!(file.composite_f32_within(peak - 1), Err(PsdError::LimitExceeded(_))), "{compression:?}");
        // 4×4: the inflater's buffer (at least 8 KiB) is larger than the result.
        let n = 4 * 4u64;
        let mut b = PsdBuilder::new(4, 4).compression(compression);
        b.composite(pixels(ColorMode::Rgb, 8, 4, 4, 1));
        let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
        let peak = u64::from(file.header.channels) * n + 8192;
        let img = file.composite_f32_within(peak).unwrap();
        assert!(matches!(file.composite_f32_within(peak - 1), Err(PsdError::LimitExceeded(_))), "{compression:?}");
        assert!(img == file.ref_composite_f32().unwrap(), "{compression:?}");
    }
}

/// The layer's channels are in memory: the decode holds the result and one channel, with its
/// PackBits row counts (one a row) or the ZIP inflater's buffer (at least 8 KiB).
#[test]
fn a_layer_holds_the_result_and_one_channel() {
    let n = 64 * 64u64;
    for compression in Compression::ALL {
        let mut b = PsdBuilder::new(64, 64).compression(compression);
        b.push_layer(LayerSpec::new("l", 0, 0, 64, 64, pixels(ColorMode::Rgb, 8, 64, 64, 1)));
        let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
        let work = match compression {
            Compression::Raw => 0,
            Compression::Rle => 64 * std::mem::size_of::<usize>() as u64,
            _ => 8192,
        };
        let peak = 16 * n + n + work;
        let img = file.layer_f32_within(0, true, peak).unwrap();
        assert!(matches!(file.layer_f32_within(0, true, peak - 1), Err(PsdError::LimitExceeded(_))), "{compression:?}");
        assert!(img == file.layer_f32(0, true).unwrap(), "{compression:?}");
    }
}

/// The mask's row of floats (4 bytes a sample) is held with the result after the mask is decoded,
/// even when the mask's bytes are borrowed from the file data.
#[test]
fn a_mask_is_charged_for_its_row_of_floats() {
    let mut b = PsdBuilder::new(64, 1).compression(Compression::Raw);
    let mut l = LayerSpec::new("l", 0, 0, 64, 1, pixels(ColorMode::Rgb, 8, 64, 1, 1));
    l.mask = Some(MaskSpec { rect: Rect::from_xywh(0, 0, 64, 1), data: (0..64).map(|i| i * 4).collect(), default_color: 255, disabled: false });
    b.push_layer(l);
    let file = PsdFile::from_bytes(&b.to_bytes().unwrap()).unwrap();
    // The result (64 pixels), then the mask's 64 bytes and its 64 floats.
    let peak = 16 * 64 + 64 + 4 * 64;
    let img = file.layer_f32_within(0, false, peak).unwrap();
    assert!(matches!(file.layer_f32_within(0, false, peak - 1), Err(PsdError::LimitExceeded(_))));
    assert!(img == file.ref_layer_f32(0, false).unwrap());
}

/// Sizes in the header are untrusted: a huge image with a few bytes of data is refused for its
/// memory before anything is allocated or inflated, whatever the compression.
#[test]
fn a_huge_header_with_a_tiny_stream_is_refused_before_it_allocates() {
    let zeros = vec![0u8; 1 << 20];
    let stream = crate::compression::zip_compress(&zeros);
    for compression in Compression::ALL {
        let mut file = merged_only(Version::Psd, ColorMode::Rgb, 8, Compression::Raw, 2, 2);
        (file.header.width, file.header.height) = (16384, 16384);
        file.image_data = ImageData::new(compression, stream.clone());
        assert!(matches!(file.composite_f32(), Err(PsdError::LimitExceeded(_))), "{compression:?}");
    }
    // A smaller image under a small budget: the stream is not inflated.
    let mut file = merged_only(Version::Psd, ColorMode::Rgb, 8, Compression::Raw, 2, 2);
    (file.header.width, file.header.height) = (4096, 4096);
    file.image_data = ImageData::new(Compression::Zip, stream);
    assert!(matches!(file.composite_f32_within(1 << 20), Err(PsdError::LimitExceeded(_))));
}

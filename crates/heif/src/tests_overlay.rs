//! Overlays (`iovl`), from lossless synthetic files ([`crate::testdata`]): every sample is known.

use crate::testdata::{Layer, OverlaySpec, Prop, Sampler, build_overlay};
use crate::{Decoded, Error, Options, decode, probe};

const FULL: Prop = Prop::Nclx(1, 13, 6, true);
const BLACK: [u16; 4] = [0, 0, 0, u16::MAX];
const CLEAR: [u16; 4] = [0; 4];

fn dark(x: u32, y: u32) -> [u16; 3] {
    [(x + y) as u16, 128, 128]
}

fn light(x: u32, y: u32) -> [u16; 3] {
    [(130 + x + y) as u16, 128, 128]
}

fn layer<'a>(size: (u32, u32), at: (i32, i32), sample: Sampler<'a>) -> Layer<'a> {
    Layer { width: size.0, height: size.1, at, sample, alpha: None, props: vec![FULL] }
}

fn overlay<'a>(size: (u32, u32), fill: [u16; 4], layers: Vec<Layer<'a>>) -> OverlaySpec<'a> {
    OverlaySpec { width: size.0, height: size.1, fill, wide: false, layers, props: Vec::new() }
}

/// The file decoded; what `probe` said of it must hold.
fn decoded(spec: &OverlaySpec<'_>) -> Decoded {
    let bytes = build_overlay(spec);
    let (info, d) = (probe(&bytes).unwrap(), decode(&bytes, &Options::default()).unwrap());
    assert_eq!((info.width, info.height, info.has_alpha, info.bit_depth), (d.width, d.height, d.has_alpha, d.bit_depth));
    d
}

/// The first and last channel at `(x, y)`, in 8-bit code values.
fn at(d: &Decoded, x: u32, y: u32) -> (u16, u16) {
    let ch = if d.has_alpha { 4 } else { 3 };
    let px = &d.data[(y * d.width + x) as usize * ch..][..ch];
    (px[0] / 257, px[ch - 1] / 257)
}

#[test]
fn later_images_lie_over_earlier_ones_at_their_offsets() {
    for wide in [false, true] {
        // A grid below; one picture inside it, and two partly outside the canvas.
        let layers = vec![
            layer((70, 50), (0, 0), &dark),
            layer((32, 32), (10, 5), &light),
            layer((32, 32), (-20, -30), &light),
            layer((32, 32), (60, 40), &light),
        ];
        let d = decoded(&OverlaySpec { wide, ..overlay((70, 50), CLEAR, layers) });
        assert_eq!((d.width, d.height, d.has_alpha), (70, 50, false), "the lowest image hides the canvas");
        for y in 0..50 {
            for x in 0..70 {
                let want = if (60..).contains(&x) && y >= 40 {
                    light(x - 60, y - 40)
                } else if x < 12 && y < 2 {
                    light(x + 20, y + 30)
                } else if (10..42).contains(&x) && (5..37).contains(&y) {
                    light(x - 10, y - 5)
                } else {
                    dark(x, y)
                };
                assert_eq!(at(&d, x, y).0, want[0], "({x}, {y}), wide: {wide}");
            }
        }
    }
}

#[test]
fn the_canvas_shows_where_no_image_lies() {
    let fill = [200 * 257, 100 * 257, 50 * 257, u16::MAX];
    let d = decoded(&overlay((64, 40), fill, vec![layer((32, 32), (16, 4), &dark)]));
    assert!(!d.has_alpha);
    assert_eq!(d.data[..3], fill[..3]);
    assert_eq!(at(&d, 16, 4).0, dark(0, 0)[0]);

    let d = decoded(&overlay((64, 40), CLEAR, vec![layer((32, 32), (16, 4), &dark)]));
    assert!(d.has_alpha, "a transparent canvas shows");
    assert_eq!((at(&d, 0, 0).1, at(&d, 20, 10)), (0, (dark(4, 6)[0], 255)));
}

#[test]
fn an_images_alpha_blends_it_over_what_is_below() {
    // Transparent on the left, a third in the middle, opaque on the right.
    let alpha = |x: u32, _: u32| [0, 85, 255][(x / 11).min(2) as usize];
    let (low, high) = (|_: u32, _: u32| [30, 128, 128], |_: u32, _: u32| [240, 128, 128]);
    let sticker = || Layer { alpha: Some(&alpha), ..layer((32, 32), (0, 0), &high) };
    let d = decoded(&overlay((32, 32), CLEAR, vec![layer((32, 32), (0, 0), &low), sticker()]));
    assert!(!d.has_alpha);
    assert_eq!([0, 15, 31].map(|x| at(&d, x, 9).0), [30, 100, 240]);

    // Over nothing it keeps its own colour and alpha.
    let d = decoded(&overlay((32, 32), CLEAR, vec![sticker()]));
    assert_eq!([0, 15, 31].map(|x| at(&d, x, 9)), [(0, 0), (240, 85), (240, 255)]);
}

#[test]
fn transforms_of_the_images_and_of_the_overlay_both_apply() {
    // The input is turned (its top-right corner comes to the top left) before it is laid down.
    let turned = Layer { props: vec![FULL, Prop::Irot(1)], ..layer((40, 32), (3, 0), &dark) };
    let mut spec = overlay((64, 40), BLACK, vec![turned]);
    let d = decoded(&spec);
    assert_eq!((at(&d, 2, 0).0, at(&d, 3, 0).0), (0, dark(39, 0)[0]));

    // Then the whole overlay is; `apply_transforms` is about that one only.
    spec.props = vec![Prop::Irot(2)];
    let d = decoded(&spec);
    assert_eq!((d.width, d.height, at(&d, 63 - 3, 39).0), (64, 40, dark(39, 0)[0]));
    let d = decode(&build_overlay(&spec), &Options { apply_transforms: false, ..Default::default() }).unwrap();
    assert_eq!(at(&d, 3, 0).0, dark(39, 0)[0]);
}

#[test]
fn colour_is_that_of_the_images() {
    let icc = |v: &[u8]| Layer { props: vec![FULL, Prop::Icc(v.to_vec())], ..layer((32, 32), (0, 0), &dark) };
    let d = decoded(&overlay((32, 32), BLACK, vec![icc(b"one"), icc(b"one")]));
    assert_eq!((d.icc.as_deref(), d.colour.primaries, d.colour.transfer), (Some(b"one".as_slice()), 1, 13));
    let r = decode(&build_overlay(&overlay((32, 32), BLACK, vec![icc(b"one"), icc(b"two")])), &Options::default());
    assert!(matches!(r, Err(Error::Unsupported(m)) if m.contains("colour")), "{r:?}");
    // The overlay names only what its images leave unspecified (2).
    let partly = Layer { props: vec![Prop::Nclx(2, 13, 6, true)], ..layer((32, 32), (0, 0), &dark) };
    let d = decoded(&OverlaySpec { props: vec![Prop::Nclx(12, 16, 9, false)], ..overlay((32, 32), BLACK, vec![partly]) });
    assert_eq!((d.colour.primaries, d.colour.transfer, d.colour.matrix), (12, 13, 6));
}

#[test]
fn limits_hold_for_the_canvas_and_for_all_the_images() {
    let decode_within = |spec: &OverlaySpec<'_>, max_pixels| decode(&build_overlay(spec), &Options { max_pixels, ..Default::default() });
    // A canvas of a few bytes.
    let huge = OverlaySpec { wide: true, ..overlay((1 << 20, 1 << 20), CLEAR, vec![layer((32, 32), (0, 0), &dark)]) };
    assert!(matches!(decode_within(&huge, 1 << 28), Err(Error::Limit(_))));
    let small = overlay((32, 32), CLEAR, vec![layer((32, 32), (0, 0), &dark), layer((32, 32), (0, 0), &dark)]);
    assert!(decode_within(&small, 32 * 32).is_ok());
    assert!(matches!(decode_within(&small, 32 * 32 - 1), Err(Error::Limit(_))));
    // More images than an overlay may have.
    let many = overlay((32, 32), CLEAR, (0..70).map(|_| layer((32, 32), (0, 0), &dark)).collect());
    assert!(matches!(probe(&build_overlay(&many)), Err(Error::Limit(_))));
}

#[test]
fn the_byte_limit_holds_for_each_buffer_of_samples() {
    let decode_within = |spec: &OverlaySpec<'_>, max_alloc| decode(&build_overlay(spec), &Options { max_alloc, ..Default::default() });
    let refused = |spec: &OverlaySpec<'_>, max_alloc| matches!(decode_within(spec, max_alloc), Err(Error::Limit(m)) if m.contains("bytes"));
    // An image larger than the canvas: three samples of two bytes per pixel, four with an alpha.
    let small = |layer| overlay((8, 8), BLACK, vec![layer]);
    let opaque = small(layer((32, 32), (0, 0), &dark));
    assert!(decode_within(&opaque, 32 * 32 * 6).is_ok());
    assert!(refused(&opaque, 32 * 32 * 6 - 1));
    let alpha = |_: u32, _: u32| 255;
    let clear = small(Layer { alpha: Some(&alpha), ..layer((32, 32), (0, 0), &dark) });
    assert!(decode_within(&clear, 32 * 32 * 8).is_ok());
    assert!(refused(&clear, 32 * 32 * 8 - 1));
    // A canvas larger than its image, transparent and not.
    for (fill, bytes) in [(CLEAR, 64 * 40 * 8), (BLACK, 64 * 40 * 6)] {
        let canvas = overlay((64, 40), fill, vec![layer((32, 32), (0, 0), &dark)]);
        assert!(decode_within(&canvas, bytes).is_ok());
        assert!(refused(&canvas, bytes - 1));
    }
}

#[test]
fn a_damaged_overlay_is_an_error_not_a_panic() {
    let alpha = |x: u32, _: u32| x as u16;
    let top = Layer { alpha: Some(&alpha), ..layer((32, 32), (4, -4), &light) };
    let bytes = build_overlay(&overlay((40, 40), CLEAR, vec![layer((40, 40), (0, 0), &dark), top]));
    // Every byte of the container, up to the pictures; then the overlay's description at the end.
    let pictures = bytes.windows(4).position(|w| w == b"mdat").unwrap();
    let options = Options { max_pixels: 1 << 16, ..Default::default() };
    let ours = |r: Result<Decoded, Error>, what: &str| match r {
        Err(Error::Malformed(m)) => assert!(!m.contains("decoder failed"), "{what}: a panic was caught"),
        Ok(d) => assert_eq!(d.data.len(), d.width as usize * d.height as usize * if d.has_alpha { 4 } else { 3 }, "{what}"),
        Err(_) => {}
    };
    for i in (bytes.len() - 22..bytes.len()).chain((0..pictures).step_by(3)) {
        for v in [0, 1, 0x7f, 0xff] {
            let mut b = bytes.clone();
            b[i] = v;
            ours(decode(&b, &options), &format!("byte {i} = {v}"));
        }
    }
    for cut in 1..22 {
        ours(decode(&bytes[..bytes.len() - cut], &options), &format!("cut by {cut}"));
    }
}

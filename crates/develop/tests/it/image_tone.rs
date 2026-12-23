//! `craft_develop::image_tone`: Exposure, Contrast, Highlights, Shadows, Whites and Blacks on rendered pixels.

use craft_develop::image_tone::{COPY_SIDE, ImageCopy, ImageTone, ToneControls};

type Image = Vec<[f32; 4]>;

fn grey(w: usize, h: usize, level: impl Fn(usize, usize) -> f32) -> Image {
    (0..w * h).map(|i| level(i % w, i / w) / 255.0).map(|v| [v, v, v, 1.0]).collect()
}

fn toned(px: &Image, w: usize, c: ToneControls) -> Image {
    let copy = ImageCopy::new(px, w, px.len() / w).unwrap();
    let mut out = px.clone();
    ImageTone::new(&c, Some(&copy)).apply(&mut out, w, [0, 0]);
    out
}

fn level(px: &Image, w: usize, x: usize, y: usize) -> f32 {
    px[y * w + x][0] * 255.0
}

/// 800 x 400: black left, white right, a small grey-128 square in the middle of each half.
fn halves() -> Image {
    grey(800, 400, |x, y| {
        if (190..210).contains(&y) && ((190..210).contains(&x) || (590..610).contains(&x)) {
            128.0
        } else if x < 400 {
            0.0
        } else {
            255.0
        }
    })
}

/// The controls at 0 but for what `set` changes.
fn with(set: impl FnOnce(&mut ToneControls)) -> ToneControls {
    let mut c = ToneControls::default();
    set(&mut c);
    c
}

fn every_control() -> Vec<ToneControls> {
    [-1.0f32, -0.3, 0.3, 1.0]
        .iter()
        .flat_map(|s| {
            let v = s * 100.0;
            [
                with(|c| c.exposure = s * 5.0),
                with(|c| c.contrast = v),
                with(|c| c.highlights = v),
                with(|c| c.shadows = v),
                with(|c| c.whites = v),
                with(|c| c.blacks = v),
                with(|c| {
                    c.exposure = *s;
                    c.contrast = v;
                    c.highlights = -v;
                    c.shadows = v;
                    c.whites = v;
                    c.blacks = -v;
                }),
            ]
        })
        .collect()
}

/// The controls, a tolerance in levels, and pairs of level in and level out.
type Measured = (ToneControls, f32, [(usize, f32); 4]);

/// Levels read from the reference application on the 256-level grey ramp.
#[test]
fn the_ramp_comes_out_as_measured() {
    let ramp = grey(256, 64, |x, _| x as f32);
    let rows: [Measured; 12] = [
        (with(|c| c.exposure = 1.0), 1.0, [(32, 55.0), (64, 102.0), (128, 181.0), (192, 229.0)]),
        (with(|c| c.exposure = 3.0), 1.0, [(32, 138.0), (64, 202.0), (128, 244.0), (192, 253.0)]),
        (with(|c| c.exposure = -1.0), 1.0, [(32, 18.0), (64, 38.0), (128, 83.0), (255, 255.0)]),
        (with(|c| c.exposure = -3.0), 1.0, [(64, 12.0), (128, 29.0), (192, 57.0), (255, 140.0)]),
        (with(|c| c.blacks = -100.0), 1.0, [(48, 0.0), (96, 48.0), (128, 91.0), (192, 178.0)]),
        (with(|c| c.blacks = 100.0), 1.0, [(8, 14.0), (32, 49.0), (128, 146.0), (192, 198.0)]),
        (with(|c| c.whites = -100.0), 1.0, [(64, 62.0), (128, 119.0), (192, 173.0), (255, 255.0)]),
        (with(|c| c.contrast = 100.0), 5.0, [(32, 8.0), (64, 35.0), (128, 119.0), (192, 213.0)]),
        (with(|c| c.contrast = -100.0), 5.0, [(32, 54.0), (64, 88.0), (128, 134.0), (192, 174.0)]),
        (with(|c| c.highlights = -50.0), 5.0, [(32, 31.0), (64, 61.0), (128, 122.0), (192, 170.0)]),
        (with(|c| c.shadows = -100.0), 11.0, [(32, 9.0), (64, 31.0), (128, 113.0), (192, 185.0)]),
        (
            with(|c| {
                c.contrast = 25.0;
                c.highlights = 15.0;
                c.shadows = 15.0;
                c.whites = 10.0;
                c.blacks = -10.0;
            }),
            6.0,
            [(32, 32.0), (64, 65.0), (128, 135.0), (192, 209.0)],
        ),
    ];
    for (c, within, levels) in rows {
        let out = toned(&ramp, 256, c);
        for (x, want) in levels {
            let got = level(&out, 256, x, 32);
            assert!((got - want).abs() <= within, "{c:?}: {x} became {got}, measured {want}");
        }
    }
}

/// Levels read from the reference application on grey ramps that leave out the brightest or the darkest levels.
#[test]
fn a_ramp_without_white_or_black_comes_out_as_measured() {
    let (whites, blacks) = (|v| with(|c| c.whites = v), |v| with(|c| c.blacks = v));
    // (first level, last level, controls, [(level in, level out)])
    let rows = [
        (0, 128, whites(50.0), [(30, 34.0), (60, 74.0), (90, 122.0), (128, 183.0)]),
        (0, 128, whites(100.0), [(8, 22.0), (23, 110.0), (38, 196.0), (90, 255.0)]),
        (64, 192, whites(100.0), [(64, 134.0), (87, 191.0), (109, 228.0), (162, 255.0)]),
        (64, 192, blacks(-100.0), [(87, 0.0), (109, 28.0), (139, 78.0), (192, 168.0)]),
        (128, 255, blacks(-50.0), [(128, 107.0), (165, 153.0), (203, 198.0), (255, 255.0)]),
        (128, 255, blacks(-100.0), [(165, 0.0), (195, 56.0), (225, 178.0), (255, 255.0)]),
    ];
    for (first, last, c, levels) in rows {
        let out = toned(&grey(256, 64, |x, _| first as f32 + ((last - first) * x) as f32 / 255.0), 256, c);
        for (at, want) in levels {
            let got = level(&out, 256, (at - first) * 255 / (last - first), 32);
            assert!((got - want).abs() <= 7.0, "{first} to {last}, {c:?}: {at} became {got}, measured {want}");
        }
    }
}

#[test]
fn a_flat_image_has_no_highlights_or_shadows_to_move() {
    let flat = grey(64, 48, |_, _| 128.0);
    for v in [-100.0, 100.0] {
        let out = toned(
            &flat,
            64,
            with(|c| {
                c.highlights = v;
                c.shadows = -v;
            }),
        );
        assert!(out.iter().zip(&flat).all(|(a, b)| (a[0] - b[0]).abs() < 1e-4));
    }
}

#[test]
fn contrast_whites_and_blacks_follow_the_image_but_not_the_place() {
    let (flat, halves) = (grey(400, 400, |_, _| 128.0), halves());
    for c in [with(|c| c.contrast = 100.0), with(|c| c.whites = 100.0), with(|c| c.blacks = -100.0)] {
        let one = level(&toned(&flat, 400, c), 400, 200, 200);
        let two = toned(&halves, 800, c);
        let (left, right) = (level(&two, 800, 200, 200), level(&two, 800, 600, 200));
        assert!((left - right).abs() < 0.01, "{c:?}: {left} and {right}");
        assert!((left - one).abs() > 5.0, "{c:?}: {left} in both images");
    }
}

#[test]
fn highlights_and_shadows_follow_the_surroundings() {
    let two = toned(&halves(), 800, with(|c| c.shadows = 100.0));
    let (on_black, on_white) = (level(&two, 800, 200, 200), level(&two, 800, 600, 200));
    assert!(on_black > on_white + 10.0, "on black {on_black}, on white {on_white}");
}

#[test]
fn black_stays_and_white_falls_only_with_exposure_or_highlights() {
    for c in every_control() {
        for (px, w, black, white) in [(grey(256, 64, |x, _| x as f32), 256, (0, 32), (255, 32)), (halves(), 800, (5, 5), (795, 5))] {
            let out = toned(&px, w, c);
            assert!(level(&out, w, black.0, black.1) < 0.5, "{c:?}");
            assert!(c.exposure < 0.0 || c.highlights < 0.0 || level(&out, w, white.0, white.1) > 254.5, "{c:?}");
        }
    }
}

/// Opaque white beside the image, in a tile that reaches past its edge, stays white whatever the edge does.
#[test]
fn white_off_the_image_stays_white() {
    let w = 64;
    let px = grey(w, 16, |x, _| if x < 32 { 120.0 } else { 20.0 });
    let copy = ImageCopy::new(&px, w, 16).unwrap();
    for c in [with(|c| c.shadows = -100.0), with(|c| c.shadows = -60.0)] {
        let tone = ImageTone::new(&c, Some(&copy));
        let mut inside = px.clone();
        tone.apply(&mut inside, w, [0, 0]);
        assert!(level(&inside, w, w - 1, 8) < level(&px, w, w - 1, 8) - 1.0, "the edge darkens: {c:?}");
        for origin in [[w as i32, 0], [w as i32 - 2, 0], [-4, 0]] {
            let mut tile = vec![[1.0f32; 4]; 4 * 16];
            tone.apply(&mut tile, 4, origin);
            for p in &tile {
                assert!(p[0] > 254.5 / 255.0, "{origin:?} {c:?}: {p:?}");
            }
        }
    }
}

/// Any part of the image comes out as in the whole one, also past [`COPY_SIDE`], where the image is measured on a
/// reduced copy.
#[test]
fn a_part_is_the_whole_images_part() {
    for side in [120, COPY_SIDE * 2 + 37] {
        let px: Image = (0..side * side)
            .map(|i| {
                let (x, y) = (i % side, i / side);
                [0.2 + 0.6 * x as f32 / side as f32, if y * 3 < side { 0.1 } else { 0.7 }, ((x / 9 + y / 7) % 5) as f32 / 5.0, 1.0]
            })
            .collect();
        for c in every_control().into_iter().step_by(4) {
            let whole = toned(&px, side, c);
            let tone = ImageTone::new(&c, ImageCopy::new(&px, side, side).as_ref());
            let (x0, y0, w, h) = (side / 3, side / 4, 40, 25);
            let mut part: Image = (0..w * h).map(|i| px[(y0 + i / w) * side + x0 + i % w]).collect();
            tone.apply(&mut part, w, [x0 as i32, y0 as i32]);
            for (i, p) in part.iter().enumerate() {
                assert_eq!(*p, whole[(y0 + i / w) * side + x0 + i % w], "{side}: {c:?} at {i}");
            }
        }
    }
}

/// The same picture gets the same look at any size.
#[test]
fn the_size_of_the_image_does_not_change_the_look() {
    let scene = |n: usize| grey(n, n, |x, y| if x < n / 3 || y < n / 4 { 40.0 } else { 180.0 });
    let c = with(|c| {
        c.contrast = 40.0;
        c.highlights = -60.0;
        c.shadows = 70.0;
        c.whites = 30.0;
    });
    let at = |n: usize| {
        let out = toned(&scene(n), n, c);
        [level(&out, n, n / 8, n / 8), level(&out, n, 3 * n / 4, 3 * n / 4)]
    };
    let (small, large) = (at(192), at(960));
    assert!((small[0] - large[0]).abs() < 4.0 && (small[1] - large[1]).abs() < 4.0, "{small:?} {large:?}");
}

#[test]
fn transparent_pixels_are_kept_and_do_not_count() {
    let w = 90;
    let opaque = grey(w, 30, |x, _| 60.0 + x as f32);
    let mut holed: Image = opaque.iter().flat_map(|p| [*p]).collect();
    holed.extend(vec![[0.9, 0.0, 0.3, 0.0]; w * 60]);
    let c = with(|c| {
        c.contrast = 60.0;
        c.whites = 40.0;
    });
    let (a, b) = (toned(&opaque, w, c), toned(&holed, w, c));
    assert!(a.iter().zip(&b).all(|(p, q)| (p[0] - q[0]).abs() < 1e-4));
    assert_eq!(b[w * 60], [0.9, 0.0, 0.3, 0.0]);
}

#[test]
fn hostile_input_does_not_panic() {
    assert!(ImageCopy::new(&[], 0, 0).is_none());
    assert!(ImageCopy::new(&[[0.5; 4]; 6], 4, 2).is_none());
    assert!(ImageCopy::new(&[[0.5; 4]; 6], usize::MAX, 2).is_none());
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -3.0, 1e30, 0.0, 0.5];
    let px: Image = (0..70).map(|i| [odd[i % 7], odd[(i / 7) % 7], 0.4, odd[(i / 3) % 7]]).collect();
    let mut controls = every_control();
    controls.push(with(|c| {
        c.exposure = f32::NAN;
        c.contrast = f32::INFINITY;
        c.highlights = 1e30;
        c.shadows = -1e30;
        c.whites = f32::NEG_INFINITY;
        c.blacks = 1e9;
    }));
    for c in controls {
        for (w, h) in [(70, 1), (1, 70), (10, 7), (1, 1)] {
            let mut p = px[..w * h].to_vec();
            let copy = ImageCopy::new(&p, w, h);
            ImageTone::new(&c, copy.as_ref()).apply(&mut p, w, [i32::MAX, i32::MIN]);
            ImageTone::new(&c, None).apply(&mut p, w, [0, 0]);
        }
    }
}

#[test]
fn finite_pixels_far_out_of_range_come_out_in_range() {
    let far = [f32::MAX, 1e30, 1e4, 1.0, 0.5, 0.0, -1e30];
    let px: Image = (0..70).map(|i| [far[i % 7], far[(i / 7) % 7], 0.4, 1.0]).collect();
    for c in every_control() {
        let out = toned(&px, 10, c);
        assert!(out.iter().flatten().all(|v| (0.0..=1.0).contains(v)), "{c:?}: {out:?}");
    }
}

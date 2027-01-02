//! Clip combinations, regions, masked and keyed bitmaps, raster operations with a brush, and the
//! limits that hold them.

use std::sync::Arc;

use super::model::NO_CLIP_OPS;
use super::*;
use crate::canvas::{MAX_CLIP_PATHS, Obj, Raw, RawTile};
use crate::combine::MAX_REGION_RECTS;
use crate::{Picture, budget};

#[test]
fn clip_convexity_is_independent_of_world_scale() {
    use crate::cliprect::convex;

    for scale in [1e-8, 1e-6, 1.0, 1e6] {
        let rect = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)].map(|(x, y)| (x * scale, y * scale));
        let notch = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (2.0, 2.0), (0.0, 4.0)].map(|(x, y)| (x * scale, y * scale));
        assert_eq!(convex(&rect).as_deref(), Some(rect.as_slice()), "rectangle at scale {scale}");
        assert!(convex(&notch).is_none(), "concave path at scale {scale}");
    }
}

#[test]
fn mapping_a_clip_keeps_a_shallow_corner() {
    use crate::geom::Op;
    use crate::plusclip::Area;

    let n = f64::from(1 << 27);
    let clip = Area::polygon(vec![(0.0, 0.0), (n, -1.0), (n + 16.0, -1.0), (0.0, 2.0 * n)]);
    let mapped = clip.map([1.0, 1.0, 0.0, 1.0, 0.0, 0.0]).expect("valid clip after a shear");
    let [path] = mapped.paths.as_slice() else { panic!("the original corners are retained in a clip path") };
    assert_eq!(path.ops.as_slice(), &[Op::M((0.0, 0.0)), Op::L((n, n - 1.0)), Op::L((n + 16.0, n + 15.0)), Op::L((0.0, 2.0 * n)), Op::Z]);
}

#[test]
fn a_small_convex_clip_cuts_a_larger_fill() {
    use crate::cliprect::{clip_raw, ops_bbox, rect_poly};
    use crate::geom::rect;

    let fill = Raw::Path {
        ops: rect(-0.01, -0.01, 0.01, 0.01),
        fill: Some([0, 0, 0, 255]),
        stroke: None,
        line: crate::LineStyle::default(),
        even_odd: true,
        region: Default::default(),
    };
    let cut = clip_raw(fill, &rect_poly([0.0, 0.0, 4e-8, 4e-8]));
    let [Raw::Path { ops, .. }] = cut.as_slice() else { panic!("the clipped fill still has an area") };
    let [left, top, right, bottom] = ops_bbox(ops).expect("the clipped fill is bounded");
    assert!(right > left && bottom > top);
    assert!(right - left < 5e-8 && bottom - top < 5e-8, "the fill is cut to the small clip");
}

#[test]
fn an_outside_fill_near_a_long_clip_edge_is_dropped() {
    use crate::cliprect::clip_raw;
    use crate::geom::rect;

    let far = (1_u64 << 54) as f64;
    let clip = [(far, far), (0.0, 0.0), (far, 0.0)];
    let fill = Raw::Path {
        ops: rect(32.0, 44.0, 36.0, 48.0),
        fill: Some([0, 0, 0, 255]),
        stroke: None,
        line: crate::LineStyle::default(),
        even_odd: true,
        region: Default::default(),
    };
    assert!(clip_raw(fill, &clip).is_empty());
}

#[test]
fn a_skewed_bitmap_touching_the_clip_survives_rounded_corners() {
    use crate::cliprect::rect_poly;
    use crate::dib::Rgba;

    let mut cv = Canvas::new();
    let edge = -f64::EPSILON / 4.0;
    cv.modify_world([1.0, 0.0625, 0.0, 1.0, edge, 0.0], 4);
    cv.set_clip(Some(rect_poly([-2.0, -1.0, edge, 2.0]).into()));
    cv.bitmap([-2.0, 0.0, 2.0, 1.0], Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] });
    assert!(matches!(cv.items.as_slice(), [Raw::Bitmap { .. }]));
}

#[test]
fn a_skewed_bitmap_disjoint_from_the_clip_at_a_large_translation_is_dropped() {
    use crate::cliprect::{clip_raw, rect_poly};
    use crate::dib::Rgba;

    let far = 4_503_599_627_370_496.0; // 2^52
    let bitmap = Raw::Bitmap {
        rect: [far, 0.0, 1.0, 1.125],
        xf: [1.0, 0.125, 0.0, 1.0, far, 0.0],
        mapped_bounds: None,
        img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
        region: Default::default(),
    };
    assert!(clip_raw(bitmap, &rect_poly([far - 4.0, -1.0, far - 1.0, 2.0])).is_empty());
}

#[test]
fn a_skewed_bitmap_outside_near_the_end_of_a_long_clip_edge_is_dropped() {
    use crate::cliprect::clip_raw;
    use crate::dib::Rgba;

    let far = (1_u64 << 54) as f64;
    let clip = [(far, far), (0.0, 0.0), (far, 0.0)];
    let bitmap = Raw::Bitmap {
        rect: [4.0, 8.0, 1.0, 1.0],
        xf: [1.0, 0.25, 0.0, 0.75, 4.0, 8.0],
        mapped_bounds: Some([4.0, 8.0, 5.0, 9.0]),
        img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
        region: Default::default(),
    };
    assert!(clip_raw(bitmap, &clip).is_empty());
}

/// A turned bitmap whose box meets the clip only at a corner that the bitmap leaves empty is dropped, with the corners
/// in either direction. One that crosses the clip counts for a picture's size with the part the clip shows.
#[test]
fn a_turned_bitmap_is_held_against_the_clip_by_its_own_corners() {
    use crate::cliprect::{clip_raw, rect_poly};
    use crate::dib::Rgba;

    // The tips of the diamond are at (5, 10), (10, 5), (15, 10) and (10, 15).
    for xf in [[5.0, -5.0, 5.0, 5.0, 5.0, 10.0], [5.0, 5.0, 5.0, -5.0, 5.0, 10.0]] {
        let clipped = |clip: [f64; 4]| {
            let bitmap = Raw::Bitmap {
                rect: [5.0, 5.0, 10.0, 10.0],
                xf,
                mapped_bounds: None,
                img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
                region: Default::default(),
            };
            clip_raw(bitmap, &rect_poly(clip))
        };
        assert_eq!(clipped([0.0, 0.0, 6.0, 6.0]).len(), 0, "{xf:?}");
        let far = (1_u64 << 54) as f64;
        for clip in [[0.0, 0.0, 20.0, 7.0], [-far, -far, far, 7.0]] {
            let shown = clipped(clip);
            assert_eq!(bitmap_clips(&shown), [1], "{xf:?}");
            let Raw::Bitmap { mapped_bounds: Some([l, t, r, b]), .. } = shown[0] else { panic!("a bitmap with bounds") };
            assert_eq!(t, 5.0, "the inside tip keeps its original coordinate");
            let off = [l - 8.0, r - 12.0, b - 7.0].map(f64::abs);
            assert!(off.into_iter().fold(0.0, f64::max) < 1e-9, "{xf:?}: {:?}", [l, t, r, b]);
        }
        budget::start(40);
        assert!(clipped([0.0, 0.0, 20.0, 7.0]).is_empty());
        assert!(budget::empty());
        budget::start(budget::MAX_WORK);
    }
}

#[test]
fn a_turned_bitmap_keeps_its_clip_when_cutting_its_bounds_reaches_the_item_limit() {
    use crate::cliprect::{clip_raw, convex, pts_bbox};
    use crate::dib::Rgba;

    // Cutting the diamond down to this polygon grows the cut enough to exhaust the item budget.
    let vertices = 2048;
    let clip: Vec<_> = (0..vertices)
        .map(|i| {
            let angle = std::f64::consts::TAU * (f64::from(i) + 0.25) / f64::from(vertices);
            (angle.cos(), angle.sin())
        })
        .collect();
    assert_eq!(convex(&clip).as_deref(), Some(clip.as_slice()));
    let bitmap = Raw::Bitmap {
        rect: [-4.0, -4.0, 8.0, 8.0],
        xf: [4.0, -4.0, 4.0, 4.0, -4.0, 0.0],
        mapped_bounds: None,
        img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
        region: Default::default(),
    };
    let cut = clip_raw(bitmap, &clip);
    let [Raw::Bitmap { mapped_bounds, region, .. }] = cut.as_slice() else { panic!("the clipped bitmap stays") };
    assert_eq!(region.paths.len(), 1);
    assert_eq!(*mapped_bounds, pts_bbox(&clip));
}

/// How many clip paths each bitmap in `raws` has.
fn bitmap_clips(raws: &[Raw]) -> Vec<usize> {
    raws.iter().map(|raw| if let Raw::Bitmap { region, .. } = raw { region.paths.len() } else { panic!("a bitmap") }).collect()
}

#[test]
fn a_turned_bitmap_keeps_visible_bounds_across_a_long_diagonal_clip_edge() {
    use crate::cliprect::clip_raw;
    use crate::dib::Rgba;

    let far = (1_u64 << 60) as f64;
    let clip = [(-far, -far), (far, far), (-far, far)];
    let bitmap = Raw::Bitmap {
        rect: [0.0, 0.0, 8.0, 8.0],
        xf: [4.0, -4.0, 4.0, 4.0, 0.0, 4.0],
        mapped_bounds: Some([0.0, 0.0, 8.0, 8.0]),
        img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
        region: Default::default(),
    };
    let cut = clip_raw(bitmap, &clip);
    assert_eq!(bitmap_clips(&cut), [1]);
    let [Raw::Bitmap { mapped_bounds: Some([l, t, r, b]), .. }] = cut.as_slice() else { panic!("a bitmap with bounds") };
    // The visible half of the diamond reaches (2, 2) and (6, 6) on the diagonal.
    assert!(*l <= 0.0 && *t <= 2.0 && *r >= 6.0 && *b >= 8.0, "visible half at {:?}", [l, t, r, b]);
}

#[test]
fn a_nested_bitmap_keeps_its_clips_when_the_bounds_scan_reaches_its_item_limit() {
    use crate::canvas::RawClip;
    use crate::cliprect::rect_poly;
    use crate::dib::Rgba;
    use crate::geom::Op;
    use crate::plusclip::polygon_path;

    let bounds = [2.0, 2.0, 6.0, 6.0];
    let mut long = polygon_path(&rect_poly([0.0, 0.0, 8.0, 8.0]));
    long.ops.pop();
    long.ops.resize(1 << 16, Op::L((0.0, 8.0)));
    long.ops.push(Op::Z);
    let long = Arc::new(long);
    let mut paths = vec![Arc::new(polygon_path(&rect_poly(bounds)))];
    paths.extend(std::iter::repeat_n(long, 16));
    let bitmap = || Raw::Bitmap {
        rect: [0.0, 0.0, 8.0, 8.0],
        xf: [8.0, 0.0, 0.0, 8.0, 0.0, 0.0],
        mapped_bounds: None,
        img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
        region: RawClip { rects: None, paths: paths.clone() },
    };
    budget::start(budget::MAX_WORK);
    let mut cv = Canvas::new();
    cv.push_device(bitmap());
    let [Raw::Bitmap { mapped_bounds: Some(shown), region, .. }] = cv.items.as_slice() else { panic!("the nested bitmap stays") };
    assert_eq!(*shown, bounds);
    assert_eq!(region.paths, paths);
    assert!(!budget::empty() && !cv.full());

    budget::start(100);
    let mut cv = Canvas::new();
    cv.push_device(bitmap());
    assert!(cv.items.is_empty() && cv.full() && budget::empty());
    budget::start(budget::MAX_WORK);
}

/// A skewed bitmap so far away that all its rounded corners are on one line stays inside a clip around it, for a
/// nested metafile's clip path and for a clip polygon, and one beside the clip goes.
#[test]
fn a_skewed_bitmap_whose_corners_round_to_a_line_stays_in_its_clip() {
    use crate::canvas::RawClip;
    use crate::cliprect::{clip_raw, rect_poly};
    use crate::dib::Rgba;
    use crate::plusclip::polygon_path;

    let far = 2f64.powi(54);
    let clip = |x: f64| rect_poly([x - 8.0, -1.0, x + 8.0, 1.0]);
    let bitmap = |paths| Raw::Bitmap {
        rect: [far, 0.0, 1.0, 1.25],
        xf: [1.0, 0.25, 0.0, 1.0, far, 0.0],
        mapped_bounds: Some([far, 0.0, far, 1.25]),
        img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
        region: RawClip { rects: None, paths },
    };
    budget::start(budget::MAX_WORK);
    for (x, kept) in [(far, 1), (far + 64.0, 0)] {
        let mut cv = Canvas::new();
        cv.push_device(bitmap(vec![Arc::new(polygon_path(&clip(x)))]));
        assert_eq!(cv.items.len(), kept, "nested, the clip at {x}");
        assert_eq!(clip_raw(bitmap(Vec::new()), &clip(x)).len(), kept, "the clip at {x}");
    }
}

/// A skewed bitmap has no clip when a corner is on a long diagonal edge of the clip and gets the clip as a path when the
/// corner is past it, also where the distance from the corner to the ends of the edge is no exact `f64`.
#[test]
fn a_skewed_bitmap_at_a_very_long_diagonal_clip_edge_is_clipped_only_past_it() {
    use crate::cliprect::{clip_raw, convex};
    use crate::dib::Rgba;

    // The bitmap's corner (3.5, 6.5) is on the first edge, which has the slope 9; (3.125, 5) is 1/8 to the right of the
    // second one, which has the slope 1.
    let on = [(-281_474_976_710_652.5, -2_533_274_790_395_897.5), (281_474_976_710_661.0, 2_533_274_790_395_924.0)];
    let past = [(-2_251_799_813_685_245.0, -2_251_799_813_685_243.0), (2_251_799_813_685_251.0, 2_251_799_813_685_253.0)];
    for ([a, b], (x, y), paths) in [(on, (3.5, 6.5), 0), (past, (3.125, 5.0), 1), (past, (3.0, 5.0), 0)] {
        let clip = convex(&[a, b, (a.0, b.1)]).expect("a triangle is convex");
        let bitmap = Raw::Bitmap {
            rect: [x - 1.0, y, 1.0, 1.0],
            xf: [1.0, 0.25, 0.0, 0.75, x - 1.0, y],
            mapped_bounds: Some([x - 1.0, y, x, y + 1.0]),
            img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
            region: Default::default(),
        };
        assert_eq!(bitmap_clips(&clip_raw(bitmap, &clip)), [paths], "corner ({x}, {y})");
    }
}

/// A skewed bitmap past a clip edge gets the clip as a path, and one inside has none, where the widths are ordinary and
/// the heights are so small that their products with the widths round.
#[test]
fn a_skewed_bitmap_at_a_wide_clip_edge_of_almost_no_height_is_clipped_only_past_it() {
    use crate::cliprect::{clip_raw, convex, rect_poly};
    use crate::dib::Rgba;

    let unit = f64::from_bits(1);
    let thin = rect_poly([0.0, 0.0, 1.0, 4.0 * unit]);
    assert_eq!(convex(&thin), Some(thin), "a rectangle of almost no height is convex");
    let clip = convex(&[(0.0, -12.0 * unit), (0.75, -11.0 * unit), (0.0, 0.0)]).expect("a triangle is convex");
    let past = [0.25, -12.0 * unit, 0.375_f64.next_up(), -10.0 * unit];
    let inside = [0.0, -11.0 * unit, 0.1, -2.0 * unit];
    for (bounds, paths) in [(past, 1), (inside, 0)] {
        let bitmap = Raw::Bitmap {
            rect: [bounds[0], bounds[1], bounds[2] - bounds[0], bounds[3] - bounds[1]],
            xf: [bounds[2] - bounds[0], unit, 0.0, bounds[3] - bounds[1], bounds[0], bounds[1]],
            mapped_bounds: Some(bounds),
            img: Rgba { w: 1, h: 1, px: vec![0, 0, 0, 255] },
            region: Default::default(),
        };
        assert_eq!(bitmap_clips(&clip_raw(bitmap, &clip)), [paths], "bounds {bounds:?}");
    }
}

/// `value` as a whole number of the smallest positive `f64`, 2^-1074.
fn whole(value: f64) -> num_bigint::BigInt {
    let bits = value.to_bits();
    let (exponent, fraction) = ((bits >> 52) & 0x7ff, bits & ((1 << 52) - 1));
    let size = if exponent == 0 { fraction.into() } else { num_bigint::BigInt::from(fraction | 1 << 52) << (exponent - 1) };
    if value < 0.0 { -size } else { size }
}

/// The side of generated edges is the one that whole numbers of any size give: for coordinates of every magnitude, with
/// the point at an end, in the middle or elsewhere and moved by up to two steps of an `f64`.
#[test]
fn the_side_of_a_clip_edge_is_the_one_of_whole_number_arithmetic() {
    use crate::cliprect::{cross, exact_side};
    use num_bigint::BigInt;
    use std::cmp::Ordering;

    // SplitMix64 with a fixed seed.
    let mut state = 11_783_u64;
    let mut random = move |below: u64| {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (mixed ^ (mixed >> 31)) % below
    };
    let (mut sides, mut misjudged) = ([0; 3], 0);
    for case in 0..40_000 {
        // Half the axes have coordinates of one magnitude, the others a magnitude for each coordinate.
        let middle = random(4);
        let mut axis = || {
            let shared = (random(2) == 0).then(|| random(2047));
            let mut coordinate = || {
                let exponent = shared.unwrap_or_else(|| random(2047));
                let digits = random(53);
                let fraction = (random(1 << 52) >> digits) << digits;
                f64::from_bits(random(2) << 63 | exponent << 52 | fraction)
            };
            let (a, b) = (coordinate(), coordinate());
            let mut p = [a, b, a / 2.0 + b / 2.0, coordinate()][middle as usize];
            for _ in 0..random(3) {
                p = if random(2) == 0 { p.next_up() } else { p.next_down() };
            }
            [a, b, p.clamp(-f64::MAX, f64::MAX)]
        };
        let (x, y) = (axis(), axis());
        let [a, b, p] = [0, 1, 2].map(|i| (x[i], y[i]));
        let ([ax, bx, px], [ay, by, py]) = (x.map(whole), y.map(whole));
        let turn: BigInt = (bx - &ax) * (py - &ay) - (by - ay) * (px - ax);
        let side = turn.cmp(&BigInt::ZERO);
        assert_eq!(exact_side(a, b, p), Some(side), "case {case}: {p:?} at the edge {a:?} to {b:?}");
        sides[(side as i8 + 1) as usize] += 1;
        misjudged += usize::from(cross(a, b, p).partial_cmp(&0.0) != Some(side));
    }
    assert!(sides.iter().all(|&count| count > 1_000), "points before, on and past the edge: {sides:?}");
    assert!(misjudged > 1_000, "points whose rounded cross product has another sign: {misjudged}");
    assert_eq!(exact_side((0.0, 0.0), (1.0, 1.0), (f64::NAN, 0.0)), None::<Ordering>, "no side without a number");
}

/// The side of an edge is exact where the products of the coordinates are too small or too large for an `f64`, on the
/// line of a horizontal or vertical edge, and for an edge without a length.
#[test]
fn the_side_of_a_clip_edge_is_exact_for_very_small_large_and_straight_edges() {
    use crate::cliprect::exact_side;
    use std::cmp::Ordering::{Equal, Greater, Less};

    for scale in [1.0, 2f64.powi(-514), 2f64.powi(-900), 2f64.powi(1000)] {
        let at = |x: f64, y: f64| (x * scale, y * scale);
        let near = 3.0 - 2.0 * f64::EPSILON;
        let cases = [
            (at(-1.0, -2.0), at(3.0, 3.0), at(near, 3.0 - 10.0 * f64::EPSILON), Less),
            (at(-1.0, -2.0), at(3.0, 3.0), at(near, 3.0), Greater),
            (at(-1.0, -2.0), at(3.0, 3.0), at(1.0, 0.5), Equal),
            // Up, down, right and left: the inside is to the left of the direction, with y up.
            (at(1.0, 0.0), at(1.0, 5.0), at(1.0, 2.0), Equal),
            (at(1.0, 0.0), at(1.0, 5.0), at(1.0 + f64::EPSILON, 2.0), Less),
            (at(1.0, 5.0), at(1.0, 0.0), at(1.0 + f64::EPSILON, 2.0), Greater),
            (at(0.0, 1.0), at(5.0, 1.0), at(2.0, 1.0 + f64::EPSILON), Greater),
            (at(5.0, 1.0), at(0.0, 1.0), at(2.0, 1.0 + f64::EPSILON), Less),
            (at(1.0, 1.0), at(1.0, 1.0), at(2.0, 3.0), Equal),
        ];
        for (a, b, p, side) in cases {
            assert_eq!(exact_side(a, b, p), Some(side), "{p:?} at the edge {a:?} to {b:?}");
        }
    }
}

#[test]
fn a_line_along_a_very_long_diagonal_clip_edge_is_kept() {
    use crate::cliprect::{clip_raw, convex};
    use crate::geom::Op;

    let (a, b) = ((-844_424_930_131_964.5, -2_533_274_790_395_897.5), (844_424_930_131_976.0, 2_533_274_790_395_924.0));
    let clip = convex(&[a, b, (a.0, b.1)]).expect("a triangle is convex");
    // Both ends are on the edge; moved right they are outside, and moved left inside.
    for (dx, kept) in [(0.0, true), (1.0, false), (-1.0, true)] {
        let ops = vec![Op::M((3.5 + dx, 6.5)), Op::L((6.5 + dx, 15.5))];
        let path = Raw::Path {
            ops: ops.clone(),
            fill: None,
            stroke: Some(([0, 0, 0, 255], 1.0)),
            line: crate::LineStyle::default(),
            even_odd: true,
            region: Default::default(),
        };
        let clipped = clip_raw(path, &clip);
        let shown: Vec<_> = clipped.iter().map(|raw| if let Raw::Path { ops, .. } = raw { ops.clone() } else { Vec::new() }).collect();
        assert_eq!(shown, if kept { vec![ops] } else { Vec::new() }, "moved by {dx}");
    }
}

#[test]
fn a_stroked_path_touching_a_diagonal_clip_edge_keeps_its_close() {
    use crate::cliprect::clip_raw;
    use crate::geom::{Op, rect};

    let clip = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
    let path = Raw::Path {
        ops: rect(3.0, 1.0, 6.0, 3.0),
        fill: None,
        stroke: Some(([0, 0, 0, 255], 1.0)),
        line: crate::LineStyle::default(),
        even_odd: true,
        region: Default::default(),
    };
    let clipped = clip_raw(path, &clip);
    let [Raw::Path { ops, .. }] = clipped.as_slice() else { panic!("the stroked path is kept") };
    assert_eq!(ops.last(), Some(&Op::Z));
}

#[test]
fn clipping_keeps_the_curve_when_a_path_starts_without_a_move() {
    use crate::cliprect::{clip_raw, rect_poly};
    use crate::geom::Op;

    let ops = || vec![Op::Z, Op::C((3.0, 2.0), (7.0, 5.0), (10.0, 0.0)), Op::Z];
    let path = || Raw::Path {
        ops: ops(),
        fill: Some([0, 0, 0, 255]),
        stroke: None,
        line: crate::LineStyle::default(),
        even_odd: true,
        region: Default::default(),
    };
    let pattern =
        Raw::Pattern { ops: ops(), even_odd: true, tile: Arc::new(RawTile::new(1, 1, vec![0, 0, 0, 255], 1.0)), region: Default::default() };
    for raw in [path(), pattern] {
        let cut = clip_raw(raw, &rect_poly([-1.0, -1.0, 5.0, 6.0]));
        let ([Raw::Path { ops, .. }] | [Raw::Pattern { ops, .. }]) = cut.as_slice() else {
            panic!("the clipped curve still encloses a fill");
        };
        let segs: Vec<_> = ops
            .iter()
            .map(|op| match *op {
                Op::M((x, y)) => Seg::Move(x as f32, y as f32),
                Op::L((x, y)) => Seg::Line(x as f32, y as f32),
                Op::Z => Seg::Close,
                Op::C(..) => panic!("a curve that crossed the clip is flattened"),
            })
            .collect();
        assert!(inside(&segs, true, (4.5, 2.0)));
        assert!(!inside(&segs, true, (1.0, 0.2)));
        assert!(!inside(&segs, true, (6.0, 2.0)));
    }

    for clip in [None, Some(rect_poly([-1.0, -1.0, 11.0, 6.0]).into())] {
        let mut cv = Canvas::new();
        cv.set_clip(clip);
        cv.push_device(path());
        let frame = crate::Frame { rect: [1.0, 1.0, 12.0, 8.0], size: None };
        let pic = crate::build(cv.items, Some(frame));
        let [Item::Path { segs, .. }] = pic.items.as_slice() else { panic!("the unclipped curve is kept") };
        assert!(matches!(segs.as_slice(), [Seg::Move(2.0, 1.0), Seg::Cubic(..), Seg::Close]));
    }
}

/// Whether `(x, y)` is in a path of straight lines, by its fill rule.
pub(super) fn inside(segs: &[Seg], even_odd: bool, (x, y): (f32, f32)) -> bool {
    let (mut start, mut at) = ((0.0, 0.0), (0.0, 0.0));
    let (mut crossings, mut winding) = (0, 0);
    let mut edge = |a: (f32, f32), b: (f32, f32)| {
        if (a.1 <= y) != (b.1 <= y) && a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) > x {
            crossings += 1;
            winding += if a.1 < b.1 { 1 } else { -1 };
        }
    };
    for s in segs {
        match *s {
            Seg::Move(x, y) => {
                edge(at, start);
                (start, at) = ((x, y), (x, y));
            }
            Seg::Line(x, y) => {
                edge(at, (x, y));
                at = (x, y);
            }
            Seg::Cubic(..) => panic!("the shapes of these tests have straight sides"),
            Seg::Close => {
                edge(at, start);
                at = start;
            }
        }
    }
    edge(at, start);
    if even_odd { crossings % 2 == 1 } else { winding != 0 }
}

/// Whether an item's clip shows `p`.
fn clipped_in(item: &Item, p: (f32, f32)) -> bool {
    let (region, clips) = match item {
        Item::Path { region, clips, .. } | Item::Bitmap { region, clips, .. } | Item::Pattern { region, clips, .. } => (region, clips),
        Item::Text(t) => (&t.region, &t.clips),
    };
    let in_region = |rects: &Vec<[f32; 4]>| rects.iter().any(|r| r[0] < p.0 && p.0 < r[2] && r[1] < p.1 && p.1 < r[3]);
    region.as_ref().is_none_or(in_region) && clips.iter().all(|c| inside(&c.segs, c.even_odd, p))
}

/// Whether the path items after the first cover `p`. The first one is drawn without a clip, so that
/// it gives the picture its size.
fn shown(p: &Picture, at: (f32, f32)) -> bool {
    p.items.iter().skip(1).any(|item| {
        let (segs, _, _, even_odd) = path_segs(item);
        inside(segs, even_odd, at) && clipped_in(item, at)
    })
}

fn rect_at([l, t, r, b]: [i32; 4]) -> Vec<u8> {
    erec(43, &cat(vec![e32(l), e32(t), e32(r), e32(b)]))
}

/// The whole drawing, clipped by `clip` when it is drawn again.
fn drawn_under(clip: Vec<Vec<u8>>) -> Picture {
    let whole = rect_at([0, 0, 100, 100]);
    let mut recs = vec![whole.clone()];
    recs.extend(clip);
    recs.push(whole);
    parse(&emf(&recs, [0; 4], [0; 4])).unwrap()
}

/// A path bracket around `r`, selected as the clip in `mode`.
fn clip_path(r: [i32; 4], mode: u32) -> Vec<Vec<u8>> {
    vec![erec(59, &[]), rect_at(r), erec(60, &[]), erec(67, &h32(mode))]
}

/// EMR_EXTSELECTCLIPRGN with `rects` in `mode`.
fn clip_region(rects: &[[i32; 4]], mode: u32) -> Vec<u8> {
    let mut data = cat(vec![h32(32), h32(1), h32(rects.len() as u32), h32(16 * rects.len() as u32), vec![0; 16]]);
    data.extend(rects.iter().flatten().flat_map(|v| v.to_le_bytes()));
    erec(75, &cat(vec![h32(data.len() as u32), h32(mode), data]))
}

const LEFT: [i32; 4] = [0, 0, 60, 60];
const RIGHT: [i32; 4] = [40, 0, 100, 60];
/// Points only in `LEFT`, in both, only in `RIGHT`, and in neither.
const POINTS: [((f32, f32), bool, bool); 4] =
    [((20.0, 30.0), true, false), ((50.0, 30.0), true, true), ((80.0, 30.0), false, true), ((50.0, 90.0), false, false)];

/// What a `RGN_*` mode makes of a point that is in the clip or not, and in the new shape or not.
fn combined(mode: u32, clip: bool, new: bool) -> bool {
    match mode {
        1 => clip && new,
        2 => clip || new,
        3 => clip != new,
        4 => clip && !new,
        _ => new,
    }
}

#[test]
fn clip_paths_and_regions_combine_in_every_mode() {
    for mode in 1..=5 {
        for (first, second) in [
            (clip_path(LEFT, 5), clip_path(RIGHT, mode)),
            (clip_path(LEFT, 5), vec![clip_region(&[RIGHT], mode)]),
            (vec![clip_region(&[LEFT], 5)], clip_path(RIGHT, mode)),
            (vec![clip_region(&[LEFT], 5)], vec![clip_region(&[RIGHT], mode)]),
        ] {
            let regions = first.len() + second.len() == 2;
            let p = drawn_under(first.into_iter().chain(second).collect());
            // Two overlapping outlines are merged; two lists of rectangles need no merging.
            if mode == 2 && NO_CLIP_OPS && !regions {
                assert_eq!(p.ignored_clips, 1);
                continue;
            }
            assert_eq!(p.ignored_clips, 0, "mode {mode}");
            for (at, a, b) in POINTS {
                assert_eq!(shown(&p, at), combined(mode, a, b), "mode {mode} at {at:?}");
            }
        }
        // With no clip before it, the clip is the whole surface.
        let p = drawn_under(clip_path(RIGHT, mode));
        for (at, _, b) in POINTS {
            assert_eq!(shown(&p, at), combined(mode, true, b), "mode {mode} on no clip at {at:?}");
        }
    }
}

#[test]
fn a_region_of_many_rectangles_clips_to_all_of_them() {
    let row = |n: usize| -> Vec<[i32; 4]> { (0..n as i32).map(|i| [i * 2, 0, i * 2 + 1, 10]).collect() };
    let under = |n: usize| {
        let whole = rect_at([0, 0, 2 * n as i32, 10]);
        parse(&emf(&[whole.clone(), clip_region(&row(n), 5), whole], [0; 4], [0; 4])).unwrap()
    };
    let p = under(MAX_REGION_RECTS);
    assert_eq!((p.items.len(), p.ignored_clips), (2, 0));
    for i in [0.0, 100.0, MAX_REGION_RECTS as f32 - 1.0] {
        assert!(shown(&p, (i * 2.0 + 0.5, 5.0)) && !shown(&p, (i * 2.0 + 1.5, 5.0)), "rectangle {i}");
    }
    // One more is not read, and the clip stays as it was.
    let p = under(MAX_REGION_RECTS + 1);
    assert_eq!((p.items.len(), p.ignored_clips), (2, 1));
    assert!(shown(&p, (1.5, 5.0)));
}

#[test]
fn a_clip_region_that_cannot_be_read_leaves_the_clip_and_is_counted() {
    let under = |clip: Vec<u8>| {
        let p = drawn_under(vec![clip]);
        (shown(&p, (50.0, 50.0)), p.ignored_clips)
    };
    // A region without rectangles hides everything drawn after it.
    let empty = clip_region(&[], 5);
    assert_eq!(under(empty.clone()), (false, 0));
    // The region data starts at 16: a header of 32 bytes, then the rectangles.
    let one = clip_region(&[[0, 0, 10, 10]], 5);
    assert_eq!(under(one.clone()), (false, 0));
    // Without region data the default clip is selected. The mode at 12 has to be there for that too.
    let none = erec(75, &cat(vec![h32(0), h32(5)]));
    assert_eq!(under(none.clone()), (true, 0));
    for (rec, len) in [(&none, 12), (&one, 8), (&one, 12), (&one, 16), (&empty, 28), (&empty, 44), (&one, 60)] {
        let mut cut = rec[..len].to_vec();
        cut[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        assert_eq!(under(cut), (true, 1), "a record of {len} bytes");
    }
    // A size that does not hold the header, and another type of region.
    for (at, value) in [(8, 31u32), (20, 2)] {
        let mut bad = one.clone();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(under(bad), (true, 1), "{value} at {at}");
    }
    // Rectangles that the size does not hold are left out.
    let mut short = clip_region(&[[40, 40, 60, 60], [70, 70, 80, 80]], 5);
    short[8..12].copy_from_slice(&48u32.to_le_bytes());
    let p = drawn_under(vec![short]);
    assert!(p.ignored_clips == 0 && shown(&p, (50.0, 50.0)) && !shown(&p, (75.0, 75.0)));
}

/// CREATEREGION with scans `(top, bottom, x values)`.
pub(super) fn wmf_region(scans: &[(i32, i32, &[i32])]) -> Vec<u8> {
    let mut b = cat(vec![h16(0), h16(6), h32(0), h16(0), h16(scans.len() as i32), h16(2), h16(0), h16(0), h16(0), h16(0)]);
    for (top, bottom, xs) in scans {
        b.extend(cat(vec![h16(xs.len() as i32), h16(*top), h16(*bottom)]));
        b.extend(xs.iter().flat_map(|x| h16(*x)));
        b.extend(h16(xs.len() as i32));
    }
    wrec(0x06FF, &b)
}

#[test]
fn wmf_regions_clip_and_move() {
    let whole = wrec(0x041B, &cat(vec![h16(100), h16(100), h16(0), h16(0)]));
    let under = |recs: Vec<Vec<u8>>| {
        let mut all = vec![whole.clone()];
        all.extend(recs);
        all.push(whole.clone());
        parse(&wmf(&all, None)).unwrap()
    };
    let ell = wmf_region(&[(0, 10, &[0, 20]), (10, 20, &[0, 10])]);
    // SELECTCLIPREGION and SELECTOBJECT both clip to a region.
    for select in [0x012C, 0x012D] {
        let p = under(vec![ell.clone(), wrec(select, &h16(0))]);
        assert_eq!((p.skipped_records, p.ignored_clips), (0, 0));
        assert!(shown(&p, (15.0, 5.0)) && shown(&p, (5.0, 15.0)), "{select:#x}");
        assert!(!shown(&p, (15.0, 15.0)) && !shown(&p, (50.0, 50.0)), "{select:#x}");
    }
    // OFFSETCLIPRGN gives the vector as y, then x.
    let p = under(vec![ell.clone(), wrec(0x012C, &h16(0)), wrec(0x0220, &cat(vec![h16(30), h16(50)]))]);
    assert_eq!(p.skipped_records, 0);
    assert!(shown(&p, (65.0, 35.0)) && !shown(&p, (65.0, 45.0)) && !shown(&p, (5.0, 5.0)));
    // A region whose scans run past its record keeps its handle, and selecting it leaves the clip.
    // So does one whose last scan ends without its second count, or with another number there.
    let cut = |bytes: usize| {
        let mut short = ell.clone();
        short.truncate(short.len() - bytes);
        let words = (short.len() / 2) as u32;
        short[..4].copy_from_slice(&words.to_le_bytes());
        short
    };
    let mut other = ell.clone();
    let end = other.len() - 2;
    other[end..].copy_from_slice(&4u16.to_le_bytes());
    for (region, what) in [(cut(6), "no values"), (cut(2), "no second count"), (other, "two counts")] {
        let brush = wrec(0x02FC, &cat(vec![h16(0), h32(0x0000_00FF), h16(0)]));
        let p = under(vec![region, brush, wrec(0x012C, &h16(0)), wrec(0x012D, &h16(1))]);
        assert_eq!(p.ignored_clips, 1, "{what}");
        assert_eq!(path_segs(&p.items[1]).1, Some([255, 0, 0, 255]), "the brush has the handle after the region: {what}");
        assert!(shown(&p, (50.0, 50.0)), "{what}");
    }
    // With a brush in slot 0, handle 0 is no region and brings the default clip back. The brush's
    // handle elsewhere leaves the clip.
    let brush = wrec(0x02FC, &cat(vec![h16(0), h32(0x0000_00FF), h16(0)]));
    let select = |i: i32| wrec(0x012C, &h16(i));
    let p = under(vec![brush.clone(), ell.clone(), select(1), select(0)]);
    assert!(p.ignored_clips == 0 && shown(&p, (50.0, 50.0)));
    let p = under(vec![brush.clone(), ell, brush, select(1), select(2)]);
    assert!(p.ignored_clips == 1 && shown(&p, (15.0, 5.0)) && !shown(&p, (50.0, 50.0)));
}

#[test]
fn an_offset_moves_the_clip_and_a_metaregion_bounds_later_clips() {
    let offset = erec(26, &cat(vec![e32(30), e32(50)]));
    for clip in [clip_path([0, 0, 20, 20], 5), vec![clip_region(&[[0, 0, 20, 20]], 5)]] {
        let mut recs = clip;
        recs.push(offset.clone());
        let p = drawn_under(recs);
        assert_eq!(p.skipped_records, 0);
        assert!(shown(&p, (40.0, 60.0)) && !shown(&p, (10.0, 10.0)));
    }
    // SETMETARGN: a clip that replaces the region cannot show more than the metaregion.
    for first in [clip_path(LEFT, 5), vec![clip_region(&[LEFT], 5)], vec![clip_region(&[[0, 0, 60, 30], [0, 30, 60, 60]], 5)]] {
        let mut recs = first;
        recs.extend([erec(28, &[]), clip_region(&[RIGHT], 5)]);
        let p = drawn_under(recs);
        assert_eq!(p.skipped_records, 0);
        for (at, a, b) in POINTS {
            assert_eq!(shown(&p, at), a && b, "{at:?}");
        }
    }
    // RESTOREDC brings the metaregion back with the rest.
    let p = drawn_under(vec![erec(33, &[]), clip_region(&[LEFT], 5), erec(28, &[]), erec(34, &e32(-1))]);
    assert!(shown(&p, (80.0, 80.0)));
    // The same region over and over is held once, and paths past the cap are merged.
    let halves = [clip_region(&[[0, 0, 60, 30], [0, 30, 60, 60]], 5), erec(28, &[])];
    let times = MAX_CLIP_PATHS * 2;
    let p = drawn_under(halves.iter().cycle().take(times * 2).cloned().collect());
    assert!(!p.truncated && p.ignored_clips == 0 && p.items.len() == 2);
    assert!(shown(&p, (20.0, 30.0)) && !shown(&p, (80.0, 30.0)));
    // A rectangle of the metaregion holds whatever paths past the cap cannot be merged: 32 L shapes
    // that overlap, then a region of two rectangles.
    let ell = |far: i32| -> Vec<Vec<u8>> {
        let lines = [(0, 90), (50, 90), (50, 50), (far, 50), (far, 0)].map(|(x, y)| erec(54, &cat(vec![e32(x), e32(y)])));
        let mut recs = vec![erec(59, &[]), erec(27, &cat(vec![e32(0), e32(0)]))];
        recs.extend(lines);
        recs.extend([erec(61, &[]), erec(60, &[]), erec(67, &h32(5)), erec(28, &[])]);
        recs
    };
    let mut recs = vec![clip_region(&[[0, 0, 100, 40]], 5), erec(28, &[])];
    recs.extend((0..MAX_CLIP_PATHS as i32).flat_map(|i| ell(60 + i)));
    recs.extend([clip_region(&[[0, 0, 20, 100], [30, 0, 100, 100]], 5), erec(28, &[])]);
    let p = drawn_under(recs);
    assert!(!p.truncated && shown(&p, (10.0, 20.0)) && !shown(&p, (10.0, 60.0)));
    if NO_CLIP_OPS {
        assert_eq!(p.ignored_clips, 1);
    }
    let holes = MAX_CLIP_PATHS as i32 + 8;
    let recs = (0..holes).flat_map(|i| [clip_path([i * 2, 0, i * 2 + 1, 100], 4), vec![erec(28, &[])]].concat());
    let p = drawn_under(recs.collect());
    assert!(!p.truncated && p.ignored_clips == 0 && p.items.len() == 2);
    for i in 0..holes {
        let x = i as f32 * 2.0;
        assert!(!shown(&p, (x + 0.5, 50.0)) && shown(&p, (x + 1.5, 50.0)), "hole {i}");
    }
}

/// A 2 x 2 one-bit mask: set at the top left and the bottom right.
fn mask_dib() -> (Vec<u8>, Vec<u8>) {
    let mut info = info_header(2, 2, 1, 8);
    info.extend([0, 0, 0, 0, 255, 255, 255, 0]);
    (info, vec![0x40, 0, 0, 0, 0x80, 0, 0, 0])
}

/// A record whose source bitmap is [`dib24_bottom_up`] when `source` is set, with [`mask_dib`] as its
/// mask. `at` holds the offsets of the source's bmi and bits pairs and of the mask's; the bitmaps
/// follow the `head` bytes.
fn masked(typ: u32, head: usize, at: [usize; 4], source: bool, fields: &[(usize, i32)]) -> Vec<u8> {
    let dib = dib24_bottom_up();
    let (info, bits) = dib.split_at(40);
    let (mask, mask_bits) = mask_dib();
    let mut all: Vec<(usize, u32)> = fields.iter().map(|(o, v)| (*o, *v as u32)).collect();
    let (mut end, mut blobs) = (head, Vec::new());
    for (o, blob) in at.into_iter().zip([info, bits, &mask, &mask_bits]) {
        if source || o >= at[2] {
            all.extend([(o, end as u32), (o + 4, blob.len() as u32)]);
            blobs.push((end, blob));
            end += blob.len();
        }
    }
    erec_at(typ, end, &all, &blobs)
}

/// MASKBLT of 2 x 2 source pixels into `size`, with the mask read from `x`.
pub(super) fn maskblt(size: [i32; 2], rops: u32, source: bool, x: i32) -> Vec<u8> {
    masked(78, 128, [84, 92, 112, 120], source, &[(32, size[0]), (36, size[1]), (40, rops as i32), (100, x)])
}

pub(super) fn pixels(item: &Item) -> (u32, u32, Vec<[u8; 4]>) {
    let Item::Bitmap { width, height, rgba, .. } = item else { panic!("expected a bitmap: {item:?}") };
    (*width, *height, rgba.as_chunks::<4>().0.to_vec())
}

pub(super) const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
pub(super) const BLUE: [u8; 4] = [0, 0, 255, 255];
pub(super) const WHITE: [u8; 4] = [255, 255, 255, 255];

fn one(recs: &[Vec<u8>]) -> Picture {
    let p = parse(&emf(recs, [0; 4], [0; 4])).unwrap();
    assert_eq!((p.items.len(), p.skipped_records, p.dropped_images, p.unplayed_raster_ops), (1, 0, 0, 0));
    p
}

/// A red brush in slot 1, selected.
pub(super) fn red_brush() -> [Vec<u8>; 2] {
    [erec(39, &cat(vec![h32(1), h32(0), h32(0xFF), h32(0)])), erec(37, &h32(1))]
}

#[test]
fn maskblt_draws_where_its_mask_is_set() {
    // SRCCOPY where the mask is set, and the destination (table AA) elsewhere.
    let copy = 0xAACC_0020;
    let p = one(&[maskblt([2, 2], copy, true, 0)]);
    let (w, h, px) = pixels(&p.items[0]);
    assert_eq!((w, h, px[0], px[1][3], px[2][3], px[3]), (2, 2, RED, 0, 0, GREEN));
    // The mask read from its second column.
    let p = one(&[maskblt([2, 2], copy, true, 1)]);
    let px = pixels(&p.items[0]).2;
    assert_eq!((px[0][3], px[1], px[2], px[3][3]), (0, WHITE, BLUE, 0));
    // PATCOPY through the mask needs no source. The mask repeats across the drawing.
    let mut recs = red_brush().to_vec();
    recs.push(maskblt([4, 3], 0xAAF0_0021, false, 0));
    let p = one(&recs);
    let (w, h, px) = pixels(&p.items[0]);
    assert_eq!((w, h), (4, 3));
    for (i, c) in px.iter().enumerate() {
        let set = (i % 4 + i / 4).is_multiple_of(2);
        assert_eq!(*c, if set { RED } else { [0; 4] }, "pixel {i}");
    }
    // A mask that cannot be read leaves the bitmap out.
    let mut bad = maskblt([2, 2], copy, true, 0);
    bad[116..120].copy_from_slice(&4u32.to_le_bytes());
    let p = parse(&emf(&[bad], [0; 4], [0; 4])).unwrap();
    assert_eq!((p.items.len(), p.dropped_images), (0, 1));
    // With the null brush selected there is nothing to fill with.
    let null = erec(37, &h32(0x8000_0005));
    let p = parse(&emf(&[null, maskblt([4, 3], 0xAAF0_0021, false, 0)], [0; 4], [0; 4])).unwrap();
    assert_eq!((p.items.len(), p.unplayed_raster_ops), (0, 1));
    // A drawing of more pixels than the limit gets fewer.
    let mut recs = red_brush().to_vec();
    recs.push(maskblt([4000, 4000], 0xAAF0_0021, false, 0));
    let (w, h, _) = pixels(&one(&recs).items[0]);
    assert_eq!((w, h), (2000, 2000));
}

#[test]
fn a_copy_from_a_device_context_counts_rows_from_the_top() {
    // One row of the bitmap: row 0 is red and white, row 1 is blue and green.
    let dib = dib24_bottom_up();
    let (info, bits) = dib.split_at(40);
    let row = |typ: u32, y: u32| {
        let rop = match typ {
            114 => 0x00FF_0000,
            116 => 0x0001_0203,
            78 => 0xCCCC_0020,
            _ => 0x00CC_0020,
        };
        let mut fields = vec![(32, 2), (36, 1), (40, rop), (48, y), (84, 128), (88, 40), (92, 168), (96, bits.len() as u32)];
        if typ != 78 {
            fields.extend([(100, 2), (104, 1)]);
        }
        let p = one(&[erec_at(typ, 128 + dib.len(), &fields, &[(128, info), (168, bits)])]);
        pixels(&p.items[0]).2
    };
    for typ in [76, 77, 78, 114, 116] {
        assert_eq!(row(typ, 0), [RED, WHITE], "record {typ}");
        assert_eq!(row(typ, 1), [BLUE, GREEN], "record {typ}");
    }
}

#[test]
fn a_clip_moved_back_and_forth_is_held_once() {
    budget::start(budget::MAX_WORK);
    let mut cv = Canvas::new();
    let row: Vec<[f64; 4]> = (0..100).map(|i| [f64::from(i) * 2.0, 0.0, f64::from(i) * 2.0 + 1.0, 1.0]).collect();
    cv.select_clip_rects(&row, 5);
    cv.offset_clip((30.0, 0.0));
    cv.offset_clip((-30.0, 0.0));
    let used = cv.used();
    assert!(used > 0, "a region of 100 rectangles is a clip path");
    for _ in 0..10 {
        cv.offset_clip((30.0, 0.0));
        cv.offset_clip((-30.0, 0.0));
    }
    assert_eq!(cv.used(), used);
}

#[test]
fn plgblt_places_the_corners_and_masks_the_source() {
    // The top edge of the source goes down the right side of a 10 x 20 box, the left edge along its top.
    let corners = [(24, 10), (28, 0), (32, 10), (36, 20), (40, 0), (44, 0), (56, 2), (60, 2)];
    let p = one(&[masked(79, 140, [96, 104, 124, 132], true, &corners)]);
    let px = pixels(&p.items[0]).2;
    assert_eq!((px[0], px[1][3], px[2][3], px[3]), (RED, 0, 0, GREEN));
    let Item::Bitmap { transform, .. } = &p.items[0] else { panic!("expected a bitmap") };
    for (got, want) in transform.iter().zip([0.0, 20.0, -10.0, 0.0, 10.0, 0.0]) {
        assert!((got - want).abs() < 1e-9, "{transform:?}");
    }
}

#[test]
fn transparentblt_leaves_its_color_out() {
    let dib = dib24_bottom_up();
    let (info, bits) = dib.split_at(40);
    let fields = [(32, 2), (36, 2), (40, 0x00FF_FFFF), (84, 108), (88, 40), (92, 148), (96, bits.len() as u32), (100, 2), (104, 2)];
    let p = one(&[erec_at(116, 108 + dib.len(), &fields, &[(108, info), (148, bits)])]);
    let px = pixels(&p.items[0]).2;
    assert_eq!((px[0], px[1][3], px[2], px[3]), (RED, 0, BLUE, GREEN));
}

#[test]
fn raster_operations_read_the_brush() {
    let brush = wrec(0x02FC, &cat(vec![h16(0), h32(0x0000_00FF), h16(0)]));
    let select = wrec(0x012D, &h16(0));
    // STRETCHDIB of the 2 x 2 bitmap over a red brush.
    let drawn = |rop: u32| {
        let blt = cat(vec![h32(rop), h16(0), h16(2), h16(2), h16(0), h16(0), h16(10), h16(20), h16(0), h16(0), dib24_bottom_up()]);
        let p = parse(&wmf(&[brush.clone(), select.clone(), wrec(0x0F43, &blt)], None)).unwrap();
        assert_eq!((p.items.len(), p.unplayed_raster_ops), (1, 0), "{rop:#x}");
        pixels(&p.items[0]).2
    };
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const CYAN: [u8; 4] = [0, 255, 255, 255];
    assert_eq!(drawn(0x00C0_00CA), [RED, RED, BLACK, BLACK], "MERGECOPY is the brush AND the source");
    assert_eq!(drawn(0x0033_0008), [CYAN, BLACK, [255, 255, 0, 255], [255, 0, 255, 255]], "NOTSRCCOPY");
    // Without a source: the brush inverted.
    let mut recs = red_brush().to_vec();
    let mut payload = vec![0u8; 92];
    payload[16..32].copy_from_slice(&cat(vec![e32(0), e32(0), e32(10), e32(10)]));
    payload[32..36].copy_from_slice(&0x000F_0001u32.to_le_bytes());
    recs.push(erec(76, &payload));
    assert_eq!(path_segs(&one(&recs).items[0]).1, Some(CYAN));
}

fn region_node([x, y, w, h]: [f32; 4]) -> Vec<u8> {
    cat(vec![h32(0x1000_0000), f32s(&[x, y, w, h])])
}

/// An EMF+ region object in slot 6: one node of `mode` over two others.
fn plus_region(mode: u32, a: Vec<u8>, b: Vec<u8>) -> Vec<u8> {
    prec(0x4008, 0x0400 | 6, &cat(vec![h32(0xDBC0_1002), h32(2), h32(mode), a, b]))
}

fn plus_fill(rect: [f32; 4]) -> Vec<u8> {
    prec(0x400A, 0x8000, &cat(vec![h32(0xFF00_0000), h32(1), f32s(&rect)]))
}

#[test]
fn emfplus_clips_combine_in_every_mode() {
    let clip = |mode: u16, [l, t, r, b]: [i32; 4]| prec(0x4032, mode << 8, &f32s(&[l as f32, t as f32, (r - l) as f32, (b - t) as f32]));
    let node = |[l, t, r, b]: [i32; 4]| region_node([l as f32, t as f32, (r - l) as f32, (b - t) as f32]);
    // GDI+ modes 1 to 5 as what they make of the clip and the new area.
    let want = |mode: u16, a: bool, b: bool| match mode {
        1 => a && b,
        2 => a || b,
        3 => a != b,
        4 => a && !b,
        _ => b && !a,
    };
    let whole = plus_fill([0.0, 0.0, 100.0, 100.0]);
    for mode in 1..=5u16 {
        let clips = vec![clip(0, LEFT), clip(mode, RIGHT)];
        let region = vec![plus_region(u32::from(mode), node(LEFT), node(RIGHT)), prec(0x4034, 6, &[])];
        for setup in [clips, region] {
            let mut recs = vec![whole.clone()];
            recs.extend(setup);
            recs.push(whole.clone());
            let p = plus_pic(recs);
            assert_eq!(p.ignored_clips, 0, "mode {mode}: the two rectangles make up one");
            for (at, a, b) in POINTS {
                assert_eq!(shown(&p, at), want(mode, a, b), "mode {mode} at {at:?}");
            }
        }
    }
    // A clip path that is not convex keeps its shape.
    let ell = f32s(&[0.0, 0.0, 60.0, 0.0, 60.0, 30.0, 30.0, 30.0, 30.0, 60.0, 0.0, 60.0]);
    let ell = cat(vec![h32(0xDBC0_1002), h32(6), h32(0), ell, vec![0, 1, 1, 1, 1, 0x81]]);
    let p = plus_pic(vec![whole.clone(), prec(0x4008, 0x0300 | 9, &ell), prec(0x4033, 9, &[]), whole.clone()]);
    assert!(shown(&p, (45.0, 15.0)) && shown(&p, (15.0, 45.0)) && !shown(&p, (45.0, 45.0)));
    // OffsetClip moves it.
    let offset = prec(0x4035, 0, &f32s(&[30.0, 30.0]));
    let p = plus_pic(vec![whole.clone(), prec(0x4008, 0x0300 | 9, &ell), prec(0x4033, 9, &[]), offset, whole]);
    assert!(shown(&p, (75.0, 45.0)) && !shown(&p, (75.0, 75.0)) && !shown(&p, (15.0, 15.0)));
}

#[test]
fn emfplus_fills_regions_of_any_shape() {
    let fill = prec(0x4013, 0x8000 | 6, &h32(0xFF30_A040));
    let ring = plus_region(4, region_node([0.0, 0.0, 60.0, 60.0]), region_node([20.0, 20.0, 20.0, 20.0]));
    let p = plus_pic(vec![plus_fill([0.0, 0.0, 100.0, 100.0]), ring, fill.clone()]);
    assert!(shown(&p, (10.0, 30.0)) && !shown(&p, (30.0, 30.0)) && !shown(&p, (80.0, 80.0)));
    // Two L shapes that meet, in a file whose header gives no frame: one is filled under a clip of
    // the other.
    let shape = |pts: &[f32], types: Vec<u8>| {
        let path = cat(vec![h32(0xDBC0_1002), h32(types.len() as u32), h32(0), f32s(pts), types]);
        cat(vec![h32(0x1000_0001), h32(path.len() as u32), path])
    };
    let ell = |pts: [f32; 12]| shape(&pts, vec![0, 1, 1, 1, 1, 0x81]);
    let upper = ell([0.0, 0.0, 60.0, 0.0, 60.0, 30.0, 30.0, 30.0, 30.0, 60.0, 0.0, 60.0]);
    let lower = ell([0.0, 0.0, 20.0, 0.0, 20.0, 10.0, 60.0, 10.0, 60.0, 60.0, 0.0, 60.0]);
    let cut = plus_region(4, upper.clone(), region_node([5.0, 5.0, 10.0, 10.0]));
    for (region, drawn) in [(plus_region(1, upper.clone(), lower), [true, false, false]), (cut, [false, true, false])] {
        let p = plus_pic(vec![plus_fill([0.0, 0.0, 100.0, 100.0]), region, fill.clone()]);
        assert_eq!([(10.0, 10.0), (45.0, 5.0), (45.0, 45.0)].map(|at| shown(&p, at)), drawn);
        assert!(shown(&p, (10.0, 45.0)) && p.ignored_clips == 0);
    }
    // The box the shapes have in common gives the picture its size, whichever comes first, however
    // small the box around the longer one is, and also when that is a rectangle or all is turned.
    let large = ell([0.0, 0.0, 9000.0, 0.0, 9000.0, 50.0, 50.0, 50.0, 50.0, 9000.0, 0.0, 9000.0]);
    let long = ell([0.0, 0.0, 9000.0, 0.0, 9000.0, 0.125, 50.0, 0.125, 50.0, 0.25, 0.0, 0.25]);
    let strip = region_node([0.0, 0.0, 9000.0, 0.25]);
    let quarter = prec(0x402F, 0, &f32s(&[90.0]));
    for (other, height, notched) in [(large, 60.0, false), (long, 0.25, true), (strip, 0.25, false)] {
        for region in [plus_region(1, other.clone(), upper.clone()), plus_region(1, upper.clone(), other)] {
            let p = plus_pic(vec![region.clone(), fill.clone()]);
            assert_eq!((p.items.len(), p.width, p.height, p.ignored_clips), (1, 60.0, height, 0));
            let (segs, _, _, even_odd) = path_segs(&p.items[0]);
            let drawn = [(40.0, 0.0625), (55.0, 0.1875)].map(|at| inside(segs, even_odd, at) && clipped_in(&p.items[0], at));
            assert_eq!(drawn, [true, !notched]);
            let p = plus_pic(vec![quarter.clone(), region, fill.clone()]);
            assert_eq!((p.items.len(), p.width, p.height), (1, height, 60.0));
        }
    }
    // A curved shape that reaches past that box keeps its curves.
    let bent = shape(&[0.0, 0.0, 9000.0, 0.0, 9000.0, 0.0625, 50.0, 0.0625, 50.0, 0.25, 0.0, 0.25], vec![0, 1, 1, 3, 3, 0x83]);
    let p = plus_pic(vec![plus_region(1, bent, upper.clone()), fill.clone()]);
    assert_eq!((p.items.len(), p.width, p.height, p.ignored_clips), (1, 60.0, 0.25, 0));
    let Item::Path { clips, .. } = &p.items[0] else { panic!("expected a path") };
    assert!(clips.iter().any(|c| c.segs.iter().any(|s| matches!(s, Seg::Cubic(..)))));
    // A polygon of many corners is cut to the box as well, and not left out.
    let corner = |i: u32| (f64::from(i) * std::f64::consts::TAU / 2000.0).sin_cos();
    let points: Vec<f32> = (0..2000).map(corner).flat_map(|(s, c)| [c as f32 * 9000.0, s as f32 * 9000.0]).collect();
    let round = shape(&points, [vec![0], vec![1; 1998], vec![0x81]].concat());
    let p = plus_pic(vec![plus_region(1, round, upper.clone()), fill.clone()]);
    assert_eq!((p.items.len(), p.width, p.height, p.ignored_clips), (1, 60.0, 60.0, 0));
    // So is a rectangle that stands for everywhere.
    let everywhere = region_node([-1.0e20, -1.0e20, 2.0e20, 2.0e20]);
    let p = plus_pic(vec![plus_region(1, everywhere, upper.clone()), fill.clone()]);
    assert_eq!((p.items.len(), p.width, p.height, p.ignored_clips), (1, 60.0, 60.0, 0));
    // A diamond turned upright is smaller than the turned box, and is filled itself.
    let diamond = ell([50.0, 0.0, 75.0, 25.0, 100.0, 50.0, 50.0, 100.0, 0.0, 50.0, 30.0, 30.0]);
    let notched = ell([1.0, 0.0, 101.0, 0.0, 101.0, 101.0, 60.0, 101.0, 55.0, 90.0, 1.0, 101.0]);
    let p = plus_pic(vec![prec(0x402F, 0, &f32s(&[45.0])), plus_region(1, diamond, notched), fill.clone()]);
    assert!(p.items.len() == 1 && p.width < 71.0 && p.height < 71.0, "{} by {}", p.width, p.height);
    // Two that lie apart have nothing in common, and leave the size of the picture as it was.
    let away = ell([500.0, 500.0, 560.0, 500.0, 560.0, 530.0, 530.0, 530.0, 530.0, 560.0, 500.0, 560.0]);
    let p = plus_pic(vec![plus_fill([0.0, 0.0, 100.0, 100.0]), plus_region(1, upper, away), fill.clone()]);
    assert_eq!((p.items.len(), p.width, p.height), (1, 100.0, 100.0));
    // Everything outside a rectangle is filled up to the picture frame.
    let outside = plus_region(4, h32(0x1000_0003), region_node([20.0, 20.0, 20.0, 20.0]));
    let recs = [plus_comment(&[plus_header(false), plus_fill([0.0, 0.0, 10.0, 10.0]), outside.clone(), fill.clone()])];
    // 100 x 50 device units.
    let p = parse(&emf(&recs, [0, 0, 99, 49], [0, 0, 2500, 1250])).unwrap();
    let k = p.width / 100.0;
    assert!(shown(&p, (90.0 * k, 40.0 * k)) && shown(&p, (5.0 * k, 45.0 * k)) && !shown(&p, (30.0 * k, 30.0 * k)));
    // Under as many clip paths as an item can have, the region is still not filled where it is not:
    // when it cannot be joined to them, the fill is left out and counted.
    let mut recs = vec![plus_header(false), plus_fill([0.0, 0.0, 10.0, 10.0])];
    for i in 0..MAX_CLIP_PATHS {
        let far = 90.0 + i as f32 * 0.25;
        let ell = f32s(&[0.0, 0.0, far, 0.0, far, 50.0, 50.0, 50.0, 50.0, 90.0, 0.0, 90.0]);
        let ell = cat(vec![h32(0xDBC0_1002), h32(6), h32(0), ell, vec![0, 1, 1, 1, 1, 0x81]]);
        recs.extend([prec(0x4008, 0x0300 | 9, &ell), prec(0x4033, 0x0100 | 9, &[])]);
    }
    recs.extend([outside, fill]);
    let p = parse(&emf(&[plus_comment(&recs)], [0, 0, 99, 99], [0, 0, 2540, 2540])).unwrap();
    let k = p.width / 100.0;
    assert!(!shown(&p, (30.0 * k, 30.0 * k)));
    if NO_CLIP_OPS {
        assert_eq!((p.items.len(), p.ignored_clips), (1, 1));
    }
}

#[test]
fn clip_paths_past_the_cap_are_merged() {
    // Holes side by side: their outlines do not overlap, so they merge without the feature too.
    let holes = MAX_CLIP_PATHS as i32 + 8;
    let recs: Vec<Vec<u8>> = (0..holes).flat_map(|i| clip_path([i * 2, 0, i * 2 + 1, 100], 4)).collect();
    let p = drawn_under(recs);
    assert!(!p.truncated && p.ignored_clips == 0);
    let Item::Path { clips, .. } = &p.items[1] else { panic!("expected a path") };
    assert!(clips.len() <= MAX_CLIP_PATHS, "{}", clips.len());
    for i in 0..holes {
        let x = i as f32 * 2.0;
        assert!(!shown(&p, (x + 0.5, 50.0)) && shown(&p, (x + 1.5, 50.0)), "hole {i}");
    }
}

#[test]
fn a_region_fill_keeps_its_holes_under_the_winding_rule() {
    // SETPOLYFILLMODE WINDING among the plain records of a file that plays both kinds.
    let hole = plus_region(3, region_node([0.0, 0.0, 60.0, 60.0]), region_node([20.0, 20.0, 20.0, 20.0]));
    let recs = [plus_header(false), plus_fill([0.0, 0.0, 100.0, 100.0]), hole, prec(0x4013, 0x8000 | 6, &h32(0xFF30_A040))];
    let p = parse(&emf(&[erec(19, &h32(2)), plus_comment(&recs)], [0; 4], [0; 4])).unwrap();
    assert!(shown(&p, (10.0, 30.0)) && !shown(&p, (30.0, 30.0)));
}

#[test]
fn a_nested_picture_keeps_its_own_clips() {
    let mut recs = vec![clip_region(&[[0, 0, 10, 4], [0, 6, 10, 10]], 5)];
    recs.extend(clip_path([0, 0, 5, 10], 1));
    recs.push(rect_at([0, 0, 10, 10]));
    let inner = emf(&recs, [0; 4], [0; 4]);
    let obj = cat(vec![h32(0xDBC0_1002), h32(2), h32(3), h32(inner.len() as u32), inner]);
    // Ten nested units go to 40 across and 20 down.
    let image = prec(0x4008, 0x0500 | 3, &obj);
    let p = plus_pic(vec![plus_fill([0.0, 0.0, 100.0, 100.0]), image.clone(), draw_image(3, [0.0, 0.0, 40.0, 20.0])]);
    assert!(shown(&p, (10.0, 4.0)) && shown(&p, (10.0, 16.0)));
    assert!(!shown(&p, (30.0, 4.0)), "outside the nested clip path");
    assert!(!shown(&p, (10.0, 10.0)), "between the nested region's rectangles");
    // The clip of the outer file holds as well.
    let outer = prec(0x4032, 0, &f32s(&[0.0, 0.0, 100.0, 8.0]));
    let p = plus_pic(vec![plus_fill([0.0, 0.0, 100.0, 100.0]), image, outer, draw_image(3, [0.0, 0.0, 40.0, 20.0])]);
    assert!(shown(&p, (10.0, 4.0)) && !shown(&p, (10.0, 16.0)) && !shown(&p, (30.0, 4.0)));
}

#[test]
fn a_clip_to_the_outside_is_placed_whatever_lies_far_away() {
    let mut recs = vec![rect_at([0, 0, 100, 100])];
    recs.extend(clip_path([20, 20, 40, 40], 4));
    recs.extend([rect_at([0, 0, 100, 100]), rect_at([4_000_000, 0, 4_000_010, 10])]);
    let p = parse(&emf(&recs, [0, 0, 99, 99], [0, 0, 2540, 2540])).unwrap();
    let placed = p.place(kurbo::Rect::new(0.0, 0.0, 100.0, 100.0), [0.0; 4]);
    assert_eq!(placed.len(), 2, "only the far item is left out");
    let crate::PlacedItem::Path { clips, .. } = &placed[1] else { panic!("expected a path") };
    assert_eq!(clips.len(), 1);
    // The hole and the ground around it, by the even-odd rule.
    use kurbo::Shape;
    let odd = |x: f64, y: f64| clips[0].path.winding(kurbo::Point::new(x, y)) % 2 != 0;
    assert!(clips[0].even_odd && odd(10.0, 10.0) && odd(90.0, 90.0) && !odd(30.0, 30.0));
    // SETWORLDTRANSFORM: an item past the range of the picture's numbers is left out alone.
    recs.pop();
    recs.extend([erec(35, &f32s(&[1.0e37, 0.0, 0.0, 1.0e37, 0.0, 0.0])), rect_at([0, 0, 100, 100])]);
    let p = parse(&emf(&recs, [0, 0, 99, 99], [0, 0, 2540, 2540])).unwrap();
    assert_eq!(p.items.len(), 2);
    let k = p.width / 100.0;
    let clipped = |x: f32, y: f32| clipped_in(&p.items[1], (x * k, y * k));
    assert!(clipped(10.0, 10.0) && !clipped(30.0, 30.0));
}

fn tile() -> RawTile {
    RawTile::new(8, 8, vec![255; 8 * 8 * 4], 1.0)
}

/// The color a picture shows at a point (picture units): that of the item's tile there.
pub(super) fn tile_at(t: &crate::Tile, (x, y): (f32, f32)) -> [u8; 4] {
    let cell = |v: f32, origin: f32, size: f32, n: u32| ((v - origin) / size).floor().rem_euclid(n as f32) as u32;
    let (i, j) = (cell(x, t.origin[0], t.cell[0], t.width), cell(y, t.origin[1], t.cell[1], t.height));
    let at = (j * t.width + i) as usize * 4;
    t.rgba[at..at + 4].try_into().unwrap()
}

#[test]
fn a_shaded_tile_starts_and_ends_with_the_shape() {
    // Black to white from edge to edge of a square that starts within a column of the tile.
    let (start, side) = (10.8, 128.0);
    let mut cv = Canvas::new();
    let square = crate::geom::rect(start, start, start + side, start + side);
    cv.shade_shape(&square, &|p| {
        let k = |v: f64| {
            assert!(v > start && v < start + side, "sampled inside the shape: {v}");
            ((v - start) / side * 255.0) as u8
        };
        [k(p.0), k(p.1), 0, 255]
    });
    let p = crate::build(cv.items, None);
    let t = pattern_of(&p.items[0]);
    // White is never next to black in the tile's image.
    assert!(close(t.origin[0], 0.0) && close(t.origin[1], 0.0), "{:?}", t.origin);
    let row: Vec<u8> = t.rgba.as_chunks::<4>().0[..t.width as usize].iter().map(|c| c[0]).collect();
    assert!(row.len() > 1 && row.is_sorted(), "{row:?}");
    let middle = tile_at(t, (64.0, 64.0));
    assert!(middle[0].abs_diff(127) < 3 && middle[1].abs_diff(127) < 3, "{middle:?}");
    for (at, dark) in [(0.05, true), (127.95, false)] {
        for px in [tile_at(t, (at, 64.0))[0], tile_at(t, (64.0, at))[1]] {
            assert!(if dark { px < 3 } else { px > 252 }, "{at}: {px}");
        }
    }
}

#[test]
fn a_nested_picture_carries_its_tiles_with_it() {
    // A brush of 2 x 2 pixels, each its own color, over ten units of a picture.
    let mut cv = Canvas::new();
    let px = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 0, 255]];
    cv.tile_shape(&crate::geom::rect(0.0, 0.0, 10.0, 10.0), RawTile::new(2, 2, px.concat(), 5.0));
    let pic = crate::build(cv.items, None);
    // Placed 40 across and 20 down at (3, 7), then mirrored both ways.
    for (m, corners) in [
        ([4.0, 0.0, 0.0, 2.0, 3.0, 7.0], [0, 1, 2, 3]),
        ([-4.0, 0.0, 0.0, 2.0, 43.0, 7.0], [1, 0, 3, 2]),
        ([4.0, 0.0, 0.0, -2.0, 3.0, 27.0], [2, 3, 0, 1]),
    ] {
        let raw = crate::emfplus::nested_tile(pattern_of(&pic.items[0]), m);
        assert_eq!(raw.cell, [20.0, 10.0]);
        let shape = Raw::Pattern {
            ops: crate::geom::rect(3.0, 7.0, 43.0, 27.0),
            even_odd: false,
            tile: Arc::new(raw),
            region: crate::canvas::RawClip::default(),
        };
        // The picture starts at the shape's corner.
        let p = crate::build(vec![shape], None);
        let t = pattern_of(&p.items[0]);
        let at = [(5.0, 5.0), (35.0, 5.0), (5.0, 15.0), (35.0, 15.0)].map(|p| tile_at(t, p));
        assert_eq!(at, corners.map(|c| px[c]), "{m:?}");
    }
    // Through a file: two rectangles with one hatch in a nested picture, drawn 40 across and 20 down.
    let brush = erec(39, &cat(vec![h32(1), h32(2), h32(0xFF), h32(4)]));
    let inner = emf(&[brush, erec(37, &h32(1)), erec(37, &h32(0x8000_0008)), rect_at([0, 0, 4, 10]), rect_at([6, 0, 10, 10])], [0; 4], [0; 4]);
    let alone = parse(&inner).unwrap();
    let obj = cat(vec![h32(0xDBC0_1002), h32(2), h32(3), h32(inner.len() as u32), inner]);
    let p = plus_pic(vec![plus_fill([0.0, 0.0, 100.0, 100.0]), prec(0x4008, 0x0500 | 3, &obj), draw_image(3, [30.0, 50.0, 40.0, 20.0])]);
    assert_eq!(p.items.len(), 3);
    let (own, t) = (pattern_of(&alone.items[0]), pattern_of(&p.items[1]));
    assert!(std::ptr::eq(t, pattern_of(&p.items[2])), "the two fills share the tile");
    let k = [40.0 / alone.width, 20.0 / alone.height];
    assert!(close(t.cell[0], own.cell[0] * k[0]) && close(t.cell[1], own.cell[1] * k[1]), "{:?} {:?}", t.cell, own.cell);
    assert!(close(t.origin[0], 30.0 + own.origin[0] * k[0]) && close(t.origin[1], 50.0 + own.origin[1] * k[1]), "{:?}", t.origin);
}

#[test]
fn a_gradient_turns_with_its_nested_picture_and_a_hatch_does_not() {
    // Black to red from left to right of a square ten units wide.
    let mut cv = Canvas::new();
    let square = crate::geom::rect(0.0, 0.0, 10.0, 10.0);
    cv.shade_shape(&square, &|p| [(p.0 * 25.0) as u8, 0, 0, 255]);
    // The hatch covers its square without repeating too.
    cv.tile_shape(&square, RawTile::new(2, 2, [[255; 4], [0; 4], [0; 4], [255; 4]].concat(), 10.0));
    let pic = crate::build(cv.items, None);
    let (gradient, hatch) = (pattern_of(&pic.items[0]), pattern_of(&pic.items[1]));
    // A quarter turn puts the left edge at the top; a half turn, with a sine that is not quite
    // zero, puts it on the right.
    let quarter = [0.0, 1.0, -1.0, 0.0, 10.0, 0.0];
    let half = [-1.0, 1.0e-7, -1.0e-7, -1.0, 10.0, 10.0];
    for (m, dark, bright) in [(quarter, (5.0, 0.2), (5.0, 9.8)), (half, (9.8, 5.0), (0.2, 5.0))] {
        let shade = crate::emfplus::nested_shade(gradient, m).expect("a gradient turns");
        assert!(shade(dark)[0] < 10 && shade(bright)[0] > 235, "{m:?}: {:?} {:?}", shade(dark), shade(bright));
        // Past an edge its color goes on.
        let past = |(x, y): (f64, f64)| (5.0 + (x - 5.0) * 2.0, 5.0 + (y - 5.0) * 2.0);
        assert!(shade(past(dark))[0] < 10 && shade(past(bright))[0] > 235, "{m:?}");
        assert!(crate::emfplus::nested_shade(hatch, m).is_none());
    }
    // A square of 1600 cells has 40 along each side and a spare one; a thin bar keeps the most
    // along its length.
    let mut cv = Canvas::new();
    let (large, bar) = (crate::geom::rect(0.0, 0.0, 100.0, 100.0), crate::geom::rect(0.0, 0.0, 1.0, 100.0));
    cv.shade_device(large.clone(), false, Default::default(), 1600, &|_| [1; 4]);
    cv.shade_device(bar, false, Default::default(), 1600, &|_| [1; 4]);
    // An empty clip keeps nothing, so nothing is sampled.
    cv.intersect_clip_rect([0.0, 0.0, 1.0, 1.0]);
    cv.exclude_clip_rect([0.0, 0.0, 1.0, 1.0]);
    cv.shade_device(large, false, Default::default(), 1600, &|_| panic!("sampled under an empty clip"));
    let [Raw::Pattern { tile, .. }, Raw::Pattern { tile: thin, .. }] = &cv.items[..] else { panic!("two fills") };
    assert_eq!((tile.w, tile.h, tile.sampled), (41, 41, true));
    assert_eq!((thin.h, thin.sampled), (129, true));
    // Through a file: the world turned a quarter around a nested gradient.
    let brush =
        cat(vec![h32(0xDBC0_1002), h32(4), h32(0), h32(0), f32s(&[0.0, 0.0, 100.0, 100.0]), h32(0xFF00_0000), h32(0xFFFF_0000), h32(0), h32(0)]);
    let fill = prec(0x400A, 0, &cat(vec![h32(5), h32(1), f32s(&[0.0, 0.0, 100.0, 100.0])]));
    let inner = emf(&[plus_comment(&[plus_header(false), prec(0x4008, 0x0100 | 5, &brush), fill])], [0; 4], [0; 4]);
    let obj = cat(vec![h32(0xDBC0_1002), h32(2), h32(3), h32(inner.len() as u32), inner]);
    let world = prec(0x402A, 0, &f32s(&[0.0, 1.0, -1.0, 0.0, 100.0, 0.0]));
    let p = plus_pic(vec![prec(0x4008, 0x0500 | 3, &obj), world, draw_image(3, [0.0, 0.0, 100.0, 100.0])]);
    assert_eq!(p.items.len(), 1);
    let t = pattern_of(&p.items[0]);
    assert!(tile_at(t, (50.0, 1.0))[0] < 10 && tile_at(t, (50.0, 99.0))[0] > 245, "the gradient runs down");
}

#[test]
fn brush_tiles_are_shared_and_held_to_the_work_and_byte_budgets() {
    let square = crate::geom::rect(0.0, 0.0, 10.0, 10.0);
    budget::start(100);
    let mut cv = Canvas::new();
    cv.tile_shape(&square, tile());
    assert_eq!((cv.items.len(), cv.full()), (1, false));
    // 36 steps are left of 100: the second tile of 64 pixels is not made.
    cv.tile_shape(&square, tile());
    assert_eq!((cv.items.len(), cv.full()), (1, true));
    budget::start(budget::MAX_WORK);
    let mut cv = Canvas::new();
    cv.hold(MAX_BYTES - 200);
    cv.tile_shape(&square, tile());
    assert_eq!((cv.items.len(), cv.full()), (0, true), "256 bytes of pixels do not fit");
    // Two fills with the same hatch hold one tile.
    let brush = erec(39, &cat(vec![h32(1), h32(2), h32(0xFF), h32(4)]));
    let recs = [brush, erec(37, &h32(1)), erec(37, &h32(0x8000_0008)), rect_at([0, 0, 10, 10]), rect_at([20, 0, 30, 10])];
    let p = parse(&emf(&recs, [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 2);
    assert!(std::ptr::eq(pattern_of(&p.items[0]), pattern_of(&p.items[1])));
}

#[test]
fn regions_and_raster_operations_are_held_to_the_budgets() {
    // Selecting one region over and over costs its rectangles each time: 32 steps each.
    let rects: Vec<[f64; 4]> = (0..8).map(|i| [f64::from(i) * 2.0, 0.0, f64::from(i) * 2.0 + 1.0, 1.0]).collect();
    budget::start(300);
    let mut cv = Canvas::new();
    cv.select_clip_rects(&rects, 5);
    assert!(!cv.full());
    cv.select_clip_rects(&rects, 5);
    assert!(cv.full());
    // A region object is charged for its rectangles.
    let mut cv = Canvas::new();
    cv.hold(MAX_BYTES - 8 * 32);
    cv.add_object(None, Obj::Region(Some(std::sync::Arc::new(rects.clone()))));
    assert!(!cv.full());
    cv.add_object(None, Obj::Region(Some(std::sync::Arc::new(rects))));
    assert!(cv.full());
    // A raster operation is worked out for every pixel of its bitmap.
    let img = || Rgba { w: 2, h: 2, px: vec![255; 16] };
    for (steps, items) in [(4, 1), (3, 0)] {
        budget::start(steps);
        let mut cv = Canvas::new();
        cv.bitmap_rop([0.0, 0.0, 2.0, 2.0], img(), 0x0033_0008);
        assert_eq!((cv.items.len(), cv.full(), cv.dropped_images), (items, items == 0, u32::from(items == 0)), "{steps} steps");
    }
    // Clips that take turns are held, and charged, once each.
    budget::start(budget::MAX_WORK);
    let mut cv = Canvas::new();
    let row = |y: f64| -> Vec<[f64; 4]> { (0..100).map(|i| [f64::from(i) * 2.0, y, f64::from(i) * 2.0 + 1.0, y + 1.0]).collect() };
    let regions = [row(0.0), row(5.0)];
    for r in &regions {
        cv.select_clip_rects(r, 5);
    }
    let used = cv.used();
    assert!(used > 0, "a region of 100 rectangles is a clip path");
    for r in regions.iter().cycle().take(10) {
        cv.select_clip_rects(r, 5);
    }
    assert_eq!(cv.used(), used);
    // An allowance is no more than what is left, and what it uses is taken from the total.
    budget::start(10);
    assert_eq!(budget::within(100, std::mem::take), 10);
    assert!(!budget::spend(1));
    // A parse starts with the whole budget again.
    let p = parse(&emf(&[maskblt([2, 2], 0xAACC_0020, true, 0)], [0; 4], [0; 4])).unwrap();
    assert_eq!(p.items.len(), 1);
}

#[test]
fn truncated_and_mutated_clips_and_masks_never_panic() {
    let mut recs = red_brush().to_vec();
    recs.extend(clip_path(LEFT, 5));
    for mode in 2..=4 {
        recs.extend(clip_path(RIGHT, mode));
        recs.push(clip_region(&[LEFT, [70, 70, 80, 80]], mode));
        recs.push(rect_at([0, 0, 90, 90]));
    }
    recs.extend([
        clip_region(&[LEFT], 5),
        erec(26, &cat(vec![e32(3), e32(5)])),
        rect_at([0, 0, 100, 100]),
        maskblt([2, 2], 0xAAC0_00CA, true, 1),
        masked(79, 140, [96, 104, 124, 132], true, &[(24, 10), (32, 10), (36, 20), (56, 2), (60, 2)]),
        erec(28, &[]),
        rect_at([0, 0, 50, 50]),
    ]);
    let efile = emf(&recs, [0, 0, 100, 100], [0, 0, 2540, 2540]);
    let ell = wmf_region(&[(0, 10, &[0, 20]), (10, 20, &[0, 10])]);
    let whole = wrec(0x041B, &cat(vec![h16(100), h16(100), h16(0), h16(0)]));
    let wfile = wmf(&[ell, wrec(0x012C, &h16(0)), wrec(0x0220, &cat(vec![h16(1), h16(2)])), whole], None);
    assert!(!parse(&efile).unwrap().items.is_empty() && !parse(&wfile).unwrap().items.is_empty());
    for file in [&efile, &wfile] {
        for n in 0..=file.len() {
            let _ = parse(&file[..n]);
        }
        for at in 0..file.len() {
            for v in [0x00, 0x7F, 0xFF] {
                let mut bad = file.clone();
                bad[at] = v;
                let _ = parse(&bad);
            }
        }
    }
}

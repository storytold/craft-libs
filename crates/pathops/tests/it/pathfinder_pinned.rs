//! The exact output of every Pathfinder operation, pinned so that work on the windings and the
//! coverage tests can't change it: overlapping ellipses, rectangles and stars (even-odd and
//! non-zero, repeated keys for Merge) at a few counts. The filled regions of Unite, Minus Front,
//! Minus Back, Intersect and Exclude on the same inputs are also checked point by point against the
//! inputs' own coverage, so the pins do not rest on the sweep that computed them alone.

use craft_geom::{FillRule, PathData, Point, Rect, SubPath, shapes};
use craft_pathops::{PathfinderOp, Shape, pathfinder};
use kurbo::{BezPath, Shape as _};

fn shapes_of(n: usize, seed: u64) -> Vec<Shape> {
    let mut r = seed | 1;
    let mut next = || {
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        (r % 1_000_000) as f64 / 1_000_000.0
    };
    (0..n)
        .map(|i| {
            let (x, y, s) = (next() * 200.0, next() * 150.0, 15.0 + next() * 40.0);
            let path = match i % 3 {
                0 => shapes::ellipse(Rect::from_center_size(Point::new(x, y), (2.0 * s, 1.4 * s))),
                1 => shapes::rectangle(Rect::new(x, y, x + 1.5 * s, y + s)),
                _ => star(Point::new(x, y), s, s / 2.0),
            };
            let rule = if i % 4 == 3 { FillRule::EvenOdd } else { FillRule::NonZero };
            Shape::new(path, rule, (i % 5) as u64)
        })
        .collect()
}

/// Builds a star as `shapes::star(center, r1, r2, 5, 0.3)` does, with the cosines and sines read
/// from `STAR_UNIT_VECTORS`.
fn star(center: Point, r1: f64, r2: f64) -> PathData {
    let pts: Vec<Point> = STAR_UNIT_VECTORS
        .iter()
        .enumerate()
        .map(|(i, &(cos, sin))| {
            let r = if i % 2 == 0 { r1 } else { r2 };
            Point::new(center.x + r * f64::from_bits(cos), center.y + r * f64::from_bits(sin))
        })
        .collect();
    PathData::single(SubPath::polyline(&pts, true))
}

/// Each row holds the correctly rounded cosine and sine, as bits, of one of the 10 angles that
/// `shapes::star` computes for 5 points and a rotation of 0.3°. A platform's libm can differ from
/// them in the last bit.
const STAR_UNIT_VECTORS: [(u64, u64); 10] = [
    (0x3f75_724e_56b4_2a6c, 0xbfef_ffe3_40b4_d4f6),
    (0x3fe2_f1c5_9f37_cbf7, 0xbfe9_ca2a_1be5_b900),
    (0x3fee_7c33_ee44_9408, 0xbfd3_7547_1564_f9f7),
    (0x3fee_61b1_8a0e_c1cb, 0x3fd4_1873_d064_86bd),
    (0x3fe2_ac5e_9e54_9166, 0x3fe9_fc96_97b3_dc51),
    (0xbf75_724e_56b4_29df, 0x3fef_ffe3_40b4_d4f6),
    (0xbfe2_f1c5_9f37_cbf5, 0x3fe9_ca2a_1be5_b901),
    (0xbfee_7c33_ee44_9407, 0x3fd3_7547_1564_f9fd),
    (0xbfee_61b1_8a0e_c1cc, 0xbfd4_1873_d064_86b7),
    (0xbfe2_ac5e_9e54_9169, 0xbfe9_fc96_97b3_dc4f),
];

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

#[test]
fn every_pathfinder_operation_is_pinned() {
    use PathfinderOp::*;
    let ops = [Unite, MinusFront, MinusBack, Intersect, Exclude, Divide, Trim, Merge, Crop, Outline];
    let mut got = vec![];
    for (n, seed) in [(2, 3), (5, 7), (12, 11), (30, 13)] {
        let input = shapes_of(n, seed);
        for op in ops {
            let out = pathfinder(op, &input);
            let text: String = out.iter().map(|s| format!("{}|{:?}|{:?};", s.key, s.rule, s.path)).collect();
            got.push(fnv(&text));
        }
    }
    assert_eq!(got.len(), PINNED.len());
    assert_eq!(got, PINNED);
}

/// Whether an operation's output covers a point, from which inputs cover it.
type CoverRule = fn(&[bool]) -> bool;

/// Shapes as kurbo paths with their fill rules.
type Filled = Vec<(BezPath, FillRule)>;

fn inside(path: &BezPath, rule: FillRule, p: kurbo::Point) -> bool {
    let w = path.winding(p);
    match rule {
        FillRule::NonZero => w != 0,
        FillRule::EvenOdd => w % 2 != 0,
    }
}

#[test]
fn the_pinned_inputs_fill_what_their_coverage_says() {
    use PathfinderOp::*;
    // Which inputs cover a point decides whether each operation's output covers it.
    let rules: [(PathfinderOp, CoverRule); 5] = [
        (Unite, |m| m.iter().any(|&c| c)),
        (MinusFront, |m| m[0] && !m[1..].iter().any(|&c| c)),
        (MinusBack, |m| m[m.len() - 1] && !m[..m.len() - 1].iter().any(|&c| c)),
        (Intersect, |m| m.iter().all(|&c| c)),
        (Exclude, |m| m.iter().filter(|&&c| c).count() % 2 == 1),
    ];
    for (n, seed) in [(2, 3), (5, 7), (12, 11), (30, 13)] {
        let input = shapes_of(n, seed);
        let paths: Filled = input.iter().map(|s| (s.path.to_bezpath(), s.rule)).collect();
        let cover = |p: kurbo::Point| paths.iter().map(|(b, r)| inside(b, *r, p)).collect::<Vec<bool>>();
        let outputs: Vec<(PathfinderOp, CoverRule, Filled)> =
            rules.iter().map(|&(op, rule)| (op, rule, pathfinder(op, &input).iter().map(|s| (s.path.to_bezpath(), s.rule)).collect())).collect();
        let (mut checked, mut filled) = (0, 0);
        // A grid whose pitch shares no factor with the inputs' coordinates; points within 0.25 pt
        // of an input edge are skipped, since the output's edge may sit there within the precision.
        for i in 0..200 {
            for j in 0..160 {
                let p = kurbo::Point::new(-60.0 + f64::from(i) * 1.37, -60.0 + f64::from(j) * 1.37);
                let m = cover(p);
                let near_edge = [(0.25, 0.25), (-0.25, 0.25), (0.25, -0.25), (-0.25, -0.25)]
                    .iter()
                    .any(|&(dx, dy)| cover(kurbo::Point::new(p.x + dx, p.y + dy)) != m);
                if near_edge {
                    continue;
                }
                checked += 1;
                for (op, rule, out) in &outputs {
                    let got = out.iter().any(|(b, r)| inside(b, *r, p));
                    assert_eq!(got, rule(&m), "{op:?} n={n} at {p:?}, covered by {m:?}");
                    filled += usize::from(got);
                }
            }
        }
        assert!(checked > 10_000 && filled > 1_000, "n={n}: {checked} points, {filled} filled");
    }
}

/// Computed with the points the sweep puts at one crossing welded into one (vectorcraft#14836):
/// every output keeps its shapes and subpaths and has at most as many anchors as with the earlier
/// pins, and its area and length agree with them to 1e-6 relative.
const PINNED: [u64; 40] = [
    0x0d5d_a1a2_7448_c2c4,
    0x9136_1c15_1b97_0869,
    0xe7b6_dfcc_7d22_84b0,
    0xe65f_7d83_0896_6cb0,
    0xc656_bf1c_ed9b_7f07,
    0x9bd7_c3f9_b2ba_52bb,
    0x37ce_a0ab_b598_31e0,
    0x37ce_a0ab_b598_31e0,
    0x5959_96b9_2bf6_4d87,
    0xc194_6236_14c2_0591,
    0xb633_97b1_90e6_a7f8,
    0x7e0d_7d21_f53b_2ab0,
    0x1a11_084e_721e_ac3b,
    0xcbf2_9ce4_8422_2325,
    0x7698_822a_a0c8_cfa8,
    0xe591_1cf9_d599_a136,
    0x0ce1_4249_6ef9_f57a,
    0x0ce1_4249_6ef9_f57a,
    0xcbf2_9ce4_8422_2325,
    0x2c80_b697_1843_0971,
    0xc280_fb3f_ba7f_1e67,
    0xcc2d_7af8_e01f_e960,
    0x7ae8_f361_f463_3cd7,
    0xcbf2_9ce4_8422_2325,
    0xd944_ec6a_3c5e_15c1,
    0x02f6_91f5_17a2_f841,
    0x95ea_5bda_2390_1ee3,
    0x43d3_e319_5ac0_6765,
    0xf798_f27c_6373_8e68,
    0x597f_2517_c677_5429,
    0xecda_d5bb_8675_b2fe,
    0xcbf2_9ce4_8422_2325,
    0xeb6a_6614_cea5_a508,
    0xcbf2_9ce4_8422_2325,
    0x41b8_6fc7_1da6_980a,
    0xd480_d026_f2b6_1851,
    0xbe5c_d030_b6e7_b487,
    0x2403_2048_761d_96cc,
    0x59dc_9268_a73f_e92e,
    0x5454_509c_877a_852b,
];

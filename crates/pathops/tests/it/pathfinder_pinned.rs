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

/// Computed with the points on straight input edges exactly on those edges: every output has the
/// shapes, subpaths and anchor counts of the earlier pins, no anchor or handle is more than 2e-6
/// from its place in them, and areas and lengths agree to 2e-5.
const PINNED: [u64; 40] = [
    0x6ca4_7a41_04c6_0c09,
    0xa421_0d0f_3bf4_5c1a,
    0x2010_920d_dacd_0bad,
    0xc788_2cb9_c16a_079d,
    0x60f9_b685_4134_52bd,
    0x0be1_d3f8_f8d0_6994,
    0x6e18_4fbc_4f55_17a1,
    0x6e18_4fbc_4f55_17a1,
    0x1667_a99d_9ccb_a8b6,
    0xbc7b_4a94_e090_2ff1,
    0x7e45_38ac_52ff_cc88,
    0x3e8d_97f2_9d62_f71b,
    0x1a11_084e_721e_ac3b,
    0xcbf2_9ce4_8422_2325,
    0x1ef0_b9a1_3cc8_4898,
    0x84c9_6d21_224f_3d84,
    0x1619_be1d_1eef_8cb0,
    0x1619_be1d_1eef_8cb0,
    0xcbf2_9ce4_8422_2325,
    // Outline of five shapes: the curves that nothing cuts keep the handles of the input.
    0xcddc_d8f5_98fa_6c54,
    0x8b46_1ae2_957c_43ea,
    0x7393_c6e2_10bd_9ec3,
    0xd99a_da3b_3dcb_dc51,
    0xcbf2_9ce4_8422_2325,
    0x3e76_a63e_4016_47e4,
    0x6fe1_6536_a246_b334,
    0xd8c6_0a95_822f_a0bb,
    0xd18f_ddf3_8605_69eb,
    0x5c1e_454a_869f_7c06,
    0xda6e_86fa_b65f_a818,
    0x30a2_c192_e103_159d,
    0xcbf2_9ce4_8422_2325,
    0xeb6a_6614_cea5_a508,
    0xcbf2_9ce4_8422_2325,
    0xbee0_545a_3303_59a8,
    0x1c9a_5aa5_42ac_f381,
    0xb9a5_dff1_dbf8_be48,
    0x3e1a_be46_3d13_8995,
    0xf327_ac26_1542_7122,
    0x7b95_ba82_4416_fc8b,
];

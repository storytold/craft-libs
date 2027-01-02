//! Minimal failures found by the property suites (`props.rs`, `prop_pathops.rs`), kept as
//! deterministic tests.

use craft_geom::{Anchor, FillRule, PathData, SubPath, shapes, signed_area};
use craft_pathops::*;
use kurbo::{BezPath, Rect, Shape as _};

const NZ: FillRule = FillRule::NonZero;

/// A closed path from `[x, y, in_x, in_y, out_x, out_y]` anchors.
fn curved(anchors: &[[f64; 6]]) -> PathData {
    let a = |v: &[f64; 6]| Anchor::with_handles((v[0], v[1]).into(), (v[2], v[3]).into(), (v[4], v[5]).into());
    PathData::single(SubPath::new(anchors.iter().map(a).collect(), true))
}

#[test]
fn intersection_keeps_a_loop_drawn_with_one_cubic() {
    let curve = BezPath::from_svg("M0 0 C1 0 0 1 0 0 Z").unwrap();
    let input = PathData::from_bezpath(&curve);
    let outer = poly(&[(-1.0, -1.0), (2.0, -1.0), (2.0, 2.0), (-1.0, 2.0)]);
    let kept = try_boolean(&input, NZ, &outer, NZ, BoolOp::Intersect, DEFAULT_PRECISION).unwrap();
    assert_eq!(kept.subpaths.len(), 1);
    assert!(kept.subpaths[0].closed);
    assert!(close(area(&kept, NZ), signed_area(&curve).abs(), 1e-9));
}

#[test]
fn checked_boolean_rejects_winding_beyond_the_validation_limit() {
    let square = poly(&[(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)]);
    let inner = poly(&[(0.5, 0.5), (1.5, 0.5), (1.5, 1.5), (0.5, 1.5)]);
    let verified = try_boolean_checked(&square, NZ, &inner, NZ, BoolOp::Intersect, DEFAULT_PRECISION).unwrap();
    assert!(close(area(&verified, NZ), area(&inner, NZ), 1e-6));
    let empty = try_boolean_checked(&square, NZ, &PathData::default(), NZ, BoolOp::Intersect, DEFAULT_PRECISION).unwrap();
    assert!(empty.subpaths.is_empty());
    // Nine identical contours have winding nine, beyond the validator's eight-level budget.
    let repeated = PathData::new(vec![square.subpaths[0].clone(); 9]);
    let usual = try_boolean(&repeated, NZ, &inner, NZ, BoolOp::Intersect, DEFAULT_PRECISION).unwrap();
    assert!(close(area(&usual, NZ), 1.0, 1e-6));
    let strict = try_boolean_checked(&repeated, NZ, &inner, NZ, BoolOp::Intersect, DEFAULT_PRECISION);
    assert_eq!(strict.unwrap_err(), PathOpsError::Degenerate);
}

#[test]
fn checked_boolean_refuses_a_lost_sliver_beside_a_retained_region() {
    let mut left = poly(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
    left.subpaths.extend(poly(&[(30.0, 0.0), (40.0, 0.0), (40.0, 10.0), (30.0, 10.0)]).subpaths);
    let mut right = poly(&[(9.99609375, 0.0), (20.0, 0.0), (20.0, 10.0), (9.99609375, 10.0)]);
    right.subpaths.extend(poly(&[(35.0, 0.0), (45.0, 0.0), (45.0, 10.0), (35.0, 10.0)]).subpaths);
    let usual = try_boolean(&left, NZ, &right, NZ, BoolOp::Intersect, DEFAULT_PRECISION).unwrap();
    assert!(!usual.subpaths.is_empty());
    let strict = try_boolean_checked(&left, NZ, &right, NZ, BoolOp::Intersect, DEFAULT_PRECISION);
    assert_eq!(strict.unwrap_err(), PathOpsError::Degenerate);
}

/// The closest two anchors of `paths` lie to each other, not counting those on one point but for
/// rounding.
fn closest_anchors(paths: &[&PathData]) -> f64 {
    let at: Vec<kurbo::Point> = paths.iter().flat_map(|p| &p.subpaths).flat_map(|sp| &sp.anchors).map(|a| a.p).collect();
    let pairs = at.iter().enumerate().flat_map(|(i, p)| at.iter().skip(i + 1).map(move |q| p.distance(*q)));
    pairs.filter(|&d| d > 1e-9).fold(f64::INFINITY, f64::min)
}

/// Random numbers between two bounds, the same ones on every run.
fn numbers() -> impl FnMut(f64, f64) -> f64 {
    let mut r = 0x5eed_9a7f_1234_u64;
    move |lo, hi| {
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        lo + (hi - lo) * (r % 1_000_000) as f64 / 1e6
    }
}

/// Two circles that cross, at random places and sizes.
fn crossing_circles(count: usize) -> Vec<[Shape; 2]> {
    let mut next = numbers();
    let mut circle = |key| {
        let (radius, center) = (next(10.0, 60.0), (next(0.0, 80.0), next(0.0, 80.0)));
        (radius, kurbo::Point::from(center), key)
    };
    std::iter::repeat_with(|| [circle(0), circle(1)])
        .filter(|[(r, p, _), (s, q, _)]| ((r - s).abs() + 1.0..r + s - 1.0).contains(&p.distance(*q)))
        .map(|pair| pair.map(|(r, p, key)| Shape::new(shapes::ellipse(Rect::from_center_size(p, (2.0 * r, 2.0 * r))), NZ, key)))
        .take(count)
        .collect()
}

/// vectorcraft#14836: a circle and a rectangle whose left edge runs through the circle's center.
/// The half circle that is left has one anchor at the top, not two on one spot.
#[test]
fn paths_that_cross_at_an_anchor_leave_one_anchor_there() {
    let circle = shapes::ellipse(Rect::new(50.0, 50.0, 150.0, 150.0));
    let rectangle = shapes::rectangle(Rect::new(100.0, 30.0, 180.0, 170.0));
    let stack = [Shape::new(circle.clone(), NZ, 0), Shape::new(rectangle.clone(), NZ, 1)];
    let half = boolean(&circle, NZ, &rectangle, NZ, BoolOp::Difference);
    assert_eq!(half.anchor_count(), 3, "{half:?}");
    assert!(half.subpaths[0].anchors.iter().any(|a| a.p == kurbo::Point::new(100.0, 50.0)), "{half:?}");
    assert!(close(area(&half, NZ), area(&circle, NZ) / 2.0, 1e-6));
    use PathfinderOp::{Divide, Exclude, Merge, MinusFront, Trim};
    let (left, right) = (area(&half, NZ), area(&rectangle, NZ));
    for (op, want) in [(MinusFront, left), (Exclude, right), (Divide, left + right), (Trim, left + right), (Merge, left + right)] {
        let out = pathfinder(op, &stack);
        let closest = closest_anchors(&out.iter().map(|s| &s.path).collect::<Vec<_>>());
        assert!(closest > 1.0, "{op:?}: two anchors {closest} pt apart");
        let covered: f64 = out.iter().map(|s| area(&s.path, s.rule)).sum();
        assert!(close(covered, want, 1e-6), "{op:?} covers {covered}, want {want}");
    }
}

/// vectorcraft#14836: what is left of the circle and of the rectangle when the Shape Builder erases
/// the area both cover has one anchor at each crossing, whichever map its faces come from.
#[test]
fn what_an_erase_leaves_of_two_paths_has_one_anchor_at_each_crossing() {
    let circle = shapes::ellipse(Rect::new(50.0, 50.0, 150.0, 150.0));
    let rectangle = shapes::rectangle(Rect::new(100.0, 30.0, 180.0, 170.0));
    let stack = [Shape::new(circle.clone(), NZ, 0), Shape::new(rectangle.clone(), NZ, 1)];
    let half = area(&circle, NZ) / 2.0;
    for (map, faces) in [("the planar map", shape_builder(&stack, true).regions), ("the arrangement", regions(&stack))] {
        let both: Vec<&Region> = faces.iter().filter(|r| r.sources == [0, 1]).collect();
        assert_eq!(both.len(), 1, "{map}: {faces:?}");
        for (shape, anchors, want) in [(0, 3, half), (1, 7, area(&rectangle, NZ) - half)] {
            let kept: Vec<&Region> = faces.iter().filter(|r| r.sources == [shape]).collect();
            let left = FaceMerger::new(&stack).merge_rest(shape, &kept, &both);
            assert_eq!(left.anchor_count(), anchors, "{map}, input {shape}: {left:?}\nfrom {kept:?}");
            assert!(close(area(&left, NZ), want, 1e-6), "{map}, input {shape}: {left:?}");
        }
    }
}

/// A cut that takes 0.5 pt off the rounded bottom of a shape stays a cut 100,000 pt from the origin,
/// where the allowance for rounding is wider than that. The cut's line runs on from the curve almost
/// smoothly.
#[test]
fn a_shallow_cut_far_from_the_origin_is_kept() {
    let (left, right, reach) = (99_000.0, 101_000.0, 2000.0 / 3.0);
    let depth = -50.0 / 3.0;
    let bowl = curved(&[[left, 50.0, left, 50.0, left + reach, depth], [right, 50.0, right - reach, depth, right, 50.0]]);
    let cutter = shapes::rectangle(Rect::new(left, -10.0, right, 0.5));
    let cut = boolean(&bowl, NZ, &cutter, NZ, BoolOp::Difference);
    let bounds = cut.to_bezpath().bounding_box();
    assert!((bounds.y0 - 0.5).abs() < 0.01, "{bounds:?}: {cut:?}");
    assert_eq!(cut.anchor_count(), 4, "{cut:?}");
}

/// vectorcraft#14836: circles that cross anywhere leave one anchor at each crossing, in the same
/// place in every face, so no gap opens between the faces.
#[test]
fn crossing_circles_leave_one_anchor_at_each_crossing() {
    for pair in crossing_circles(150) {
        let [a, b] = &pair;
        let faces = pathfinder(PathfinderOp::Divide, &pair);
        let united = unite_all(&[(&a.path, NZ), (&b.path, NZ)]);
        // All of the regions but one, as the Shape Builder merges them, beside the one left.
        let regions = regions(&pair);
        let merger = FaceMerger::new(&pair);
        let merged = regions.iter().enumerate().map(|(skip, left)| {
            let rest = regions.iter().enumerate().filter(|(i, _)| *i != skip);
            vec![merger.merge(&rest.map(|(_, r)| r).collect::<Vec<_>>()), left.path.clone()]
        });
        for (what, paths) in std::iter::once(("the faces", faces.iter().map(|s| s.path.clone()).collect()))
            .chain(std::iter::once(("their union", vec![united.clone()])))
            .chain(merged.map(|m| ("a merge beside the face left", m)))
        {
            let closest = closest_anchors(&paths.iter().collect::<Vec<_>>());
            assert!(closest > DEFAULT_PRECISION / 16.0, "{what}: two anchors {closest} pt apart from {pair:?}");
            let covered: f64 = paths.iter().map(|p| area(p, NZ)).sum();
            assert!(close(covered, area(&united, NZ), 1e-7), "{what} covers {covered} from {pair:?}");
        }
    }
}

/// Where a curve runs nearly level, a contour can end it a little beside the sweep's own point and
/// close the gap with a short line. A turned ellipse cut upright near its top gets one anchor there.
#[test]
fn a_cut_near_the_top_of_a_turned_ellipse_leaves_one_anchor() {
    let mut next = numbers();
    for _ in 0..100 {
        let (w, h, turn) = (next(20.0, 60.0), next(20.0, 60.0), next(0.1, 1.4));
        let mut ellipse = shapes::ellipse(Rect::from_center_size((0.0, 0.0), (2.0 * w, 2.0 * h)));
        ellipse.transform(kurbo::Affine::rotate(turn));
        let (s, c) = turn.sin_cos();
        let top = (h * h - w * w) * s * c / (w * w * s * s + h * h * c * c).sqrt();
        let x = top + next(-1.5, 1.5);
        let half_plane = shapes::rectangle(Rect::new(x, -200.0, x + 300.0, 200.0));
        let pair = [Shape::new(ellipse, NZ, 0), Shape::new(half_plane, NZ, 1)];
        let faces = pathfinder(PathfinderOp::Divide, &pair);
        let closest = closest_anchors(&faces.iter().map(|s| &s.path).collect::<Vec<_>>());
        assert!(closest > DEFAULT_PRECISION / 16.0, "two anchors {closest} pt apart from {pair:?}");
        let covered: f64 = faces.iter().map(|s| area(&s.path, NZ)).sum();
        let united = unite_all(&[(&pair[0].path, NZ), (&pair[1].path, NZ)]);
        assert!(close(covered, area(&united, NZ), 1e-6), "the faces cover {covered} from {pair:?}");
    }
}

/// Two faces whose contours have the cuts of one crossing apart merge into an outline with one
/// anchor there.
#[test]
fn merged_faces_leave_one_anchor_at_a_crossing_cut_twice() {
    let circle = |x: f64, y: f64, size: f64, key| Shape::new(shapes::ellipse(Rect::new(x, y, x + size, y + size)), NZ, key);
    let pair = [circle(5056.37, 5062.38, 40.65, 0), circle(5012.83, 5071.23, 94.16, 1)];
    let regions = regions(&pair);
    let merged = FaceMerger::new(&pair).merge(&[&regions[0], &regions[1]]);
    assert!(close(area(&merged, NZ), area(&regions[0].path, NZ) + area(&regions[1].path, NZ), 1e-5));
    let closest = closest_anchors(&[&merged]);
    assert!(closest > DEFAULT_PRECISION / 16.0, "two anchors {closest} pt apart: {merged:?}");
}

/// Art smaller than a sweep's leftover edges are long keeps its anchors at a precision that fits it.
#[test]
fn tiny_art_keeps_its_anchors_at_a_finer_precision() {
    let size = 2e-4;
    let square = |x: f64| poly(&[(x, x), (x + size, x), (x + size, x + size), (x, x + size)]);
    let (a, b) = (square(0.0), square(size / 2.0));
    let left = try_boolean(&a, NZ, &b, NZ, BoolOp::Difference, 1e-6).unwrap();
    assert_eq!(left.anchor_count(), 6, "{left:?}");
    assert!((area(&left, NZ) / (0.75 * size * size) - 1.0).abs() < 0.05, "{left:?}");
}

fn poly(pts: &[(f64, f64)]) -> PathData {
    PathData::single(SubPath::polyline(&pts.iter().map(|&p| p.into()).collect::<Vec<_>>(), true))
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1.0)
}

/// Area identities between the four boolean operations of `a` and `b`.
fn assert_identities(a: &PathData, b: &PathData) {
    let op = |p: &PathData, q: &PathData, op| area(&boolean(p, NZ, q, NZ, op), NZ);
    let (aa, ab) = (area(a, NZ), area(b, NZ));
    let (u, i, x) = (op(a, b, BoolOp::Union), op(a, b, BoolOp::Intersect), op(a, b, BoolOp::Xor));
    let (d1, d2) = (op(a, b, BoolOp::Difference), op(b, a, BoolOp::Difference));
    let tol = 1e-6;
    assert!(close(d1 + d2, x, tol), "a−b {d1} + b−a {d2} != xor {x}");
    assert!(close(u - i, x, tol), "union {u} − intersection {i} != xor {x}");
    assert!(close(u + i, aa + ab, tol), "union {u} + intersection {i} != {aa} + {ab}");
    assert!(close(d1 + i, aa, tol), "a−b {d1} + intersection {i} != a {aa}");
    assert!(close(d2 + i, ab, tol), "b−a {d2} + intersection {i} != b {ab}");
}

/// A rectangle edge cutting a circle near its top or bottom: the cut leaves an edge that is
/// horizontal up to the intersection's rounding (a rise of ~1e-12), which the sweep used to
/// mis-order against the circle's arc, dropping a corner (`difference_and_xor_consistent`).
#[test]
fn rect_edge_through_circle_cap() {
    let cases = [
        (
            curved(&[
                [19.32739846439343, 15.797214477812503, 19.32739846439343, 14.207108832129435, 19.32739846439343, 17.38732012349557],
                [17.360120998998184, 19.882308227700324, 18.60331565324336, 18.890893573738936, 16.116926344753008, 20.873722881661713],
                [12.939688659402073, 20.89124306319632, 14.489927036696397, 21.245074856562926, 11.389450282107749, 20.537411269829715],
                [9.394777157707882, 18.064270474652044, 10.084698140848792, 19.49690615808836, 8.704856174566974, 16.631634791215724],
                [9.394777157707882, 13.530158480972963, 8.704856174566974, 14.962794164409281, 10.08469814084879, 12.097522797536644],
                [12.939688659402071, 10.703185892428685, 11.389450282107747, 11.05701768579529, 14.489927036696395, 10.34935409906208],
                [17.360120998998184, 11.712120727924681, 16.116926344753004, 10.720706073963292, 18.60331565324336, 12.70353538188607],
            ]),
            poly(&[
                (0.0, 20.17376246815288),
                (37.21494402256868, 20.17376246815288),
                (37.21494402256868, 21.17376246815288),
                (0.0, 21.17376246815288),
            ]),
        ),
        (
            curved(&[
                [23.57990847002715, 27.750243942757283, 23.57990847002715, 26.818683968734558, 23.57990847002715, 28.68180391678001],
                [22.276172537520765, 30.00838081751153, 23.08292714017322, 29.542600830500167, 21.46941793486831, 30.474160804522892],
                [19.668700672507995, 30.00838081751153, 20.47545527516045, 30.474160804522892, 18.86194606985554, 29.542600830500167],
                [18.36496474000161, 27.750243942757283, 18.36496474000161, 28.68180391678001, 18.36496474000161, 26.818683968734558],
                [19.668700672507995, 25.492107068003037, 18.86194606985554, 25.9578870550144, 20.475455275160446, 25.026327080991674],
                [22.276172537520765, 25.492107068003037, 21.46941793486831, 25.02632708099167, 23.08292714017322, 25.9578870550144],
            ]),
            poly(&[
                (0.0, 30.068083063105394),
                (34.105297058743425, 30.068083063105394),
                (34.105297058743425, 31.068083063105394),
                (0.0, 31.068083063105394),
            ]),
        ),
        (
            poly(&[
                (9.700636443853261, 23.969159526578938),
                (26.555106262718724, 23.969159526578938),
                (26.555106262718724, 54.82336332868054),
                (9.700636443853261, 54.82336332868054),
            ]),
            curved(&[
                [27.958532449581877, 19.508138986349657, 27.958532449581877, 17.819765427048214, 27.958532449581877, 21.1965125456511],
                [25.869677998055128, 23.845689949270323, 27.1897016008836, 22.79300625331794, 24.549654395226657, 24.898373645222705],
                [21.176064650340088, 24.916976567196787, 22.822107159492838, 25.292675028479692, 19.530022141187338, 24.541278105913882],
                [17.412078989530123, 21.91529816656589, 18.144636822467053, 23.436470180886086, 16.67952115659319, 20.39412615224569],
                [17.412078989530123, 17.100979806133427, 16.67952115659319, 18.622151820453624, 18.14463682246705, 15.579807791813227],
                [21.176064650340088, 14.099301405502526, 19.530022141187338, 14.474999866785431, 22.822107159492838, 13.723602944219623],
                [25.869677998055128, 15.17058802342899, 24.549654395226657, 14.117904327476609, 27.1897016008836, 16.223271719381373],
            ]),
        ),
        (
            poly(&[
                (0.0, 36.673784808936425),
                (36.25829503976694, 36.673784808936425),
                (36.25829503976694, 61.69546684624716),
                (0.0, 61.69546684624716),
            ]),
            curved(&[
                [38.42179318629935, 31.567929837130343, 38.42179318629935, 29.68809407962987, 38.42179318629935, 33.447765594630816],
                [36.096061852400304, 36.39736071465043, 37.56577662948331, 35.225302290679494, 34.6263470753173, 37.56941913862136],
                [30.870190981402537, 37.59013163896124, 32.70289533170721, 38.00843444740472, 29.037486631097863, 37.171828830517754],
                [26.679367927506128, 34.24806177596396, 27.49499809489732, 35.94173527024165, 25.863737760114933, 32.55438828168628],
                [26.679367927506128, 28.887797898296725, 25.863737760114933, 30.58147139257441, 27.49499809489732, 27.194124404019036],
                [30.870190981402533, 25.545728035299447, 29.037486631097863, 25.96403084374293, 32.70289533170721, 25.127425226855966],
                [36.096061852400304, 26.738498959610258, 34.6263470753173, 25.566440535639327, 37.56577662948331, 27.91055738358119],
            ]),
        ),
        (
            poly(&[
                (13.843112028864478, 38.445768817380575),
                (40.14690269607463, 38.445768817380575),
                (40.14690269607463, 39.445768817380575),
                (13.843112028864478, 39.445768817380575),
            ]),
            curved(&[
                [39.74299892595637, 33.15627685561371, 39.74299892595637, 31.327165913276996, 39.74299892595637, 34.98538779795043],
                [37.48002429383932, 37.855392099105174, 38.91008081348493, 36.714960080090016, 36.04996777419372, 38.99582411812034],
                [32.39516645174228, 39.01597771976541, 34.17841776390354, 39.42299319496389, 30.61191513958101, 38.608962244566925],
                [28.317427066961493, 35.76408907360503, 29.111048561883386, 37.412061088590065, 27.523805572039596, 34.11611705861999],
                [28.317427066961493, 30.548464637622395, 27.523805572039596, 32.19643665260743, 29.111048561883386, 28.90049262263736],
                [32.39516645174227, 27.296575991462014, 30.61191513958101, 27.703591466660495, 34.17841776390354, 26.889560516263533],
                [37.48002429383932, 28.457161612122245, 36.04996777419371, 27.316729593107084, 38.91008081348493, 29.597593631137407],
            ]),
        ),
        (
            poly(&[
                (29.861827337105368, 18.136938945855064),
                (66.57181423170378, 18.136938945855064),
                (66.57181423170378, 20.881417410214578),
                (29.861827337105368, 20.881417410214578),
            ]),
            curved(&[
                [50.05371460858578, 9.878937912496232, 50.05371460858578, 6.762209599042626, 50.05371460858578, 12.995666225949838],
                [46.19770076858542, 17.886033156736026, 48.634457086342934, 15.94278483813333, 43.76094445082791, 19.829281475338718],
                [37.53331631845236, 19.863622367086386, 40.57190174592566, 20.55715966228417, 34.494730890979056, 19.1700850718886],
                [30.585019470370003, 14.32254053268522, 31.937317204824815, 17.130615712816933, 29.23272173591519, 11.51446535255351],
                [30.58501947037, 5.435335292307244, 29.23272173591519, 8.243410472438956, 31.937317204824815, 2.6272601121755335],
                [37.53331631845236, -0.10574654209391987, 34.494730890979056, 0.5877907531038655, 40.57190174592566, -0.7992838372917053],
                [46.19770076858542, 1.8718426682564377, 43.76094445082791, -0.07140565034625546, 48.634457086342934, 3.815090986859132],
            ]),
        ),
    ];
    for (a, b) in &cases {
        assert_identities(a, b);
    }
}

/// The root cause in isolation: a strip whose top edge rises by less than the sweep tolerance
/// (1e-6 here) and ends level with the point where an arc meets a horizontal edge of a second
/// contour. Every tilt must keep the strip's full area.
#[test]
fn almost_horizontal_edge_meeting_an_arc_end() {
    for dy in [1e-14, 1e-12, 1e-10, 1e-8, 1e-7, 5e-7, 9e-7] {
        let svg = format!("M10,10 L20,10 L20,16 C19,18 18,19 17,20 L11,20 Z M0,21 L0,20 L11,20 L13,20.9 L16,{} L37,20 L37,21 Z", 20.0 - dy);
        let bp = BezPath::from_svg(&svg).unwrap();
        // The contours overlap by at most a `dy`-thin sliver (and levelling the edge moves it by
        // `dy`), so the filled area is the plain (Green's theorem) area up to `dy` × its length.
        let want = signed_area(&bp).abs();
        let got = area(&PathData::from_bezpath(&bp), NZ);
        assert!((got - want).abs() <= dy * 40.0, "rise {dy}: area {got}, want {want}");
    }
}

/// `polygon_area_matches_shoelace` once drew this "star" polygon, whose wide angular step made it
/// cross itself (the strategy now rejects those): its shoelace area cancels across the crossing,
/// while the filled area is that of the two loops.
#[test]
fn self_crossing_quad_fills_both_loops() {
    let [p0, p1, p2, p3]: [kurbo::Point; 4] = [
        (43.48211493626725, 43.58815768474916),
        (39.45699865107951, 58.097908614334145),
        (56.35982114265447, 23.14196428649071),
        (72.23596128912416, 39.99999999999999),
    ]
    .map(Into::into);
    // Where p1→p2 crosses p3→p0.
    let (d1, d2) = (p2 - p1, p0 - p3);
    let x = p1 + d1 * ((p3 - p1).cross(d2) / d1.cross(d2));
    let tri = |a: kurbo::Point, b: kurbo::Point, c: kurbo::Point| (b - a).cross(c - a).abs() / 2.0;
    let want = tri(p0, p1, x) + tri(x, p2, p3);
    let got = area(&poly(&[p0, p1, p2, p3].map(|p| (p.x, p.y))), NZ);
    assert!(close(got, want, 1e-9), "area {got}, want {want}");
}

/// #5478: an operand that crosses itself (`b`), meeting another along its crossings: the sweep
/// gave each operation a wrong area (union 5.5, intersection 1.5, difference 3, xor 4), so
/// union + intersection was 7 where |a| + |b| is 5.5. The exact areas, under both fill rules.
#[test]
fn a_self_crossing_operand_gets_the_exact_areas() {
    let a = poly(&[(3.0, 1.0), (3.0, 3.0), (0.0, 1.0)]);
    let b = poly(&[(3.0, 0.0), (0.0, 2.0), (3.0, 2.0), (0.0, 0.0), (0.0, 1.0)]);
    for rule in [NZ, FillRule::EvenOdd] {
        assert!(close(area(&a, rule), 3.0, 1e-9) && close(area(&b, rule), 2.5, 1e-9), "{rule:?}");
        for (op, want) in [(BoolOp::Union, 4.375), (BoolOp::Intersect, 1.125), (BoolOp::Difference, 1.875), (BoolOp::Xor, 3.25)] {
            let got = area(&boolean(&a, rule, &b, rule, op), NZ);
            assert!(close(got, want, 1e-6), "{op:?} {rule:?}: {got}, want {want}");
            let tried = try_boolean(&a, rule, &b, rule, op, DEFAULT_PRECISION).unwrap();
            assert!(close(area(&tried, NZ), want, 1e-6), "try_boolean {op:?} {rule:?}");
        }
    }
}

/// The area of the triangle that `CUSP_FILL` fills: the edge from (-1296, -309.6) to
/// (-1296, 1310.4), 1,620 long, and the point (0, 14.4), 1,296 to its right.
const CUSP_TRIANGLE: f64 = 1296.0 * 1620.0 / 2.0;

/// A fill of an EMF writer, in twips (found by fuzzing): an edge straight down, then a cubic whose
/// last handle is its end point. That cubic is a straight line that runs through its end, 0.24 % of
/// its length past it, and back to it.
const CUSP_FILL: &str = "M -1296,-309.6 L -1296,1310.4 C 129.60000000000002,-115.20000000000002 0,14.4 0,14.4 L 0,14.4";

/// What the union of `CUSP_FILL` sweeps the second time: its first sweep's contours, the triangle and
/// the stretch past the end as a contour of its own, one cubic from (0, 14.4) out and back.
const CUSP_CONTOURS: [&str; 2] = [
    "M -1296,1310.4 L -1296,-309.6 L 0,14.4 C -23.00591715976337,37.40591715976332 -199.38461538461593,213.78461538461556 -1296,1310.4 Z ",
    "M 0,14.4 C 6.901775147928988,7.4982248520710115 0,14.4 0,14.4 Z",
];

/// The union of `CUSP_FILL` under the non-zero rule is its triangle: the sweep cuts the contour of
/// one cubic out and back into two pieces of that cubic, and every end of each can be merged with
/// the next, which `linesweeper`'s `segs_to_path` must not take for a missing end.
#[test]
fn a_fill_whose_cubic_runs_past_its_end_and_back_is_its_triangle() {
    let fill = PathData::from_bezpath(&BezPath::from_svg(CUSP_FILL).unwrap());
    assert!(close(area(&fill, NZ), CUSP_TRIANGLE, 1e-9), "the fill's own area {}", area(&fill, NZ));
    let united = try_unite_all_with(&[(&fill, NZ)], 0.1).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(united.subpaths.len(), 1, "one contour: {}", united.to_bezpath().to_svg());
    assert!(close(area(&united, NZ), CUSP_TRIANGLE, 1e-9), "{}", united.to_bezpath().to_svg());
}

/// The second sweep of that union on its own, called with nothing around it to catch a panic, as on
/// a build that aborts on one (WebAssembly): the contours of both inputs, and of the contour out and
/// back alone, fill the triangle and nothing more.
#[test]
fn a_contour_of_one_cubic_out_and_back_is_swept_with_no_panic() {
    use linesweeper::topology::Topology;
    let both = BezPath::from_svg(&CUSP_CONTOURS.concat()).unwrap();
    let alone = BezPath::from_svg(CUSP_CONTOURS[1]).unwrap();
    for (input, want) in [(&both, CUSP_TRIANGLE), (&alone, 0.0)] {
        let top = Topology::<i32>::from_path(input, 1e-6).unwrap();
        let contours = top.contours(|w| *w != 0);
        let filled: f64 = contours.contours().map(|c| c.path.area().abs()).sum();
        assert!((filled - want).abs() < 1e-3, "{} fills {filled}, not {want}", input.to_svg());
    }
}

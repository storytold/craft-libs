//! Fountain fills of tagged `fild` records (R98, R99, R102, R104), and where a linear one runs on the
//! shape that carries it (R101).

use crate::Warning;
use crate::bytes::Rd;
use crate::layout::Profile;
use crate::limits::Budget;
use crate::model::{FountainFill, FountainKind, FountainStop, Geometry, Matrix, Pt};
use crate::records;
use crate::riff::push;
use crate::tiles::reach;

const HEADER_SIZE: usize = 42;
/// The most zero bytes that may follow the stops or the placement (R99, R103).
const PADDING: usize = 8;
const MAX_STOPS: usize = 256;
const PLACEMENT_TAG: u32 = 1700;
/// Center and axes, plus the flags and reserved bytes before the stop attributes (R102).
const PLACEMENT_HEADER_SIZE: usize = 80;
const STOP_ATTRIBUTES_SIZE: usize = 5;
/// The original two-stop placement block (R99).
const LEGACY_PLACEMENT_SIZE: usize = PLACEMENT_HEADER_SIZE + 2 * STOP_ATTRIBUTES_SIZE;
/// Near-perpendicular axes are treated as a rotation and scale (R99).
const AXIS_DRIFT: f64 = 1e-5;
/// How far, in degrees, recorded ends may lie off the fill's angle (R101).
const ANGLE_DRIFT: f64 = 0.5;
/// How far, in degrees, a radial fill's first axis may differ from the header angle (R99).
const RADIAL_ANGLE_PRECISION: f64 = 0.001;

/// The fountain fill in `body`, with the placement that may follow it in `tail`. The error is the
/// warning for a fill that is not read.
pub(crate) fn read(body: &[u8], tail: Rd<'_>, p: &Profile, budget: &mut Budget, warnings: &mut Vec<Warning>) -> Result<FountainFill, Warning> {
    let header = body.get(..HEADER_SIZE).ok_or(Warning::Damaged)?;
    let kind = match Rd::new(header).u8() {
        Some(1) => FountainKind::Linear,
        Some(2) => FountainKind::Radial,
        _ => return Err(Warning::UnsupportedFills),
    };
    let mut r = Rd::at(header, 18);
    let edge_offset = r.i16().ok_or(Warning::Damaged)?;
    let mut angle = f64::from(r.i32().ok_or(Warning::Damaged)?) / 1_000_000.0;
    let mut center_offset = [f64::from(r.i32().ok_or(Warning::Damaged)?) / 100.0, f64::from(r.i32().ok_or(Warning::Damaged)?) / 100.0];
    let mode = Rd::at(header, 34).u8().ok_or(Warning::Damaged)?;
    let midpoint = Rd::at(header, 38).u8().filter(|&m| m <= 100).ok_or(Warning::Damaged)?;
    let count = usize::from(Rd::at(header, 40).u16().ok_or(Warning::Damaged)?);
    if count < 2 {
        return Err(Warning::Damaged);
    }
    if count > MAX_STOPS {
        return Err(Warning::TooDeep);
    }
    // In addition to direct mode 0, the sampled custom ramps with three or more specified
    // stops use mode 3. The hue sweeps and two-stop mode-3 ramps have not been verified (R102).
    if mode != 0 && !(mode == 3 && count > 2) {
        return Err(Warning::UnsupportedFills);
    }
    let (scale, frame, attributes, rows) = match placement(tail, kind, count)? {
        Some(placement) => {
            center_offset = placement.center_offset;
            // An ellipse turned by half a turn is the same ellipse.
            if let Some(turn) = placement.turn.filter(|&turn| apart(turn, angle, 180.0) > RADIAL_ANGLE_PRECISION) {
                angle = turn;
            }
            (placement.scale, placement.frame, placement.attributes, placement.rows)
        }
        None => ([1.0, 1.0], None, None, Default::default()),
    };
    if !budget.take_fountain_stops(count) {
        return Err(Warning::TooDeep);
    }
    let mut r = Rd::at(body, HEADER_SIZE);
    let mut stops = Vec::with_capacity(count);
    for i in 0..count {
        let mut stop = stop(body, &mut r, p, warnings).ok_or(Warning::Damaged)?;
        // The attributes are in record order, not the order after the stable stop sort.
        if let Some(row) = attributes.and_then(|a| a.get(i)) {
            stop.opacity = f32::from(row[0]) / 255.0;
        }
        stops.push((stop, rows.get(i).map_or(0, |row| row[3])));
    }
    if !padding(r) {
        return Err(Warning::Damaged);
    }
    // Stable ordering preserves a hard transition where two stops have the same position.
    stops.sort_by(|(a, _), (b, _)| a.offset.total_cmp(&b.offset));
    let (stops, midpoints): (Vec<_>, Vec<_>) = stops.into_iter().unzip();
    if own_midpoints(&midpoints, midpoint) {
        push(warnings, Warning::UnsupportedFills);
    }
    Ok(FountainFill { kind, angle, center_offset, scale, frame, midpoint, edge_offset, stops: stops.into_boxed_slice() })
}

/// The stop at `r` of `body`: a property list (R11) with one color, whose length depends on the
/// version and on the color, then its u16 position in percent (R98, R104).
fn stop(body: &[u8], r: &mut Rd<'_>, p: &Profile, warnings: &mut Vec<Warning>) -> Option<FountainStop> {
    let start = r.pos();
    loop {
        let tag = r.u8()?;
        let size = r.u32()? as usize;
        // A color property carries exactly one color record (R14), and the end holds nothing.
        if (tag == 1 && size != 12) || (tag == 0 && size != 0) {
            return None;
        }
        if tag == 0 {
            break;
        }
        r.skip(size)?;
    }
    let properties = body.get(start..r.pos())?;
    let offset = r.u16().filter(|&n| n <= 100)?;
    Some(FountainStop { offset: f64::from(offset) / 100.0, color: records::property_color(properties, p, warnings)?, opacity: 1.0 })
}

/// Whether `stops`, the midpoint of each stop by position, hold some that the fill's own `midpoint`
/// does not tell (R102): one other than it and 50, or, between three stops or more, midpoints that
/// differ. 0 is none, and no stop follows the last one.
fn own_midpoints(stops: &[u8], midpoint: u8) -> bool {
    let between = stops.get(..stops.len().saturating_sub(1)).unwrap_or_default();
    let mut given = between.iter().filter(|&&m| m != 0);
    let first = given.next();
    given.any(|m| Some(m) != first) || stops.iter().any(|&m| ![0, 50, midpoint].contains(&m))
}

/// How far the angles `a` and `b` lie from each other, in degrees, when a turn of `turn` degrees
/// changes nothing.
fn apart(a: f64, b: f64, turn: f64) -> f64 {
    let off = (a - b).rem_euclid(turn);
    off.min(turn - off)
}

struct Placement<'a> {
    center_offset: [f64; 2],
    scale: [f64; 2],
    /// The direction of a radial fill's first axis, in degrees.
    turn: Option<f64>,
    frame: Option<Matrix>,
    /// The attributes whose opacities apply.
    attributes: Option<&'a [[u8; STOP_ATTRIBUTES_SIZE]]>,
    /// The attributes, one row a stop, whether or not their opacities apply; empty when the record
    /// is not as long as they make it.
    rows: &'a [[u8; STOP_ATTRIBUTES_SIZE]],
}

/// Optional exact center offsets, placement and stop attributes (R99, R101, R102). Known records
/// may end in one empty tag.
fn placement(mut tail: Rd<'_>, kind: FountainKind, count: usize) -> Result<Option<Placement<'_>>, Warning> {
    if padding(tail) {
        return Ok(None);
    }
    let tag = tail.u32().ok_or(Warning::Damaged)?;
    let len = tail.u32().ok_or(Warning::Damaged)? as usize;
    let bytes = tail.bytes(len).ok_or(Warning::Damaged)?;
    if tag != PLACEMENT_TAG || !padding(tail) {
        return Err(Warning::UnsupportedFills);
    }
    let count_size = PLACEMENT_HEADER_SIZE + count * STOP_ATTRIBUTES_SIZE;
    let marker = Rd::at(bytes, 64).u32().ok_or(Warning::Damaged)?;
    let rows = bytes.get(PLACEMENT_HEADER_SIZE..).filter(|_| len == count_size).unwrap_or_default().as_chunks::<STOP_ATTRIBUTES_SIZE>().0;
    let attributes = match marker {
        0 if len == LEGACY_PLACEMENT_SIZE || len == count_size => None,
        1 if len == count_size => {
            let reserved = bytes.get(68..PLACEMENT_HEADER_SIZE).ok_or(Warning::Damaged)?;
            if reserved != [0; 12] || rows.iter().any(|row| row[1] != 0 || row[2] != 0 || row[4] != 0) {
                return Err(Warning::UnsupportedFills);
            }
            Some(rows)
        }
        1 => return Err(Warning::Damaged),
        _ => return Err(Warning::UnsupportedFills),
    };
    let mut r = Rd::new(bytes);
    let mut number = || r.f64().ok_or(Warning::Damaged);
    let center_offset = [number()?, number()?];
    let (a, c, tx, b, d, ty) = (number()?, number()?, number()?, number()?, number()?, number()?);
    let (sx, sy) = (a.hypot(b), c.hypot(d));
    if !(sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0) {
        return Err(Warning::Damaged);
    }
    let (ax, ay, bx, by) = (a / sx, b / sx, c / sy, d / sy);
    // Which way the second axis points changes neither the bands of a linear fill nor the ellipse of
    // a radial one.
    if tx != 0.0 || ty != 0.0 || (ax * by - ay * bx).abs() <= 1e-9 {
        return Err(Warning::UnsupportedFills);
    }
    let (frame, turn) = if kind == FountainKind::Linear {
        (Some(Matrix([a, b, c, d, 0.0, 0.0])), None)
    } else if (ax * bx + ay * by).abs() <= AXIS_DRIFT {
        (None, Some(ay.atan2(ax).to_degrees()))
    } else {
        return Err(Warning::UnsupportedFills);
    };
    Ok(Some(Placement { center_offset, scale: [sx, sy], turn, frame, attributes, rows }))
}

/// Whether nothing is left of `r`, or only the zero bytes that may end a record.
fn padding(mut r: Rd<'_>) -> bool {
    let left = r.left();
    left <= PADDING && r.bytes(left).is_some_and(|b| b.iter().all(|&b| b == 0))
}

/// The first and last colors' points of linear fill `f` on the object that `m` places `g` as, in the
/// object's own space, where its bands are square to the line between them (R101). They come from
/// the fill's placement record, else from `recorded`, the ends the object itself names, when they
/// fit the fill and the object, else from the fill's angle, center and edge offset. `None` for other
/// kinds of fill, and on an object without the extent that the line needs.
pub(crate) fn linear_ends(f: &FountainFill, g: &Geometry, m: &Matrix, recorded: Option<[Pt; 2]>) -> Option<[Pt; 2]> {
    if f.kind != FountainKind::Linear {
        return None;
    }
    let [x0, y0, x1, y1] = reach(g, &Matrix::IDENTITY)?;
    let (w, h) = (x1 - x0, y1 - y0);
    let middle = Pt { x: x0 + w / 2.0, y: y0 + h / 2.0 };
    let center = Pt { x: middle.x + f.center_offset[0] * w, y: middle.y + f.center_offset[1] * h };
    // Half of the line, from its center.
    let half = if let Some(Matrix([a, b, c, d, _, _])) = f.frame {
        square_to(Pt { x: a * w, y: b * h }, Pt { x: c * w, y: d * h })
    } else if let Some(ends) = recorded.filter(|ends| fits(f.angle, *ends, m, middle, w, h)) {
        return Some(ends);
    } else {
        // A mirrored object holds the angle with its sign turned.
        let angle = if mirrors(m) { -f.angle } else { f.angle };
        let (sin, cos) = angle.to_radians().sin_cos();
        let length = extent(cos, sin, w, h)?;
        let share = 1.0 - 2.0 * f64::from(f.edge_offset.clamp(0, 49)) / 100.0;
        let length = length * share;
        Pt { x: cos * length / 2.0, y: sin * length / 2.0 }
    };
    let ends = [Pt { x: center.x - half.x, y: center.y - half.y }, Pt { x: center.x + half.x, y: center.y + half.y }];
    (ends[0] != ends[1] && ends.iter().all(|e| e.x.is_finite() && e.y.is_finite())).then_some(ends)
}

/// How far a box `w` by `h` reaches along the direction (`x`, `y`), which is 1 long. `None` when that
/// is nowhere.
fn extent(x: f64, y: f64, w: f64, h: f64) -> Option<f64> {
    let length = (w * x).abs() + (h * y).abs();
    (length > 1e-12 * w.max(h)).then_some(length)
}

/// Half of the line square to `band` that crosses the same bands as `run`. On a flat object, whose
/// bands may have no length, it is half of the run.
fn square_to(run: Pt, band: Pt) -> Pt {
    let length = band.x.hypot(band.y);
    if length == 0.0 {
        return Pt { x: run.x / 2.0, y: run.y / 2.0 };
    }
    let across = Pt { x: band.y / length, y: -band.x / length };
    let half = (run.x * across.x + run.y * across.y) / 2.0;
    Pt { x: across.x * half, y: across.y * half }
}

fn mirrors(m: &Matrix) -> bool {
    let [a, b, c, d, _, _] = m.0;
    a * d - b * c < 0.0
}

/// Whether the recorded `ends` belong to the fill at `angle` on the object that `m` places (R101):
/// the middle of their line lies no more than half the size of the object's box (`w` by `h` around
/// `middle`) outside it, the box has an extent along their line, and they agree with the angle in the
/// object's own space, or on the page less the turn of the object's x axis.
fn fits(angle: f64, [start, end]: [Pt; 2], m: &Matrix, middle: Pt, w: f64, h: f64) -> bool {
    let near = ((start.x + end.x) / 2.0 - middle.x).abs() <= w && ((start.y + end.y) / 2.0 - middle.y).abs() <= h;
    let agrees = |a: f64, b: f64| apart(a, b, 360.0) <= ANGLE_DRIFT;
    let (x, y) = (end.x - start.x, end.y - start.y);
    let own = y.atan2(x).to_degrees();
    let [a, b, c, d, _, _] = m.0;
    let page = (b * x + d * y).atan2(a * x + c * y).to_degrees() - b.atan2(a).to_degrees();
    let length = x.hypot(y);
    near && extent(x / length, y / length, w, h).is_some() && (agrees(own, if mirrors(m) { -angle } else { angle }) || agrees(page, angle))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: Geometry = Geometry::Rect { w: 80.0, h: 10.0, radii: [0.0; 4] };

    fn pt(x: f64, y: f64) -> Pt {
        Pt { x, y }
    }

    fn linear(angle: f64, frame: Option<[f64; 4]>) -> FountainFill {
        FountainFill {
            kind: FountainKind::Linear,
            angle,
            center_offset: [0.0, 0.0],
            scale: [1.0, 1.0],
            frame: frame.map(|[a, b, c, d]| Matrix([a, b, c, d, 0.0, 0.0])),
            midpoint: 50,
            edge_offset: 0,
            stops: Box::default(),
        }
    }

    fn near(a: Pt, b: Pt) -> bool {
        (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9
    }

    /// How far along the line from `a` to `b` the point `p` lies, from 0 to 1.
    fn along([a, b]: [Pt; 2], p: Pt) -> f64 {
        let (x, y) = (b.x - a.x, b.y - a.y);
        ((p.x - a.x) * x + (p.y - a.y) * y) / (x * x + y * y)
    }

    #[test]
    fn a_placed_run_spans_the_box_from_side_to_side() {
        let ends = linear_ends(&linear(0.0, Some([1.0, 0.0, 0.0, 1.0])), &WIDE, &Matrix::IDENTITY, None).unwrap();
        assert!(near(ends[0], pt(0.0, 5.0)) && near(ends[1], pt(80.0, 5.0)), "{ends:?}");
        let mut moved = linear(0.0, Some([0.5, 0.0, 0.0, 1.0]));
        moved.center_offset = [0.25, 0.0];
        let ends = linear_ends(&moved, &WIDE, &Matrix::IDENTITY, None).unwrap();
        assert!(near(ends[0], pt(40.0, 5.0)) && near(ends[1], pt(80.0, 5.0)), "{ends:?}");
    }

    /// The bands of a turned run follow the second axis in units of the box, so on a wide box they
    /// are not square to the run. The line given for it still meets the bands of the run's two ends.
    #[test]
    fn a_turned_run_on_a_wide_box_keeps_its_bands() {
        let k = std::f64::consts::FRAC_1_SQRT_2;
        let ends = linear_ends(&linear(45.0, Some([k, k, -k, k])), &WIDE, &Matrix::IDENTITY, None).unwrap();
        let (run, band) = (pt(k * 80.0, k * 10.0), pt(-k * 80.0, k * 10.0));
        for shift in [-1.0, 0.0, 1.0] {
            let at = |side: f64| pt(40.0 + side * run.x / 2.0 + shift * band.x, 5.0 + side * run.y / 2.0 + shift * band.y);
            assert!(along(ends, at(-1.0)).abs() < 1e-9 && (along(ends, at(1.0)) - 1.0).abs() < 1e-9, "{ends:?}");
        }
    }

    #[test]
    fn recorded_ends_place_the_run_when_they_fit_the_fill_and_the_object() {
        let recorded = [pt(10.0, 2.0), pt(30.0, 2.0)];
        let ends = |f: &FountainFill, m: &Matrix, recorded| linear_ends(f, &WIDE, m, Some(recorded)).unwrap();
        assert_eq!(ends(&linear(0.0, None), &Matrix::IDENTITY, recorded), recorded);
        // The placement record goes first.
        assert_ne!(ends(&linear(0.0, Some([1.0, 0.0, 0.0, 1.0])), &Matrix::IDENTITY, recorded), recorded);
        // Another angle, and a line that lies away from the object.
        assert_ne!(ends(&linear(90.0, None), &Matrix::IDENTITY, recorded), recorded);
        let away = [pt(500.0, 2.0), pt(520.0, 2.0)];
        assert_ne!(ends(&linear(0.0, None), &Matrix::IDENTITY, away), away);
        // A mirrored object holds the angle with its sign turned.
        let up = [pt(40.0, 1.0), pt(40.0, 8.0)];
        let mirrored = Matrix([-1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(ends(&linear(-90.0, None), &mirrored, up), up);
        assert_ne!(ends(&linear(90.0, None), &mirrored, up), up);
        // A slanted one holds the angle on the page.
        let slanted = Matrix([1.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
        assert_eq!(ends(&linear(45.0, None), &slanted, up), up);
    }

    #[test]
    fn a_run_without_a_place_of_its_own_crosses_the_box_at_its_angle() {
        let mut f = linear(90.0, None);
        let ends = linear_ends(&f, &WIDE, &Matrix::IDENTITY, None).unwrap();
        assert!(near(ends[0], pt(40.0, 0.0)) && near(ends[1], pt(40.0, 10.0)), "{ends:?}");
        let ends = linear_ends(&f, &WIDE, &Matrix([-1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), None).unwrap();
        assert!(near(ends[0], pt(40.0, 10.0)) && near(ends[1], pt(40.0, 0.0)), "{ends:?}");
        // The edge offset holds that share of the reach at each end in the end colors.
        f.edge_offset = 20;
        let ends = linear_ends(&f, &WIDE, &Matrix::IDENTITY, None).unwrap();
        assert!(near(ends[0], pt(40.0, 2.0)) && near(ends[1], pt(40.0, 8.0)), "{ends:?}");
    }

    #[test]
    fn an_object_without_an_extent_along_the_run_has_no_ends() {
        let flat = Geometry::Rect { w: 80.0, h: 0.0, radii: [0.0; 4] };
        let across = Some([1.0, 0.0, 0.0, 1.0]);
        for frame in [None, across] {
            assert_eq!(linear_ends(&linear(0.0, frame), &Geometry::Path(Default::default()), &Matrix::IDENTITY, None), None);
            assert!(linear_ends(&linear(0.0, frame), &flat, &Matrix::IDENTITY, None).is_some());
        }
        assert_eq!(linear_ends(&linear(90.0, Some([0.0, 1.0, -1.0, 0.0])), &flat, &Matrix::IDENTITY, None), None);
        assert_eq!(linear_ends(&linear(90.0, None), &flat, &Matrix::IDENTITY, None), None);
        // Ends that the object records do not give it one; along its length they place the run.
        assert_eq!(linear_ends(&linear(90.0, None), &flat, &Matrix::IDENTITY, Some([pt(40.0, -1.0), pt(40.0, 1.0)])), None);
        let recorded = [pt(10.0, 0.0), pt(30.0, 0.0)];
        assert_eq!(linear_ends(&linear(0.0, None), &flat, &Matrix::IDENTITY, Some(recorded)), Some(recorded));
        let mut radial = linear(0.0, None);
        radial.kind = FountainKind::Radial;
        assert_eq!(linear_ends(&radial, &WIDE, &Matrix::IDENTITY, None), None);
    }
}

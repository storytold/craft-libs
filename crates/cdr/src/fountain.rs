//! Fountain paint in tagged `fild` records (R98, R99, R104, R106). Placement on the object's geometry
//! belongs to the caller; this decoder keeps the file's stop direction, opacity, midpoint and edge offset.

use crate::Warning;
use crate::bytes::Rd;
use crate::layout::Profile;
use crate::limits::Budget;
use crate::model::{FountainFill, FountainKind, FountainStop, Matrix};
use crate::records;

const HEADER_SIZE: usize = 42;
const STOP_SIZE: usize = 45;
/// A stop of the legacy version-13 layout: a 17-byte colour property list, five zero bytes and
/// its u16 position in percent (R106).
const LEGACY_STOP_SIZE: usize = 24;
const MAX_STOPS: usize = 256;
const PLACEMENT_TAG: u32 = 1700;
/// Center and axes, plus the flags and reserved bytes before the stop attributes (R104).
const PLACEMENT_HEADER_SIZE: usize = 80;
const STOP_ATTRIBUTES_SIZE: usize = 5;
/// The original two-stop placement block (R99).
const LEGACY_PLACEMENT_SIZE: usize = PLACEMENT_HEADER_SIZE + 2 * STOP_ATTRIBUTES_SIZE;
/// Near-perpendicular axes are treated as a rotation and scale (R99).
const AXIS_DRIFT: f64 = 1e-5;

pub(crate) fn read(body: &[u8], tail: Rd<'_>, p: &Profile, budget: &mut Budget, warnings: &mut Vec<Warning>) -> Result<FountainFill, Warning> {
    let header = body.get(..HEADER_SIZE).ok_or(Warning::Damaged)?;
    let kind = match Rd::new(header).u8() {
        Some(1) => FountainKind::Linear,
        Some(2) => FountainKind::Radial,
        _ => return Err(Warning::UnsupportedFills),
    };
    let mut r = Rd::at(header, 18);
    let edge_offset = r.i16().ok_or(Warning::Damaged)?;
    let angle = f64::from(r.i32().ok_or(Warning::Damaged)?) / 1_000_000.0;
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
    // stops use mode 3. The hue sweeps and two-stop mode-3 ramps have not been verified (R104).
    if mode != 0 && !(mode == 3 && count > 2) {
        return Err(Warning::UnsupportedFills);
    }
    // The tested version-15 layout has 45-byte stops (R98). A version-13 drawing has the same
    // 42-byte header and count with 24-byte stops followed by eight zero bytes (R106); that is the
    // Shading Issue sample's graded-transparency fill. Its stop layout is only read when the
    // body has exactly that size.
    let stop_size = if body.len() == HEADER_SIZE + count * STOP_SIZE || body.len() == HEADER_SIZE + count * STOP_SIZE + 8 {
        STOP_SIZE
    } else if body.len() == HEADER_SIZE + count * LEGACY_STOP_SIZE + 8 {
        LEGACY_STOP_SIZE
    } else {
        return Err(Warning::Damaged);
    };
    let mut entries = Rd::at(body, HEADER_SIZE);
    let entries = entries.bytes(count * stop_size).ok_or(Warning::Damaged)?;
    // A version-15 sample's grayscale mask fill pads the inner 1300 body with eight zero bytes
    // after the stops (R105), while its placement tail is in the outer record. Accept only that
    // zero padding; any other trailing bytes remain damage.
    let trailing = body.get(HEADER_SIZE + count * stop_size..).ok_or(Warning::Damaged)?;
    if trailing.len() > 8 || trailing.iter().any(|b| *b != 0) {
        return Err(Warning::Damaged);
    }
    let (scale, linear_frame, attributes) = match placement(tail, kind, count)? {
        Some(placement) => {
            center_offset = placement.center_offset;
            (placement.scale, placement.linear_frame, placement.attributes)
        }
        None => ([1.0, 1.0], None, None),
    };
    if !budget.take_fountain_stops(count) {
        return Err(Warning::TooDeep);
    }
    let mut stops = Vec::with_capacity(count);
    for (i, entry) in entries.chunks_exact(stop_size).enumerate() {
        let mut stop =
            if stop_size == LEGACY_STOP_SIZE { legacy_stop(entry, p, warnings) } else { stop(entry, p, warnings) }.ok_or(Warning::Damaged)?;
        // The attributes are in record order, not the order after the stable stop sort.
        if let Some(row) = attributes.and_then(|a| a.get(i)) {
            stop.opacity = f32::from(row[0]) / 255.0;
        }
        stops.push(stop);
    }
    // Stable ordering preserves a hard transition where two stops have the same position.
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    Ok(FountainFill { kind, angle, center_offset, scale, linear_frame, midpoint, edge_offset, stops: stops.into_boxed_slice() })
}

/// A legacy version-13 stop: a colour property list (R11) with its 12-byte colour, five zero
/// bytes and its u16 position in percent (R106).
fn legacy_stop(entry: &[u8], p: &Profile, warnings: &mut Vec<Warning>) -> Option<FountainStop> {
    let offset = Rd::new(entry.get(22..24)?).u16().filter(|&n| n <= 100)?;
    let color = records::property_color(entry.get(..22)?, p, warnings)?;
    Some(FountainStop { offset: f64::from(offset) / 100.0, color, opacity: 1.0 })
}

/// A stop is a color property list, terminated before its two-byte position in percent (R98).
fn stop(entry: &[u8], p: &Profile, warnings: &mut Vec<Warning>) -> Option<FountainStop> {
    let (properties, position) = entry.split_at_checked(STOP_SIZE - 2)?;
    let mut r = Rd::new(properties);
    loop {
        let tag = r.u8()?;
        let size = r.u32()? as usize;
        if tag == 0 {
            if size != 0 || r.left() != 0 {
                return None;
            }
            break;
        }
        // A color property carries exactly one color record (R14).
        if tag == 1 && size != 12 {
            return None;
        }
        r.skip(size)?;
    }
    let offset = Rd::new(position).u16().filter(|&n| n <= 100)?;
    Some(FountainStop { offset: f64::from(offset) / 100.0, color: records::property_color(properties, p, warnings)?, opacity: 1.0 })
}

struct Placement<'a> {
    center_offset: [f64; 2],
    scale: [f64; 2],
    linear_frame: Option<Matrix>,
    attributes: Option<&'a [[u8; STOP_ATTRIBUTES_SIZE]]>,
}

/// Optional exact center offsets, placement and stop attributes (R99, R103, R104). Known records
/// may end in one empty tag.
fn placement(mut tail: Rd<'_>, kind: FountainKind, count: usize) -> Result<Option<Placement<'_>>, Warning> {
    if empty_tail(tail) {
        return Ok(None);
    }
    let tag = tail.u32().ok_or(Warning::Damaged)?;
    let len = tail.u32().ok_or(Warning::Damaged)? as usize;
    let bytes = tail.bytes(len).ok_or(Warning::Damaged)?;
    if tag != PLACEMENT_TAG || !empty_tail(tail) {
        return Err(Warning::UnsupportedFills);
    }
    let count_size = PLACEMENT_HEADER_SIZE + count * STOP_ATTRIBUTES_SIZE;
    let marker = Rd::at(bytes, 64).u32().ok_or(Warning::Damaged)?;
    let attributes = match marker {
        0 if len == LEGACY_PLACEMENT_SIZE || len == count_size => None,
        1 if len == count_size => {
            let reserved = bytes.get(68..PLACEMENT_HEADER_SIZE).ok_or(Warning::Damaged)?;
            let attributes = bytes.get(PLACEMENT_HEADER_SIZE..).ok_or(Warning::Damaged)?.as_chunks::<STOP_ATTRIBUTES_SIZE>().0;
            if reserved != [0; 12] || attributes.iter().any(|row| row[1] != 0 || row[2] != 0 || row[4] != 0) {
                return Err(Warning::UnsupportedFills);
            }
            Some(attributes)
        }
        1 => return Err(Warning::Damaged),
        _ => return Err(Warning::UnsupportedFills),
    };
    let mut r = Rd::new(bytes);
    let mut number = || r.f64().ok_or(Warning::Damaged);
    let offset = [number()?, number()?];
    let (a, c, tx, b, d, ty) = (number()?, number()?, number()?, number()?, number()?, number()?);
    let (sx, sy) = (a.hypot(b), c.hypot(d));
    if !(sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0) {
        return Err(Warning::Damaged);
    }
    let (ax, ay, bx, by) = (a / sx, b / sx, c / sy, d / sy);
    let determinant = ax * by - ay * bx;
    if tx != 0.0 || ty != 0.0 || determinant <= 1e-9 {
        return Err(Warning::UnsupportedFills);
    }
    let linear_frame = if kind == FountainKind::Linear {
        Some(Matrix([a, b, c, d, 0.0, 0.0]))
    } else if (ax * bx + ay * by).abs() <= AXIS_DRIFT {
        None
    } else {
        return Err(Warning::UnsupportedFills);
    };
    Ok(Some(Placement { center_offset: offset, scale: [sx, sy], linear_frame, attributes }))
}

fn empty_tail(mut tail: Rd<'_>) -> bool {
    let count = tail.left();
    count == 0 || (count == 8 && tail.bytes(8) == Some(&[0; 8]))
}

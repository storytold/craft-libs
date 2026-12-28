//! The settings of a live extrusion (R120). The link table that names its object is in `links.rs`.

use crate::Warning;
use crate::bytes::Rd;
use crate::layout::Profile;
use crate::model::{Color, Matrix, Pt};
use crate::records;

/// The object type of an extrusion's linked group (R95), which holds no objects.
pub(crate) const KIND: u32 = 8;
/// The first version whose `trfd` entries hold an extrusion (R120).
pub(crate) const FIRST: u16 = 1600;
/// The entry type of an extrusion in a `trfd` (R120).
const ENTRY: u16 = 4;
/// The tag that starts an extrusion record (R120).
const RECORD: u32 = 1300;
/// The shortest record length read (R120).
const MIN_LEN: u32 = 98;

/// What the extrusion of an object says, before the object's matrix places it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    /// Where the faces converge, in the object's own space before its matrix.
    pub(crate) vanishing: Pt,
    /// From 0 to 1: the share of the way from the near face to the vanishing point at which the
    /// far face lies.
    pub(crate) depth: f64,
    /// The colour of the faces when they take one colour.
    pub(crate) color: Option<Color>,
    /// The colours the faces shade from, at the object and at the far face.
    pub(crate) shade: Option<[Color; 2]>,
}

/// The extrusion entry of a version 16+ `trfd` (R120) and the matrices before and after it.
/// `None` when the record holds no extrusion entry, its entry or record is not laid out as
/// read, or its matrices flatten the object so that the vanishing point has no place in its own
/// space.
pub(crate) fn settings(b: &[u8], p: &Profile, warn: &mut Vec<Warning>) -> Option<Settings> {
    let mut r = Rd::new(b);
    let (_len, count, offsets_at) = (records::word(&mut r, p)?, records::word(&mut r, p)?, records::word(&mut r, p)?);
    let step = p.word();
    let mut matrix = Matrix::IDENTITY;
    // The matrices after the first extrusion entry, applied to the vanishing point but not to the
    // object's outline.
    let mut after: Option<Matrix> = None;
    let mut record: Option<&[u8]> = None;
    for i in 0..count.min(b.len() / step) {
        let slot = offsets_at.checked_add(i.checked_mul(step)?)?;
        let start = records::word(&mut Rd::at(b, slot), p)?;
        // A table that stops before the last entry's end offset leaves that entry the rest of the
        // record, as records::trfd reads it.
        let end = records::word(&mut Rd::at(b, slot.checked_add(step)?), p).unwrap_or(b.len());
        let entry = b.get(start..end)?;
        let mut e = Rd::at(entry, p.trfd_head);
        let kind = e.u16()?;
        if kind == ENTRY {
            if record.is_none() {
                record = Some(entry);
                after = Some(Matrix::IDENTITY);
            }
            continue;
        }
        if kind != 8 {
            continue;
        }
        e.skip(p.matrix_skip)?;
        let next = if p.fixed_matrix {
            records::fixed_matrix(&mut e, p.unit())?
        } else {
            let (a, c, tx, bb, d, ty) = (e.f64()?, e.f64()?, e.f64()?, e.f64()?, e.f64()?, e.f64()?);
            Matrix([a, bb, c, d, tx * p.unit(), ty * p.unit()])
        };
        matrix = next.after(&matrix);
        if let Some(m) = after {
            after = Some(next.after(&m));
        }
    }
    let entry = record?;
    // The entry's header, type and six zero bytes precede the record.
    let rec = p.trfd_head.checked_add(2)?.checked_add(p.matrix_skip)?;
    let mut head = Rd::at(entry, rec);
    if head.u32()? != RECORD || head.u32()? < MIN_LEN {
        return None;
    }
    let mut vp = Rd::at(entry, rec.checked_add(68)?);
    let raw = Pt { x: f64::from(vp.i32()?) * p.unit(), y: f64::from(vp.i32()?) * p.unit() };
    let mut far = Rd::at(entry, rec.checked_add(80)?);
    let size = far.u16()?;
    if !(1..=99).contains(&size) {
        return None;
    }
    let depth = f64::from(100 - size) / 100.0;
    let flags = Rd::at(entry, rec.checked_add(218)?).u8().unwrap_or(0);
    let first = sized_color(entry, rec.checked_add(89)?, p, warn);
    // With 4 set and 2 clear in the flags the faces shade from the second colour, at the object,
    // to the third, at the far face; otherwise they take the first colour.
    let shade = if flags & 0x06 == 0x04 {
        sized_color(entry, rec.checked_add(132)?, p, warn).zip(sized_color(entry, rec.checked_add(175)?, p, warn)).map(|(near, far)| [near, far])
    } else {
        None
    };
    let color = if shade.is_some() { None } else { first };
    // The vanishing point is in the page's space after the matrices before the entry; those after
    // it carry it farther, and the object's own matrices then take it back into its own space.
    let on_page = after.unwrap_or(Matrix::IDENTITY).apply(raw);
    let vanishing = inverse(&matrix)?.apply(on_page);
    Some(Settings { vanishing, depth, color, shade })
}

/// The colour of a sized colour record at `at` in `entry`: a byte 1, a u32 12, then the 12-byte
/// colour (R120). `None` for another layout or a colour model not read.
fn sized_color(entry: &[u8], at: usize, p: &Profile, warn: &mut Vec<Warning>) -> Option<Color> {
    let mut r = Rd::at(entry, at);
    if r.u8()? != 1 || r.u32()? != 12 {
        return None;
    }
    records::color(&mut r, p, warn)
}

/// The inverse of `m`, or `None` when it flattens the plane to a line or a point.
fn inverse(m: &Matrix) -> Option<Matrix> {
    let [a, b, c, d, e, f] = m.0;
    let det = a * d - b * c;
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let (ia, ib, ic, id) = (d / det, -b / det, -c / det, a / det);
    Some(Matrix([ia, ib, ic, id, -(ia * e + ic * f), -(ib * e + id * f)]))
}

//! Fit-point splines whose knots are spaced by square-root chord or uniformly, on their way from a
//! DWG to its DXF.
//!
//! A DWG keeps such a spline as its fit points and the way its knots are spaced, with no control
//! points. acadrust after 0.6.9 writes the curve it computes from them to the DXF and leaves the fit
//! points out (hakanaktt/acadrust#1836), so the drawing's splines would lose the points they are
//! edited by. Here the DWG record decides: the fit points are written with the computed curve.

use std::io::Cursor;

use acadrust::entities::{EntityCommon, EntityType, Spline};
use acadrust::{CadDocument, DxfReader, Handle};

/// Knot spacings of a DWG spline, and their bits in a DXF SPLINE's group 70.
const SQUARE_ROOT: (i32, i16) = (1, 64);
const UNIFORM: (i32, i16) = (2, 128);
/// Every knot spacing bit of group 70.
const SPACING_BITS: i16 = 0x1e0;
/// No spacing acadrust knows: its DXF writer takes the bits from the spline's own group 70 instead.
const SPACING_IN_DXF_FLAGS: i32 = -1;

/// The group 70 bit of `spline`'s knot spacing, when it is one of the splines described above.
fn spacing_bit(spline: &Spline) -> Option<i16> {
    if spline.fit_points.is_empty() || !spline.control_points.is_empty() {
        return None;
    }
    [SQUARE_ROOT, UNIFORM].into_iter().find(|(spacing, _)| *spacing == spline.knot_parameterization).map(|(_, bit)| bit)
}

/// Gives each such spline of `doc` the curve acadrust computes for it, so its DXF writer writes that
/// curve, the fit points and the knot spacing, whichever version of acadrust it is. A spline it
/// computes no curve for has its fit points written by every version, and is left as it is.
pub(crate) fn keep_fit_points(doc: &mut CadDocument, limit: usize) -> acadrust::Result<()> {
    // The computed curve is only given in a DXF, so the splines are written to one of their own.
    let mut computed = CadDocument::new();
    let mut copies: Vec<Handle> = Vec::new();
    for entity in doc.entities() {
        let EntityType::Spline(spline) = entity else { continue };
        if spacing_bit(spline).is_some() {
            copies.push(computed.add_entity(EntityType::Spline(Spline { common: EntityCommon::new(), ..spline.clone() }))?);
        }
    }
    if copies.is_empty() {
        return Ok(());
    }
    let dxf = crate::native::spline_dxf(&computed, limit)?;
    let computed = DxfReader::from_reader(Cursor::new(dxf))?.read()?;
    let mut copies = copies.into_iter();
    for entity in doc.entities_mut() {
        let EntityType::Spline(spline) = entity else { continue };
        let Some(bit) = spacing_bit(spline) else { continue };
        let Some(EntityType::Spline(curve)) = copies.next().and_then(|copy| computed.get_entity(copy)) else { continue };
        if curve.control_points.is_empty() {
            continue;
        }
        spline.control_points.clone_from(&curve.control_points);
        spline.knots.clone_from(&curve.knots);
        spline.knot_parameterization = SPACING_IN_DXF_FLAGS;
        spline.dxf_flags = (spline.dxf_flags & !SPACING_BITS) | bit;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DXF of one fit-point spline through `points`, with `flags` in group 70.
    fn fit_spline(flags: i16, points: &[(f64, f64)]) -> Vec<u8> {
        let mut dxf = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
        dxf += &format!("0\nSPLINE\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbSpline\n70\n{flags}\n71\n3\n72\n0\n73\n0\n74\n{}\n", points.len());
        for (x, y) in points {
            dxf += &format!("11\n{x}\n21\n{y}\n31\n0\n");
        }
        (dxf + "0\nENDSEC\n0\nEOF\n").into_bytes()
    }

    /// The spline of `dxf` after a DWG.
    fn through_dwg(dxf: &[u8]) -> Spline {
        let dwg = crate::dxf_to_dwg_as(dxf, "AC1032").unwrap();
        let back = crate::dwg_to_dxf(&dwg).unwrap();
        let doc = DxfReader::from_reader(Cursor::new(back)).unwrap().read().unwrap();
        doc.entities().find_map(|e| if let EntityType::Spline(s) = e { Some(s.clone()) } else { None }).unwrap()
    }

    fn check_fallback(convert: fn(&mut CadDocument, usize) -> acadrust::Result<()>) {
        let points = [(0.0, 0.0), (1.0, 0.0), (1.0, 4.0), (2.0, 4.0)];
        let dwg = crate::dxf_to_dwg_as(&fit_spline(1024 | 8 | UNIFORM.1, &points), "AC1032").unwrap();
        let options = crate::LimitOptions::fixed(crate::Limits::DEFAULT);
        let (dxf, notes) = crate::native::dwg_to_dxf_using(&dwg, options, convert).unwrap();
        assert!(notes.iter().any(|note| note.contains("fit points")), "{notes:?}");
        let back = DxfReader::from_reader(Cursor::new(dxf)).unwrap().read().unwrap();
        assert!(back.entities().any(|e| matches!(e, EntityType::Spline(_))));
    }

    #[test]
    fn a_failed_fit_conversion_at_the_byte_limit_still_writes_the_drawing() {
        // Restrict only the intermediate write so the final DXF and its notes are observable.
        check_fallback(|doc, _| keep_fit_points(doc, 64));
    }

    #[test]
    fn a_failed_fit_conversion_after_a_panic_still_writes_the_drawing() {
        check_fallback(|_, _| panic!("intermediate conversion"));
    }

    #[test]
    fn a_dwgs_fit_splines_keep_their_points_spacing_and_closure() {
        // Fit points 1 and then 4 apart, so each spacing gives other knots.
        let open = [(0.0, 0.0), (1.0, 0.0), (1.0, 4.0), (2.0, 4.0)];
        let closed = [(0.0, 0.0), (1.0, 0.0), (1.0, 4.0), (0.0, 4.0), (0.0, 0.0)];
        for (spacing, second_span) in [(SQUARE_ROOT, 2.0), (UNIFORM, 1.0)] {
            for (points, closure) in [(&open[..], 0), (&closed[..], 1)] {
                let spline = through_dwg(&fit_spline(1024 | 8 | spacing.1 | closure, points));
                let kept: Vec<_> = spline.fit_points.iter().map(|p| (p.x, p.y)).collect();
                assert_eq!(kept, points, "{spacing:?}, closure {closure}");
                assert_eq!(spline.knot_parameterization, spacing.0, "closure {closure}");
                assert_eq!(spline.flags.closed, closure == 1, "{spacing:?}");
                // The curve beside them is the one of that spacing: degree 3, four knots at its start.
                assert_eq!(spline.knots.len(), spline.control_points.len() + 4);
                let span = |i: usize| spline.knots[i + 1] - spline.knots[i];
                assert!((span(4) / span(3) - second_span).abs() < 1e-9, "{spacing:?}: {:?}", spline.knots);
            }
        }
    }
}

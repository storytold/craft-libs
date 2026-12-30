//! Adjust values: where a preset shape's handles are ([MS-ODRAW] §2.3.6.10, `adjustValue` to
//! `adjust8Value`), as the DrawingML preset has them.

/// The units along each side of an OfficeArt shape's own square, whatever the shape's frame.
const UNITS: f64 = 21600.0;

/// The adjust values of the preset for `shape_type`, from the `values` the file states, on a frame
/// of `w` × `h`; none for a shape whose handles aren't translated here, which keeps the preset's.
///
/// OfficeArt stretches a square of 21600 units over the frame, so a value is a fraction of the
/// width or of the height. DrawingML has many of them as 100000ths of the shorter side instead, and
/// some usual values differ, so a shape whose handles were never moved is translated too.
pub fn adjusts(shape_type: u16, values: &[Option<i32>; 8], w: f64, h: f64) -> Vec<f64> {
    let shorter = match w.min(h) {
        shorter if shorter > 0.0 => shorter,
        // A frame with no height, say, has no proportions to keep.
        _ => (w.max(h) / 1000.0).max(f64::MIN_POSITIVE),
    };
    let (w, h) = (w / shorter, h / shorter);
    let at = |i: usize, usual: i32| f64::from(values[i].unwrap_or(usual)) / UNITS;
    // The thickness of a shaft whose edge is this far in.
    let shaft = |i: usize| 1.0 - 2.0 * at(i, 5400);
    let parts = match shape_type {
        // Along a side of the frame: a triangle's tip, a moon's inner edge, a connector's bends.
        5 | 184 | 34 | 38 => vec![at(0, 10800)],
        35 | 39 => vec![at(0, 10800), at(1, 10800)],
        36 | 40 => vec![at(0, 10800), at(1, 10800), at(2, 10800)],
        // The same on every side.
        10 => vec![at(0, 6326)],
        11 | 16 | 23 | 183 => vec![at(0, 5400)],
        21 | 185 => vec![at(0, 3600)],
        57 | 84 | 97 | 98 => vec![at(0, 2700)],
        186 => vec![at(0, 1800)],
        65 => vec![1.0 - at(0, 18900)],
        // A parallelogram's and a hexagon's slant, a can's lid.
        7 | 9 => vec![at(0, 5400) * w],
        22 => vec![at(0, 5400) * h],
        // Block arrows: the shaft, then the head.
        13 | 93 | 94 => vec![shaft(1), (1.0 - at(0, 16200)) * w],
        66 => vec![shaft(1), at(0, 5400) * w],
        67 => vec![shaft(1), (1.0 - at(0, 16200)) * h],
        68 => vec![shaft(1), at(0, 5400) * h],
        69 => vec![shaft(1), at(0, 4320) * w],
        70 => vec![shaft(0), at(1, 4320) * h],
        15 | 55 => vec![(1.0 - at(0, 16200)) * w],
        // Stars: how far in the inner corners are, from the centre in DrawingML.
        58..=60 | 92 => vec![0.5 - at(0, 2700)],
        187 => vec![0.5 - at(0, 8100)],
        // Ribbons: how far the middle hangs, and its width.
        53 => vec![at(1, 2700), 1.0 - 2.0 * at(0, 5400)],
        54 => vec![1.0 - at(1, 18900), 1.0 - 2.0 * at(0, 5400)],
        64 => vec![at(0, 2809), at(1, 10800) - 0.5],
        188 => vec![at(0, 1404), at(1, 10800) - 0.5],
        // Brackets and braces: the bend, then a brace's tip.
        85 | 86 => vec![at(0, 1800) * h],
        87 | 88 => vec![at(0, 1800) * h, at(1, 10800)],
        // A smile's depth.
        96 => vec![at(0, 17520) - 16515.0 / UNITS],
        // Where a speech bubble points, from the middle in DrawingML.
        61..=63 | 106 => vec![at(0, 1350) - 0.5, at(1, 25920) - 0.5],
        // A line callout's points from the tip back to the frame, x before y; the other way round in
        // DrawingML.
        41 | 44 | 47 | 50 => vec![at(3, 4050), at(2, -1800), at(1, 24300), at(0, -8280)],
        178..=181 => vec![at(3, 4050), at(2, -1800), at(1, 24300), at(0, -1800)],
        42 | 45 | 48 | 51 => vec![at(5, 4050), at(4, -1800), at(3, 4050), at(2, -3600), at(1, 24300), at(0, -10080)],
        43 | 46 | 49 | 52 => {
            vec![at(7, 4050), at(6, 23400), at(5, 4050), at(4, 25200), at(3, 21600), at(2, 25200), at(1, 24400), at(0, 23400)]
        }
        _ => vec![],
    };
    parts.into_iter().map(|v| (v * 100_000.0).round()).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// The corners of the outline of `shape_type` with `values`, on a frame, in its 21600 units.
    fn corners(shape_type: u16, values: &[i32], w: f64, h: f64) -> Vec<(f64, f64)> {
        let name = crate::geom::preset_name(shape_type).unwrap();
        let adjusts = adjusts(shape_type, &std::array::from_fn(|i| values.get(i).copied()), w, h);
        let outline = craft_drawingml::preset::build(name, w, h, &adjusts).unwrap();
        let points = outline.paths.iter().flat_map(|p| p.path.elements()).filter_map(|e| e.end_point());
        points.map(|p| (p.x / w * UNITS, p.y / h * UNITS)).collect()
    }

    /// A shape has a corner where the file puts its handle, whichever side of its frame is longer.
    #[test]
    fn a_shape_keeps_its_handles() {
        let shapes: [(u16, &[i32], (f64, f64)); 26] = [
            (5, &[4000], (4000.0, 0.0)),
            (7, &[4000], (4000.0, 0.0)),
            (9, &[4000], (4000.0, 0.0)),
            (13, &[12000, 3000], (12000.0, 3000.0)),
            (93, &[12000, 3000], (12000.0, 3000.0)),
            (94, &[12000, 3000], (12000.0, 3000.0)),
            (66, &[9000, 3000], (9000.0, 3000.0)),
            (67, &[12000, 3000], (3000.0, 12000.0)),
            (68, &[9000, 3000], (3000.0, 9000.0)),
            (69, &[7000, 3000], (7000.0, 3000.0)),
            (70, &[3000, 7000], (3000.0, 7000.0)),
            (15, &[12000], (12000.0, 0.0)),
            (55, &[12000], (12000.0, 0.0)),
            (87, &[1000, 6000], (0.0, 6000.0)),
            (88, &[1000, 6000], (21600.0, 6000.0)),
            (34, &[5000], (5000.0, 21600.0)),
            (53, &[4000, 2000], (4000.0, 2000.0)),
            (54, &[4000, 19000], (4000.0, 19000.0)),
            // A wave's second handle is the middle of its bottom edge, which starts this far in.
            (64, &[3000, 12000], (2400.0, 18600.0)),
            (188, &[2000, 12000], (2400.0, 19600.0)),
            (61, &[25000, 3000], (25000.0, 3000.0)),
            (62, &[25000, 3000], (25000.0, 3000.0)),
            (63, &[25000, 3000], (25000.0, 3000.0)),
            (47, &[-5000, 15000, -3000, 9000], (-5000.0, 15000.0)),
            // Never moved: the usual place in this format.
            (13, &[], (16200.0, 5400.0)),
            (61, &[], (1350.0, 25920.0)),
        ];
        for (shape_type, values, (x, y)) in shapes {
            for (w, h) in [(100.0, 100.0), (300.0, 100.0), (100.0, 300.0), (1800.0, 1.0)] {
                let corners = corners(shape_type, values, w, h);
                let there = corners.iter().any(|c| (c.0 - x).abs() < 1.0 && (c.1 - y).abs() < 1.0);
                assert!(there, "type {shape_type} on {w} × {h}: no corner at {x}, {y} in {corners:?}");
            }
        }
    }

    /// A star's inner corners are as far from its middle as its handle.
    #[test]
    fn a_star_keeps_its_handle() {
        for shape_type in [58, 59, 60, 92, 187] {
            for (w, h) in [(100.0, 100.0), (300.0, 100.0)] {
                let inner = corners(shape_type, &[4000], w, h).iter().map(|c| (c.0 - 10800.0).hypot(c.1 - 10800.0)).fold(f64::MAX, f64::min);
                assert!((inner - 6800.0).abs() < 1.0, "type {shape_type} on {w} × {h}: {inner}");
            }
        }
    }

    /// Handles and frames no real file has give numbers all the same.
    #[test]
    fn extreme_handles_are_finite() {
        for shape_type in 0..=255 {
            for value in [i32::MIN, 0, i32::MAX] {
                for (w, h) in [(0.0, 0.0), (0.0, 1e9), (1e9, 1e-9)] {
                    assert!(adjusts(shape_type, &[Some(value); 8], w, h).iter().all(|v| v.is_finite()));
                }
            }
        }
    }
}

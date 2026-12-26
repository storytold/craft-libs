//! The frame of a region (FRAMERGN, FRAMEREGION): the band inside its edge that vertical strokes of
//! one width and horizontal strokes of one height cover.

use std::collections::HashMap;

use crate::combine::MAX_REGION_RECTS;

/// Rectangles that the strokes of one direction may take.
pub(crate) const MAX_STROKES: usize = 8 * MAX_REGION_RECTS;

/// Rectangles `[x0, y0, x1, y1]`, each with a positive area, that together cover the frame of the
/// region that `rects` (positive areas too, overlaps allowed) make. None when the frame takes more
/// than [`MAX_STROKES`] of them in one direction, or when `work` refuses the steps, which it is
/// asked for before they are done.
pub(crate) fn frame(rects: &[[f64; 4]], width: f64, height: f64, work: &mut dyn FnMut(usize) -> bool) -> Option<Vec<[f64; 4]>> {
    let turned = |r: &[f64; 4]| [r[1], r[0], r[3], r[2]];
    let mut out = Vec::new();
    vertical_strokes(rects, width, work, &mut out)?;
    let mut across = Vec::new();
    vertical_strokes(&rects.iter().map(turned).collect::<Vec<_>>(), height, work, &mut across)?;
    out.extend(across.iter().map(turned));
    Some(out)
}

/// The parts of the region within `width` of an edge to their left or right. The region is read in
/// rows between the tops and bottoms of its rectangles; a part that goes on in the next row is one
/// rectangle.
fn vertical_strokes(rects: &[[f64; 4]], width: f64, work: &mut dyn FnMut(usize) -> bool, out: &mut Vec<[f64; 4]>) -> Option<()> {
    if width <= 0.0 {
        return Some(());
    }
    if !work(rects.len()) {
        return None;
    }
    let mut rows: Vec<f64> = rects.iter().flat_map(|r| [r[1], r[3]]).collect();
    rows.sort_by(f64::total_cmp);
    rows.dedup();
    let mut waiting = rects.to_vec();
    waiting.sort_by(|a, b| b[1].total_cmp(&a[1]));
    // The rectangles that reach into the row, from left to right.
    let mut open: Vec<[f64; 4]> = Vec::new();
    // Where each stroke of the rows before is in `out`, by its left and right side.
    let mut last: HashMap<[u64; 2], usize> = HashMap::new();
    for row in rows.windows(2) {
        let (top, bottom) = (row[0], row[1]);
        open.retain(|r| r[3] > top);
        let reached = open.len();
        while let Some(r) = waiting.pop_if(|r| r[1] <= top) {
            open.push(r);
        }
        if !work(open.len() + 1) {
            return None;
        }
        if open.len() > reached {
            open.sort_by(|a, b| a[0].total_cmp(&b[0]));
        }
        let mut stroke = |x0: f64, x1: f64| {
            let sides = [x0.to_bits(), x1.to_bits()];
            if let Some(before) = last.get(&sides).and_then(|i| out.get_mut(*i)).filter(|r| r[3] == top) {
                before[3] = bottom;
                return Some(());
            }
            last.insert(sides, out.len());
            out.push([x0, top, x1, bottom]);
            (out.len() <= MAX_STROKES).then_some(())
        };
        let mut strokes = |[l, r]: [f64; 2]| {
            if r - l <= 2.0 * width {
                return stroke(l, r);
            }
            stroke(l, l + width)?;
            stroke(r - width, r)
        };
        let mut span: Option<[f64; 2]> = None;
        for r in &open {
            match &mut span {
                Some(s) if r[0] <= s[1] => s[1] = s[1].max(r[2]),
                _ => {
                    if let Some(s) = span.replace([r[0], r[2]]) {
                        strokes(s)?;
                    }
                }
            }
        }
        if let Some(s) = span {
            strokes(s)?;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framed(rects: &[[f64; 4]], width: f64, height: f64) -> Vec<[f64; 4]> {
        frame(rects, width, height, &mut |_| true).unwrap()
    }

    #[test]
    fn a_stroke_goes_on_through_the_rows_of_a_region() {
        // Two rectangles, one above the other, are framed as one, and a gap in a row has edges.
        assert_eq!(framed(&[[0.0, 0.0, 10.0, 5.0], [0.0, 5.0, 10.0, 20.0]], 1.0, 0.0), [[0.0, 0.0, 1.0, 20.0], [9.0, 0.0, 10.0, 20.0]]);
        assert_eq!(
            framed(&[[0.0, 0.0, 10.0, 5.0], [20.0, 0.0, 30.0, 5.0]], 1.0, 0.0),
            [[0.0, 0.0, 1.0, 5.0], [9.0, 0.0, 10.0, 5.0], [20.0, 0.0, 21.0, 5.0], [29.0, 0.0, 30.0, 5.0]]
        );
        // Overlapping rectangles have no edge between them.
        assert_eq!(framed(&[[0.0, 0.0, 10.0, 5.0], [6.0, 0.0, 30.0, 5.0]], 1.0, 0.0), [[0.0, 0.0, 1.0, 5.0], [29.0, 0.0, 30.0, 5.0]]);
        assert_eq!(framed(&[[0.0, 0.0, 10.0, 5.0]], 0.0, 1.0), [[0.0, 0.0, 10.0, 1.0], [0.0, 4.0, 10.0, 5.0]]);
        assert!(framed(&[[0.0, 0.0, 10.0, 5.0]], 0.0, 0.0).is_empty());
    }

    #[test]
    fn a_frame_of_too_many_strokes_and_one_without_the_work_for_it_are_refused() {
        // A comb: `teeth` teeth beside each other in `rows` rows that no two share an edge.
        let comb = |teeth: usize, rows: usize| -> Vec<[f64; 4]> {
            let teeth = (0..teeth).map(|i| [i as f64 * 10.0, 0.0, i as f64 * 10.0 + 5.0, 2.0 * rows as f64]);
            // Each row's own rectangle moves the first tooth's left edge.
            let shift = (0..rows).map(|j| [-1.0 - j as f64, 2.0 * j as f64, 0.0, 2.0 * j as f64 + 2.0]);
            teeth.chain(shift).collect()
        };
        // Two strokes a tooth, and one a row for the left edge that moves.
        assert_eq!(framed(&comb(3, 4), 1.0, 0.0).len(), 2 * 2 + 1 + 4);
        let half = MAX_STROKES / 2;
        let beside = |n: usize| -> Vec<[f64; 4]> { (0..n).map(|i| [i as f64 * 10.0, 0.0, i as f64 * 10.0 + 5.0, 5.0]).collect() };
        assert_eq!(framed(&beside(half), 1.0, 0.0).len(), MAX_STROKES);
        assert!(frame(&beside(half + 1), 1.0, 0.0, &mut |_| true).is_none());
        // One rectangle: a step to read it and two for its row.
        let steps = |most: usize| {
            let mut left = most;
            frame(&[[0.0, 0.0, 10.0, 5.0]], 1.0, 0.0, &mut |n| left.checked_sub(n).map(|l| left = l).is_some()).is_some()
        };
        assert!(steps(3) && !steps(2));
    }
}

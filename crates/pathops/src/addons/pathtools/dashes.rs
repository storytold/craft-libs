//! Divide into Dashes: a subpath (or some of its segments) cut into open pieces of a given length
//! measured along the curve, with gaps of a given length between them.

use std::collections::BTreeSet;

use craft_geom::{Anchor, AnchorKind, SubPath};
use kurbo::{CubicBez, ParamCurveArclen};

use super::{ACCURACY, SAME_LENGTH, TINY, part};

/// What a piece [`divide_dashes`] cuts is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Dash,
    /// The stretch between two dashes.
    Gap,
    /// A stretch of segments that weren't to be divided, as it was.
    Rest,
}

/// How [`divide_dashes`] measures.
/// A boundary within a billionth of a point of an anchor is placed at that anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DashSpec {
    /// Each dash's length (pt), more than 0.
    pub dash: f64,
    /// Each gap's length (pt), 0 or more (0: the dashes touch).
    pub gap: f64,
    /// Fit to corners and ends: every run between corners and ends holds a whole number of dashes
    /// (and the gaps between them), all stretched or squeezed alike so it starts and ends on a
    /// dash; a closed subpath with no corner holds whole periods. Otherwise the lengths are exact
    /// and the last piece of each run is what is left. A rest shorter than a ten-thousandth of a
    /// point belongs to the piece before it, so a piece divided again by the same lengths stays whole.
    /// A dash shorter than a five-thousandth of a point lowers this limit to half of its length, and
    /// so does such a gap, unless it is 0.
    pub fit: bool,
}

/// `sp` cut into open pieces in order along it: the segments `segments` picks (all when `None`)
/// cut into dashes and gaps as `spec` says, the dash pattern running on across the picked
/// segments that follow one another, and each stretch of segments not picked as one piece. `None`
/// when that would make more than `room` pieces, or `spec` is no pattern (lengths not finite, a
/// dash not more than 0, a negative gap).
pub fn divide_dashes(sp: &SubPath, segments: Option<&BTreeSet<usize>>, spec: DashSpec, room: usize) -> Option<Vec<(SubPath, Piece)>> {
    let DashSpec { dash, gap, fit } = spec;
    if !(dash.is_finite() && gap.is_finite() && dash > TINY && gap >= 0.0) {
        return None;
    }
    let n = sp.segment_count();
    let picked = |k: usize| segments.is_none_or(|s| s.contains(&k));
    if !(0..n).any(picked) {
        return (room > 0).then(|| vec![(sp.clone(), Piece::Rest)]);
    }
    // An anchor between two segments where the outline turns: a corner a fitted run ends at.
    let corner = |i: usize| sp.anchors.get(i).is_some_and(|a| Anchor::with_handles(a.p, a.h_in, a.h_out).kind != AnchorKind::Smooth);
    // A closed subpath starts where picked and unpicked segments meet, else (fitting) at a corner.
    let start = if sp.closed {
        (0..n).find(|&k| picked(k) != picked((k + n - 1) % n)).or_else(|| (0..n).find(|&k| fit && corner(k))).unwrap_or(0)
    } else {
        0
    };
    // Runs of segments alike; a fitted picked run also ends at each corner.
    let mut runs: Vec<(bool, Vec<usize>)> = vec![];
    for k in (0..n).map(|i| (start + i) % n) {
        let p = picked(k);
        match runs.last_mut() {
            Some((q, segs)) if *q == p && !(p && fit && corner(k)) => segs.push(k),
            _ => runs.push((p, vec![k])),
        }
    }
    let whole_loop = sp.closed && runs.len() == 1 && !(fit && corner(start));
    let mut out = vec![];
    let mut piece = vec![];
    for (p, segs) in runs {
        if !p {
            let curves: Vec<CubicBez> = segs.iter().map(|&k| sp.segment(k)).collect();
            add_piece(&mut out, &curves, Piece::Rest, room)?;
            continue;
        }
        let mut measured: Vec<_> = segs
            .iter()
            .map(|&k| {
                let curve = sp.segment(k);
                let length = curve.arclen(ACCURACY);
                (curve, length, 0.0)
            })
            .collect();
        let len: f64 = measured.iter().map(|(_, length, _)| length).sum();
        if !(len.is_finite() && len > TINY) {
            continue;
        }
        // An anchor can split a very short piece into parts that are too short to cut, so each anchor inside the run allows
        // one more here. `add_piece` checks the number of the pieces that are cut.
        let most = room.checked_sub(out.len())?.saturating_add(segs.len() - 1);
        let cuts = spans(len, spec, whole_loop, most)?;
        let mut cursor = 0;
        let mut from = 0.0;
        for (_, length, start) in &mut measured {
            *start = from;
            from += *length;
        }
        for (a, b, kind) in cuts {
            piece.clear();
            let mut j = cursor;
            while let Some((c, l, s0)) = measured.get(j) {
                let (l, s0) = (*l, *s0);
                if s0 >= b - TINY {
                    break;
                }
                // `b - s0` can round to less than the length of a segment that ends at `b`.
                let (t0, t1) = ((a - s0).max(0.0), if b >= s0 + l { l } else { (b - s0).min(l) });
                if t1 - t0 > TINY {
                    let at = |d: f64| {
                        // The sums of the lengths round: this close to an anchor is the anchor.
                        if d <= TINY {
                            0.0
                        } else if d >= l - TINY {
                            1.0
                        } else {
                            super::inv_arclen(c, d, l)
                        }
                    };
                    piece.push(part(c, at(t0), at(t1)));
                }
                if s0 + l > b + TINY {
                    break;
                }
                j += 1;
            }
            cursor = j;
            add_piece(&mut out, &piece, kind, room)?;
        }
    }
    Some(out)
}

/// Adds the piece that `curves` make to `out`, and nothing when there are no curves; `None` when `out` holds `room` pieces
/// already.
fn add_piece(out: &mut Vec<(SubPath, Piece)>, curves: &[CubicBez], kind: Piece, room: usize) -> Option<()> {
    if let Some(sp) = from_cubics(curves) {
        if out.len() >= room {
            return None;
        }
        out.push((sp, kind));
    }
    Some(())
}

/// The pieces (start, end along the run, kind) of a run `len` long; `None` past `room` pieces. A piece no longer than `TINY`
/// is never cut and does not count toward `room`.
fn spans(len: f64, DashSpec { dash, gap, fit }: DashSpec, whole_loop: bool, room: usize) -> Option<Vec<(f64, f64, Piece)>> {
    if fit {
        return fitted_spans(len, dash, gap, whole_loop, room);
    }
    // What is left past `end` is no piece of its own: the length measured and the sum of many pieces are not exact. A run,
    // a dash or a gap that is very short itself still makes a piece. A rest shorter than `TINY` is never cut.
    let shortest = if gap > TINY { SAME_LENGTH.min(gap / 2.0) } else { SAME_LENGTH };
    let end = len - (len * 1e-9).max(shortest).min(dash.min(len) / 2.0).max(TINY);
    // Count whole periods using an upper bound on how far their steps can advance with rounding.
    // If this bound overflows, the loop checks the piece limit.
    let steps_per_period = if gap > 0.0 { 2.0 } else { 1.0 };
    let pieces_per_period = if gap > TINY { 2 } else { 1 };
    let period = dash + gap + steps_per_period * (end * f64::EPSILON);
    if (end / period).floor() > (room / pieces_per_period) as f64 {
        return None;
    }
    let mut out = vec![];
    let (mut at, mut on, mut counted) = (0.0, true, 0);
    #[expect(clippy::while_float, reason = "every dash checks the piece limit, and at most one gap follows each dash")]
    while at < end {
        let step = if on { dash } else { gap };
        if step > 0.0 {
            let to = (at + step).min(len);
            let to = if to >= end { len } else { to };
            if on || to - at > TINY {
                if counted == room {
                    return None;
                }
                counted += 1;
            }
            out.push((at, to, if on { Piece::Dash } else { Piece::Gap }));
            at = to;
        }
        on = !on;
    }
    Some(out)
}

/// The pieces of a run that holds a whole number of dashes, as [`spans`] gives them: the lengths are stretched or squeezed
/// alike, an open run ends with a dash and a loop with a gap. The count of the pieces is exact, and the last one ends at
/// `len`. There are none when the dashes and the gaps are all too short to cut.
fn fitted_spans(len: f64, dash: f64, gap: f64, whole_loop: bool, room: usize) -> Option<Vec<(f64, f64, Piece)>> {
    let period = dash + gap;
    if !period.is_finite() {
        return None;
    }
    let count = if whole_loop { len / period } else { (len + gap) / period }.round();
    if !count.is_finite() || count >= usize::MAX as f64 + 1.0 {
        return None;
    }
    let count = count.max(1.0);
    let dashes = count as usize;
    // An open run has one fewer gap than dashes, and a loop has one gap per dash.
    let gaps = if gap > 0.0 { dashes - usize::from(!whole_loop) } else { 0 };
    let pieces = dashes.checked_add(gaps)?;
    let pattern_len = if whole_loop { count * period } else { count * dash + (count - 1.0) * gap };
    let scale = len / pattern_len;
    if !(pattern_len.is_finite() && scale.is_finite() && scale > 0.0) {
        return None;
    }
    let dash = dash * scale;
    let gap = if gaps > 0 { gap * scale } else { 0.0 };
    if !(dash.is_finite() && gap.is_finite()) {
        return None;
    }
    // Squeezing can make a dash or a gap too short to cut.
    let counted = if dash > TINY { dashes } else { 0 } + if gap > TINY { gaps } else { 0 };
    if counted > room {
        return None;
    }
    let mut out = vec![];
    if counted == 0 {
        return Some(out);
    }
    out.try_reserve_exact(pieces).ok()?;
    let mut at = 0.0;
    // Measure each boundary from the start of the run and place the last boundary at its end.
    for i in 0..pieces {
        let (index, on) = if gaps > 0 { (i / 2, i.is_multiple_of(2)) } else { (i, true) };
        let to = if i == pieces - 1 { len } else { (index + 1) as f64 * dash + (index + usize::from(!on)) as f64 * gap };
        if !to.is_finite() {
            return None;
        }
        let to = to.min(len);
        out.push((at, to, if on { Piece::Dash } else { Piece::Gap }));
        at = to;
    }
    Some(out)
}

/// An open subpath through cubic segments that follow one another; `None` for none.
fn from_cubics(cs: &[CubicBez]) -> Option<SubPath> {
    let (first, last) = (cs.first()?, cs.last()?);
    let mut anchors = vec![Anchor::with_handles(first.p0, first.p0, first.p1)];
    anchors.extend(cs.windows(2).filter_map(|w| match w {
        [a, b] => Some(Anchor::with_handles(b.p0, a.p2, b.p1)),
        _ => None,
    }));
    anchors.push(Anchor::with_handles(last.p3, last.p2, last.p3));
    Some(SubPath::new(anchors, false))
}

#[cfg(test)]
mod tests {
    use kurbo::Point;

    use super::*;

    fn line(len: f64) -> SubPath {
        SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(len, 0.0)], false)
    }

    fn length(sp: &SubPath) -> f64 {
        (0..sp.segment_count()).map(|k| sp.segment(k).arclen(ACCURACY)).sum()
    }

    fn lengths(pieces: &[(SubPath, Piece)]) -> Vec<(i64, Piece)> {
        pieces.iter().map(|(s, k)| ((length(s) * 1000.0).round() as i64, *k)).collect()
    }

    const EXACT: DashSpec = DashSpec { dash: 10.0, gap: 0.0, fit: false };

    #[test]
    fn a_line_is_cut_into_dashes_and_gaps() {
        let p = divide_dashes(&line(35.0), None, EXACT, 100).unwrap();
        assert_eq!(lengths(&p), [(10_000, Piece::Dash), (10_000, Piece::Dash), (10_000, Piece::Dash), (5_000, Piece::Dash)]);
        assert_eq!(p[0].0.anchors[1].p, p[1].0.anchors[0].p, "touching");
        assert!(p[1].0.anchors[0].p.distance(Point::new(10.0, 0.0)) < 1e-6);
        let p = divide_dashes(&line(35.0), None, DashSpec { gap: 5.0, ..EXACT }, 100).unwrap();
        let kinds: Vec<Piece> = p.iter().map(|(_, k)| *k).collect();
        assert_eq!(kinds, [Piece::Dash, Piece::Gap, Piece::Dash, Piece::Gap, Piece::Dash]);
        assert_eq!(lengths(&p)[4], (5_000, Piece::Dash));
    }

    #[test]
    fn fitting_stretches_the_pattern_to_start_and_end_on_a_dash() {
        // 35 with 10 + 5: three dashes and two gaps, squeezed from 40 to 35.
        let p = divide_dashes(&line(35.0), None, DashSpec { dash: 10.0, gap: 5.0, fit: true }, 100).unwrap();
        let (d, g) = ((8_750, Piece::Dash), (4_375, Piece::Gap));
        assert_eq!(lengths(&p), [d, g, d, g, d]);
        // A square: each side its own run, each starting and ending on a dash.
        let sq = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(30.0, 0.0), Point::new(30.0, 30.0), Point::new(0.0, 30.0)], true);
        let p = divide_dashes(&sq, None, DashSpec { dash: 7.0, gap: 0.0, fit: true }, 100).unwrap();
        assert_eq!(p.len(), 16, "four dashes of 7.5 on each side");
        assert!(lengths(&p).iter().all(|(l, k)| *l == 7_500 && *k == Piece::Dash));
    }

    /// An unfitted run uses one piece when the first dash reaches the end or absorbs a short remainder.
    #[test]
    fn an_unfitted_run_fits_a_single_dash() {
        let spec = DashSpec { gap: 5.0, ..EXACT };
        for len in [10.0, 10.00009] {
            let sp = line(len);
            assert_eq!(divide_dashes(&sp, None, spec, 1).unwrap(), [(sp, Piece::Dash)]);
        }
        assert!(divide_dashes(&line(10.00011), None, spec, 1).is_none());
    }

    #[test]
    fn an_unfitted_run_counts_dashes_and_gaps_toward_room() {
        let spec = DashSpec { dash: 100.0, gap: 1.0, fit: false };
        assert_eq!(spans(202.0, spec, false, 4).unwrap().len(), 4);
        assert!(spans(202.0, spec, false, 3).is_none());
        assert!(spans(100_000_000.0, spec, false, 1_000_000).is_none());

        let spec = DashSpec { dash: 1e308, gap: 1e308, fit: false };
        assert_eq!(spans(100.0, spec, false, 1).unwrap(), [(0.0, 100.0, Piece::Dash)]);
        assert!(spans(1.5e308, spec, false, 1).is_none());
    }

    /// A stretch of segments that are not divided is a piece that counts toward `room`, before and after the dashes and when
    /// nothing is divided.
    #[test]
    fn a_stretch_that_is_not_divided_counts_toward_room() {
        let sp = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 20.0)], false);
        let (dash, gap, rest) = ((10_000, Piece::Dash), (5_000, Piece::Gap), |l: i64| (l, Piece::Rest));
        for (segment, spec, expected) in [
            (Some(0), DashSpec { gap: 5.0, ..EXACT }, vec![dash, rest(20_000)]),
            (Some(0), EXACT, vec![dash, rest(20_000)]),
            (Some(0), DashSpec { gap: 5.0, fit: true, ..EXACT }, vec![dash, rest(20_000)]),
            (Some(1), DashSpec { gap: 5.0, ..EXACT }, vec![rest(10_000), dash, gap, (5_000, Piece::Dash)]),
            (None, EXACT, vec![rest(30_000)]),
        ] {
            let picked: BTreeSet<usize> = segment.into_iter().collect();
            let pieces = divide_dashes(&sp, Some(&picked), spec, expected.len()).unwrap();
            assert_eq!(lengths(&pieces), expected, "segment {segment:?}, {spec:?}");
            assert!(divide_dashes(&sp, Some(&picked), spec, expected.len() - 1).is_none(), "segment {segment:?}, {spec:?}");
        }
    }

    /// Dashes and gaps of a billionth of a point or less are not cut, so they do not count toward `room`. The same holds
    /// for a gap that an anchor splits into two parts of that length.
    #[test]
    fn a_length_too_short_to_cut_does_not_count_toward_room() {
        let dash = (10_000, Piece::Dash);
        for (ends, spec, expected) in [
            // Fitting squeezes the two dashes to less than a billionth of a point, and the gap between them is cut.
            (vec![0.6], DashSpec { dash: 1.1e-9, gap: 1.0, fit: true }, vec![(600, Piece::Gap)]),
            (vec![30.0], DashSpec { gap: 5e-10, fit: true, ..EXACT }, vec![dash; 3]),
            (vec![30.0], DashSpec { gap: 5e-10, ..EXACT }, vec![dash; 3]),
            (vec![10.0 + 7.5e-10, 20.0], DashSpec { gap: 1.5e-9, ..EXACT }, vec![dash; 2]),
        ] {
            let points: Vec<Point> = std::iter::once(0.0).chain(ends).map(|x| Point::new(x, 0.0)).collect();
            let sp = SubPath::polyline(&points, false);
            let pieces = divide_dashes(&sp, None, spec, expected.len()).unwrap();
            assert_eq!(lengths(&pieces), expected, "{spec:?}");
            assert!(divide_dashes(&sp, None, spec, expected.len() - 1).is_none(), "{spec:?}");
        }
        // Nothing of this run is long enough to cut.
        assert_eq!(spans(1.7e-9, DashSpec { dash: 1.1e-9, gap: 0.0, fit: true }, false, 0).unwrap(), []);
    }

    #[test]
    fn a_fitted_run_with_one_dash_does_not_scale_the_gap() {
        let spec = DashSpec { dash: 1.0, gap: 1e307, fit: true };
        assert_eq!(spans(1000.0, spec, false, 1).unwrap(), [(0.0, 1000.0, Piece::Dash)]);
    }

    /// A fitted run has the exact number of pieces and ends with a dash a few billionths of a point long.
    #[test]
    fn a_fitted_line_ends_on_a_very_short_dash() {
        let len = 20_000.0;
        let spec = DashSpec { dash: 5e-9, gap: 2.0, fit: true };
        let count = 2 * 10_001 - 1;
        let pieces = spans(len, spec, false, count).unwrap();
        assert_eq!(pieces.len(), count);
        assert_eq!(pieces[0].0, 0.0);
        assert!(pieces.windows(2).all(|pair| pair[0].1 == pair[1].0));
        for (i, &(start, end, kind)) in pieces.iter().enumerate() {
            let (expected_len, expected_kind) = if i.is_multiple_of(2) { (spec.dash, Piece::Dash) } else { (spec.gap, Piece::Gap) };
            assert_eq!(kind, expected_kind);
            assert!((end - start - expected_len).abs() < 1e-8 * expected_len + 1e-11);
        }
        assert_eq!(pieces.last().unwrap().1, len);
        assert!(spans(len, spec, false, count - 1).is_none());
    }

    /// A fitted pattern is rejected when the lengths used to fit it overflow.
    #[test]
    fn a_fitted_pattern_must_have_a_finite_length() {
        let spec = DashSpec { dash: 1e308, gap: 1e308, fit: true };
        assert!(spans(100.0, spec, true, 2).is_none());
        assert!(spans(f64::MAX, DashSpec { gap: 0.0, ..spec }, true, 2).is_none());
        assert!(spans(f64::MAX, DashSpec { dash: 1.0, ..spec }, false, 2).is_none());
    }

    #[test]
    fn a_curve_is_measured_along_it() {
        let arc = SubPath::new(
            vec![
                Anchor::with_handles(Point::new(0.0, 0.0), Point::new(0.0, 0.0), Point::new(0.0, 55.0)),
                Anchor::with_handles(Point::new(100.0, 100.0), Point::new(45.0, 100.0), Point::new(100.0, 100.0)),
            ],
            false,
        );
        let total = length(&arc);
        let p = divide_dashes(&arc, None, EXACT, 1000).unwrap();
        assert_eq!(p.len(), (total / 10.0).ceil() as usize);
        assert!(p.iter().rev().skip(1).all(|(s, _)| (length(s) - 10.0).abs() < 1e-4));
        assert!((p.iter().map(|(s, _)| length(s)).sum::<f64>() - total).abs() < 1e-4);
    }

    /// The segments inside a dash have their own handles, to the bit.
    #[test]
    fn a_dash_keeps_the_whole_segments_in_it() {
        let p = Point::new;
        let anchors = vec![
            Anchor::with_handles(p(0.1, 0.7), p(0.1, 0.7), p(3.3, 19.1)),
            Anchor::with_handles(p(20.3, 21.7), p(11.9, 21.7), p(27.7, 25.3)),
            Anchor::with_handles(p(41.9, 3.1), p(37.3, 13.9), p(41.9, 3.1)),
        ];
        let sp = SubPath::new(anchors, false);
        let pieces = divide_dashes(&sp, None, DashSpec { dash: 1000.0, ..EXACT }, 100).unwrap();
        assert_eq!(pieces, [(sp, Piece::Dash)]);
        // Also at the end of a path so long that its length rounds by more than the shortest distance.
        let long = SubPath::polyline(&[p(0.0, 0.0), p(1e8, 0.0), p(1e8, 1.1)], false);
        let pieces = divide_dashes(&long, None, DashSpec { dash: 1e9, ..EXACT }, 100).unwrap();
        assert_eq!(pieces, [(long, Piece::Dash)]);
    }

    /// Each piece of a curve, divided again by the lengths that made it, comes back to the bit as one dash.
    #[test]
    fn a_piece_divided_again_by_the_same_lengths_stays_whole() {
        let p = Point::new;
        let curve = SubPath::new(
            vec![
                Anchor::with_handles(p(0.0, 0.0), p(0.0, 0.0), p(300.0, 20.0)),
                Anchor::with_handles(p(120.0, 250.0), p(-90.0, 200.0), p(210.0, 275.0)),
                Anchor::with_handles(p(400.0, 90.0), p(390.0, 400.0), p(400.0, 90.0)),
            ],
            false,
        );
        for (dash, gap) in [(7.3, 0.0), (10.0, 0.0), (31.7, 0.0), (10.0, 3.1), (7.3, 12.9)] {
            let spec = DashSpec { dash, gap, fit: false };
            let pieces = divide_dashes(&curve, None, spec, 1000).unwrap();
            assert!(pieces.len() > 20, "dash {dash}, gap {gap}: {}", pieces.len());
            for (piece, kind) in pieces {
                // A gap longer than a dash is divided in its turn.
                if kind == Piece::Gap && gap > dash {
                    continue;
                }
                assert_eq!(divide_dashes(&piece, None, spec, 1000).unwrap(), [(piece, Piece::Dash)], "dash {dash}, gap {gap}");
            }
        }
    }

    /// A rest shorter than a ten-thousandth of a point is a part of the last dash, and a longer one is a piece. A run or
    /// a dash that is that short itself still makes pieces, and the last one ends where the run does. The run is divided
    /// when exactly as many pieces as it makes are allowed.
    #[test]
    fn a_rest_shorter_than_a_ten_thousandth_of_a_point_belongs_to_the_last_dash() {
        for (len, dash, count) in [
            (20.0, 10.0, 2),
            (20.0 + 9e-5, 10.0, 2),
            (20.0 + 1.1e-4, 10.0, 3),
            (5e-5, 10.0, 1),
            (1e-8, 10.0, 1),
            (4e-5, 1e-5, 4),
            (4.4e-5, 1e-5, 4),
            (4.6e-5, 1e-5, 5),
            (2.4e-9, 1.5e-9, 1),
        ] {
            let pieces = divide_dashes(&line(len), None, DashSpec { dash, ..EXACT }, count).unwrap();
            assert_eq!(pieces.len(), count, "{len} by {dash}");
            assert_eq!(pieces[count - 1].0.anchors.last().unwrap().p, Point::new(len, 0.0), "{len} by {dash}");
        }
    }

    /// A gap shorter than a ten-thousandth of a point is a piece also at the end of a run. Less than half of it is a part
    /// of the dash before it.
    #[test]
    fn a_very_short_gap_at_the_end_of_a_run_is_a_piece() {
        let gap = 5e-5;
        for (rest, count) in [(gap, 2), (0.6 * gap, 2), (0.4 * gap, 1)] {
            let len = 10.0 + rest;
            let pieces = divide_dashes(&line(len), None, DashSpec { gap, ..EXACT }, 100).unwrap();
            let kinds: Vec<Piece> = pieces.iter().map(|(_, kind)| *kind).collect();
            assert_eq!(kinds, [Piece::Dash, Piece::Gap][..count], "a rest of {rest}");
            assert_eq!(pieces[count - 1].0.anchors.last().unwrap().p, Point::new(len, 0.0), "a rest of {rest}");
        }
    }

    /// A fitted loop holds whole periods, so its last gap stays also when it is shorter than a ten-thousandth of a point.
    #[test]
    fn a_fitted_loop_keeps_a_very_short_last_gap() {
        let (p, k) = (Point::new, 11.0);
        let circle = SubPath::new(
            vec![
                Anchor::with_handles(p(20.0, 0.0), p(20.0, -k), p(20.0, k)),
                Anchor::with_handles(p(0.0, 20.0), p(k, 20.0), p(-k, 20.0)),
                Anchor::with_handles(p(-20.0, 0.0), p(-20.0, k), p(-20.0, -k)),
                Anchor::with_handles(p(0.0, -20.0), p(-k, -20.0), p(k, -20.0)),
            ],
            true,
        );
        let pieces = divide_dashes(&circle, None, DashSpec { dash: 10.0, gap: 5e-5, fit: true }, 100).unwrap();
        let kinds: Vec<Piece> = pieces.iter().map(|(_, kind)| *kind).collect();
        assert_eq!(kinds, [Piece::Dash, Piece::Gap].repeat(13));
    }

    #[test]
    fn zero_gap_dashes_touch_at_a_nearby_anchor() {
        let join = Point::new(3.0, 0.0);
        let sp = SubPath::polyline(&[Point::new(0.0, 0.0), join, Point::new(6.0, 0.0)], false);
        for dash in [3.0 - 5e-10, 3.0 + 5e-10] {
            let pieces = divide_dashes(&sp, None, DashSpec { dash, ..EXACT }, 100).unwrap();
            assert_eq!(pieces.len(), 2, "dash length {dash}");
            assert_eq!(pieces[0].0.anchors.last().unwrap().p, join, "dash length {dash}");
            assert_eq!(pieces[1].0.anchors.first().unwrap().p, join, "dash length {dash}");
        }
    }

    #[test]
    fn only_the_picked_segments_are_divided() {
        // Three sides of 20; the middle one picked.
        let u = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(20.0, 0.0), Point::new(20.0, 20.0), Point::new(0.0, 20.0)], false);
        let p = divide_dashes(&u, Some(&BTreeSet::from([1])), EXACT, 100).unwrap();
        assert_eq!(lengths(&p), [(20_000, Piece::Rest), (10_000, Piece::Dash), (10_000, Piece::Dash), (20_000, Piece::Rest)]);
        // Closed: the unpicked rest is one piece round the start.
        let sq = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(20.0, 0.0), Point::new(20.0, 20.0), Point::new(0.0, 20.0)], true);
        let p = divide_dashes(&sq, Some(&BTreeSet::from([1])), EXACT, 100).unwrap();
        assert_eq!(lengths(&p), [(10_000, Piece::Dash), (10_000, Piece::Dash), (60_000, Piece::Rest)]);
        assert!(p.iter().all(|(s, _)| !s.closed));
    }

    #[test]
    fn too_many_pieces_or_no_pattern_is_none() {
        assert!(divide_dashes(&line(1000.0), None, EXACT, 99).is_none());
        assert!(divide_dashes(&line(1000.0), None, EXACT, 100).is_some());
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(divide_dashes(&line(10.0), None, DashSpec { dash: bad, ..EXACT }, 100).is_none());
        }
        assert!(divide_dashes(&line(10.0), None, DashSpec { gap: -1.0, ..EXACT }, 100).is_none());
        assert!(divide_dashes(&line(1e6), None, DashSpec { dash: 1e-6, ..EXACT }, 100_000).is_none());
    }
}

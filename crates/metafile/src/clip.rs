//! Clipping regions for EMF and WMF (MS-EMF 2.3.12, MS-WMF 2.3.5).
//!
//! A region is a set of axis-aligned rectangles in device units: `None` is the default clip (the
//! whole surface), `Some([])` draws nothing, and `Some(rects)` is their union. That is how GDI
//! stores a region (`RGNDATA` is a list of rectangles). Counts are capped so a hostile file cannot
//! grow the set without bound. EMF and WMF clips past the cap are kept as clip paths instead (see
//! [`try_combine`] and `combine.rs`); a PICT region past it loses its last rectangles, which can only
//! hide drawing.

use std::sync::Arc;

/// Rectangles in one region list.
pub(crate) const MAX_CLIP_RECTS: usize = 64;

/// A region list that the drawing state, its saves and the items drawn under it share.
pub(crate) type Rects = Arc<[[f64; 4]]>;

pub(crate) const RGN_AND: u32 = 1;
pub(crate) const RGN_OR: u32 = 2;
pub(crate) const RGN_XOR: u32 = 3;
pub(crate) const RGN_DIFF: u32 = 4;
pub(crate) const RGN_COPY: u32 = 5;

/// A rectangle `[x0, y0, x1, y1]` with a positive area, or none.
pub(crate) fn normalize(rect: [f64; 4]) -> Option<[f64; 4]> {
    let [l, t, r, b] = rect;
    if ![l, t, r, b].iter().all(|v| v.is_finite()) {
        return None;
    }
    let (x0, x1) = (l.min(r), l.max(r));
    let (y0, y1) = (t.min(b), t.max(b));
    (x1 - x0 > 1e-6 && y1 - y0 > 1e-6).then_some([x0, y0, x1, y1])
}

fn intersection(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (a[2].min(b[2]), a[3].min(b[3]));
    (x1 - x0 > 1e-6 && y1 - y0 > 1e-6 && [x0, y0, x1, y1].iter().all(|v| v.is_finite())).then_some([x0, y0, x1, y1])
}

/// `a` with `b` removed, as up to four rectangles.
fn subtract_one(a: [f64; 4], b: [f64; 4]) -> Vec<[f64; 4]> {
    let Some(i) = intersection(a, b) else { return vec![a] };
    let mut out = Vec::new();
    if i[1] > a[1]
        && let Some(r) = normalize([a[0], a[1], a[2], i[1]])
    {
        out.push(r);
    }
    if i[3] < a[3]
        && let Some(r) = normalize([a[0], i[3], a[2], a[3]])
    {
        out.push(r);
    }
    if i[0] > a[0]
        && let Some(r) = normalize([a[0], i[1], i[0], i[3]])
    {
        out.push(r);
    }
    if i[2] < a[2]
        && let Some(r) = normalize([i[2], i[1], a[2], i[3]])
    {
        out.push(r);
    }
    out
}

fn cap(mut rects: Vec<[f64; 4]>, max: usize) -> Vec<[f64; 4]> {
    rects.truncate(max);
    rects
}

/// `subject` without `cuts`, stopping at `max` rectangles.
fn subtract_all(subject: Vec<[f64; 4]>, cuts: &[[f64; 4]], max: usize) -> Vec<[f64; 4]> {
    let mut cur = subject;
    for cut in cuts {
        let mut next = Vec::new();
        for s in cur {
            for piece in subtract_one(s, *cut) {
                next.push(piece);
                if next.len() >= max {
                    return next;
                }
            }
        }
        cur = next;
    }
    cur
}

/// Rectangles of a current region read to change it, counted for the tests.
#[cfg(test)]
pub(crate) mod counted {
    use std::cell::Cell;

    thread_local! {
        pub static READ: Cell<usize> = const { Cell::new(0) };
    }

    pub fn add(current: Option<&[[f64; 4]]>) {
        READ.set(READ.get() + current.map_or(0, <[_]>::len));
    }
}

/// Intersects the current region with one rectangle.
pub(crate) fn intersect(current: Option<&[[f64; 4]]>, rect: [f64; 4]) -> Vec<[f64; 4]> {
    #[cfg(test)]
    counted::add(current);
    let Some(rect) = normalize(rect) else { return Vec::new() };
    match current {
        None => vec![rect],
        Some(rects) => cap(rects.iter().filter_map(|r| intersection(*r, rect)).collect(), MAX_CLIP_RECTS),
    }
}

/// [`combine`], or None when the result is not a list of up to [`MAX_CLIP_RECTS`] rectangles:
/// it takes more, or it cuts the default clip of a picture that gives no `surface`.
pub(crate) fn try_combine(
    current: Option<&[[f64; 4]]>,
    incoming: &[[f64; 4]],
    mode: u32,
    surface: Option<[f64; 4]>,
) -> Option<Option<Vec<[f64; 4]>>> {
    let endless = current.is_none() && surface.is_none() && matches!(mode, RGN_XOR | RGN_DIFF) && !incoming.is_empty();
    if endless || incoming.len() > MAX_CLIP_RECTS {
        return None;
    }
    #[cfg(test)]
    counted::add(current);
    let out = combine_within(current.map(<[_]>::to_vec), incoming.to_vec(), mode, surface, MAX_CLIP_RECTS + 1);
    out.as_ref().is_none_or(|r| r.len() <= MAX_CLIP_RECTS).then_some(out)
}

/// Combines `incoming` with the current region in a region mode (`RGN_*`). An unknown mode leaves
/// the region as it was. `RGN_COPY` replaces it. An `RGN_OR` with the default clip stays the default
/// clip, which already covers the incoming rectangles; `RGN_XOR` cuts them from it, as `RGN_DIFF`
/// does. `surface` is the device bounds, which stand for the default clip when it is cut. The result
/// is held to [`MAX_CLIP_RECTS`].
pub(crate) fn combine(current: Option<Vec<[f64; 4]>>, incoming: Vec<[f64; 4]>, mode: u32, surface: Option<[f64; 4]>) -> Option<Vec<[f64; 4]>> {
    combine_within(current, incoming, mode, surface, MAX_CLIP_RECTS)
}

fn combine_within(
    current: Option<Vec<[f64; 4]>>,
    incoming: Vec<[f64; 4]>,
    mode: u32,
    surface: Option<[f64; 4]>,
    max: usize,
) -> Option<Vec<[f64; 4]>> {
    let incoming: Vec<[f64; 4]> = cap(incoming.iter().copied().filter_map(normalize).collect(), max);
    match mode {
        RGN_COPY => Some(incoming),
        RGN_AND => match current {
            None => Some(incoming),
            Some(rects) => {
                let mut out = Vec::new();
                for a in &rects {
                    for b in &incoming {
                        if out.len() >= max {
                            return Some(out);
                        }
                        if let Some(r) = intersection(*a, *b) {
                            out.push(r);
                        }
                    }
                }
                Some(out)
            }
        },
        RGN_OR => match current {
            None => None,
            Some(mut rects) => {
                rects.extend(incoming);
                Some(cap(rects, max))
            }
        },
        RGN_DIFF | RGN_XOR if incoming.is_empty() => current,
        RGN_DIFF => match current {
            Some(rects) => Some(subtract_all(rects, &incoming, max)),
            None => surface.and_then(normalize).map(|s| subtract_all(vec![s], &incoming, max)),
        },
        RGN_XOR => {
            let Some(base) = current else { return surface.and_then(normalize).map(|s| subtract_all(vec![s], &incoming, max)) };
            let mut out = subtract_all(base.clone(), &incoming, max);
            let rest = subtract_all(incoming, &base, max);
            for r in rest {
                if out.len() >= max {
                    break;
                }
                out.push(r);
            }
            Some(out)
        }
        _ => current,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_copy_and_or_diff_and_xor() {
        let a = Some(vec![[0.0, 0.0, 100.0, 40.0]]);
        assert_eq!(combine(a.clone(), vec![[10.0, 10.0, 30.0, 20.0]], RGN_COPY, None), Some(vec![[10.0, 10.0, 30.0, 20.0]]));
        let and = combine(a.clone(), vec![[50.0, 0.0, 150.0, 40.0]], RGN_AND, None);
        assert_eq!(and, Some(vec![[50.0, 0.0, 100.0, 40.0]]));
        let or = combine(a.clone(), vec![[200.0, 0.0, 210.0, 10.0]], RGN_OR, None).unwrap();
        assert_eq!(or.len(), 2);
        let diff = combine(a.clone(), vec![[20.0, 0.0, 40.0, 40.0]], RGN_DIFF, None).unwrap();
        assert_eq!(diff, vec![[0.0, 0.0, 20.0, 40.0], [40.0, 0.0, 100.0, 40.0]]);
        let xor = combine(a, vec![[80.0, 0.0, 120.0, 40.0]], RGN_XOR, None).unwrap();
        assert!(xor.contains(&[0.0, 0.0, 80.0, 40.0]));
        assert!(xor.contains(&[100.0, 0.0, 120.0, 40.0]));
    }

    #[test]
    fn a_symmetric_difference_with_the_default_clip_cuts_it() {
        let surface = Some([0.0, 0.0, 100.0, 40.0]);
        let cut = vec![[0.0, 0.0, 60.0, 40.0]];
        assert_eq!(combine(None, cut.clone(), RGN_XOR, surface), Some(vec![[60.0, 0.0, 100.0, 40.0]]));
        // Without a surface the rest cannot be named as rectangles.
        assert_eq!(try_combine(None, &cut, RGN_XOR, None), None);
        assert_eq!(try_combine(None, &[], RGN_XOR, None), Some(None));
        assert_eq!(try_combine(None, &cut, RGN_OR, None), Some(None));
    }

    #[test]
    fn a_result_past_the_cap_is_not_a_list() {
        let row = |n: usize| (0..n).map(|i| [i as f64 * 10.0, 0.0, i as f64 * 10.0 + 5.0, 40.0]).collect::<Vec<_>>();
        let kept = |r: Option<Option<Vec<[f64; 4]>>>| r.and_then(|r| r.map(|r| r.len()));
        assert_eq!(kept(try_combine(None, &row(MAX_CLIP_RECTS), RGN_COPY, None)), Some(MAX_CLIP_RECTS));
        assert_eq!(kept(try_combine(None, &row(MAX_CLIP_RECTS + 1), RGN_COPY, None)), None);
        // A band across a full row: the union has one rectangle more, the cut twice as many.
        let full = row(MAX_CLIP_RECTS);
        let band = [[0.0, 10.0, 1000.0, 20.0]];
        assert_eq!(kept(try_combine(Some(&full), &band, RGN_AND, None)), Some(MAX_CLIP_RECTS));
        assert_eq!(kept(try_combine(Some(&full), &band, RGN_OR, None)), None);
        assert_eq!(kept(try_combine(Some(&full), &band, RGN_DIFF, None)), None);
        assert_eq!(kept(try_combine(Some(&full), &band, RGN_XOR, None)), None);
    }
}

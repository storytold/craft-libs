//! `DetailPlan`: the detail texture a zoomed-in view of a reduced document needs, and the texel-grid maths of
//! region updates.

use crate::canvas::PixelRect;
use crate::primitives::texture_factor;
use craft_behavior::CanvasView;

/// The detail region snaps outward to multiples of this many texels.
const DETAIL_QUANTUM: i32 = 256;

/// The coarsest texel, in document pixels, a detail texture may use.
const COARSEST_PROXY: u32 = 64;

/// The visible region grows by this many pixels on every side so filtering at its edges reads real pixels.
const FILTER_MARGIN: i32 = 2;

/// The detail texture a zoomed-in view of a reduced document needs: the part in view (`region`, snapped outward to
/// 256-texel steps so a small pan reuses it) at one texel per `factor` pixels, a power of two no coarser than the
/// screen and capped by the texture side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DetailPlan {
    /// Pixels of the document per texel; a power of two.
    pub factor: u32,
    /// The part of the document in view, in document pixels.
    pub region: PixelRect,
}

/// The largest power of two, up to `COARSEST_PROXY`, whose texels are still no coarser than a device pixel at
/// `device_zoom`.
fn proxy_factor(device_zoom: f64) -> u32 {
    let mut k = 1u32;
    while k < COARSEST_PROXY && f64::from(k * 2) * device_zoom <= 1.0 {
        k *= 2;
    }
    k
}

impl DetailPlan {
    /// The plan for a view at `device_zoom` (device pixels per document pixel) over `visible`, or `None` when the
    /// base texture is already as fine as the screen or nothing is in view. `bounds` is what the base texture holds
    /// (the document, or a region reaching past it) and `side` the device's texture side.
    pub fn of(bounds: PixelRect, side: u32, device_zoom: f64, visible: PixelRect) -> Option<DetailPlan> {
        Self::over(bounds, texture_factor(bounds.size(), side), side, device_zoom, visible)
    }

    /// [`of`](Self::of) over a base texture read at `base` pixels per texel, which a wrapping base can make coarser
    /// than the texture side needs.
    fn over(bounds: PixelRect, base: u32, side: u32, device_zoom: f64, visible: PixelRect) -> Option<DetailPlan> {
        if !device_zoom.is_finite() || device_zoom <= 0.0 {
            return None;
        }
        let seen = visible.intersect(&bounds);
        if seen.is_empty() {
            return None;
        }
        let mut factor = proxy_factor(device_zoom);
        while factor < base {
            let quantum = DETAIL_QUANTUM.saturating_mul(i32::try_from(factor).unwrap_or(i32::MAX));
            let down = |x: i32| x.div_euclid(quantum).saturating_mul(quantum);
            let up = |x: i32| x.div_euclid(quantum).saturating_add(i32::from(x.rem_euclid(quantum) != 0)).saturating_mul(quantum);
            let snapped = PixelRect::new(down(seen.x0), down(seen.y0), up(seen.x1), up(seen.y1)).intersect(&bounds);
            // A reduced region's texel count can round one up.
            let fits = |n: i32| n.unsigned_abs().div_ceil(factor).saturating_add(1) <= side;
            if !snapped.is_empty() && fits(snapped.width()) && fits(snapped.height()) {
                return Some(DetailPlan { factor, region: snapped });
            }
            // Near the device's limit, keep the visible region on the factor grid.
            // The one-texel allowance in `fits` covers the outward rounding;
            // check the actual allocation size after clipping to the bounds.
            if fits(seen.width()) && fits(seen.height()) {
                let region = snap_to_texels(seen, [0, 0], factor).intersect(&bounds);
                if !region.is_empty() && texel_extent(region, factor).iter().all(|&n| n <= side as usize) {
                    return Some(DetailPlan { factor, region });
                }
            }
            factor = factor.saturating_mul(2);
        }
        None
    }

    /// The source regions visible in any copy of a periodic document. A view that crosses a seam
    /// sees two disjoint intervals along that axis, never their (potentially whole-document) hull.
    pub(super) fn periodic(view: &CanvasView, bounds: PixelRect, base: u32, side: u32, pixels_per_point: f32) -> Vec<DetailPlan> {
        let seen = view.visible();
        let device_zoom = view.zoom.max(view.zoom_x()) * f64::from(pixels_per_point);
        let x = periodic_spans(seen.x0, seen.x1, bounds.width());
        let y = periodic_spans(seen.y0, seen.y1, bounds.height());
        let mut plans = Vec::new();
        for (x0, x1) in x {
            for &(y0, y1) in &y {
                if let Some(plan) = Self::over(bounds, base, side, device_zoom, PixelRect::new(x0, y0, x1, y1))
                    && !plans.contains(&plan)
                {
                    plans.push(plan);
                }
            }
        }
        // The complete set of stripes/corners uses no more texels than the previous single
        // detail texture. The base and all detail textures then fit the same store budget.
        let budget = u64::from(side) * u64::from(side);
        while plans
            .iter()
            .map(|plan| {
                let [w, h] = texel_extent(plan.region, plan.factor);
                w as u64 * h as u64
            })
            .sum::<u64>()
            > budget
        {
            for plan in &mut plans {
                plan.factor = plan.factor.saturating_mul(2);
            }
            plans.retain(|plan| plan.factor < base);
        }
        plans.sort_by_key(|plan| (plan.factor, plan.region.x0, plan.region.y0, plan.region.x1, plan.region.y1));
        plans.dedup();
        // Snapping can make plans overlap; a finer plan over a coarser one keeps the finest available pixels.
        plans.sort_by_key(|plan| std::cmp::Reverse(plan.factor));
        plans
    }

    /// The plan for `view` over a base texture of `bounds`: the pixels of it the view shows, and the device zoom of
    /// its finer axis at `pixels_per_point`.
    pub fn in_view(view: &CanvasView, bounds: PixelRect, side: u32, pixels_per_point: f32) -> Option<DetailPlan> {
        Self::in_view_over(view, bounds, texture_factor(bounds.size(), side), side, pixels_per_point)
    }

    /// [`in_view`](Self::in_view) over a base texture read at `base` pixels per texel.
    pub(super) fn in_view_over(view: &CanvasView, bounds: PixelRect, base: u32, side: u32, pixels_per_point: f32) -> Option<DetailPlan> {
        let device_zoom = view.zoom.max(view.zoom_x()) * f64::from(pixels_per_point);
        Self::over(bounds, base, side, device_zoom, visible_pixels(view, bounds))
    }
}

/// At most two source intervals after folding the visible span into one period. Round and pad before
/// folding, so filtering at a periodic edge also requests pixels from the other edge.
fn periodic_spans(lo: f64, hi: f64, period: i32) -> Vec<(i32, i32)> {
    if period <= 0 || !lo.is_finite() || !hi.is_finite() || hi <= lo {
        return Vec::new();
    }
    let (lo, hi) = (lo.floor() - f64::from(FILTER_MARGIN), hi.ceil() + f64::from(FILTER_MARGIN));
    let length = hi - lo;
    let n = f64::from(period);
    if length >= n {
        return vec![(0, period)];
    }
    let start = lo.rem_euclid(n);
    let end = start + length;
    if end <= n { vec![(start.floor() as i32, end.ceil() as i32)] } else { vec![(start.floor() as i32, period), (0, (end - n).ceil() as i32)] }
}

/// The document pixels `view` shows (its bounding box when turned), rounded outward with a margin for filtering and
/// clipped to `bounds`.
fn visible_pixels(view: &CanvasView, bounds: PixelRect) -> PixelRect {
    let shown = view.visible();
    let clamp = |n: f64| n.clamp(-1e9, 1e9) as i32;
    let seen = PixelRect::new(
        clamp(shown.x0.floor()) - FILTER_MARGIN,
        clamp(shown.y0.floor()) - FILTER_MARGIN,
        clamp(shown.x1.ceil()) + FILTER_MARGIN,
        clamp(shown.y1.ceil()) + FILTER_MARGIN,
    );
    seen.intersect(&bounds)
}

/// `region` grown outward to whole texels of `factor` pixels counted from `origin`, the document pixel where the
/// texture starts. A base texture starts at `[0, 0]`; clipping a detail region to the bounds can leave its origin
/// off the factor grid. A region update must land on whole texels of its own grid.
pub fn snap_to_texels(region: PixelRect, origin: [i32; 2], factor: u32) -> PixelRect {
    let f = i32::try_from(factor.max(1)).unwrap_or(i32::MAX);
    let [dx, dy] = origin;
    let down = |n: i32| n.div_euclid(f).saturating_mul(f);
    let up = |n: i32| n.div_euclid(f).saturating_add(i32::from(n.rem_euclid(f) != 0)).saturating_mul(f);
    PixelRect::new(
        down(region.x0 - dx).saturating_add(dx),
        down(region.y0 - dy).saturating_add(dy),
        up(region.x1 - dx).saturating_add(dx),
        up(region.y1 - dy).saturating_add(dy),
    )
}

/// The size of `region` in texels at one texel per `factor` pixels, rounded up.
pub(super) fn texel_extent(region: PixelRect, factor: u32) -> [usize; 2] {
    let f = factor.max(1) as usize;
    [region.width() as usize, region.height() as usize].map(|n| n.div_ceil(f))
}

/// The part of `to` a texture of `from` at one texel per `factor` pixels already holds, when the two textures put their
/// texels on the same grid there, so a texel of one is the same texel of the other: the shared part starts on both
/// grids, and each far edge is on the grid of `to` or is the far edge of both (the document's last, partial texel).
/// `None` when they share nothing or not on one grid.
pub(super) fn shares_texels(from: PixelRect, to: PixelRect, factor: u32) -> Option<PixelRect> {
    let shared = from.intersect(&to);
    if shared.is_empty() {
        return None;
    }
    let f = i32::try_from(factor.max(1)).unwrap_or(i32::MAX);
    let on = |n: i32, start: i32| (n - start).rem_euclid(f) == 0;
    let starts = on(shared.x0, to.x0) && on(shared.y0, to.y0) && on(shared.x0, from.x0) && on(shared.y0, from.y0);
    let ends = (on(shared.x1, to.x0) || (shared.x1 == to.x1 && shared.x1 == from.x1))
        && (on(shared.y1, to.y0) || (shared.y1 == to.y1 && shared.y1 == from.y1));
    (starts && ends).then_some(shared)
}

/// The parts of `region` outside `inner`, a part of it: the bands above and below `inner` across the whole region, and
/// those left and right of it beside it. Empty bands are left out.
pub(super) fn outside(region: PixelRect, inner: PixelRect) -> impl Iterator<Item = PixelRect> {
    [
        PixelRect::new(region.x0, region.y0, region.x1, inner.y0),
        PixelRect::new(region.x0, inner.y1, region.x1, region.y1),
        PixelRect::new(region.x0, inner.y0, inner.x0, inner.y1),
        PixelRect::new(inner.x1, inner.y0, region.x1, inner.y1),
    ]
    .into_iter()
    .filter(|band| !band.is_empty())
}

/// Where `region` starts, in texels, in a texture that holds `origin` at one texel per `factor` pixels.
pub(super) fn texel_origin(region: PixelRect, origin: [i32; 2], factor: u32) -> [u32; 2] {
    let f = factor.max(1);
    [(region.x0 - origin[0]).max(0) as u32 / f, (region.y0 - origin[1]).max(0) as u32 / f]
}

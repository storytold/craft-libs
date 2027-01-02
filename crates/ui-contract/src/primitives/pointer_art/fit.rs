//! Compact tool pointers: drawn a step smaller, with their hairlines and straight edges on whole device pixels.

use super::ICON_UNITS;
use craft_behavior::{PaintedCursor, PointerGlyph};
use egui::{Rect, Vec2, vec2};

/// A compact pointer's size as a share of the art's: the tool icon box is 20 pixels instead of 24, and the arrow stands
/// 17 pixels tall instead of 20, at one device pixel per point.
pub(super) const COMPACT_SHARE: f32 = 20.0 / 24.0;
/// Room for the rounding of a product that should come out whole.
const WHOLE_SLACK: f32 = 1e-3;
/// The middle of a pixel, where an image puts the hotspot.
const MIDDLE: f32 = 0.5;

/// How a pointer's art meets the pixels it is drawn on. Coordinates are art points; `pixels` device pixels make one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fit {
    pixels: f32,
    /// The hairline in whole device pixels.
    hairline: f32,
}

impl Fit {
    /// The fit of `cursor` at `scale` device pixels per point for a hairline of `thin` points. `None` for a pointer that
    /// keeps its size and art: a brush tip, strokes an app draws, the precise painting pointers and the badge beside the
    /// system's own arrow.
    pub(crate) fn of(cursor: &PaintedCursor, scale: f32, thin: f32) -> Option<Fit> {
        let share = match cursor {
            // The rings are brush geometry and keep their size; the tool's pointer inside them is fitted.
            PaintedCursor::Ringed { pointer, .. } => return Fit::of(pointer, scale, thin),
            PaintedCursor::Circle { .. }
            | PaintedCursor::Outline { .. }
            | PaintedCursor::SmallTip { .. }
            | PaintedCursor::Strokes { .. }
            | PaintedCursor::PreciseCrosshair
            | PaintedCursor::FourDots
            | PaintedCursor::Badged { .. }
            | PaintedCursor::Hidden => return None,
            // The aiming cross keeps its size, straight or turned, alone and beside a tool's icon; the icon takes `compact`.
            // Marks drawn round the cross keep theirs, so they stay where the app drew them.
            PaintedCursor::Crosshair
            | PaintedCursor::DiagonalCrosshair
            | PaintedCursor::PointerTool { pointer: PointerGlyph::Crosshair, .. }
            | PaintedCursor::Drawn { pointer: Some(PointerGlyph::Crosshair), .. } => 1.0,
            _ => COMPACT_SHARE,
        };
        if !scale.is_finite() || scale <= 0.0 || !thin.is_finite() || thin <= 0.0 {
            return None;
        }
        // The icon box takes an even number of pixels, so a line down its middle covers the same part of two columns.
        // Rounded down: no scale draws a pointer past its share.
        let side = (2.0 * (ICON_UNITS * share * scale / 2.0 + WHOLE_SLACK).floor()).max(2.0);
        let pixels = side / ICON_UNITS;
        Some(Fit { pixels, hairline: (thin * pixels).round().max(1.0) })
    }

    /// The factor that brings the art to points at `scale` device pixels per point.
    pub(crate) fn factor(self, scale: f32) -> f32 {
        self.pixels / scale
    }

    /// Fit straight filled edges without changing the standard cursor's point size.
    pub(super) fn standard_edges(scale: f32) -> Option<Self> {
        (scale.is_finite() && scale > 0.0).then_some(Self { pixels: scale, hairline: 1.0 })
    }

    /// One fitted device pixel in art points.
    pub(super) fn pixel(self) -> f32 {
        self.pixels.recip()
    }

    /// The hairline in art points.
    pub(crate) fn thin(self) -> f32 {
        self.hairline / self.pixels
    }

    /// The widest line up to `limit` art points that covers whole pixels where a hairline does: an odd number of them for an
    /// odd hairline and an even one for an even. `limit` itself where not even one or two fit.
    pub(crate) fn widest(self, limit: f32) -> f32 {
        let least = if self.odd() { 1.0 } else { 2.0 };
        let steps = ((limit * self.pixels - least + WHOLE_SLACK) / 2.0).floor();
        if steps < 0.0 { limit } else { (steps * 2.0 + least) / self.pixels }
    }

    /// Whether the hairline is an odd number of pixels, so it is centred on a pixel; an even one is centred between two.
    pub(crate) fn odd(self) -> bool {
        self.hairline % 2.0 == 1.0
    }

    /// The offset of the whole art from the hotspot: an image puts the hotspot at a pixel's centre, where a hairline of
    /// an even width would cover two halves, so that art starts at the pixel's edge.
    pub(crate) fn shift(self) -> Vec2 {
        if self.odd() { Vec2::ZERO } else { Vec2::splat(-MIDDLE / self.pixels) }
    }

    /// `at` moved to a whole number of pixels from the hotspot.
    pub(crate) fn snap(self, at: Vec2) -> Vec2 {
        (at * self.pixels).round() / self.pixels
    }

    /// How far from the hotspot an arm of `length` runs so that its last pixel ([`Fit::line`]) is within `length`: at least
    /// one pixel, so a stroke drawn small keeps its arms.
    pub(crate) fn arm(self, length: f32) -> f32 {
        (length * self.pixels - self.end() + WHOLE_SLACK).floor().max(1.0) / self.pixels
    }

    /// How far from the hotspot an arm runs so that its last pixel ends as near `length` as it can.
    pub(crate) fn nearest_arm(self, length: f32) -> f32 {
        (length * self.pixels - self.end()).round().max(1.0) / self.pixels
    }

    /// The part of a pixel a line runs past its snapped end to fill the pixel it stops in, which is also where the art's
    /// origin lies in the hotspot's pixel.
    fn end(self) -> f32 {
        if self.odd() { MIDDLE } else { 0.0 }
    }

    /// The ends of a line from `a` to `b`: on whole pixels and filling the pixels they stop in, at least one, for a line
    /// along an axis; as they are for another.
    pub(crate) fn line(self, a: Vec2, b: Vec2) -> [Vec2; 2] {
        if !along_axis(a, b) {
            return [a, b];
        }
        let direction = (b - a).normalized();
        let [a, mut b] = [self.snap(a), self.snap(b)];
        if a == b && !self.odd() {
            b += direction / self.pixels;
        }
        let end = direction * (self.end() / self.pixels);
        [a - end, b + end]
    }

    /// An arrowhead from the middle of its base to its tip, and its half width: on whole pixels, as [`Fit::line`] puts its
    /// shaft, for one along an axis; as they are for another.
    pub(crate) fn head(self, base: Vec2, tip: Vec2, half_width: f32) -> ([Vec2; 2], f32) {
        if !along_axis(base, tip) {
            return ([base, tip], half_width);
        }
        (self.line(base, tip), self.nearest_arm(half_width) + self.end() / self.pixels)
    }

    /// `points` on whole pixels when an edge of the shape runs along an axis, so the edge is not split between two pixel
    /// columns; a turned shape keeps its points.
    pub(crate) fn shape(self, points: Vec<Vec2>) -> Vec<Vec2> {
        let next = points.iter().cycle().skip(1);
        if points.iter().zip(next).any(|(a, b)| along_axis(*a, *b)) { points.into_iter().map(|p| self.snap(p)).collect() } else { points }
    }

    /// `rect` with its corners on whole pixels from the hotspot.
    pub(crate) fn rect(self, rect: Rect) -> Rect {
        Rect::from_min_max(self.snap(rect.min.to_vec2()).to_pos2(), self.snap(rect.max.to_vec2()).to_pos2())
    }

    /// The `corner` of a filled shape moved to the nearest one between pixels.
    pub(crate) fn filled(self, corner: Vec2) -> Vec2 {
        ((corner * self.pixels + Vec2::splat(self.end())).round() - Vec2::splat(self.end())) / self.pixels
    }

    /// The side an icon of `side` takes: the even number of pixels within it, in art points.
    pub(crate) fn icon_side(self, side: f32) -> f32 {
        (2.0 * (side * self.pixels / 2.0 + WHOLE_SLACK).floor()).max(2.0) / self.pixels
    }

    /// The box of an icon whose art box is `rect`: [`icon_side`](Fit::icon_side) wide, starting at a pixel's edge. A point
    /// of `rect` that lies on the hotspot stays inside the hotspot's pixel when `rect` has that side.
    pub(crate) fn icon(self, rect: Rect) -> Rect {
        self.pixel_square(rect.min.to_vec2() * self.pixels + Vec2::splat(MIDDLE), self.icon_side(rect.width()) * self.pixels)
    }

    /// The square `rect` as a whole number of pixels, at least one, about its centre.
    pub(crate) fn square(self, rect: Rect) -> Rect {
        let side = (rect.width() * self.pixels + WHOLE_SLACK).round().max(1.0);
        self.pixel_square(rect.center().to_vec2() * self.pixels + Vec2::splat(MIDDLE - side / 2.0), side)
    }

    /// The square of `side` pixels from the pixel edge nearest `min`, which counts from the edge of the hotspot's pixel.
    fn pixel_square(self, min: Vec2, side: f32) -> Rect {
        let side = side / self.pixels;
        Rect::from_min_size(((min.round() - Vec2::splat(self.end())) / self.pixels).to_pos2(), vec2(side, side))
    }
}

/// `rect` at the compact share of its size and of its distance from the hotspot.
pub(super) fn compact(rect: Rect) -> Rect {
    Rect::from_min_size((rect.min.to_vec2() * COMPACT_SHARE).to_pos2(), rect.size() * COMPACT_SHARE)
}

/// Whether `a` to `b` runs along the x or the y axis.
fn along_axis(a: Vec2, b: Vec2) -> bool {
    let d = (b - a).abs();
    d.x.max(d.y) > WHOLE_SLACK && d.x.min(d.y) <= WHOLE_SLACK
}

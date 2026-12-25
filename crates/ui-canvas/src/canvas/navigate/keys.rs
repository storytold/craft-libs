//! Page keys: Photoshop's keyboard scrolling of a canvas, read from the intents a focused canvas takes.

use super::{document_bounds, pan};
use crate::canvas::scrollbars::KEPT_IN_VIEW;
use craft_behavior::kurbo::{Point, Rect, Size, Vec2 as DocVec};
use craft_behavior::{CanvasView, MoveMods, NavMove};
use egui::Vec2;

/// What a page key does to the view.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PageKey {
    /// Scroll by this many screen points (positive: show what is below or to the right).
    Scroll(Vec2),
    /// Show the document's top-left corner (Home).
    Start,
    /// Show the document's bottom-right corner (End).
    End,
    /// Show the top-left overscroll limit (Ctrl/Cmd + Home).
    StartLimit,
    /// Show the bottom-right overscroll limit (Ctrl/Cmd + End).
    EndLimit,
}

impl PageKey {
    /// Document pixels a Shift + page key scrolls, at any zoom ([`small_step`](Self::small_step)).
    pub const SMALL_STEP: f32 = 10.0;

    /// The points a Shift + page key scrolls a view of `zoom` (screen points per document pixel) on a screen of
    /// `pixels_per_point`: [`SMALL_STEP`](Self::SMALL_STEP) document pixels, rounded to whole device pixels and at
    /// least one, so 10 at 50 %, 100 %, 200 % and 400 % and 12 at 25 % (2.5 device pixels make 3), whatever the
    /// display scaling. A zoom or scale that is not finite and positive steps one device pixel.
    pub fn small_step(zoom: f64, pixels_per_point: f32) -> f32 {
        let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 { pixels_per_point } else { 1.0 };
        let device = f64::from(Self::SMALL_STEP) * zoom * f64::from(ppp);
        let device = if device.is_finite() { device.round().max(1.0) } else { 1.0 };
        // At most a few thousand device pixels at the largest zoom, so the cast keeps the value.
        let device = device.min(f64::from(f32::MAX)) as f32;
        device / ppp
    }

    /// [`small_step`](Self::small_step) for each screen axis of `view` on a screen of `pixels_per_point`: sideways (`x`)
    /// and up and down (`y`), each at the screen length of one document pixel along that axis, so a Shift step is
    /// [`SMALL_STEP`](Self::SMALL_STEP) document pixels either way at any zoom, rotation and pixel aspect (up to the
    /// rounding to whole device pixels). Upright, a document pixel is drawn `zoom × aspect` wide and `zoom` tall; a
    /// quarter turn swaps the two. A zoom that is not a positive number steps one device pixel each way.
    pub fn small_steps(view: &CanvasView, pixels_per_point: f32) -> Vec2 {
        if !(view.zoom.is_finite() && view.zoom > 0.0) {
            let step = Self::small_step(view.zoom, pixels_per_point);
            return Vec2::splat(step);
        }
        // Screen points per document pixel along a screen axis: one point along it crosses `|unmap_vec|` document
        // pixels. A length of zero or one that is not finite gives a zoom `small_step` steps one device pixel at.
        let along = |axis: Vec2| {
            let d = view.unmap_vec(axis);
            1.0 / d.x.hypot(d.y)
        };
        Vec2::new(Self::small_step(along(Vec2::X), pixels_per_point), Self::small_step(along(Vec2::Y), pixels_per_point))
    }

    /// Photoshop's page keys for the move a focused canvas took: Page Up and Page Down scroll a canvas height minus
    /// 16 screen points up or down, Cmd/Ctrl turns them sideways (Page Up left, Page Down right), Shift makes the step
    /// `small.x` points sideways and `small.y` up and down ([`small_steps`](Self::small_steps)); Home and End show the
    /// corners, Ctrl/Cmd takes them to the overscroll limits. `None` for other moves, with Alt, or with Shift on Home
    /// and End. `canvas` is the canvas size in points.
    pub fn of(step: NavMove, mods: MoveMods, canvas: Vec2, small: Vec2) -> Option<PageKey> {
        if mods.fine {
            return None;
        }
        let sign = match step {
            NavMove::PageUp => -1.0,
            NavMove::PageDown => 1.0,
            NavMove::Start if !mods.extend => return Some(if mods.lead { PageKey::StartLimit } else { PageKey::Start }),
            NavMove::End if !mods.extend => return Some(if mods.lead { PageKey::EndLimit } else { PageKey::End }),
            _ => return None,
        };
        let sideways = mods.lead;
        let length = match (mods.extend, sideways) {
            (true, true) => small.x,
            (true, false) => small.y,
            (false, true) => (canvas.x - 16.0).max(0.0),
            (false, false) => (canvas.y - 16.0).max(0.0),
        };
        Some(PageKey::Scroll(if sideways { Vec2::new(sign * length, 0.0) } else { Vec2::new(0.0, sign * length) }))
    }

    /// Applies the key to `view` for a document of `size`: a scroll, or the corner at the canvas corner the document
    /// runs on from, or the opposite corner with 100 screen points of the image kept for a Ctrl/Cmd jump. The zoom
    /// stays. End leaves an already-visible corner in place. With Overscroll off the caller keeps an explicit limit
    /// jump and clamps other moves with the canvas's scroll limits. Returns whether the view changed.
    pub fn apply(self, view: &mut CanvasView, size: Size) -> bool {
        self.apply_in(view, Rect::new(0.0, 0.0, size.width, size.height))
    }

    /// [`apply`](Self::apply) for a document that covers `document`, which may start anywhere.
    pub fn apply_in(self, view: &mut CanvasView, document: Rect) -> bool {
        let before = *view;
        match self {
            PageKey::Scroll(delta) => pan(view, -delta),
            PageKey::Start | PageKey::End | PageKey::StartLimit | PageKey::EndLimit => {
                let end = matches!(self, PageKey::End | PageKey::EndLimit);
                let limit = matches!(self, PageKey::StartLimit | PageKey::EndLimit);
                // The document corner goes to the canvas corner the document runs on from: the top-left one in an
                // upright view, another when it is turned or mirrored.
                let toward = if end { -1.0 } else { 1.0 };
                let corner = if end { Point::new(document.x1, document.y1) } else { document.origin() };
                if self == PageKey::End && view.rect.contains(view.to_screen(corner)) {
                    return false;
                }
                let dir = view.map_vec(DocVec::new(toward, toward));
                let canvas = view.rect.size();
                let at = if limit {
                    // Keep the same 100-point strip as the scroll bars, or the whole image if it is smaller.
                    let Some(bounds) = document_bounds(view, document) else { return false };
                    let extent = bounds.size();
                    let kept = extent.min(canvas).min(Vec2::splat(KEPT_IN_VIEW as f32));
                    let mut at = Vec2::new(dir.x.signum() * (canvas.x / 2.0 - kept.x), dir.y.signum() * (canvas.y / 2.0 - kept.y));
                    // A corner of the document can lie inside its projected bounding box. Keep a wholly retained
                    // axis in view by including that corner's offset from the bounding-box edge.
                    if !view.axis_aligned() {
                        let offset = view.to_screen(corner) - bounds.center();
                        if kept.x == extent.x {
                            at.x += offset.x + dir.x.signum() * extent.x / 2.0;
                        }
                        if kept.y == extent.y {
                            at.y += offset.y + dir.y.signum() * extent.y / 2.0;
                        }
                    }
                    at
                } else {
                    Vec2::new(-dir.x.signum() * canvas.x / 2.0, -dir.y.signum() * canvas.y / 2.0)
                };
                let center = corner - view.unmap_vec(at);
                if center.x.is_finite() && center.y.is_finite() {
                    view.center = center;
                }
            }
        }
        *view != before
    }

    /// An explicit Ctrl/Cmd corner placement survives the ordinary Overscroll-off clamp on subsequent passes.
    /// The host may align a whole zoom to device pixels, so allow one screen point of settling.
    pub(crate) fn at_limit(view: &CanvasView, document: Rect) -> bool {
        let size = document.size();
        if !(document.is_finite() && size.width > 0.0 && size.height > 0.0 && view.zoom.is_finite() && view.zoom > 0.0 && view.rect.is_finite()) {
            return false;
        }
        [PageKey::StartLimit, PageKey::EndLimit].into_iter().any(|key| {
            let mut target = *view;
            key.apply_in(&mut target, document);
            view.map_vec(target.center - view.center).length_sq() <= 1.0
        })
    }
}

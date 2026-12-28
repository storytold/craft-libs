//! Captured geometry of the Hand tool's temporary H overview.
use craft_behavior::CanvasView;
use craft_behavior::kurbo::Vec2 as DocVec;
use egui::Pos2;

/// A temporary fitted view and the frame representing the zoom restored on mouse release.
/// This is view state only. The frame follows the pointer in screen points without image clamping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BirdsEyeView {
    original: CanvasView,
    fitted: CanvasView,
    press: Pos2,
    origin: Pos2,
    center: Pos2,
    half: DocVec,
}

impl BirdsEyeView {
    /// Starts only above Fit, with finite, nonempty geometry.
    pub fn new(original: CanvasView, fitted: CanvasView, press: Pos2) -> Option<Self> {
        Self::with_below_fit(original, fitted, press, false)
    }

    pub(crate) fn with_below_fit(original: CanvasView, fitted: CanvasView, press: Pos2, below_fit_enabled: bool) -> Option<Self> {
        let valid = |v: CanvasView| {
            v.zoom.is_finite()
                && v.zoom > 0.0
                && v.aspect.is_finite()
                && v.aspect > 0.0
                && v.rotation.is_finite()
                && v.center.x.is_finite()
                && v.center.y.is_finite()
                && v.rect.is_finite()
                && v.rect.width() > 0.0
                && v.rect.height() > 0.0
        };
        if !valid(original) || !valid(fitted) || !press.is_finite() {
            return None;
        }
        // With below-Fit enabled, a Fit zoom read back through f32 still pans on either side of rounding.
        let fit_epsilon = if below_fit_enabled { f64::from(f32::EPSILON) } else { 1e-9 };
        let above_fit = original.zoom > fitted.zoom * (1.0 + fit_epsilon);
        let below_fit = original.zoom < fitted.zoom * (1.0 - fit_epsilon);
        if !(above_fit || below_fit_enabled && below_fit) {
            return None;
        }
        let half = DocVec::new(
            f64::from(original.rect.width()) / (2.0 * original.zoom * original.aspect),
            f64::from(original.rect.height()) / (2.0 * original.zoom),
        );
        let mut origin = fitted.to_screen(original.center);
        if above_fit {
            let offset = press - original.rect.center();
            // Preserve the pointer's fractional location inside the old-zoom frame, including a mirrored view.
            let doc_offset = DocVec::new(f64::from(offset.x) / (original.zoom * original.aspect), f64::from(offset.y) / original.zoom);
            origin = origin + offset - fitted.map_vec(doc_offset);
        }
        if !origin.is_finite() || !half.x.is_finite() || !half.y.is_finite() {
            return None;
        }
        let overview = Self { original, fitted, press, origin, center: origin, half };
        overview.valid_frame().then_some(overview)
    }

    /// The captured view whose zoom and rotation are restored on release.
    pub fn original(&self) -> CanvasView {
        self.original
    }
    /// The actual temporary Fit view.
    pub fn fitted(&self) -> CanvasView {
        self.fitted
    }
    /// The frame's center in screen points, also outside the image.
    pub fn center(&self) -> Pos2 {
        self.center
    }
    /// Moves the frame one screen point for every pointer point.
    pub fn move_to(&mut self, pointer: Pos2) {
        let center = self.origin + (pointer - self.press);
        if center.is_finite() {
            let next = Self { center, ..*self };
            if next.valid_frame() {
                *self = next;
            }
        }
    }
    // Extreme but finite host geometry must not put infinities into painting or the restored view.
    fn valid_frame(&self) -> bool {
        let center = self.fitted.to_doc(self.center);
        center.x.is_finite() && center.y.is_finite() && self.frame().iter().all(|point| point.is_finite())
    }

    /// Whether to draw the frame. A temporary overview entered below Fit has no visible frame.
    pub fn shows_frame(&self) -> bool {
        self.original.zoom > self.fitted.zoom
    }

    /// The four corners of the rotated frame, in screen points. Draw them only when [`Self::shows_frame`] is true.
    pub fn frame(&self) -> [Pos2; 4] {
        let center = self.fitted.to_doc(self.center);
        [DocVec::new(-self.half.x, -self.half.y), DocVec::new(self.half.x, -self.half.y), self.half, DocVec::new(-self.half.x, self.half.y)]
            .map(|offset| self.fitted.to_screen(center + offset))
    }
    /// The original zoom centered on the image point under the frame's center.
    pub fn restored(&self) -> CanvasView {
        let mut view = self.original;
        view.center = self.fitted.to_doc(self.center);
        view
    }
}

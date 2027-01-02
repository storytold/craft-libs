//! `FullWindowView`: the view of a full-window canvas as plain data. The canvas view commands
//! ([`ViewCommands`](crate::canvas::ViewCommands)) act on it.

use crate::canvas::{ViewCommands, ViewFit, ViewTarget};
use craft_behavior::canvas::zoom;
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, PixelSize, ZoomScheme};
use egui::{Pos2, Rect};

/// Zooms closer than this are the same zoom (a round trip through points per unit and back differs in the last
/// bits).
const SAME: f64 = 1e-9;

/// The highest device zoom a fitted view reaches: a small image is magnified up to 400 % to fill the canvas.
const FIT_MAX: f64 = 4.0;

/// The fitted view of a canvas whose fit follows its size, or a zoom and centre the user chose.
///
/// Plain data the workspace keeps beside its session, never in its undo history: Undo never moves the view. A new
/// view is fitted. The canvas settles it on its rect each pass (so a window resize refits a fitted view) and reports
/// the next view in its output; the zoom bar steps from the same value.
///
/// - Fitted: the whole image shows centred, magnified up to 400 % ([`ViewCommands::FitOnScreen`] with a fit ceiling of
///   400 %).
/// - A zoom (wheel, pinch, commands, the Zoom tool, the zoom bar) or a pan (Space, the middle button, the Hand tool)
///   by the user ends the fit; [`ViewCommands::FitOnScreen`] returns to it.
/// - Zooms stay inside the zoom scheme's range for the image's size; the scheme is the one the canvas last settled the
///   view with.
/// - The fit policy is [`ViewFit::Editor`] (the theme's fit inset around the image) unless the host names another with
///   [`fitting`](Self::fitting): a video monitor fits its picture [`ViewFit::EdgeToEdge`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FullWindowView {
    fit: bool,
    /// The device zoom last left for the fit: what [`toggle_fit`](Self::toggle_fit) goes back to.
    level: f64,
    /// The fitted device zoom a pan ended the fit at: the image moved, but no other zoom was chosen.
    panned: Option<f64>,
    policy: ViewFit,
    view: CanvasView,
    size: Size,
    pixels_per_point: f32,
    scheme: ZoomScheme,
    /// The room the canvas leaves around a fitted image, in points; `None` before a canvas has shown the view.
    margin: Option<f64>,
}

impl Default for FullWindowView {
    fn default() -> Self {
        Self::new()
    }
}

impl FullWindowView {
    /// A fitted view of an image not yet shown.
    pub fn new() -> Self {
        Self {
            fit: true,
            level: 1.0,
            panned: None,
            policy: ViewFit::Editor,
            view: CanvasView::new(Rect::ZERO, Point::ZERO, 1.0),
            size: Size::ZERO,
            pixels_per_point: 1.0,
            scheme: ZoomScheme::PHOTOSHOP,
            margin: None,
        }
    }

    /// The same view, fitted by `policy` (initial fitting and Fit on Screen).
    #[must_use]
    pub fn fitting(mut self, policy: ViewFit) -> Self {
        self.policy = policy;
        self
    }

    /// Whether the view fits the image: until the user zooms or pans, and after `ViewCommands::FitOnScreen`.
    pub fn is_fit(&self) -> bool {
        self.fit
    }

    /// The canvas view of the last settled pass.
    pub fn view(&self) -> CanvasView {
        self.view
    }

    /// The image's size as the last settled pass saw it.
    pub fn size(&self) -> Size {
        self.size
    }

    /// The device zoom on screen, 1 = 100 %.
    pub fn device_zoom(&self) -> f64 {
        zoom::device(&self.view, self.pixels_per_point)
    }

    /// The zoom on screen as a percentage (66.7 for 66.7 %), the fitted zoom while fitted: the title's and the zoom
    /// bar's value.
    pub fn zoom_percent(&self) -> f64 {
        self.scheme.percent(self.device_zoom())
    }

    /// Records the rect, image size, pixel scale and zoom scheme. The canvas fits the view when `is_fit` is true.
    #[must_use]
    pub fn settled(mut self, rect: Rect, size: PixelSize, pixels_per_point: f32, scheme: &ZoomScheme) -> Self {
        self.size = Size::new(f64::from(size.width), f64::from(size.height));
        self.pixels_per_point = pixels_per_point;
        self.scheme = *scheme;
        self.view.rect = rect;
        self
    }

    /// The view on a canvas whose theme leaves `margin` points around a fitted image (`space.inset.fit`).
    #[must_use]
    pub(crate) fn with_margin(mut self, margin: f64) -> Self {
        self.margin = Some(margin);
        self
    }

    /// What the view commands act on: the image, fitted by the view's policy (an editor fit up to 4×, `FIT_MAX`) with
    /// the margin of the canvas that showed it.
    pub fn target(&self) -> ViewTarget {
        let target = ViewTarget::new(self.size).fit_ceiling(FIT_MAX).fit(self.policy);
        match self.margin {
            Some(margin) => target.fit_margin(margin),
            None => target,
        }
    }

    /// The view after the canvas reported `next` this pass (a wheel zoom, a pan, a tool); a change of the zoom or the
    /// centre ends the fit.
    #[must_use]
    pub fn took(mut self, next: CanvasView) -> Self {
        if self.fit {
            let mut fitted = next;
            ViewCommands::FitOnScreen.apply(&mut fitted, &self.target(), None, self.pixels_per_point, &self.scheme);
            let zoomed = (next.zoom - fitted.zoom).abs() >= SAME;
            self.fit = !zoomed && (next.center.x - fitted.center.x).abs() < SAME && (next.center.y - fitted.center.y).abs() < SAME;
            self.panned = (!self.fit && !zoomed).then(|| zoom::device(&next, self.pixels_per_point));
        }
        self.view = next;
        self
    }

    /// Whether a zoom step in (`dir` > 0) or out would change the zoom.
    pub fn can_step(&self, dir: i32) -> bool {
        let command = if dir > 0 { ViewCommands::ZoomIn } else { ViewCommands::ZoomOut };
        command.available(&self.view, &self.target(), None, self.pixels_per_point, &self.scheme)
    }

    /// Sets the device zoom (kept inside the scheme's range) about the view's centre and ends the fit. Returns whether
    /// anything changed.
    pub fn set_device_zoom(&mut self, device: f64) -> bool {
        let device = self.scheme.clamp(device, self.size);
        let changed = self.fit || (device / self.device_zoom() - 1.0).abs() > SAME;
        let center = self.view.rect.center();
        zoom::about(&mut self.view, center, device, false, self.pixels_per_point);
        self.fit = false;
        changed
    }

    /// Switches between the fitted image and the zoom last left for it, 100 % at first, at `at`, a screen point, which
    /// keeps the image point under it: what a click of a Zoom tool or a double click on the image does. A view at any
    /// other zoom, or panned, goes back to the fitted image; a pan alone leaves no zoom to come back to.
    pub fn toggle_fit(&mut self, at: Pos2) {
        self.toggle_fit_showing(None, at);
    }

    /// [`toggle_fit`](Self::toggle_fit) for a click this pass's canvas took: the view the canvas found switches, in
    /// place of what the canvas made of the click (the Zoom tool's own step), on the rect, image size, pixel scale
    /// and fit margin the canvas settled this view on. `shown` is the view on screen while a zoom eases
    /// ([`easing_view`](crate::canvas::easing_view)): the image point it shows at `at` stays there.
    pub fn toggle_fit_from(&mut self, found: &FullWindowView, shown: Option<CanvasView>, at: Pos2) {
        let settled = *self;
        *self = FullWindowView {
            size: settled.size,
            pixels_per_point: settled.pixels_per_point,
            scheme: settled.scheme,
            margin: settled.margin,
            ..*found
        };
        self.view.rect = settled.view.rect;
        if self.fit {
            let target = self.target();
            ViewCommands::FitOnScreen.apply(&mut self.view, &target, None, self.pixels_per_point, &self.scheme);
        }
        self.toggle_fit_showing(shown, at);
    }

    fn toggle_fit_showing(&mut self, shown: Option<CanvasView>, at: Pos2) {
        if self.fit {
            let point = shown.unwrap_or(self.view).to_doc(at);
            let device = self.scheme.clamp(self.level, self.size);
            zoom::anchor(&mut self.view, at, point, device, self.pixels_per_point);
            self.fit = false;
        } else {
            self.apply(ViewCommands::FitOnScreen);
        }
    }

    /// Applies a view command: the zoom commands (zoom in and out, fit on screen, 100 %), as
    /// [`ViewCommands::apply`] runs them on the image. The rest (fill screen, the other zooms and the rotations) leave
    /// the view as it is. Returns whether the view changed. Fit on screen refits on the rect and image size of the last
    /// settled pass, so the zoom it reports is the fitted one at once.
    pub fn apply(&mut self, command: ViewCommands) -> bool {
        match command {
            ViewCommands::ZoomIn | ViewCommands::ZoomOut => {
                let target = self.target();
                let changed = command.apply(&mut self.view, &target, None, self.pixels_per_point, &self.scheme);
                self.fit &= !changed;
                changed
            }
            ViewCommands::FitOnScreen => {
                let before = *self;
                self.fit = true;
                let target = self.target();
                ViewCommands::FitOnScreen.apply(&mut self.view, &target, None, self.pixels_per_point, &self.scheme);
                // A view left at the fitted zoom, panned or not, is no other zoom to go back to.
                let left = before.device_zoom();
                let same = |zoom: f64| (left - zoom).abs() < SAME;
                if !before.fit && !same(self.device_zoom()) && !self.panned.is_some_and(same) {
                    self.level = left;
                }
                self.panned = None;
                *self != before
            }
            ViewCommands::ActualPixels => {
                let target = self.target();
                let changed = command.apply(&mut self.view, &target, None, self.pixels_per_point, &self.scheme) || self.fit;
                self.fit = false;
                changed
            }
            _ => false,
        }
    }
}

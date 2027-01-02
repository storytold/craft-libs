//! The view tools (Hand, Zoom, Rotate View) and the view commands.
//!
//! A view tool never writes the app's view. It computes the view the gesture asks for from the canvas's
//! [`CanvasSpace`](super::CanvasSpace) and sets it with [`ToolContext::set_view`](super::ToolContext::set_view):
//! [`ToolHost::run`](super::ToolHost::run) reports it in [`ToolHostResponse::view`](super::ToolHostResponse::view) and
//! the app copies it into its own view (through a [`ZoomAnimation`](super::ZoomAnimation) when the response says the
//! change eases).

use super::navigate::{BirdsEyeView, FlickPan, NavigationOptions, PanRest, pan, whole_device_pixels};
use super::readout::angle_row;
use super::rotate::{RotateViewOverlay, ViewTurn};
use super::scrollbars::CanvasScrollbars;
use super::zoom_motion::{EaseToken, HoldZoom, ZoomDrag};
use super::{CanvasTool, CanvasWords, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer, ViewZoom};
use crate::primitives::{Draw, PaintShape, StrokeWidth};
use crate::runtime::env::Label;
use craft_behavior::canvas::zoom;
use craft_behavior::geometry::crop::normalized_angle;
use craft_behavior::kurbo::{Point, Rect, Size, Vec2};
use craft_behavior::{CancelReason, CanvasView, Cursor, PaintedCursor, ZoomScheme};
use craft_behavior::{PointerButton, PointerKind};
use craft_keymap::{Key, Mods};
use egui::Pos2;

/// The rotation step of the Rotate View commands, in degrees.
const ROTATE_STEP_DEG: f64 = 15.0;

/// The room Fit Artboard on Screen leaves around the board on each side, in points.
const ARTBOARD_MARGIN: Vec2 = Vec2::new(30.0, 30.0);

/// The room Fit Layers on Screen leaves around the layers' bounds, in points.
const LAYERS_MARGIN: Vec2 = Vec2::new(20.0, 20.0);

/// The room Fit on Screen leaves around the document on each side, in points, for a target no canvas fits; a canvas
/// fits with the theme's `space.inset.fit`.
const FIT_MARGIN: f64 = 20.0;

/// Photoshop's default Screen Resolution (Preferences, Units & Rulers), in pixels per inch.
const SCREEN_PPI: f64 = 72.0;

/// The policy for initial fitting and Fit on Screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ViewFit {
    /// Keeps the editor margin and fit ceiling.
    #[default]
    Editor,
    /// Uses zero margin and may fill up to the scoped zoom ceiling.
    EdgeToEdge,
}

/// How far a view with Overscroll off scrolls a document larger than it. A document smaller than the view is centred
/// either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScrollBounds {
    /// Up to the document's edges.
    #[default]
    Document,
    /// Image pasteboard bounds: an upright image overflowing either axis may pan on both axes until
    /// 100 screen points (or the whole shorter image) remain visible. Select the same policy on the scroll bars.
    Image,
    /// Up to the room editor fitting leaves past each edge, as a slide or page editor's, so a zoomed-in document's
    /// edge can still show with that room beside it, and a zoom out about a point near an edge keeps the point.
    /// [`ViewFit::EdgeToEdge`] leaves no room.
    FitMargin,
    /// Up to the room fitting the whole document edge to edge leaves past each edge (a slide show's letterbox), so a
    /// zoomed-in document always covers the picture the fitted one filled and never leaves its edge inside it.
    Fitted,
}

/// Points along each edge of a canvas's view that chrome drawn over it covers, such as a document window's scroll
/// bars along the bottom and right edges. Fitting and the Overscroll-off clamp keep the document in the part they
/// leave; the view's rect stays the whole canvas, so the pasteboard and the picture still draw under the chrome.
/// Default: nothing covered.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CoveredEdges {
    /// Points covered along the left edge.
    pub left: f32,
    /// Points covered along the top edge.
    pub top: f32,
    /// Points covered along the right edge.
    pub right: f32,
    /// Points covered along the bottom edge.
    pub bottom: f32,
}

impl CoveredEdges {
    /// `left`, `top`, `right` and `bottom` points covered.
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        CoveredEdges { left, top, right, bottom }
    }

    /// The part of `rect` they leave, or `rect` itself when an edge is negative or not finite or they would leave no
    /// area.
    pub fn uncovered(&self, rect: egui::Rect) -> egui::Rect {
        let edges = [self.left, self.top, self.right, self.bottom];
        if edges.iter().any(|e| !e.is_finite() || *e < 0.0) {
            return rect;
        }
        let inner = egui::Rect::from_min_max(
            egui::pos2(rect.left() + self.left, rect.top() + self.top),
            egui::pos2(rect.right() - self.right, rect.bottom() - self.bottom),
        );
        if inner.width() > 0.0 && inner.height() > 0.0 { inner } else { rect }
    }
}

/// Runs `f` on `view` as if its rect were the part `covered` leaves, then gives the view back its whole rect, moved so
/// the document stays where `f` put it on screen.
pub(crate) fn in_uncovered(view: &mut CanvasView, covered: CoveredEdges, f: impl FnOnce(&mut CanvasView)) {
    let whole = view.rect;
    let mut inner = uncovered_view(view, covered);
    if inner.rect == whole {
        f(view);
        return;
    }
    f(&mut inner);
    *view = with_whole_rect(&inner, whole);
}

/// Applies `limit` to `view`, a drag's step from `before`: the drag stops at the limit, but never pulls back a view
/// that already lay past it (put there by a wheel, a zoom or a turn). On an axis where `before` lay past the limit on
/// the side the step crosses, the step may move back toward the limit but no further out than `before`.
///
/// An upright view's axes are the document's; a turned view's limit lies on the screen's axes
/// ([`clamp_hand_overscroll`]), so its steps are weighed on those.
pub(crate) fn limit_drag(before: &CanvasView, view: &mut CanvasView, limit: impl Fn(&mut CanvasView)) {
    let mut limited = *view;
    limit(&mut limited);
    let mut before_limited = *before;
    limit(&mut before_limited);
    let axis = |proposed: f64, limited: f64, before: f64, before_limited: f64, slack: f64| {
        let past = proposed - limited;
        if past.abs() <= slack {
            return limited;
        }
        let out = past.signum();
        if (before - before_limited) * out > slack { if (proposed - before) * out > 0.0 { before } else { proposed } } else { limited }
    };
    let center = if view.rotation.abs() < 1e-8 {
        Point::new(
            axis(view.center.x, limited.center.x, before.center.x, before_limited.center.x, 1e-6),
            axis(view.center.y, limited.center.y, before.center.y, before_limited.center.y, 1e-6),
        )
    } else {
        // Each centre as a screen offset from `before`'s; a thousandth of a point absorbs the single-precision round
        // trip.
        let screen = |of: &CanvasView| view.map_vec(of.center - before.center);
        let (proposed, at_limit, before_at_limit) = (screen(view), screen(&limited), screen(&before_limited));
        let x = axis(f64::from(proposed.x), f64::from(at_limit.x), 0.0, f64::from(before_at_limit.x), 1e-3);
        let y = axis(f64::from(proposed.y), f64::from(at_limit.y), 0.0, f64::from(before_at_limit.y), 1e-3);
        if (x, y) == (f64::from(at_limit.x), f64::from(at_limit.y)) {
            limited.center
        } else if (x, y) == (f64::from(proposed.x), f64::from(proposed.y)) {
            view.center
        } else {
            before.center + view.unmap_vec(egui::vec2(x as f32, y as f32))
        }
    };
    *view = limited;
    view.center = center;
}

/// The Overscroll-on limit of a Hand pan (the tool, Space, the middle button): an upright view stops where the scroll
/// bars let a thumb go ([`CanvasScrollbars::clamp_overscroll`], photocraft#12025), a turned one where 100 points of the
/// turned document's screen-aligned bounds stay in view on each screen axis
/// ([`CanvasScrollbars::clamp_rotated_overscroll`], photocraft#18745).
pub(crate) fn clamp_hand_overscroll(view: &mut CanvasView, document: Rect) {
    if !CanvasScrollbars::clamp_overscroll(view, document) {
        CanvasScrollbars::clamp_rotated_overscroll(view, document);
    }
}

/// `view` as if its rect were the part `covered` leaves, showing the document where `view` does: its centre is the
/// document point shown at that part's centre.
pub(crate) fn uncovered_view(view: &CanvasView, covered: CoveredEdges) -> CanvasView {
    let mut inner = *view;
    inner.rect = covered.uncovered(view.rect);
    inner.center += view.unmap_vec(inner.rect.center() - view.rect.center());
    inner
}

/// [`uncovered_view`] undone: `inner` given back its `whole` rect, showing the document where `inner` does.
pub(crate) fn with_whole_rect(inner: &CanvasView, whole: egui::Rect) -> CanvasView {
    let mut view = *inner;
    view.rect = whole;
    view.center -= inner.unmap_vec(inner.rect.center() - whole.center());
    view
}

/// What the view commands act on: the document's size and the facts some commands need. The app gives it to
/// [`Canvas::document`](super::Canvas::document); a command whose fact is absent is disabled
/// ([`ViewCommands::available`]). Fit Layers reads the layers' bounds from [`LayerBounds`] instead, which only the
/// command runs.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ViewTarget {
    /// The document's size, in document units.
    pub document: Size,
    /// The document's top-left corner, in document units. Default: zero. A document whose content starts elsewhere
    /// (artwork above or left of its first artboard) gives its bounds to [`over`](Self::over).
    pub origin: Point,
    /// The artboard Fit Artboard on Screen shows (the active layer's board, else the last one), in document units.
    pub artboard: Option<Rect>,
    /// The union of boards and the space above their centre for the title, in screen points.
    board_fit: Option<(Rect, f32)>,
    /// The document's resolution in pixels per inch, for Print Size.
    pub ppi: Option<f64>,
    /// The screen resolution Print Size shows the document at, in pixels per inch (Preferences, Units & Rulers).
    /// Default: 72.
    pub screen_ppi: f64,
    /// The highest device zoom editor fitting reaches (1 = 100 %). Default: 1, so a document window never opens a small
    /// document magnified; a full-window dialog can magnify a small image to fill its canvas. Edge-to-edge fitting uses
    /// the scoped scheme's ceiling instead.
    pub fit_ceiling: f64,
    /// The policy shared by initial fitting and Fit on Screen.
    pub fit: ViewFit,
    /// How far a view with Overscroll off scrolls past the document's edges. Default: [`ScrollBounds::Document`].
    pub scroll: ScrollBounds,
    /// The view's edges that chrome drawn over the canvas covers, which fitting and the Overscroll-off clamp keep the
    /// document clear of. Default: none.
    pub covered: CoveredEdges,
    /// The room editor fitting leaves around the document at each side, in points: the theme's `space.inset.fit` in a
    /// canvas.
    pub(crate) fit_margin: f64,
    pub(crate) fit_margin_override: Option<f64>,
    /// What Fit on Screen shows besides the document ([`fit_area`](Self::fit_area)).
    fit_area: Option<Rect>,
    /// The rect fitted for a document with no edges.
    extent: Option<Rect>,
}

impl ViewTarget {
    /// Sets the single policy used by initial fitting and Fit on Screen.
    #[must_use]
    pub fn fit(mut self, fit: ViewFit) -> Self {
        self.fit = fit;
        self
    }

    /// A document of `size` with no artboard and no resolution.
    pub fn new(document: Size) -> Self {
        Self {
            document,
            origin: Point::ZERO,
            artboard: None,
            board_fit: None,
            ppi: None,
            screen_ppi: SCREEN_PPI,
            fit_ceiling: 1.0,
            fit: ViewFit::Editor,
            scroll: ScrollBounds::Document,
            covered: CoveredEdges::default(),
            fit_margin: FIT_MARGIN,
            fit_margin_override: None,
            fit_area: None,
            extent: None,
        }
    }

    /// A document that covers `bounds`, which may start anywhere, with no artboard and no resolution: fitting, filling,
    /// the scroll limits, the page keys and the wheel's anchor work on `bounds`.
    pub fn over(bounds: Rect) -> Self {
        let bounds = bounds.abs();
        Self { origin: bounds.origin(), ..Self::new(bounds.size()) }
    }

    /// The document's bounds, in document units: its size from its origin, preserving signed dimensions.
    pub fn bounds(&self) -> Rect {
        Rect::new(self.origin.x, self.origin.y, self.origin.x + self.document.width, self.origin.y + self.document.height)
    }

    /// The view's edges that chrome drawn over the canvas covers (a document window's scroll bars): fitting and the
    /// Overscroll-off clamp centre the document in what they leave.
    #[must_use]
    pub fn covered(mut self, covered: CoveredEdges) -> Self {
        self.covered = covered;
        if let Some((_, offset)) = self.board_fit {
            // The clamp centres a fitting axis in the uncovered area. Reserve twice the
            // title offset above it to keep that centre through the next idle pass.
            self.covered.top += 2.0 * offset;
        }
        self
    }

    /// Fit against the full viewport inside the actual chrome, before the title translation.
    fn fit_edges(&self) -> CoveredEdges {
        let mut edges = self.covered;
        if let Some((_, offset)) = self.board_fit {
            edges.top -= 2.0 * offset;
        }
        edges
    }

    /// How far a view with Overscroll off scrolls past the document's edges.
    #[must_use]
    pub fn scroll(mut self, scroll: ScrollBounds) -> Self {
        self.scroll = scroll;
        self
    }

    /// The room, in points across and down, a view of `room` points with Overscroll off scrolls past each edge of a
    /// document larger than it.
    pub(crate) fn scroll_margin(&self, room: (f64, f64)) -> (f64, f64) {
        let (w, h) = (self.document.width, self.document.height);
        match (self.scroll, self.fit) {
            (ScrollBounds::FitMargin, ViewFit::Editor) => (self.fit_margin, self.fit_margin),
            (ScrollBounds::Fitted, _) if w > 0.0 && h > 0.0 && room.0 > 0.0 && room.1 > 0.0 => {
                let fit = (room.0 / w).min(room.1 / h);
                (((room.0 - w * fit) / 2.0).max(0.0), ((room.1 - h * fit) / 2.0).max(0.0))
            }
            _ => (0.0, 0.0),
        }
    }

    /// A document with no edges: fitting frames the extent, with no overscroll clamp.
    pub fn unbounded(extent: Rect) -> ViewTarget {
        ViewTarget { extent: Some(extent), ..Self::new(Size::ZERO) }
    }

    /// Whether the document has no edges.
    pub(crate) fn is_unbounded(&self) -> bool {
        self.extent.is_some()
    }

    /// The artboard Fit Artboard on Screen shows.
    #[must_use]
    pub fn artboard(mut self, artboard: Rect) -> Self {
        self.artboard = Some(artboard);
        self
    }

    /// Fit explicit view commands to the boards without an inset. Fit on Screen shows their union,
    /// Fit Artboard shows the active board. A title offset moves the fitted content down in screen points.
    /// Automatic placement and opening still use the document.
    #[must_use]
    pub fn fit_artboards(mut self, union: Rect, title_offset: f32) -> Self {
        if union.is_finite() && union.width() > 0.0 && union.height() > 0.0 && title_offset.is_finite() && title_offset >= 0.0 {
            let edges = self.fit_edges();
            self.board_fit = Some((union, title_offset));
            return self.covered(edges);
        }
        self
    }

    /// The document's resolution, for Print Size.
    #[must_use]
    pub fn ppi(mut self, ppi: f64) -> Self {
        self.ppi = Some(ppi);
        self
    }

    /// The screen resolution Print Size shows the document at.
    #[must_use]
    pub fn screen_ppi(mut self, screen_ppi: f64) -> Self {
        self.screen_ppi = screen_ppi;
        self
    }

    /// The highest device zoom editor fitting reaches.
    #[must_use]
    pub fn fit_ceiling(mut self, device: f64) -> Self {
        self.fit_ceiling = device;
        self
    }

    /// The room Fit on Screen leaves around the document on each side, in points.
    #[must_use]
    pub fn fit_margin(mut self, margin: f64) -> Self {
        self.fit_margin = margin;
        self.fit_margin_override = Some(margin);
        self
    }

    /// An area Fit on Screen shows along with the document, in document units: a box whose handles lie outside the
    /// document. The document stays centred, so the fit zooms out until the area shows around it. The scroll limits and
    /// the other commands ignore it, and so does a document with no edges. The zoom stays in the document's range, so an
    /// area very large next to a tiny document can reach past the view. An area that is not finite is ignored.
    #[must_use]
    pub fn fit_area(mut self, area: Rect) -> Self {
        self.fit_area = Some(area).filter(|area| area.is_finite()).map(|area| area.abs());
        self
    }

    /// The bounds Fit on Screen shows: the document's, grown evenly about its centre until they hold the
    /// [`fit_area`](Self::fit_area). A document with no edges gives its extent.
    pub fn fitted_bounds(&self) -> Rect {
        if let Some(extent) = self.extent {
            return extent;
        }
        let bounds = self.bounds();
        let Some(area) = self.fit_area else { return bounds };
        let (shown, centre) = (bounds.abs(), bounds.center());
        let half_width = (shown.width() / 2.0).max(centre.x - area.x0).max(area.x1 - centre.x);
        let half_height = (shown.height() / 2.0).max(centre.y - area.y0).max(area.y1 - centre.y);
        let grown = Rect::new(centre.x - half_width, centre.y - half_height, centre.x + half_width, centre.y + half_height);
        // An area so far away that the sums overflow or round the document off centre is ignored (a NaN distance too).
        if grown.center().distance(centre) < 0.01 { grown } else { bounds }
    }

    /// Print Size's device zoom: the screen resolution over the document's.
    fn print_zoom(&self) -> Option<f64> {
        self.ppi.filter(|ppi| ppi.is_finite() && *ppi > 0.0).map(|ppi| self.screen_ppi / ppi).filter(|zoom| zoom.is_finite() && *zoom > 0.0)
    }
}

impl From<Size> for ViewTarget {
    fn from(document: Size) -> Self {
        Self::new(document)
    }
}

/// The bounds Fit Layer(s) on Screen shows (the selected layers' content), in document units, asked only when the
/// command runs: an app finds them by walking its layers' pixels, which no other pass needs. The app gives it to
/// [`Canvas::layer_bounds`](super::Canvas::layer_bounds); `None` from it changes nothing.
pub type LayerBounds<'a> = &'a dyn Fn() -> Option<Rect>;

/// A rect with area, or none.
fn with_area(rect: Option<Rect>) -> Option<Rect> {
    rect.map(|rect| rect.abs()).filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
}

/// The view commands: the keyboard path of the view tools, of the navigation menu and of the navigation bar's buttons.
/// [`apply`](Self::apply) is the one place that says what each does to a view, and [`available`](Self::available) when
/// each can run. The commands are scoped: a canvas container and a full-window dialog can be instances of the
/// `canvasView` scope, and a fired command goes to the instance that holds the key focus, else the one that held it
/// last, so a chord acts on the dialog's view while the dialog is open. The zoom commands also fire inside a dialog.
/// Their chords are defaults: a command the canvas does not offer now leaves its chord to the next binding, and an app
/// whose own command owns one of them (a word processor's Ctrl+= Subscript) drops or replaces it with
/// `AppCatalog::replace_defaults`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "canvasView", scope = "canvasView")]
#[non_exhaustive]
pub enum ViewCommands {
    /// Zoom in to the next step of the zoom ladder about the view's centre.
    #[command(label = "Zoom In", modal = "in_dialogs", default = "Cmd+=", default = "Cmd++")]
    ZoomIn,
    /// Zoom out to the previous step of the zoom ladder about the view's centre.
    #[command(label = "Zoom Out", modal = "in_dialogs", default = "Cmd+-")]
    ZoomOut,
    /// Show the whole document.
    #[command(label = "Fit on Screen", modal = "in_dialogs", default = "Cmd+0")]
    FitOnScreen,
    /// Zoom until the document covers the canvas.
    #[command(label = "Fill Screen")]
    FillScreen,
    /// Show the document at 100 percent: one document pixel per device pixel, about the view's centre.
    #[command(label = "100%", modal = "in_dialogs", default = "Cmd+1")]
    ActualPixels,
    /// Show the document at 200 percent about the view's centre.
    #[command(label = "200%")]
    TwoHundredPercent,
    /// Show the document at its print size: the screen resolution over the document's, about the view's centre.
    /// Disabled without the document's resolution.
    #[command(label = "Print Size")]
    PrintSize,
    /// Show the whole artboard, centred, with room for its name. Disabled without an artboard.
    #[command(label = "Fit Artboard on Screen")]
    FitArtboard,
    /// Show the selected layers' bounds, centred. Disabled without them.
    #[command(label = "Fit Layer(s) on Screen")]
    FitLayers,
    /// Turn the view clockwise on screen by 15 degrees, in a mirrored view too.
    #[command(label = "Rotate View Clockwise")]
    RotateClockwise,
    /// Turn the view counterclockwise on screen by 15 degrees, in a mirrored view too.
    #[command(label = "Rotate View Counterclockwise")]
    RotateCounterclockwise,
    /// Turn the view back to upright.
    #[command(label = "Reset Rotation")]
    ResetRotation,
}

impl ViewCommands {
    /// Every view command, in menu order.
    pub const ALL: [ViewCommands; 12] = [
        ViewCommands::ZoomIn,
        ViewCommands::ZoomOut,
        ViewCommands::FitOnScreen,
        ViewCommands::FillScreen,
        ViewCommands::ActualPixels,
        ViewCommands::TwoHundredPercent,
        ViewCommands::PrintSize,
        ViewCommands::FitArtboard,
        ViewCommands::FitLayers,
        ViewCommands::RotateClockwise,
        ViewCommands::RotateCounterclockwise,
        ViewCommands::ResetRotation,
    ];

    /// Applies the command to `view` for `target` and the layers' bounds `layers` at `pixels_per_point`. Returns whether
    /// the view changed: a command whose fact is absent changes nothing. Only Fit Layers asks `layers`.
    pub fn apply(
        self,
        view: &mut CanvasView,
        target: &ViewTarget,
        layers: Option<LayerBounds<'_>>,
        pixels_per_point: f32,
        scheme: &ZoomScheme,
    ) -> bool {
        let before = *view;
        let size = target.document;
        let zoom_about_centre = |view: &mut CanvasView, device: f64| {
            zoom::about(view, view.rect.center(), scheme.clamp(device, size), false, pixels_per_point);
        };
        match self {
            ViewCommands::ZoomIn => {
                zoom::step(view, 1, size, pixels_per_point, scheme);
            }
            ViewCommands::ZoomOut => {
                zoom::step(view, -1, size, pixels_per_point, scheme);
            }
            ViewCommands::FitOnScreen | ViewCommands::FitArtboard if target.board_fit.is_some() && !target.is_unbounded() => {
                let Some((union, offset)) = target.board_fit else { return false };
                let bounds = if self == Self::FitArtboard { with_area(target.artboard) } else { Some(union) };
                if let Some(bounds) = bounds {
                    in_uncovered(view, target.fit_edges(), |view| {
                        zoom::fit_rect(view, bounds, size, pixels_per_point, Vec2::ZERO, scheme);
                        view.center -= view.unmap_vec(egui::vec2(0.0, offset));
                    });
                }
            }
            ViewCommands::FitOnScreen => {
                let (ceiling, margin) = match target.fit {
                    ViewFit::Editor => (target.fit_ceiling, target.fit_margin),
                    ViewFit::EdgeToEdge => (scheme.max_device(), 0.0),
                };
                if target.is_unbounded() {
                    if let Some(extent) = with_area(target.extent) {
                        in_uncovered(view, target.fit_edges(), |view| {
                            zoom::fit_rect_up_to(view, extent, size, pixels_per_point, ceiling, Vec2::new(margin, margin), scheme);
                        });
                    }
                } else {
                    in_uncovered(view, target.fit_edges(), |view| {
                        zoom::fit_rect_up_to(view, target.fitted_bounds(), size, pixels_per_point, ceiling, Vec2::new(margin, margin), scheme);
                    });
                }
            }
            // A document with no edges has nothing for Fill Screen to cover: its size is a placeholder of zero.
            ViewCommands::FillScreen if target.is_unbounded() => {}
            ViewCommands::FillScreen => {
                in_uncovered(view, target.fit_edges(), |view| zoom::fill_rect(view, target.bounds(), pixels_per_point, scheme));
            }
            ViewCommands::ActualPixels => zoom_about_centre(view, scheme.hundred),
            ViewCommands::TwoHundredPercent => zoom_about_centre(view, 2.0 * scheme.hundred),
            // A document with no edges has no print size and no artboard.
            ViewCommands::PrintSize | ViewCommands::FitArtboard if target.is_unbounded() => {}
            ViewCommands::PrintSize => {
                if let Some(device) = target.print_zoom() {
                    zoom_about_centre(view, device);
                }
            }
            ViewCommands::FitArtboard => {
                if let Some(board) = with_area(target.artboard) {
                    in_uncovered(view, target.fit_edges(), |view| zoom::fit_rect(view, board, size, pixels_per_point, ARTBOARD_MARGIN, scheme));
                }
            }
            ViewCommands::FitLayers => {
                if let Some(bounds) = with_area(layers.and_then(|layers| layers())) {
                    // A graph's layers are capped by the fit ceiling: the scheme's greatest zoom would let one node
                    // fill the canvas.
                    let ceiling = if target.is_unbounded() { target.fit_ceiling } else { scheme.max_device() };
                    in_uncovered(view, target.fit_edges(), |view| {
                        zoom::fit_rect_up_to(view, bounds, size, pixels_per_point, ceiling, LAYERS_MARGIN, scheme);
                    });
                }
            }
            ViewCommands::RotateClockwise => view.rotation = normalized_angle(view.rotation + ViewTurn::screen_delta(ROTATE_STEP_DEG, view.flip_x)),
            ViewCommands::RotateCounterclockwise => {
                view.rotation = normalized_angle(view.rotation + ViewTurn::screen_delta(-ROTATE_STEP_DEG, view.flip_x));
            }
            ViewCommands::ResetRotation => view.rotation = 0.0,
        }
        *view != before
    }

    /// Whether the command can run on `view` for `target` and the layers' bounds `layers`: Zoom In and Zoom Out stop at
    /// the ends of the zoom range, Print Size needs the document's resolution, Fit Artboard an artboard and Fit Layers
    /// the layers' bounds, which it does not ask for here.
    pub fn available(
        self,
        view: &CanvasView,
        target: &ViewTarget,
        layers: Option<LayerBounds<'_>>,
        pixels_per_point: f32,
        scheme: &ZoomScheme,
    ) -> bool {
        match self {
            ViewCommands::ZoomIn | ViewCommands::ZoomOut => self.apply(&mut view.clone(), target, None, pixels_per_point, scheme),
            ViewCommands::FillScreen => !target.is_unbounded(),
            ViewCommands::PrintSize => !target.is_unbounded() && target.print_zoom().is_some(),
            ViewCommands::FitArtboard => !target.is_unbounded() && with_area(target.artboard).is_some(),
            ViewCommands::FitLayers => layers.is_some(),
            _ => true,
        }
    }

    /// Whether the command changes the zoom or the centre, so it eases under Animated Zoom; the rotate commands only
    /// turn the view.
    pub fn zooms(self) -> bool {
        !matches!(self, ViewCommands::RotateClockwise | ViewCommands::RotateCounterclockwise | ViewCommands::ResetRotation)
    }
}

/// A view command an app asks of its canvas ([`Canvas::queued`](super::Canvas::queued)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ViewRequest {
    /// A command the user gave (a menu row, an action step): it eases under Animated Zoom, as its chord does.
    Command(ViewCommands),
    /// The app placing the view (a new or cropped document's fit, a new arrangement's fits): the view jumps there.
    Place(ViewCommands),
    /// The app opening a document: Fit on Screen, then the greatest Zoom In / Zoom Out rung not above that fit and not
    /// above 100 %, never below the document's least zoom ([`ZoomScheme::rung_at_or_below`]). The view jumps there.
    /// Its command is [`ViewCommands::FitOnScreen`].
    Open,
}

impl ViewRequest {
    /// The view command asked for.
    pub fn command(self) -> ViewCommands {
        match self {
            ViewRequest::Command(command) | ViewRequest::Place(command) => command,
            ViewRequest::Open => ViewCommands::FitOnScreen,
        }
    }

    /// Applies the request to `view` for `target`, as [`ViewCommands::apply`] does. Returns whether the view changed.
    pub fn apply(
        self,
        view: &mut CanvasView,
        target: &ViewTarget,
        layers: Option<LayerBounds<'_>>,
        pixels_per_point: f32,
        scheme: &ZoomScheme,
    ) -> bool {
        let before = *view;
        let mut fit_target = *target;
        if !matches!(self, Self::Command(_)) {
            fit_target.covered = target.fit_edges();
            fit_target.board_fit = None;
        }
        let fitted = self.command().apply(view, &fit_target, layers, pixels_per_point, scheme);
        if self != ViewRequest::Open || target.is_unbounded() {
            return fitted;
        }
        in_uncovered(view, target.fit_edges(), |view| {
            let fit = zoom::device(view, pixels_per_point);
            let device = scheme.rung_at_or_below(fit.min(scheme.hundred), target.document);
            zoom::about(view, view.rect.center(), device, false, pixels_per_point);
        });
        *view != before
    }
}

/// The Hand tool: a drag pans the view with the document under the pointer; a release while still moving glides on
/// with [`FlickPan`] when Flick Panning is on, unless the drag scrolls all windows (the Scroll All Windows option, or
/// Shift held at the press: no glide, as in the reference application, photocraft#16007); Escape during the drag puts
/// the view back. A wheel zoom or scroll during the drag stays, and the drag pans on from it. It does not autoscroll.
/// Its cursor is the open hand, closed during a press with [`NavigationOptions::grabbing_hand`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct HandTool {
    /// The user's navigation choices (Flick Panning, the closed hand).
    pub options: NavigationOptions,
    /// The view and pointer when the drag began.
    start: Option<(CanvasView, Pos2)>,
    /// The view and pointer the drag maps from: `start`, or the canvas's view and the last pointer once something else
    /// (a wheel zoom or scroll, a page key) moved the view during the drag; a scroll replaces only the axis it moved.
    /// `start` stays the view `cancel` restores.
    base: Option<(CanvasView, Pos2)>,
    /// The view the drag last set, or the canvas's target at the press before any drag: a target that differs from it
    /// was moved by something else.
    seen: Option<CanvasView>,
    /// The pointer at the previous drag pass: a drag step is the flick's input.
    last: Pos2,
    flick: FlickPan,
    birds_eye: Option<BirdsEyeView>,
    /// Lent by the momentary set: a secondary press pans too.
    lent: bool,
    /// The press's scroll-all-windows choice, reported with every pan of the gesture; its release does not glide.
    scroll_all: bool,
    /// The part of a device pixel the glide's steps have not moved yet.
    rest: PanRest,
}

impl HandTool {
    /// A Hand tool under `options`.
    pub fn new(options: NavigationOptions) -> Self {
        Self {
            options,
            start: None,
            base: None,
            seen: None,
            last: Pos2::ZERO,
            flick: FlickPan::default(),
            birds_eye: None,
            lent: false,
            scroll_all: false,
            rest: PanRest::default(),
        }
    }

    /// The captured overview while H was held before the primary mouse press.
    pub fn birds_eye_view(&self) -> Option<BirdsEyeView> {
        self.birds_eye
    }

    /// This tool as the momentary set lends it: a secondary press pans as well.
    #[must_use]
    pub(super) fn lent(mut self) -> Self {
        self.lent = true;
        self
    }

    /// Ends a glide: the app's clamp of the view the tool set (Overscroll off) moved it, so the view hit a scroll
    /// limit.
    pub fn stop_glide(&mut self) {
        self.flick.stop();
    }

    /// The limit of this tool's own pan: with Overscroll on the view stops where the canvas's scroll bars let a thumb
    /// go, with 100 points of the document left in view at the opposite edge of the part the canvas's chrome leaves
    /// ([`CanvasScrollbars::clamp_overscroll`], photocraft#12025); a turned view keeps 100 points of the turned
    /// document's screen-aligned bounds instead (photocraft#18745, [`clamp_hand_overscroll`]). With Overscroll off the
    /// canvas clamps the view it is given to the document's edges. A glide's steps stop at the same limit
    /// ([`limit_glide`](Self::limit_glide)). A view the drag began past the limit is not pulled back ([`limit_drag`]).
    fn limit_pan(&self, start: &CanvasView, view: &mut CanvasView, cx: &ToolContext<'_>) {
        if !self.options.overscroll {
            return;
        }
        let Some(space) = cx.space() else { return };
        let Some(document) = space.document_bounds() else { return };
        // The limit keeps the document in the part of the view the canvas's chrome (a window's scroll bars) leaves, as
        // the canvas's own limit of a middle-button drag does.
        let covered = space.covered();
        limit_drag(start, view, |view| {
            in_uncovered(view, covered, |view| {
                clamp_hand_overscroll(view, document);
            });
        });
    }

    /// Whether a flick glides on.
    pub(crate) fn is_gliding(&self) -> bool {
        self.flick.gliding()
    }

    /// The view after this pass's step of a glide at `now` from `view`, moved by whole device pixels at
    /// `pixels_per_point`.
    fn glide(&mut self, view: &CanvasView, now: f64, pixels_per_point: f32) -> Option<CanvasView> {
        let step = self.flick.advance(now)?;
        let mut next = *view;
        self.rest.pan(&mut next, step, pixels_per_point);
        Some(next)
    }

    /// The limit of a glide's step from `from` to `view`: the drag's ([`limit_pan`](Self::limit_pan)), without a bounce.
    /// In an upright view the glide ends along the axis that reached its limit and runs on along the other
    /// (photocraft#32944); in a turned view a step the limit stops ends the whole glide (photocraft#18745).
    fn limit_glide(&mut self, from: &CanvasView, view: &mut CanvasView, cx: &ToolContext<'_>) {
        let stepped = view.center;
        self.limit_pan(from, view, cx);
        // The limit is measured in the part of the view the chrome leaves, and the way there and back can round the
        // center: only a move past that rounding is the limit's.
        let limited = |at: f64, stepped: f64| (at - stepped).abs() > 1e-6;
        let (x, y) = (limited(view.center.x, stepped.x), limited(view.center.y, stepped.y));
        if from.rotation.abs() < 1e-8 {
            self.flick.stop_axes(x, y);
        } else if x || y {
            self.flick.stop();
        }
    }

    /// The drag's `offset` from its press, in whole device pixels of the canvas's space: the picture moves by whole
    /// device pixels and stays within half a pixel of the pointer.
    fn drag_offset(offset: egui::Vec2, cx: &ToolContext<'_>) -> egui::Vec2 {
        cx.space().map_or(offset, |space| whole_device_pixels(offset, space.pixels_per_point))
    }

    /// Maps the drag from the canvas's view and the last pointer when something else moved the view since the drag last
    /// set it, so the pan keeps that move. The canvas's own clamp of the view the drag set is not such a move, and
    /// neither is a zoom that was already easing at the press. A scroll keeps the drag origin on each screen axis
    /// the scroll did not move.
    fn rebase_on_moved_view(&mut self, cx: &ToolContext<'_>) {
        let (Some(space), Some(mut seen), Some((base, from))) = (cx.space(), self.seen, self.base.as_mut()) else { return };
        let target = space.target();
        seen.rect = target.rect;
        let rezoomed = |zoom: f64| (target.zoom - zoom).abs() > 1e-6 * zoom;
        let turned = (target.rotation - seen.rotation).abs() > 1e-6 || target.flip_x != seen.flip_x;
        // This tolerance absorbs single-precision rounding when measuring the scroll in device pixels. A host can also
        // keep the center itself in single precision: the view the drag set then comes back with a rounded center.
        let scrolled_from = |view: CanvasView| {
            let moved = |center: Point| target.map_vec(target.center - center).abs() * space.pixels_per_point;
            let rounded = Point::new(f64::from(view.center.x as f32), f64::from(view.center.y as f32));
            let moved = moved(view.center).min(moved(rounded));
            (moved.x > 0.05, moved.y > 0.05)
        };
        let (set, settled) = (scrolled_from(seen), scrolled_from(cx.pan_clamped(seen)));
        let (x, y) = (set.0 && settled.0, set.1 && settled.1);
        if rezoomed(seen.zoom) || turned || ((x || y) && rezoomed(base.zoom)) {
            (*base, *from) = (target, self.last);
            return;
        }
        if !x && !y {
            return;
        }
        let offset = self.last - *from;
        // Shrink the remainder so it stays below half a device pixel after the f32 round trip through the origin.
        let remainder = (offset - Self::drag_offset(offset, cx)) * 0.999;
        let origin = self.last - remainder;
        let mut masked = target.map_vec(target.center - base.center);
        if x {
            from.x = origin.x;
        } else {
            masked.x = 0.0;
        }
        if y {
            from.y = origin.y;
        } else {
            masked.y = 0.0;
        }
        base.center += target.unmap_vec(masked);
    }
}

impl CanvasTool for HandTool {
    fn view_only(&self) -> bool {
        true
    }

    fn takes(&self, button: PointerButton, _mods: Mods) -> bool {
        button == PointerButton::Primary || (self.lent && button == PointerButton::Secondary)
    }

    fn secondary_navigates(&self, _mods: Mods) -> bool {
        self.lent
    }

    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        if self.start.is_some() || !self.flick.gliding() {
            return;
        }
        let Some(space) = cx.space() else { return };
        // The glide steps from the view it set, not the shown one, so the parts of a device pixel it keeps add up.
        let from = space.target();
        if let Some(mut view) = self.glide(&from, cx.time, space.pixels_per_point) {
            self.limit_glide(&from, &mut view, cx);
            cx.pan_view(view, self.scroll_all);
        }
        if self.flick.gliding() {
            cx.request_repaint();
        }
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.flick.stop();
        // Use the retained center so a zero-distance pan cannot report display pixel alignment as movement.
        // During a zoom ease, a real drag still takes over from the currently displayed view.
        self.start = cx.space().map(|space| (if space.easing() { space.view } else { space.target() }, pointer.pos));
        self.base = self.start;
        self.seen = cx.space().map(|space| space.target());
        self.last = pointer.pos;
        self.birds_eye = if pointer.button == PointerButton::Primary && pointer.kind == PointerKind::Mouse && cx.held(Key::H) {
            cx.space()
                .zip(cx.fit_view())
                .and_then(|(space, fitted)| BirdsEyeView::with_below_fit(space.target(), fitted, pointer.pos, self.options.birds_eye_below_fit))
        } else {
            None
        };
        if let Some(overview) = self.birds_eye {
            cx.set_view(overview.fitted());
        }
        // Chosen here so a Shift released during the drag does not change where the pan goes.
        self.scroll_all = self.options.scroll_all_windows || pointer.mods.shift;
        ToolAction::Claimed
    }

    fn claims(&self) -> super::ToolClaims {
        let mut claims = super::ToolClaims::NONE;
        claims.freeze_wheel = self.birds_eye.is_some();
        claims
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(overview) = self.birds_eye.as_mut() {
            overview.move_to(pointer.pos);
            cx.request_repaint();
            return;
        }
        self.rebase_on_moved_view(cx);
        let Some((view, from)) = self.base else { return };
        let delta = pointer.pos - self.last;
        self.last = pointer.pos;
        let mut next = view;
        pan(&mut next, Self::drag_offset(pointer.pos - from, cx));
        self.limit_pan(&view, &mut next, cx);
        cx.pan_view(next, self.scroll_all);
        self.seen = Some(next);
        self.flick.drag(pointer.time, delta);
        if delta != egui::Vec2::ZERO {
            cx.request_repaint();
        }
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(mut overview) = self.birds_eye.take() {
            overview.move_to(pointer.pos);
            self.start = None;
            self.base = None;
            self.seen = None;
            cx.set_view(overview.restored());
            return;
        }
        self.rebase_on_moved_view(cx);
        self.start = None;
        self.seen = None;
        let Some((view, from)) = self.base.take() else { return };
        let mut next = view;
        pan(&mut next, Self::drag_offset(pointer.pos - from, cx));
        // The drag's own end, before the glide: the same limit the drag stops at.
        self.limit_pan(&view, &mut next, cx);
        // Letting go while the pointer still moves starts the glide, whose first step is this pass's.
        self.flick.release(pointer.time, self.options.flick_panning && !self.scroll_all);
        let pixels_per_point = cx.space().map_or(0.0, |space| space.pixels_per_point);
        if let Some(mut view) = self.glide(&next, pointer.time, pixels_per_point) {
            self.limit_glide(&next, &mut view, cx);
            next = view;
        }
        if self.flick.gliding() {
            cx.request_repaint();
        }
        cx.pan_view(next, self.scroll_all);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        if let Some(overview) = self.birds_eye.take() {
            self.start = None;
            // Escape accepts the temporary Fit; host/focus cancellation restores the pre-gesture view.
            cx.set_view(if reason == CancelReason::Escape { overview.fitted() } else { overview.original() });
        }
        if let Some((view, _)) = self.start.take() {
            cx.set_view(view);
        }
        self.base = None;
        self.seen = None;
        self.flick.stop();
    }

    fn key(&mut self, _key: &ToolKey, _cx: &mut ToolContext<'_>) -> bool {
        self.flick.stop();
        false
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(overview), Some(style)) = (self.birds_eye.filter(BirdsEyeView::shows_frame), cx.style()) else { return };
        draw.stroke(
            &PaintShape::Polygon(overview.frame().to_vec()),
            StrokeWidth::Hairline,
            style.color(style.tokens.color.overlay.halo.with_alpha(255)),
        );
    }

    fn cursor(&self, _cx: &ToolContext<'_>) -> Cursor {
        // The press sets `start`, for Bird's Eye View too, and its release or cancel takes it: a glide has an open hand.
        let holds = self.options.grabbing_hand && self.start.is_some();
        if holds { PaintedCursor::Grabbing } else { PaintedCursor::Hand }.into()
    }

    fn autoscrolls(&self) -> bool {
        false
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the arrow keys and the page keys scroll the view")
    }
}

/// The Zoom tool: a click steps the ladder about the clicked point (Alt: out; Zoom Clicked Point to Center centres
/// it), from the zoom a running ease heads for, so each click during an ease is one more step. A press held still zooms
/// continuously ([`HoldZoom`], Animated Zoom only), a drag scrubs or draws a zoom rectangle ([`ZoomDrag`], Scrubby Zoom,
/// once the pointer is [`ZoomDrag::START`] points away; Shift at the release
/// snaps a scrub to the nearest rung), which Space moves while held. Space held since the press (Cmd+Space lends the
/// tool) sizes the rectangle until it is let go. A rectangle's corner held at the canvas edge or past it scrolls the
/// view, and the corner under the press stays on its document point. The cursor is the magnifier, with a minus while the
/// tool zooms out. At a zoom limit the view stays put. The tool reads the document's size from the canvas's
/// [`CanvasSpace`](super::CanvasSpace) (the size given to [`Canvas::document`](super::Canvas::document)); on a canvas
/// given no document it does nothing.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ZoomTool {
    /// Zoom out instead of in (the tool's zoom-out mode); a held Alt flips it on the selected tool.
    pub out: bool,
    /// Lent by the momentary set: the held keys chose the direction, Alt included, so Alt flips nothing.
    lent: bool,
    /// The navigation choices the tool reads.
    pub options: NavigationOptions,
    hold: Option<HoldZoom>,
    /// The pass time at which the hold started zooming.
    hold_began: Option<f64>,
    drag: Option<ZoomDrag>,
    /// The view, time and screen point of the press in progress.
    press: Option<(CanvasView, f64, Pos2)>,
    /// A zoom eased at any point during this press: its click steps from the current target.
    eased: bool,
    /// The pointer at the last drag sample.
    last: Pos2,
    /// The press is a drag: a scrub's pointer reached [`ZoomDrag::START`]; a rectangle got a host `drag` call (the
    /// pointer moved past the arena's slop). A scrub takes every move, so it gets `drag` calls short of the slop too.
    dragged: bool,
    /// Space moves the rectangle while held: it was up at the press, or let go since.
    space_moves: bool,
    /// An Alt+click zoom-out step whose ease letting go of Alt ends at its target.
    alt_step: Option<AltStep>,
}

/// An Alt+click zoom-out step on its way: asked for in the click's release on `canvas`, then easing from the next pass
/// there as the ease of `token`. Any other ease of that canvas (a view command's, toward the same zoom too) replaced
/// the step; the passes of other canvases the app runs the same tool on (side-by-side documents) leave it alone.
#[derive(Clone, Copy, Debug, PartialEq)]
struct AltStep {
    token: EaseToken,
    easing: bool,
    canvas: Option<egui::Id>,
}

impl ZoomTool {
    /// A Zoom tool under `options`.
    pub fn new(options: NavigationOptions) -> Self {
        Self {
            out: false,
            lent: false,
            options,
            hold: None,
            hold_began: None,
            drag: None,
            press: None,
            eased: false,
            last: Pos2::ZERO,
            dragged: false,
            space_moves: false,
            alt_step: None,
        }
    }

    /// This tool as the momentary set lends it: its direction is final.
    #[must_use]
    pub(super) fn lent(mut self) -> Self {
        self.lent = true;
        self
    }

    /// Whether the tool zooms out with `mods` held.
    fn zooms_out(&self, mods: Mods) -> bool {
        self.out != (mods.alt && !self.lent)
    }

    /// Whether the press in progress is a rectangle drag of a lent Zoom Out: it shows no rectangle, and its release
    /// steps out once about the press point, however far and in whatever direction the pointer went.
    fn steps_out_on_release(&self) -> bool {
        self.lent && self.out && self.drag.as_ref().is_some_and(|drag| drag.rect().is_some())
    }

    /// While Space moves the rectangle, brings it along with the pointer from its last sample to `at`, and with a view
    /// that scrolled under it.
    fn move_with_space(&mut self, at: Pos2, cx: &ToolContext<'_>) {
        if self.space_moves
            && cx.held(Key::Space)
            && let (Some(drag), Some(space)) = (self.drag.as_mut(), cx.space())
        {
            drag.shift(&space.view, at - self.last);
        }
    }

    /// One pass of a press in progress, with the pointer at `at`: the hold zooms once past its delay (and then the
    /// drag has nothing to do), else the drag scrubs or moves the rectangle's corner. The hold runs on the pass clock
    /// in `each_pass` only ([`HoldPass::Pass`]); a `drag` call ([`HoldPass::Move`]) leaves it as the pass left it.
    fn advance(&mut self, at: Pos2, mods: Mods, time: f64, pass: HoldPass, cx: &mut ToolContext<'_>) {
        let out = self.zooms_out(mods);
        let (Some(drag), Some(space)) = (self.drag.as_mut(), cx.space()) else { return };
        let Some(size) = space.document() else { return };
        let ppp = space.pixels_per_point;
        let scheme = space.zoom_scheme();
        let mut view = space.view;
        let before = view;
        let mut waiting = false;
        let mut began = false;
        let held = match (self.hold.as_mut(), pass) {
            (Some(hold), HoldPass::Pass) => {
                let was = hold.zooming();
                let held = hold.advance(&mut view, time, out, size, ppp, &scheme);
                began = !was && held;
                // The press asks for passes while it waits out the delay and while it zooms.
                waiting = held || hold.waiting(time);
                held
            }
            // A move of a hold that zooms: the pass's `each_pass` already zoomed it to the pass time.
            (Some(hold), HoldPass::Move) if hold.zooming() => true,
            // A move of a hold that has not started: the next pass's `each_pass` starts it or the drag drops it.
            (Some(_), HoldPass::Move) => {
                waiting = true;
                false
            }
            (None, _) => false,
        };
        if began {
            self.hold_began = Some(time);
        }
        if !held {
            drag.drag(&mut view, at, size, ppp, &scheme);
            if drag.scrubbing() {
                cx.zoomed(ViewZoom::Scrub);
            }
        }
        if waiting {
            cx.request_repaint();
        }
        if view != before {
            cx.set_view(view);
        }
    }

    /// Letting go of Alt while an Alt+click zoom-out step eases shows the step's target at once, with its anchor: the
    /// target already keeps the clicked point. Other keys, the pointer and an ease that ended leave the step alone.
    fn end_alt_step(&mut self, cx: &mut ToolContext<'_>) {
        let Some(step) = self.alt_step.filter(|step| step.canvas == cx.space().and_then(|space| space.canvas())) else { return };
        let ours = cx.space().filter(|space| space.ease_token() == Some(step.token));
        if !cx.mods.alt {
            self.alt_step = None;
            if let Some(space) = ours {
                cx.set_view(space.target());
            }
            return;
        }
        self.alt_step = match (step.easing, ours.is_some()) {
            (false, true) => Some(AltStep { easing: true, ..step }),
            (true, false) => None,
            _ => Some(step),
        };
    }

    /// The zoom rectangle's width and height in document pixels beside the pointer, as the marquee shows its size
    /// (Scrubby Zoom off). The sides are measured along the screen, so a turned view reads them as drawn. A press held
    /// still that zooms has no rectangle to size.
    fn show_readout(&self, cx: &mut ToolContext<'_>) {
        if self.hold.is_some() || self.steps_out_on_release() {
            return;
        }
        let (Some(rect), Some(space)) = (self.drag.as_ref().and_then(ZoomDrag::rect), cx.space()) else { return };
        let view = space.view;
        let side = |to: Pos2| (view.to_doc(to) - view.to_doc(rect.left_top())).hypot().round();
        let (w, h) = (side(rect.right_top()), side(rect.left_bottom()));
        let (words, units) = (cx.words::<CanvasWords>(), cx.units());
        cx.readout(vec![
            (Label::from(words.crop_width.as_str().to_owned()), units.pixels(w)),
            (Label::from(words.crop_height.as_str().to_owned()), units.pixels(h)),
        ]);
    }
}

/// Which call advances a Zoom tool press: the hold zooms on the pass clock, so only `each_pass` moves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldPass {
    /// `each_pass`, at the pass time, before the pass's moves reach `drag`.
    Pass,
    /// A `drag` call, at a move's own time: a scrub takes several in one pass.
    Move,
}

/// The result of a valid click, kept separate from an invalid or unavailable click.
enum ZoomClick {
    Changed(CanvasView),
    AtLimit,
}

/// The view a click during a zoom ease steps from: `shown` (the view part way through the ease) at the zoom of
/// `target` (the view the ease heads for), with the document point shown at `screen` kept there. `None` when the
/// target's zoom is not a finite positive number or `screen` is not finite: the click has no view to step from.
fn step_base(shown: &CanvasView, target: &CanvasView, screen: Pos2, pixels_per_point: f32) -> Option<CanvasView> {
    let goal = zoom::device(target, pixels_per_point);
    if !(goal.is_finite() && goal > 0.0 && screen.is_finite()) {
        return None;
    }
    let mut base = *shown;
    zoom::anchor(&mut base, screen, shown.to_doc(screen), goal, pixels_per_point);
    Some(base)
}

/// A click steps once using the current scheme. A real directional bound is an eligible click;
/// malformed input or a scheme with no applicable step is not a bound and reports nothing.
fn click_step(
    view: &CanvasView,
    screen: Pos2,
    out: bool,
    size: Size,
    options: &NavigationOptions,
    pixels_per_point: f32,
    scheme: &ZoomScheme,
) -> Option<ZoomClick> {
    let current = zoom::device(view, pixels_per_point);
    let (minimum, maximum) = (scheme.min(size), scheme.max_device());
    let valid_floor = match scheme.floor {
        craft_behavior::ZoomFloor::ShorterSide(value) | craft_behavior::ZoomFloor::Fixed(value) => value.is_finite() && value > 0.0,
        craft_behavior::ZoomFloor::ShorterSideWithin { pixels, least, most, .. } => {
            [pixels, least, most].iter().all(|value| value.is_finite() && *value > 0.0)
        }
        _ => false,
    };
    if !pixels_per_point.is_finite()
        || pixels_per_point <= 0.0
        || !current.is_finite()
        || current <= 0.0
        || !view.rect.is_finite()
        || !view.rect.size().is_finite()
        || !view.rect.is_positive()
        || !view.center.x.is_finite()
        || !view.center.y.is_finite()
        || !screen.is_finite()
        || !size.width.is_finite()
        || size.width <= 0.0
        || !size.height.is_finite()
        || size.height <= 0.0
        || !scheme.hundred.is_finite()
        || scheme.hundred <= 0.0
        || !valid_floor
        || !minimum.is_finite()
        || minimum <= 0.0
        || !maximum.is_finite()
        || maximum < minimum
        || !scheme.rungs.iter().all(|rung| rung.is_finite() && *rung > 0.0)
    {
        return None;
    }
    let limit = if out { minimum } else { maximum };
    let at_limit = (if out { current <= limit } else { current >= limit }) || (current / limit - 1.0).abs() <= 1e-9;
    // The host may store its zoom in f32, so a view read back at the floor can be rounded to either side.
    let steps_up_from_minimum = out && options.zoom_out_click_toggles_minimum && (current / minimum - 1.0).abs() <= f64::from(f32::EPSILON);
    if at_limit && !steps_up_from_minimum {
        return Some(ZoomClick::AtLimit);
    }
    let next = if steps_up_from_minimum {
        // The first rung above the minimum, also one closer to it than the ladder's 0.1 % rung tolerance.
        let next = scheme
            .rungs
            .iter()
            .map(|rung| rung * scheme.hundred)
            .find(|rung| *rung > minimum * (1.0 + 1e-9))
            .map_or(maximum, |rung| rung.min(maximum));
        if next <= minimum {
            return Some(ZoomClick::AtLimit);
        }
        next
    } else {
        let next = scheme.step(current, if out { -1 } else { 1 }, size);
        // Below the lowest rung there is no stop to step out to, so the toggle goes back to the minimum itself.
        if out && options.zoom_out_click_toggles_minimum && next >= current { minimum } else { next }
    };
    if !next.is_finite() || next <= 0.0 {
        return None;
    }
    if (next / current - 1.0).abs() <= 1e-9 {
        return None;
    }
    let mut stepped = *view;
    zoom::about(&mut stepped, screen, next, options.zoom_clicked_point_to_center, pixels_per_point);
    (stepped.zoom.is_finite() && stepped.zoom > 0.0 && stepped.center.x.is_finite() && stepped.center.y.is_finite())
        .then_some(ZoomClick::Changed(stepped))
}

impl CanvasTool for ZoomTool {
    fn view_only(&self) -> bool {
        true
    }

    fn each_pass_lent(&mut self, cx: &mut ToolContext<'_>) {
        self.end_alt_step(cx);
    }

    /// A scrub takes every move: its start is the first move [`ZoomDrag::START`] points out, and a slow pass that
    /// brings many moves would otherwise hand it only the last one, so the scrub would start far out and lose the
    /// offset up to there. The tool decides its click itself ([`ZoomDrag::starts`]). A zoom rectangle keeps the host's
    /// click distance.
    fn takes_every_move(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.rect().is_none())
    }

    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.end_alt_step(cx);
        // The hold advances without pointer movement, so a press held perfectly still keeps zooming.
        if self.press.is_some() {
            self.eased |= cx.space().is_some_and(|space| space.easing());
            let (at, mods, time) = (self.last, cx.mods, cx.time);
            self.move_with_space(at, cx);
            self.advance(at, mods, time, HoldPass::Pass, cx);
        }
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let Some(space) = cx.space().filter(|space| space.document().is_some()) else {
            return ToolAction::Claimed;
        };
        let view = space.view;
        // A no-op click can leave this ease running; keep only the step this canvas still owns.
        self.alt_step = self.alt_step.filter(|step| space.ease_token() == Some(step.token) && space.canvas() == step.canvas);
        self.press = Some((view, pointer.time, pointer.pos));
        self.eased = space.easing();
        self.last = pointer.pos;
        self.dragged = false;
        self.space_moves = !cx.held(Key::Space);
        self.hold = self.options.animated_zoom.then(|| HoldZoom::press(pointer.pos, view.to_doc(pointer.pos), pointer.time));
        self.hold_began = None;
        self.drag = Some(ZoomDrag::begin(&view, pointer.pos, self.options.scrubby_zoom, space.pixels_per_point));
        if self.hold.is_some() {
            cx.request_repaint();
        }
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.space_moves |= !cx.held(Key::Space);
        self.move_with_space(pointer.pos, cx);
        self.last = pointer.pos;
        // A scrub starts only once the pointer is far enough from the press; short of that the press is still a click
        // or a hold.
        self.dragged |= self.drag.as_ref().is_some_and(|drag| drag.starts(pointer.pos));
        // A hold that has not started zooming is a drag now. So is one that started in this pass: `each_pass` runs
        // before the pass's moves arrive, and a slow pass can bring moves made before the delay ran out. Its zoom is
        // undone, back to the press's view.
        let began_now = self.hold_began == Some(cx.time);
        if self.dragged && self.hold.as_ref().is_some_and(|hold| !hold.zooming() || began_now) {
            if self.hold.take().is_some_and(|hold| hold.zooming())
                && let Some((view, _, _)) = self.press
            {
                cx.set_view(view);
            }
            self.hold_began = None;
        }
        self.advance(pointer.pos, pointer.mods, pointer.time, HoldPass::Move, cx);
        self.show_readout(cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let steps_out = self.steps_out_on_release();
        let (Some((start, _, anchor)), Some(drag), Some(space)) = (self.press.take(), self.drag.take(), cx.space()) else { return };
        let hold = self.hold.take();
        let Some(document) = space.document_bounds() else { return };
        let size = document.size();
        let ppp = space.pixels_per_point;
        let scheme = space.zoom_scheme();
        let out = self.zooms_out(pointer.mods);
        // A release can first reach the scrub's start after smaller moves: the host has already called `drag` for
        // those moves, so it need not call it again at the release position. Apply the same-pass rule here too.
        let scrubs = drag.rect().is_none() && drag.starts(pointer.pos);
        let held = hold.is_some_and(|hold| hold.zooming());
        let interrupted = held && scrubs && self.hold_began == Some(cx.time);
        // A hold from an earlier pass, or a release short of the start, keeps its zoom and is no click.
        if held && !interrupted {
            return;
        }
        if !self.dragged && !scrubs {
            // A click steps from the view the press found. If a zoom eased during the press, it steps from the
            // current target's zoom about the point shown under the pointer, even if the ease already ended.
            let eased = self.eased || space.easing();
            let seen = if eased { space.view } else { start };
            let from = if eased { step_base(&seen, &space.target(), anchor, ppp) } else { Some(start) };
            let step = from.and_then(|from| click_step(&from, anchor, out, size, &self.options, ppp, &scheme));
            let report = step.is_some();
            match step {
                Some(ZoomClick::Changed(next)) if self.options.animated_zoom => {
                    let anchored = (!self.options.zoom_clicked_point_to_center).then(|| (seen.to_doc(anchor), anchor));
                    let token = cx.ease_view(next, anchored);
                    // Alt chose this step's zoom-out: letting go of it ends the ease.
                    let alt_out = out && !self.out && pointer.mods.alt && !self.lent;
                    self.alt_step = alt_out.then_some(AltStep { token, easing: false, canvas: space.canvas() });
                }
                Some(ZoomClick::Changed(next)) => cx.set_view(next),
                // An ease that runs on toward its zoom keeps running.
                Some(ZoomClick::AtLimit) | None if eased => {}
                Some(ZoomClick::AtLimit) | None => cx.set_view(start),
            }
            if report {
                cx.zoomed(ViewZoom::Step { out });
                if !self.lent {
                    cx.zoom_step(out);
                }
            }
            return;
        }
        // The first scrub sample zooms nothing, so undo the interrupted hold before passing it the release.
        let mut view = if interrupted { start } else { space.view };
        if steps_out {
            let current = zoom::device(&view, ppp);
            let next = scheme.step(current, -1, size);
            // From a zoom below the document's least, the step gives that least: a zoom out never zooms in.
            if next < current {
                zoom::anchor(&mut view, anchor, start.to_doc(anchor), next, ppp);
            }
            cx.set_view(view);
            cx.zoomed(ViewZoom::Step { out: true });
            return;
        }
        let mut drag = drag;
        // Shift held at the release fills the view with the rectangle, and so does the option.
        drag.fill(pointer.mods.shift || self.options.zoom_rectangle_fills);
        drag.drag(&mut view, pointer.pos, size, ppp, &scheme);
        // Shift at the release puts a scrub on the nearest rung.
        if pointer.mods.shift {
            drag.snap(&mut view, size, ppp, &scheme);
        }
        let zoomed = if drag.scrubbing() { Some(ViewZoom::Scrub) } else { drag.released(&view, out, document, cx.slop) };
        drag.release_in(&mut view, out, document, ppp, cx.slop, &scheme);
        cx.set_view(view);
        if let Some(zoomed) = zoomed {
            cx.zoomed(zoomed);
        }
    }

    fn cancel(&mut self, _reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.hold = None;
        self.drag = None;
        if let Some((view, _, _)) = self.press.take() {
            cx.set_view(view);
        }
    }

    /// The zoom rectangle while drawn.
    fn paint(&self, _draw: &Draw<'_>, cx: &ToolContext<'_>) {
        if self.steps_out_on_release() {
            return;
        }
        let Some(rect) = self.drag.as_ref().and_then(ZoomDrag::rect) else { return };
        let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
        cx.marching_ants(&corners, true);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        PaintedCursor::zoom(self.zooms_out(cx.mods)).into()
    }

    /// Only a rectangle being drawn scrolls: not a scrub, a press held still that zooms, or a lent zoom-out drag, which
    /// has no rectangle to grow.
    fn autoscrolls(&self) -> bool {
        self.dragged && self.hold.is_none() && !self.steps_out_on_release() && self.drag.as_ref().is_some_and(|drag| drag.rect().is_some())
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Zoom In and Zoom Out commands; the zoom rectangle has no numeric form")
    }
}

/// State of an active Rotate View drag.
#[derive(Clone, Copy, Debug)]
struct RotateDrag {
    turn: ViewTurn,
    start: CanvasView,
    /// Angle produced by `drag` in the current pass, cleared at the start of each pass so stationary passes follow
    /// `space.view.rotation` when a view command turns the canvas.
    drag_angle: Option<f64>,
    last_sign: f64,
    /// Overlay latched when the drag began so changing the overlay mid-drag does not mix readouts.
    overlay: RotateViewOverlay,
}

fn update_last_sign(last_sign: &mut f64, rotation: f64) {
    let mut norm = rotation.rem_euclid(360.0);
    if norm > 180.0 {
        norm -= 360.0;
    }
    if norm.abs() > 0.05 && (norm.abs() - 180.0).abs() > 0.05 {
        *last_sign = norm.signum();
    }
}

/// The Rotate View tool: a drag turns the view about the canvas centre ([`ViewTurn`]); a double click or Escape (with
/// no drag running) resets the angle to 0.
#[derive(Clone, Debug, Default)]
pub struct RotateViewTool {
    drag: Option<RotateDrag>,
    dragged: bool,
    overlay: RotateViewOverlay,
}

impl RotateViewTool {
    /// Sets what the tool paints over the canvas during a drag. Defaults to [`RotateViewOverlay::Compass`].
    #[must_use]
    pub fn overlay(mut self, overlay: RotateViewOverlay) -> Self {
        self.overlay = overlay;
        self
    }

    /// Changes what the tool paints over the canvas during a drag. An active drag keeps the overlay it started with;
    /// the new overlay takes effect on the next drag.
    pub fn set_overlay(&mut self, overlay: RotateViewOverlay) {
        self.overlay = overlay;
    }
}

impl CanvasTool for RotateViewTool {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        if let Some(space) = cx.space() {
            if space.rotation_reset() {
                self.drag = None;
            } else if let Some(drag) = &mut self.drag {
                drag.drag_angle = None;
                update_last_sign(&mut drag.last_sign, space.view.rotation);
            }
        }
    }

    fn view_only(&self) -> bool {
        true
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.drag = cx.space().map(|space| {
            let rot = space.view.rotation;
            RotateDrag {
                turn: ViewTurn::begin(&space.view, pointer.pos),
                start: space.view,
                drag_angle: None,
                last_sign: if rot < 0.0 { -1.0 } else { 1.0 },
                overlay: self.overlay,
            }
        });
        self.dragged = false;
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(drag) = &mut self.drag else { return };
        self.dragged = true;
        let mut view = drag.start;
        view.rotation = drag.turn.drag(pointer.pos, pointer.mods.shift, drag.start.flip_x);
        update_last_sign(&mut drag.last_sign, view.rotation);
        drag.drag_angle = Some(view.rotation);
        let rows = (drag.overlay == RotateViewOverlay::Compass).then(|| angle_row(&cx.words::<CanvasWords>(), &cx.units(), view.rotation));
        // A second press resets only this view on release, so its interim turns stay local too.
        if pointer.clicks >= 2 {
            cx.set_view(view);
        } else {
            cx.rotate_view(view);
        }
        if let Some(rows) = rows {
            cx.readout(rows);
        }
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(drag) = self.drag.take() else { return };
        let mut view = drag.start;
        view.rotation = if pointer.clicks >= 2 { 0.0 } else { drag.turn.drag(pointer.pos, pointer.mods.shift, drag.start.flip_x) };
        if std::mem::take(&mut self.dragged) && pointer.clicks < 2 {
            cx.rotate_view(view);
        } else {
            cx.set_view(view);
        }
    }

    /// Escape puts the angle back to 0 (not during a drag: that cancels it).
    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        let Some(space) = cx.space() else { return false };
        if !matches!(key, ToolKey::Cancel) || self.drag.is_some() || space.view.rotation == 0.0 {
            return false;
        }
        let mut view = space.view;
        view.rotation = 0.0;
        cx.set_view(view);
        true
    }

    fn cancel(&mut self, _reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.dragged = false;
        if let Some(drag) = self.drag.take() {
            cx.set_view(drag.start);
        }
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(drag), Some(space), Some(style)) = (self.drag, cx.space(), cx.style()) else { return };
        match drag.overlay {
            RotateViewOverlay::Compass => super::rotate::paint_drag_compass(draw, style, &space.view),
            RotateViewOverlay::AngleGuide => {
                let units = cx.units();
                let rotation = drag.drag_angle.unwrap_or(space.view.rotation);
                super::rotate::paint_drag_angle_guide(draw, style, &units, &space.view, rotation, drag.last_sign, cx.readouts_shown());
            }
        }
    }

    fn cursor(&self, _cx: &ToolContext<'_>) -> Cursor {
        PaintedCursor::RotateView.into()
    }

    fn autoscrolls(&self) -> bool {
        false
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Rotate View commands")
    }
}

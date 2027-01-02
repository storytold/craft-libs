//! `FullWindowCanvas`: the canvas region of a full-window dialog, and `RasterOverlay`, a further image drawn over it.

use super::view::FullWindowView;
use crate::canvas::{
    Canvas, CanvasTool, HandTool, Momentary, NavigationOptions, PixelRect, RasterDisplay, RasterSource, ToolHost, ToolHostResponse, tool_pass,
    zoom_motion,
};
use crate::contract::{Bind, NoValue, Outcome, Props as _, Show as _, ShowContainer as _};
use crate::dialog::DialogWords;
use crate::layout_components::Stack;
use crate::primitives::{Checker, Revision};
use crate::runtime::env::{Env, Label};
use crate::runtime::measure;
use crate::runtime::memory::{global, with_session};
use craft_behavior::geometry::quad::Homography;
use craft_behavior::kurbo::{Point, Rect as Rect64};
use craft_behavior::{CancelReason, CanvasView, EditEvent, Mixed, PixelSize};
use egui::{Color32, ColorImage, Context, Id, Rect, Response, Ui};
use std::sync::Arc;

/// An image drawn over the canvas's image: the selection's ants, Content-Aware Fill's sampling tint, Liquify's freeze
/// mask. The source covers the image's pixels as the image's own source does (one texel per pixel at factor 1); an
/// app that keeps the overlay at a reduced resolution answers `read` from its reduced copy. The overlay is drawn
/// through a `RasterDisplay` of its own over the same view, so it lines up with the image at every zoom.
pub struct RasterOverlay<'a> {
    source: &'a dyn RasterSource,
    tint: Option<Color32>,
    mapping: Option<(Homography, u32, Option<Rect64>)>,
}

impl<'a> RasterOverlay<'a> {
    /// An overlay of `source`.
    pub fn new(source: &'a dyn RasterSource) -> Self {
        RasterOverlay { source, tint: None, mapping: None }
    }

    /// Multiplies the overlay's texels by `tint`: the user's sampling-area colour over a coverage mask.
    #[must_use]
    pub fn tint(mut self, tint: Color32) -> Self {
        self.tint = Some(tint);
        self
    }

    /// Draws the overlay through `frame` (the unit square onto the document) on a `cells` by `cells` mesh, so a
    /// perspective frame shows it foreshortened: Vanishing Point's paste on a plane. A cell whose centre lies
    /// outside the frame's unit square is left out. The mesh goes through the same raster path as the overlay's
    /// flat form.
    #[must_use]
    pub fn mapped(mut self, frame: Homography, cells: u32) -> Self {
        self.mapping = Some((frame, cells, self.mapping.and_then(|(_, _, placed)| placed)));
        self
    }

    /// Where the overlay's image lies in the mapped frame's unit square (default: all of it), so the frame can be
    /// the plane the image sits on. Only with [`mapped`](Self::mapped).
    #[must_use]
    pub fn placed(mut self, placed: Rect64) -> Self {
        if let Some((_, _, at)) = self.mapping.as_mut() {
            *at = Some(placed);
        }
        self
    }
}

/// A source with its texels multiplied by a tint.
struct Tinted<'a> {
    source: &'a dyn RasterSource,
    tint: Color32,
}

impl RasterSource for Tinted<'_> {
    fn size(&self) -> PixelSize {
        self.source.size()
    }

    fn revision(&self) -> Revision {
        Revision::of(&(self.source.revision(), self.tint.to_array()))
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        self.source.read(region, factor, out);
        let times = |a: u8, b: u8| ((u16::from(a) * u16::from(b) + 127) / 255) as u8;
        let tint = self.tint;
        for texel in &mut out.pixels {
            *texel = Color32::from_rgba_premultiplied(
                times(texel.r(), tint.r()),
                times(texel.g(), tint.g()),
                times(texel.b(), tint.b()),
                times(texel.a(), tint.a()),
            );
        }
    }
}

/// What a full-window canvas reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct FullWindowCanvasOutput {
    /// The canvas's response.
    pub response: Response,
    /// The image point under the pointer, in image pixels, while it is over the canvas.
    pub hover: Option<Point>,
    /// What the tool host did: the gesture phase, the key the tool took and the cursor it asked for.
    pub tool: ToolHostResponse,
}

impl Outcome for FullWindowCanvasOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

type ControlsFn<'a> = Box<dyn FnMut(&mut Ui, Rect) + 'a>;

/// The canvas region of a full-window dialog: the app's image, its overlays and one tool, filling what the other
/// regions left.
///
/// - **Look.** The canvas surface; the image through `RasterDisplay` over the [checkerboard](Self::checkerboard), with
///   the divider rule outside its edge;
///   then each [`RasterOverlay`] in the order given (they paint and have no AccessKit node of their own); then the canvas controls of [`controls`](Self::controls); then
///   the tool's own painting and cursor.
/// - **View.** [`FullWindowView`], bound by the app, fits the image on the first pass and keeps fitting it until the
///   user zooms or pans. The inner `Canvas` fits it on the rect its body fills and writes it back. The canvas
///   moves the view as every document canvas does: the wheel, pinch and two-finger scroll follow the user's
///   [`NavigationOptions`], zooming about the pointer; the middle button pans; Overscroll off keeps the image in view;
///   a tool's eased zoom eases. Space-drag and the momentary Zoom (Cmd+Space, Alt+Space) run in the tool host
///   from a [`Momentary`] set the canvas keeps between passes. The zoom commands (`ViewCommands`) reach the view through the dialog's command scope and the
///   zoom bar; the canvas is no instance of them, so the chords act on the view while it has the focus.
/// - **Tool.** One `CanvasTool` in a `ToolHost` on this canvas; presses, drags, keys and the cursor are the host's.
///   Without a tool the canvas navigates with a Hand tool it keeps between passes.
/// - **Keyboard and AccessKit.** The canvas is one Tab stop named by its label; while it has the focus its keys are
///   the tool's. The image, overlays and tool geometry never mirror in a right-to-left interface.
#[derive(crate::contract::Pattern)]
#[must_use = "show the canvas with `show`"]
pub struct FullWindowCanvas<'a> {
    view: Bind<'a, FullWindowView>,
    source: &'a dyn RasterSource,
    checkerboard: Option<Checker>,
    overlays: Vec<RasterOverlay<'a>>,
    tool: Option<&'a mut dyn CanvasTool>,
    navigation: NavigationOptions,
    controls: Option<ControlsFn<'a>>,
}

impl<'a> FullWindowCanvas<'a> {
    /// A canvas showing the image `source` through `view`.
    ///
    /// The canvas writes the view it settled on its rect, and the view the wheel, a pan or the tool made, through
    /// `view`, so a binding is the one place the view lives: one the app owns (`Bind::bound`), the canvas's own
    /// memory (`Bind::kept`), or a given value (`Bind::given`), which is read and never written.
    pub fn new(view: Bind<'a, FullWindowView>, source: &'a dyn RasterSource) -> Self {
        FullWindowCanvas {
            view,
            source,
            checkerboard: None,
            overlays: Vec::new(),
            tool: None,
            navigation: NavigationOptions::default(),
            controls: None,
        }
    }

    /// The user's transparency grid under the image; without one the image draws straight on the canvas.
    pub fn checkerboard(mut self, checker: Checker) -> Self {
        self.checkerboard = Some(checker);
        self
    }

    /// Draws `overlay` over the image, after the overlays added before it.
    pub fn overlay(mut self, overlay: RasterOverlay<'a>) -> Self {
        self.overlays.push(overlay);
        self
    }

    /// The tool the canvas runs this pass.
    pub fn tool(mut self, tool: &'a mut dyn CanvasTool) -> Self {
        self.tool = Some(tool);
        self
    }

    /// The user's navigation options (default: Photoshop's).
    pub fn navigation(mut self, options: NavigationOptions) -> Self {
        self.navigation = options;
        self
    }

    /// Shows the workspace's canvas controls (guides, a crop, planes, pins) over the image and overlays. `show` gets
    /// the canvas's body and the rect to show each control at (`show_at`).
    pub fn controls(mut self, show: impl FnMut(&mut Ui, Rect) + 'a) -> Self {
        self.controls = Some(Box::new(show));
        self
    }

    /// Ends the gesture in progress on the full-window canvas `canvas` (the id of its response) now, without a commit:
    /// the workspace switches its tool or steps its history. `tool` is the tool the canvas ran in its last pass, `None`
    /// for a canvas without one.
    ///
    /// Call it in place of [`ToolHost::cancel`], which does not reach the tools the canvas keeps. A drag of the momentary
    /// Hand or Zoom, or of the Hand a canvas without a tool navigates with, ends here too: the view goes back to where
    /// the press found it, and a zoom marquee is no longer drawn. `tool` is not told of such a drag. Returns what
    /// [`ToolHost::cancel`] returns.
    pub fn cancel(ctx: &Context, canvas: Id, tool: Option<&mut dyn CanvasTool>, reason: CancelReason) -> ToolHostResponse {
        with_session(ctx, kept_tools(canvas), |slot: &mut KeptTools| {
            let host = match slot.momentary.as_mut() {
                Some(momentary) => ToolHost::new().momentary(momentary),
                None => ToolHost::new(),
            };
            match tool {
                Some(tool) => host.cancel(ctx, canvas, tool, reason),
                None => {
                    let hand = slot.hand.get_or_insert_with(|| HandTool::new(NavigationOptions::default()));
                    host.cancel(ctx, canvas, hand, reason)
                }
            }
        })
    }

    /// Takes the view the gesture that [`cancel`](Self::cancel) ended puts back, for a workspace that may not show the
    /// canvas in its next pass. Left there, the canvas reports it in the next pass that shows it, however late.
    pub fn take_cancelled_view(ctx: &Context, canvas: Id) -> Option<CanvasView> {
        ToolHost::take_cancelled_view(ctx, canvas)
    }

    /// Whether the tool of the canvas `canvas` (the id of its response) zoomed in its last pass with a zoom that eases
    /// from the next pass on: the canvas still shows the view before it. A canvas shown beside it, on the same
    /// [`FullWindowView`], shows that one too in this pass, and then takes the ease with [`share_ease`](Self::share_ease).
    pub fn ease_waits(ctx: &Context, canvas: Id) -> bool {
        zoom_motion::ease_waits(ctx, canvas)
    }

    /// Moves the canvas `to` as the canvas `from` (the ids of their responses), where both show one [`FullWindowView`]
    /// side by side: a zoom that eases on `from` from the next pass on does so on `to`, and an ease still running on `to`
    /// ends when `from` runs none. Call it after `from` has shown.
    pub fn share_ease(ctx: &Context, from: Id, to: Id) {
        let middle = |canvas| ToolHost::shown_space(ctx, canvas).map(|space| space.view.rect.center());
        let by = middle(from).zip(middle(to)).map_or(egui::Vec2::ZERO, |(from, to)| to - from);
        zoom_motion::share_ease(ctx, from, to, by);
    }

    /// Shows the canvas in the rest of `ui`.
    pub fn show(self, ui: &mut Ui) -> FullWindowCanvasOutput {
        let FullWindowCanvas { mut view, source, checkerboard, overlays, mut tool, navigation, mut controls } = self;
        let ppp = ui.pixels_per_point();
        let label: Label = Env::of(ui).words::<DialogWords>().full_window_canvas.clone();
        let name: Arc<str> = Arc::from(label.as_str());
        let size = source.size();
        // The root container is the stage the view's binding is read and written in, so a kept binding holds the view.
        let root = Stack::new().fill().show(ui, |ui, cx| {
            let mut bind = view.reborrow();
            let given = bind.read(cx).and_then(|held| held.same().copied()).unwrap_or_default();
            // The canvas is shown at exactly this rect and has no padding, header or label, so it is the rect the body
            // gets: the fit, the drawn image and the hover mapping share it. The root takes the room in the parent's
            // flow; the canvas itself has no content size, so a content-sized column around it (a preview pane in a
            // side column) sizes from its other content instead of taking the whole room the canvas is offered.
            let rect = ui.available_rect_before_wrap();
            let scheme = cx.env.get::<craft_behavior::ZoomScheme>();
            let shown = given.settled(rect, size, ppp, &scheme);
            // What the tool host did; none in a measuring run, where it does not run.
            let mut hosted = None;
            let canvas = Canvas::new(label.clone())
                .view(shown.view())
                .fitted(shown.is_fit())
                .document(shown.target())
                .navigation(navigation)
                .outer_view_commands()
                .show_at(ui, rect, |ui, body| {
                    if let Some(controls) = controls.as_mut() {
                        controls(ui, body.rect);
                    }
                    // The tool runs after the controls, which take a press first, and before the image and overlays,
                    // which show what it did with this pass's input. The body runs for the measuring pass and again
                    // for the real one, so the tool is reborrowed on each run.
                    if let Some(pass) = tool_pass(&body.env) {
                        hosted = Some(with_session(&ui.ctx().clone(), kept_tools(pass.id), |slot: &mut KeptTools| {
                            let momentary = slot.momentary.get_or_insert_with(|| Momentary::new(navigation));
                            momentary.set_options(navigation);
                            let host = ToolHost::new().momentary(momentary);
                            match tool.as_deref_mut() {
                                Some(tool) => host.run(ui, &pass, tool),
                                None => {
                                    let hand = slot.hand.get_or_insert_with(|| HandTool::new(navigation));
                                    hand.options = navigation;
                                    host.run(ui, &pass, hand)
                                }
                            }
                        }));
                    }
                    // The image and its overlays paint in the canvas's picture slot, under the controls and the tool.
                    let mut image = RasterDisplay::new(label.clone(), source).outlined().picture();
                    if let Some(checker) = checkerboard {
                        image = image.checkerboard(checker);
                    }
                    image.show_at(ui, body.rect);
                    for (n, overlay) in overlays.iter().enumerate() {
                        let tinted = overlay.tint.map(|tint| Tinted { source: overlay.source, tint });
                        let source: &dyn RasterSource = match &tinted {
                            Some(tinted) => tinted,
                            None => overlay.source,
                        };
                        let mut display = RasterDisplay::new(Label::Empty, source).id_salt(("overlay", n)).picture();
                        if let Some((frame, cells, placed)) = overlay.mapping {
                            display = display.mapped(frame, cells);
                            if let Some(placed) = placed {
                                display = display.placed(placed);
                            }
                        }
                        display.show_at(ui, body.rect);
                    }
                });
            let output = canvas.output;
            let hosted: ToolHostResponse = hosted.unwrap_or_default();
            // The host's view is the tool's, else the canvas's own (the wheel, a middle-button pan, the clamp).
            let next = shown.took(hosted.view.or(output.view).unwrap_or_else(|| shown.view()));
            if next != given && measure::effect(&ui.ctx().clone(), "full-window canvas view write") {
                let event = EditEvent::set(Mixed::Same(given), next, name.clone(), None);
                let _ = bind.write(cx, &event);
            }
            let hover = output
                .response
                .hovered()
                .then(|| crate::runtime::pointer::hover_point_in(ui.ctx(), output.response.rect))
                .flatten()
                .map(|at| next.view().to_doc(at));
            FullWindowCanvasOutput { response: output.response, hover, tool: hosted }
        });
        root.inner.unwrap_or_else(|| FullWindowCanvasOutput { response: root.output, hover: None, tool: ToolHostResponse::default() })
    }
}

/// The tools the canvas keeps between passes: the momentary set, and the Hand a canvas without a tool navigates with.
/// Each keeps the drag it began.
#[derive(Clone, Default)]
struct KeptTools {
    momentary: Option<Momentary>,
    hand: Option<HandTool>,
}

/// The session slot of the [`KeptTools`] of the canvas `canvas`.
fn kept_tools(canvas: Id) -> Id {
    global("craft-ui full-window canvas tools", canvas)
}

#[cfg(feature = "testing")]
mod trials {}

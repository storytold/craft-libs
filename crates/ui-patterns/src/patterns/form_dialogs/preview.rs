//! `PreviewPane` and `PreviewZoom`: a picture in a well that the pointer pans and the zoom buttons scale, for the
//! preview of a filter dialog and of an export dialog.

use crate::buttons::IconButton;
use crate::contract::{
    Bind, Common, Component, Cx, DisabledLook, Focus as _, Input, MeasureCx, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _,
    Remember as _, Role, Show as _, ShowContainer as _,
};
use crate::display::{Progress, ProgressStyle, Shade, Text};
use crate::layout_components::Row;
use crate::primitives::{ContentPainterCx, StrokeWidth};
use crate::runtime::access::Access;
use crate::runtime::env::{Env, Label, UnitKind};
use crate::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use crate::style::{ComponentStyle, DataColor, FocusLook, StyleCx};
use crate::text::NumberField;
use craft_behavior::{
    AccessAction, AccessData, CanvasTransform, CursorIcon, CursorPriority, EditedPart, IconId, Metrics, NavMove, PartKey, PointerButton, PressPhase,
    Sense,
};

use egui::load::SizedTexture;
use egui::{Color32, Mesh, Pos2, Rect, Response, Shape, Ui, Vec2, pos2};
use std::ops::RangeInclusive;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The well: a drag on it pans the picture and a click centres the view on the point clicked.
const WELL: PartKey = PartKey::new("well");

/// The progress line of a pending pane and the message of a failed one.
const PROGRESS: &str = "progress";
const MESSAGE: &str = "message";

/// The zoom levels of the preview, as fractions of the picture's size.
const ZOOM_STEPS: [f32; 11] = [0.125, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0];

/// The zoom a view allows until its `zoom_range` says otherwise: the first and last of `ZOOM_STEPS`.
const ZOOM_RANGE: RangeInclusive<f32> = RangeInclusive::new(ZOOM_STEPS[0], ZOOM_STEPS[ZOOM_STEPS.len() - 1]);

/// Within this distance two zoom levels are the same level.
const ZOOM_EPSILON: f32 = 1e-4;

/// A picture that overflows the well by no more than this many points on an axis fits it: the fit zoom of a picture
/// that touches both edges can round to a hair over.
const PAN_TOLERANCE: f32 = 0.01;

/// The height of a thumbnail pane in its widths: a page's proportion, near enough.
const THUMBNAIL_HEIGHT_IN_WIDTHS: f32 = 4.0 / 3.0;

/// The share of the well an arrow key pans the view by.
const PAN_SHARE: f32 = 0.1;

/// How many picture pixels Shift with an arrow key moves the sampling position by; an arrow alone moves it by one.
const PROBE_JUMP: f32 = 10.0;

/// Half the least side, in points, of the mark that shows the sampling position.
const PROBE_HALF: f32 = 5.0;

craft_ui::words! {
    /// The words of the keyboard sampling position of a pane whose tool takes the clicks.
    struct ProbeWords {
        /// `{x}` and `{y}`: the column and row of the picture pixel Space samples.
        sample_point: template "preview.samplePoint" = "Sample point {x}, {y}";
    }
}

/// The keyboard's sampling position of a pane whose tool takes the clicks: a point of the picture at a pixel's centre,
/// or none while Space samples the well's centre.
#[derive(Clone, Copy, Debug, Default)]
struct Probe(Option<Pos2>);

craft_ui::words! {
    /// The words of the preview pane and its zoom row.
    pub struct PreviewWords {
        zoom_in: "preview.zoomIn" = "Zoom in";
        zoom_out: "preview.zoomOut" = "Zoom out";
        zoom: "preview.zoom" = "Zoom";
        rendering: "preview.rendering" = "Rendering preview";
        page_of: template "preview.pageOf" = "Page {p} of {n}";
        sheet_of: template "preview.sheetOf" = "Sheet {p} of {n}";
        /// The caption of the pager beside a document dialog's small preview picture.
        preview_page_of: template "preview.previewPageOf" = "Preview: page {p} of {n}";
        preview_sheet_of: template "preview.previewSheetOf" = "Preview: sheet {p} of {n}";
        no_pages: "preview.noPages" = "No pages";
        no_sheets: "preview.noSheets" = "No sheets";
        previous: "preview.previous" = "Previous";
        next: "preview.next" = "Next";
    }
}

/// The style of a preview pane.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PreviewPaneStyle {
    /// The least size. The picture fills the whole pane, so padding only makes the pane larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
}

/// What a preview pane shows in its well.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum PreviewState {
    /// The host is rendering: the well with a progress line, `Some` of the fraction done or `None` while unknown.
    Pending(Option<f32>),
    /// The rendered picture.
    Ready(SizedTexture),
    /// The render failed: the well with this message. The label is resolved when the pane is drawn.
    Failed(Label),
    /// No picture to show (nothing picked yet, a source without pictures): the well with this placeholder in the muted
    /// shade, and no progress line. The label is resolved when the pane is drawn.
    Empty(Label),
}

/// The view of a preview pane, the one value a caller keeps per pane and passes to the pane and to its
/// [`PreviewZoom`]. Both report the next one, so the transform, the fit flag and the zoom range cannot disagree.
///
/// `transform` is a `CanvasTransform` whose canvas origin is the centre of the picture and whose layer origin is the
/// centre of the well: `scale` is the zoom (1 is the picture's own size) and `offset` is how far the picture's centre
/// lies from the well's centre.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PreviewView {
    /// The pan and zoom. While `fit` is set the pane shows the fit view instead, and a pass that reports a fit view
    /// carries it here.
    pub transform: CanvasTransform,
    /// Whether the view follows the well: the zoom is the one that shows the whole picture in it, recomputed when the
    /// well changes. A pan or zoom leaves fit and a double click on the pane returns to it.
    pub fit: bool,
    /// The zoom the wheel, the zoom buttons and fit stay inside.
    pub range: RangeInclusive<f32>,
    /// A fitted view the user cannot change (a survey tile): the pane sizes from the room it is given with no minimum,
    /// takes no wheel zoom and ignores a double click, and the zoom steps leave the view as it is.
    pub fixed: bool,
    /// The zoom levels the zoom buttons step through, ascending, as fractions of the picture's size; `None` steps
    /// through the pane's own levels. Set only by [`zoom_levels`](PreviewView::zoom_levels), which keeps them in order.
    levels: Option<Arc<[f32]>>,
}

impl PreviewView {
    /// A view at `transform`, not following the well, with the default zoom range (0.125 to 8).
    pub fn new(transform: CanvasTransform) -> Self {
        PreviewView { transform, fit: false, range: ZOOM_RANGE, fixed: false, levels: None }
    }

    /// A view that follows the well.
    pub fn fitting() -> Self {
        PreviewView { fit: true, ..PreviewView::new(CanvasTransform::new(1.0, Vec2::ZERO)) }
    }

    /// A view that follows the well and cannot be changed: the whole picture in the room given, no zoom, no pan.
    pub fn fixed() -> Self {
        PreviewView { fixed: true, ..PreviewView::fitting() }
    }

    /// The same view with the zoom kept inside `range`.
    #[must_use]
    pub fn zoom_range(mut self, range: RangeInclusive<f32>) -> Self {
        self.range = range;
        self
    }

    /// The same view with `levels` as the zoom levels its zoom buttons step through, in place of the pane's own
    /// (12.5 % to 800 %): a host whose picture has its own steps names them (0.67, 1, 2 and 3, say). The levels are
    /// fractions of the picture's size; the ones inside the zoom range count, with the range's two ends as the first
    /// and the last level. Levels that are not positive numbers are left out, and an empty list keeps the pane's own.
    /// The wheel and a typed zoom are not bound to the levels.
    #[must_use]
    pub fn zoom_levels(mut self, levels: impl IntoIterator<Item = f32>) -> Self {
        let mut levels: Vec<f32> = levels.into_iter().filter(|level| level.is_finite() && *level > 0.0).collect();
        levels.sort_by(f32::total_cmp);
        levels.dedup_by(|a, b| (*a - *b).abs() <= ZOOM_EPSILON);
        self.levels = (!levels.is_empty()).then(|| levels.into());
        self
    }

    /// The zoom levels the host named with [`zoom_levels`](PreviewView::zoom_levels), ascending; `None` while the zoom
    /// buttons step through the pane's own levels.
    pub fn levels(&self) -> Option<&[f32]> {
        self.levels.as_deref()
    }

    /// The levels the zoom buttons step through before the zoom range bounds them.
    fn steps(&self) -> &[f32] {
        self.levels.as_deref().unwrap_or(&ZOOM_STEPS)
    }

    /// Whether the zoom can go further in.
    pub fn can_zoom_in(&self) -> bool {
        !self.fixed && PreviewPane::can_zoom_in_within(self.transform, &self.range)
    }

    /// Whether the zoom can go further out.
    pub fn can_zoom_out(&self) -> bool {
        !self.fixed && PreviewPane::can_zoom_out_within(self.transform, &self.range)
    }

    /// The view one zoom level in, with the picture's centre kept in place; it no longer follows the well.
    #[must_use]
    pub fn zoomed_in(&self) -> Self {
        if self.fixed {
            return self.clone();
        }
        PreviewView { transform: PreviewPane::stepped_in(self.transform, &self.range, self.steps()), fit: false, ..self.clone() }
    }

    /// The view one zoom level out, with the picture's centre kept in place; it no longer follows the well.
    #[must_use]
    pub fn zoomed_out(&self) -> Self {
        if self.fixed {
            return self.clone();
        }
        PreviewView { transform: PreviewPane::stepped_out(self.transform, &self.range, self.steps()), fit: false, ..self.clone() }
    }

    /// The view at `scale`, kept inside the zoom range, with the picture's centre kept in place; it no longer follows
    /// the well.
    #[must_use]
    pub fn zoomed_to(&self, scale: f32) -> Self {
        if self.fixed {
            return self.clone();
        }
        PreviewView { transform: PreviewPane::rescaled(self.transform, scale, &self.range, Vec2::ZERO), fit: false, ..self.clone() }
    }

    /// The view at the same zoom with the point `point` of a picture of `picture` points at the well's centre, as a
    /// click there centres it; it no longer follows the well. The pane settles it at the picture's edges. The inverse
    /// of [`centre`](PreviewView::centre).
    #[must_use]
    pub(crate) fn centred_on(&self, point: Pos2, picture: Vec2) -> Self {
        if self.fixed {
            return self.clone();
        }
        let scale = self.transform.scale;
        PreviewView { transform: CanvasTransform::new(scale, (picture / 2.0 - point.to_vec2()) * scale), fit: false, ..self.clone() }
    }

    /// The point of a picture of `picture` points at the well's centre in this view: `offset` is how far the
    /// picture's centre lies from the well's centre, at the view's zoom.
    pub(crate) fn centre(&self, picture: Vec2) -> Pos2 {
        (picture / 2.0 - self.transform.offset / self.transform.scale).to_pos2()
    }
}

impl Default for PreviewView {
    fn default() -> Self {
        PreviewView::new(CanvasTransform::new(1.0, Vec2::ZERO))
    }
}

type PaneOverlayFn<'a> = Box<dyn FnOnce(&ContentPainterCx, CanvasTransform, Rect) + 'a>;

/// The host's drawing over a pane's picture: it gets the content painter, the transform the pane drew the picture with
/// (the picture's centre is the canvas origin) and the picture's rect in the painter's coordinates. It runs after the
/// picture and before the pending line or the failed message.
pub struct PaneOverlay<'a>(PaneOverlayFn<'a>);

impl<'a> PaneOverlay<'a> {
    /// The overlay that runs `paint`.
    pub fn new(paint: impl FnOnce(&ContentPainterCx, CanvasTransform, Rect) + 'a) -> Self {
        PaneOverlay(Box::new(paint))
    }

    /// The drawing to run, for a caller that passes the overlay on.
    pub fn into_paint(self) -> PaneOverlayFn<'a> {
        self.0
    }
}

/// What a preview pane reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PreviewOutput {
    /// The pane's response.
    pub response: Response,
    /// The view after a pan, a zoom or a double click of this pass; `None` when the view did not change. A pane that
    /// is not `Ready` reports none.
    pub view: Option<PreviewView>,
    /// The view the pane drew this pass: the given view with its transform settled in the well, or the fit view
    /// while fitting. A caller that keeps the view adopts `view.unwrap_or(shown)`, so a zoom row steps from what is on
    /// screen.
    pub shown: PreviewView,
    /// The well took the second press of a double click this pass. The pane returns to fit on it; a caller may
    /// also act on it (open the picture larger, say).
    pub double_clicked: bool,
    /// The pane's primary press ended in a single click, whether or not it hit the picture.
    pub(super) single_clicked: bool,
    /// The point of the picture a single click landed on this pass, in the picture's own units (its pixels when the
    /// texture's size is its pixel size) from its top-left corner; `None` when there was no click or it missed the
    /// picture. It is reported whether or not the click centres the view: an eyedropper or a locator reads it.
    pub clicked: Option<Pos2>,
    /// The point of the picture a primary press of a `fixed` view landed on this pass, in the same units as `clicked`:
    /// on the press and on each pass the held pointer moves, not when it ends as a click. `None` for a view that is not
    /// `fixed` (a drag pans there), off the picture, or in a pass that carries no press or move.
    pub pressed: Option<Pos2>,
    /// The point of the picture under the pointer this pass, in the same units as `clicked`, for a pane built with
    /// `report_hover(true)`; `None` for any other pane, when the pointer is off the picture, or when it is not `Ready`.
    pub hovered: Option<Pos2>,
}

impl Outcome for PreviewOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A picture in a well, over a checkerboard where it is transparent. A picture smaller than the well sits in the
/// middle and one larger than it never leaves a gap at an edge.
///
/// - Drag pans, a click centres the view on the point clicked (unless `click_centres(false)`), the arrow keys pan, the
///   wheel pans where the picture overflows the well and Ctrl or Cmd with the wheel zooms about the pointer, so the
///   point under it stays. On an axis where the picture fits the well the wheel does not scroll the pane, so the
///   scroll region around it takes it; zoom is always the pane's.
/// - A click reports the picture point under it in `PreviewOutput::clicked`, centring or not.
/// - With `tool_clicks(true)` the caller's tool takes the clicks: each one reports its point, a double click does not
///   return to fit, and Space on the focused pane (or AccessKit's Click on it) reports the keyboard's sampling position.
///   That position starts at the point at the well's centre; the arrow keys move it by one picture pixel (ten with
///   Shift) up to every edge pixel, the view following only as far as it needs to keep the position in the well, and a
///   pointer click puts it back at the centre. The pane marks the position and names it in its description.
/// - While the [`PreviewView`] is `fit` the zoom is the one that shows the whole picture in the well, recomputed when
///   the well changes. A pan or zoom leaves fit and a double click returns to it.
/// - The pane keeps no view: it shows the one given and reports the next in `PreviewOutput::view`. `PreviewZoom`
///   steps the same view with buttons. Panes that show the same picture area (a 2-up or 4-up dialog) take one view
///   and the dialog applies the first view any of them reports to all.
/// - A pane marked `selected` takes a thick accent outline over the well's thin one, so the choice shows by weight
///   as well as by colour, and is exposed as selected.
/// - A pane whose state is not `Ready` draws no picture and reports no view.
/// - An `opaque` pane draws no checkerboard, under the picture or in the well while it renders: the picture has no
///   transparency, so a checkerboard would only read as transparent parts it does not have.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(content_painter)]
pub struct PreviewPane<'a> {
    #[common]
    common: Common,
    state: PreviewState,
    view: PreviewView,
    fit_below_min_zoom: bool,
    /// Whether a click centres the view on the point clicked.
    #[prop]
    click_centres: bool,
    /// Whether a tool of the caller takes the pane's clicks: every click reports its point in `clicked`, the second
    /// of a double click too, a double click does not return to fit, and Space on the focused pane (or an AccessKit
    /// click) reports the keyboard's sampling position, which the arrow keys move by picture pixels.
    #[prop]
    tool_clicks: bool,
    /// Snaps only the painted picture origin to the device-pixel grid; the stored, bounded view stays unchanged.
    #[prop]
    pixel_aligned_origin: bool,
    /// Whether the picture has no transparency, so no checkerboard is drawn.
    #[prop]
    opaque: bool,
    /// Whether the pane reports the picture point under the pointer in `PreviewOutput::hovered`, as a pixel readout
    /// reads it. Off by default, so a pane nobody reads does not follow the pointer.
    #[prop]
    report_hover: bool,
    /// The well's width over its height: the pane is as tall as its width over this. Without one, the height is the
    /// one its container gives, at least the plot height.
    #[prop(quantity = "aspect ratio")]
    aspect: Option<f32>,
    /// A small picture of the first page beside its caption, as a document dialog shows it, not a well across the
    /// dialog: the pane is a fixed sample-sized box and the view is fitted.
    #[prop]
    thumbnail: bool,
    /// Optional width of a document thumbnail, bounded by the available window.
    #[prop(quantity = "points, from the host's document thumbnail preference")]
    thumbnail_width: Option<f32>,
    /// The view after this pass, when the user changed it.
    moved: Option<PreviewView>,
    /// The well took the second press of a double click this pass.
    double_clicked: bool,
    single_clicked: bool,
    /// The picture point a single click landed on this pass.
    clicked: Option<Pos2>,
    /// The picture point a primary press of a fixed view landed on or moved over this pass.
    pressed: Option<Pos2>,
    /// The picture point under the pointer this pass, when `report_hover` is set.
    hovered: Option<Pos2>,
    /// The host's drawing over the picture of a `Ready` pane.
    #[prop(func = "FnOnce(&ContentPainterCx, CanvasTransform, Rect)")]
    overlay: Option<PaneOverlay<'a>>,
    /// Multiplies the `Ready` picture's colours, as `ThumbPaint::tint` does.
    #[prop]
    tint: Option<DataColor>,
    /// Whether the picture overflows the well horizontally, and vertically. Set by `parts`, which runs before the
    /// root's sense is read: the wheel scrolls the pane only on an axis it pans on.
    overflow: (bool, bool),
    /// The view is fitted and its zoom range is one value: the pane cannot zoom or pan, so it sizes from the room it
    /// is given and declares no wheel sense.
    #[style_key]
    fixed: bool,
    /// The pane is as tall as its width over its aspect, with no floor of the plot height (`sized`).
    #[style_key]
    sized: bool,
    /// The well's size whatever room the container gives (`well_size`).
    well_size: Option<Vec2>,
}

impl PreviewPane<'_> {
    /// Lets a fitted view shrink past the minimum interactive zoom to show the full picture.
    pub(super) fn fit_below_min_zoom(mut self) -> Self {
        self.fit_below_min_zoom = true;
        self
    }

    /// A pane exactly `width` over `aspect` tall at the width its container gives: the aspect alone decides its height,
    /// with no floor of the plot height (a dialog's fixed preview box, production FilmCraft's Link Media 192 by 108).
    #[must_use]
    // design: allow[props/point-size](`aspect` is a width over height ratio, as the `aspect` prop declares, not a size in points)
    pub fn sized(mut self, aspect: f32) -> Self {
        self.aspect = Some(aspect);
        self.sized = aspect > 0.0;
        self
    }

    /// A pane whose well is `size` points whatever width its container gives, with no floor of the plot size and never
    /// larger than the window: a dialog whose preview is a fixed box (a square thumbnail of the edited layer). A size
    /// that is not positive on both axes leaves the pane as it was.
    #[must_use]
    // design: allow[props/point-size](the host's measured preview box in points, as `ParamDialog::preview_size` declares; capped by the window)
    pub fn well_size(mut self, size: Vec2) -> Self {
        if size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0 {
            self.well_size = Some(size);
            self.sized = true;
        }
        self
    }

    /// A pane named `label` showing `texture` through `view`.
    pub fn new(label: impl Into<Label>, texture: SizedTexture, view: &PreviewView) -> Self {
        Self::state(label, PreviewState::Ready(texture), view)
    }

    /// A pane named `label` showing `state` through `view`.
    pub fn state(label: impl Into<Label>, state: PreviewState, view: &PreviewView) -> Self {
        PreviewPane {
            common: Common::new(),
            state,
            view: view.clone(),
            fit_below_min_zoom: false,
            click_centres: true,
            tool_clicks: false,
            pixel_aligned_origin: false,
            opaque: false,
            report_hover: false,
            aspect: None,
            thumbnail: false,
            thumbnail_width: None,
            moved: None,
            double_clicked: false,
            single_clicked: false,
            clicked: None,
            pressed: None,
            hovered: None,
            overlay: None,
            tint: None,
            overflow: (false, false),
            fixed: view.fixed,
            sized: false,
            well_size: None,
        }
        .label(label)
    }

    /// The view at the next zoom level above the view's, with the picture's centre kept in place.
    pub fn zoom_in(view: CanvasTransform) -> CanvasTransform {
        Self::zoom_in_within(view, &ZOOM_RANGE)
    }

    /// The view at the next zoom level below the view's, with the picture's centre kept in place.
    pub fn zoom_out(view: CanvasTransform) -> CanvasTransform {
        Self::zoom_out_within(view, &ZOOM_RANGE)
    }

    /// Whether `view` can zoom further in.
    pub fn can_zoom_in(view: CanvasTransform) -> bool {
        Self::can_zoom_in_within(view, &ZOOM_RANGE)
    }

    /// Whether `view` can zoom further out.
    pub fn can_zoom_out(view: CanvasTransform) -> bool {
        Self::can_zoom_out_within(view, &ZOOM_RANGE)
    }

    /// `zoom_in` with the zoom kept inside `range`: the levels are the base ones inside it and its two ends.
    pub fn zoom_in_within(view: CanvasTransform, range: &RangeInclusive<f32>) -> CanvasTransform {
        Self::stepped_in(view, range, &ZOOM_STEPS)
    }

    /// `view` at the next of `steps` above its zoom, inside `range`.
    fn stepped_in(view: CanvasTransform, range: &RangeInclusive<f32>, steps: &[f32]) -> CanvasTransform {
        let next = Self::levels(range, steps).into_iter().find(|level| *level > view.scale + ZOOM_EPSILON).unwrap_or(*range.end());
        Self::rescaled(view, next, range, Vec2::ZERO)
    }

    /// `zoom_out` with the zoom kept inside `range`.
    pub fn zoom_out_within(view: CanvasTransform, range: &RangeInclusive<f32>) -> CanvasTransform {
        Self::stepped_out(view, range, &ZOOM_STEPS)
    }

    /// `view` at the next of `steps` below its zoom, inside `range`.
    fn stepped_out(view: CanvasTransform, range: &RangeInclusive<f32>, steps: &[f32]) -> CanvasTransform {
        let next = Self::levels(range, steps).into_iter().rev().find(|level| *level < view.scale - ZOOM_EPSILON).unwrap_or(*range.start());
        Self::rescaled(view, next, range, Vec2::ZERO)
    }

    /// Whether `view` can zoom further in inside `range`.
    pub fn can_zoom_in_within(view: CanvasTransform, range: &RangeInclusive<f32>) -> bool {
        view.scale < *range.end() - ZOOM_EPSILON
    }

    /// Whether `view` can zoom further out inside `range`.
    pub fn can_zoom_out_within(view: CanvasTransform, range: &RangeInclusive<f32>) -> bool {
        view.scale > *range.start() + ZOOM_EPSILON
    }

    /// The view that shows the whole picture of `picture` points in a well of `well` points, with its zoom kept
    /// inside `range`.
    pub fn fit_view(picture: Vec2, well: Vec2, range: &RangeInclusive<f32>) -> CanvasTransform {
        let scale = if picture.x > 0.0 && picture.y > 0.0 { (well.x / picture.x).min(well.y / picture.y) } else { 1.0 };
        CanvasTransform::new(scale.clamp(*range.start(), *range.end()), Vec2::ZERO)
    }

    fn fitted(&self, picture: Vec2, well: Vec2) -> CanvasTransform {
        if self.fit_below_min_zoom {
            Self::fit_view(picture, well, &(f32::MIN_POSITIVE..=*self.view.range.end()))
        } else {
            Self::fit_view(picture, well, &self.view.range)
        }
    }

    fn wheel_zoom(&self, view: CanvasTransform, factor: f32, about: Vec2) -> CanvasTransform {
        // Clamping to the interactive minimum from a smaller fit would zoom in.
        if self.fit_below_min_zoom && factor < 1.0 && view.scale <= *self.view.range.start() {
            return view;
        }
        Self::rescaled(view, view.scale * factor, &self.view.range, about)
    }

    /// The zoom levels inside `range`, ascending: its ends and the levels of `steps` between them.
    fn levels(range: &RangeInclusive<f32>, steps: &[f32]) -> Vec<f32> {
        let inside = steps.iter().copied().filter(|step| *step > *range.start() + ZOOM_EPSILON && *step < *range.end() - ZOOM_EPSILON);
        std::iter::once(*range.start()).chain(inside).chain(std::iter::once(*range.end())).collect()
    }

    /// `view` at zoom `scale` (kept inside `range`), the point `about` (from the well's centre) staying where it is.
    fn rescaled(view: CanvasTransform, scale: f32, range: &RangeInclusive<f32>, about: Vec2) -> CanvasTransform {
        let scale = scale.clamp(*range.start(), *range.end());
        let ratio = scale / view.scale;
        CanvasTransform::new(scale, about - (about - view.offset) * ratio)
    }

    /// `view` with its offset moved to where the picture of `picture` points shown in a well of `well` points allows:
    /// centred on an axis where the picture fits, else not further than the picture's edge at the well's edge.
    pub fn settled(view: CanvasTransform, picture: Vec2, well: Vec2) -> CanvasTransform {
        let slack = ((picture * view.scale - well) / 2.0).max(Vec2::ZERO);
        CanvasTransform::new(view.scale, view.offset.clamp(-slack, slack))
    }

    /// The point of a picture of `picture` points shown through `shown` in `well` that the pointer at `pos` is over, from
    /// the picture's top-left corner; `None` off the picture.
    fn picture_point(pos: Pos2, well: Rect, shown: CanvasTransform, picture: Vec2) -> Option<Pos2> {
        let point = (pos - well.center() - shown.offset) / shown.scale + picture / 2.0;
        let on_picture = (0.0..=picture.x).contains(&point.x) && (0.0..=picture.y).contains(&point.y);
        on_picture.then(|| point.to_pos2())
    }

    /// `at` moved to the centre of the picture pixel it lies in, kept on the picture: the edge pixels are reachable
    /// whatever the view, and a point on the right or bottom edge is the last pixel, as the pixel readout reads it.
    /// `None` for a picture with no pixels.
    fn snapped(at: Pos2, picture: Vec2) -> Option<Pos2> {
        if !(picture.x > 0.0 && picture.y > 0.0) {
            return None;
        }
        let centre = |at: f32, length: f32| {
            let last = (length.ceil() - 1.0).max(0.0);
            (at.floor().clamp(0.0, last) + 0.5).min(length.next_down())
        };
        Some(pos2(centre(at.x, picture.x), centre(at.y, picture.y)))
    }

    /// The picture point a key or AccessKit activation takes for the caller's tool: the keyboard's sampling position,
    /// else the point at the well's centre. `None` for a picture with no pixels.
    fn keyed_point(probe: Option<Pos2>, well: Rect, painted: CanvasTransform, picture: Vec2) -> Option<Pos2> {
        let at = probe.or_else(|| Self::picture_point(well.center(), well, painted, picture))?;
        Self::snapped(at, picture)
    }

    /// The picture of a `Ready` pane.
    fn picture(&self) -> Option<SizedTexture> {
        match &self.state {
            PreviewState::Ready(texture) => Some(*texture),
            _ => None,
        }
    }

    /// How far the picture's centre may lie from the well's centre on each axis: 0 where the picture fits.
    fn slack(&self, well: Vec2) -> Vec2 {
        match self.picture() {
            Some(texture) => ((texture.size * self.shown(well).scale - well) / 2.0).max(Vec2::ZERO),
            None => Vec2::ZERO,
        }
    }

    /// Whether the picture overflows a well of `well` points horizontally and vertically, so the view can pan there.
    fn pans(&self, well: Vec2) -> (bool, bool) {
        let slack = self.slack(well);
        (slack.x > PAN_TOLERANCE, slack.y > PAN_TOLERANCE)
    }

    /// The transform the pane shows in a well of `well` points: the given one settled in the well, the fit view while
    /// fitting, and the given one as it is where there is no picture.
    fn shown(&self, well: Vec2) -> CanvasTransform {
        let Some(texture) = self.picture() else { return self.view.transform };
        let view = if self.view.fit { self.fitted(texture.size, well) } else { self.view.transform };
        Self::settled(view, texture.size, well)
    }
}

impl Component for PreviewPane<'_> {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::LIST_ITEM];
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    type Style = PreviewPaneStyle;
    type Output = PreviewOutput;

    /// A pane whose clicks a tool takes keeps Space as the tool's click at the sampling position; Enter stays the
    /// dialog's.
    fn keys(&self) -> KeyUse {
        if self.tool_clicks { Self::KEYS.with_activate(ActivateKeys::Space) } else { Self::KEYS }
    }

    fn style(cx: &StyleCx<'_>, key: PreviewPaneStyleKey) -> PreviewPaneStyle {
        PreviewPaneStyle {
            metrics: if key.fixed || key.sized {
                Metrics::new()
            } else {
                // The width's floor is `measure`'s (`picture_width`), which a narrow room may take below the plot width.
                Metrics::new().min_size(Vec2::new(0.0, cx.tokens.size.plot.height))
            },
            focus: cx.focus_look(),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.thumbnail {
            let width = self.thumbnail_width.filter(|w| w.is_finite() && *w > 0.0).map_or(cx.tokens.size.thumb.sample.lg, |width| {
                let window = cx.ui.ctx().content_rect().size();
                width.min(window.x * 0.45).min(window.y * 0.35 / THUMBNAIL_HEIGHT_IN_WIDTHS).max(0.0)
            });
            return Vec2::new(width, width * THUMBNAIL_HEIGHT_IN_WIDTHS);
        }
        if let Some(size) = self.well_size {
            return size.min(cx.ui.ctx().content_rect().size());
        }
        let least = cx.tokens.size.plot.width;
        match self.aspect.filter(|aspect| *aspect > 0.0) {
            Some(aspect) => cx.picture_size(least, f32::INFINITY, |width| width / aspect),
            None => Vec2::new(cx.picture_width(least, f32::INFINITY), 0.0),
        }
    }

    fn sense(&self) -> Sense {
        let (x, y) = self.overflow;
        let mut sense = Sense::FOCUS;
        if !self.fixed {
            sense |= Sense::WHEEL_ZOOM;
        }
        // The keyboard's and assistive technology's click for the caller's tool: the node advertises Click only while a
        // picture is there to take it. The pointer's click is the well's.
        if self.tool_clicks && self.picture().is_some() {
            sense |= Sense::CLICK;
        }
        if x {
            sense |= Sense::WHEEL_X;
        }
        if y {
            sense |= Sense::WHEEL_Y;
        }
        sense
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let (x, y) = self.pans(cx.rect.size());
        access.pans(y, x);
        if cx.resolved.selected.is_some() {
            access.role(Role::LIST_ITEM);
        }
        // Where Space or the Click action takes the tool's point: the keyboard's sampling position or the well's centre.
        if self.tool_clicks
            && let Some(texture) = self.picture()
        {
            let well = cx.rect;
            let shown = PreviewView { transform: self.shown(well.size()), ..self.view.clone() };
            let centre = shown.centre(texture.size);
            if let Some(at) = Self::snapped(cx.recall::<Probe>().0.unwrap_or(centre), texture.size) {
                let words = cx.env.words::<ProbeWords>();
                access.description(words.sample_point.fill(&[("x", &(at.x.floor() as u32).to_string()), ("y", &(at.y.floor() as u32).to_string())]));
            }
        }
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        self.overflow = self.pans(rect.size());
        let part = cx.part(WELL, rect).sense(Sense::CLICK | Sense::DRAG).pointer_only("the arrow keys pan the view");
        if self.overflow != (false, false) {
            part.cursor(CursorIcon::Grab);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(texture) = self.picture() else { return };
        let well = cx.rect;
        let shown = self.shown(well.size());
        // The click results identify pixels in the picture as painted, including the device-pixel origin snap. Keep
        // that display-only adjustment out of `self.view` and use the same transform as paint below.
        let to_global = cx.core.ctx.layer_transform_to_global(cx.core.response.layer_id).unwrap_or(egui::emath::TSTransform::IDENTITY);
        let (_, painted) = painted_picture(shown, well, texture.size, self.pixel_aligned_origin, cx.ctx.pixels_per_point(), to_global);
        if self.report_hover {
            self.hovered = cx.hover_pos(WELL).and_then(|at| Self::picture_point(at, well, painted, texture.size));
        }
        let mut next = shown;
        // The keyboard's sampling position belongs to the tool that takes the clicks; with another tool it is gone.
        let kept = cx.recall::<Probe>().0;
        let mut probe = if self.tool_clicks { kept } else { None };
        // The second press of a double click returns to fit, as the other double-click readers detect it. The pane
        // reports a view only when the result differs from what it shows, so the press staying down changes nothing.
        let mut refit = false;
        match cx.part(WELL).press.phase {
            PressPhase::Drag { start, pos, delta, .. } => {
                next.offset += delta;
                cx.cursor(CursorIcon::Grabbing, CursorPriority::Drag);
                if self.fixed && start.button == PointerButton::Primary && delta != Vec2::ZERO {
                    self.pressed = Self::picture_point(pos, well, painted, texture.size);
                }
            }
            PressPhase::DragStart { start, pos, .. } if !self.fixed => {
                // The first drag phase carries the movement since the press; later Drag phases carry per-frame deltas.
                next.offset += pos - start.origin;
                cx.cursor(CursorIcon::Grabbing, CursorPriority::Drag);
            }
            PressPhase::DragStart { start, pos, .. } if self.fixed && start.button == PointerButton::Primary => {
                self.pressed = Self::picture_point(pos, well, painted, texture.size);
            }
            PressPhase::Down { start, .. } if self.fixed && start.button == PointerButton::Primary => {
                self.pressed = Self::picture_point(start.origin, well, painted, texture.size);
            }
            PressPhase::Down { start, .. } if start.clicks >= 2 && !self.fixed && !self.tool_clicks => {
                refit = true;
                self.double_clicked = true;
            }
            PressPhase::Release { start, pos, click: true, .. } if start.clicks < 2 || self.tool_clicks => {
                self.single_clicked = start.button == PointerButton::Primary;
                self.clicked = Self::picture_point(pos, well, painted, texture.size);
                if self.click_centres {
                    next.offset += well.center() - pos;
                }
                // A pointer click takes the next keyboard sample from the well's centre again.
                probe = None;
            }
            _ => {}
        }
        // The keyboard's click for the caller's tool (Space, or AccessKit's Click on the pane): the sampling position.
        if self.tool_clicks && cx.activation().is_some_and(|activation| activation.by_key) {
            self.clicked = Self::keyed_point(probe, well, painted, texture.size);
        }
        let well_size = well.size();
        let pan = |mv: NavMove| match mv {
            NavMove::Forward => Some(-Vec2::X * well_size * PAN_SHARE),
            NavMove::Back => Some(Vec2::X * well_size * PAN_SHARE),
            NavMove::Down => Some(-Vec2::Y * well_size * PAN_SHARE),
            NavMove::Up => Some(Vec2::Y * well_size * PAN_SHARE),
            _ => None,
        };
        let rtl = cx.flow.is_rtl();
        while let Some((mv, mods)) = cx.intents().take_move() {
            if !self.tool_clicks {
                next.offset += pan(mv).unwrap_or(Vec2::ZERO);
                continue;
            }
            // The tool's arrow keys move the sampling position by picture pixels, wherever the view lies; the view
            // follows only as far as the position needs to stay in the well.
            let along = if rtl { -1.0 } else { 1.0 };
            let step = match mv {
                NavMove::Forward => Vec2::X * along,
                NavMove::Back => -Vec2::X * along,
                NavMove::Down => Vec2::Y,
                NavMove::Up => -Vec2::Y,
                _ => continue,
            };
            let from = probe.or_else(|| Self::picture_point(well.center(), well, painted, texture.size));
            let by = if mods.extend { PROBE_JUMP } else { 1.0 };
            if let Some(to) = from.and_then(|from| Self::snapped(from + step * by, texture.size)) {
                probe = Some(to);
                let at = next.offset + (to.to_vec2() - texture.size / 2.0) * next.scale;
                let room = (well.size() / 2.0 - Vec2::splat(PROBE_HALF)).max(Vec2::ZERO);
                next.offset -= at - at.clamp(-room, room);
            }
        }
        if self.tool_clicks && probe != kept {
            cx.memory::<Probe>().0 = probe;
        } else if !self.tool_clicks && kept.is_some() {
            cx.memory::<Probe>().0 = None;
        }
        // AccessKit's scroll actions are the arrows for assistive technology: the same pans.
        while let Some(request) = cx.intents().take_scroll_access(false) {
            match (request.action, request.data) {
                (AccessAction::ScrollRight, _) => next.offset += pan(if rtl { NavMove::Back } else { NavMove::Forward }).unwrap_or(Vec2::ZERO),
                (AccessAction::ScrollLeft, _) => next.offset += pan(if rtl { NavMove::Forward } else { NavMove::Back }).unwrap_or(Vec2::ZERO),
                (AccessAction::ScrollDown, _) => next.offset += pan(NavMove::Down).unwrap_or(Vec2::ZERO),
                (AccessAction::ScrollUp, _) => next.offset += pan(NavMove::Up).unwrap_or(Vec2::ZERO),
                (AccessAction::SetScrollOffset, Some(AccessData::SetScrollOffset(point))) => {
                    // A scroll offset counts from the picture's top-left edge in the well; the view offset from its centre.
                    let slack = self.slack(well_size);
                    next.offset = Vec2::new(slack.x - point.x as f32, slack.y - point.y as f32);
                }
                _ => {}
            }
        }
        if let Some(wheel) = cx.take_wheel() {
            if (wheel.zoom - 1.0).abs() > ZOOM_EPSILON {
                let about = cx.hover_pos(WELL).map_or(Vec2::ZERO, |at| at - well.center());
                next = self.wheel_zoom(next, wheel.zoom, about);
            } else {
                next.offset += wheel.scroll;
            }
        }
        let drawn = PreviewView { transform: shown, ..self.view.clone() };
        let after = if refit {
            PreviewView { transform: Self::settled(self.fitted(texture.size, well_size), texture.size, well_size), fit: true, ..drawn.clone() }
        } else {
            let next = Self::settled(next, texture.size, well_size);
            if next == shown { drawn.clone() } else { PreviewView { transform: next, fit: false, ..drawn.clone() } }
        };
        self.moved = (after != drawn).then_some(after);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let inside = {
            let painter = ui.content_painter(cx);
            let inside = painter.plot_frame(cx.rect);
            match &self.state {
                PreviewState::Ready(texture) => {
                    let view = self.shown(cx.rect.size());
                    let to_global = cx.core.ctx.layer_transform_to_global(cx.core.response.layer_id).unwrap_or(egui::emath::TSTransform::IDENTITY);
                    let (picture, painted) =
                        painted_picture(view, cx.rect, texture.size, self.pixel_aligned_origin, painter.pixels_per_point(), to_global);
                    let size = texture.size * view.scale;
                    let visible = picture.intersect(inside);
                    if size.x > 0.0 && size.y > 0.0 && visible.width() > 0.0 && visible.height() > 0.0 {
                        if !self.opaque {
                            painter.checker(visible);
                        }
                        let uv = Rect::from_min_max(
                            pos2((visible.min.x - picture.min.x) / size.x, (visible.min.y - picture.min.y) / size.y),
                            pos2((visible.max.x - picture.min.x) / size.x, (visible.max.y - picture.min.y) / size.y),
                        );
                        match self.tint {
                            // The tint multiplies the mesh's vertex colours; as data, a Disabled pane still dims it.
                            Some(tint) => {
                                let mut mesh = Mesh::with_texture(texture.id);
                                mesh.add_rect_with_uv(visible, uv, tint.0);
                                painter.data_shapes([Shape::mesh(mesh)]);
                            }
                            None => painter.picture(texture.id, visible, uv, 0.0),
                        }
                    }
                    if let Some(PaneOverlay(overlay)) = self.overlay.take() {
                        overlay(&painter, painted, picture);
                    }
                    // The keyboard's sampling position: a pixel's outline in the accent colour with the ink inside it,
                    // so it shows over any picture.
                    if self.tool_clicks
                        && let Some(at) = cx.recall::<Probe>().0
                    {
                        let centre = picture.min + at.to_vec2() * view.scale;
                        let mark = Rect::from_center_size(centre, Vec2::splat((view.scale / 2.0).max(PROBE_HALF) * 2.0));
                        let (thin, thick) = (painter.stroke_width(StrokeWidth::Thin), painter.stroke_width(StrokeWidth::Thick));
                        let accent = Color32::from(craft_theme::Srgba::from(painter.style_cx().tokens.color.accent.indicator));
                        painter.painter.add(Shape::rect_stroke(mark, 0.0, egui::Stroke::new(thick, accent), egui::StrokeKind::Outside));
                        painter.painter.add(Shape::rect_stroke(mark, 0.0, egui::Stroke::new(thin, painter.ink()), egui::StrokeKind::Inside));
                    }
                }
                PreviewState::Pending(_) if !self.opaque => painter.checker(inside),
                PreviewState::Pending(_) | PreviewState::Failed(_) | PreviewState::Empty(_) => {}
            }
            if cx.resolved.selected == Some(true) {
                let ring = painter.stroke_width(StrokeWidth::Thick);
                let accent = Color32::from(craft_theme::Srgba::from(painter.style_cx().tokens.color.accent.indicator));
                painter.painter.add(Shape::rect_stroke(cx.rect.shrink(ring / 2.0), 0.0, egui::Stroke::new(ring, accent), egui::StrokeKind::Inside));
            }
            inside
        };
        let (track, gap) = ui.with_style(cx.resolved.variant, |style| (style.tokens.size.length.track, style.tokens.space.gap.inline));
        let rendering = ui.env.words::<PreviewWords>().rendering.clone();
        match &self.state {
            PreviewState::Pending(done) => {
                let thickness = ui.with_style(cx.resolved.variant, |style| style.track().thickness.max(ProgressStyle::grown_height(style)));
                let bar = Rect::from_center_size(inside.center(), Vec2::new(track.min(inside.width()), thickness));
                match done {
                    Some(fraction) => ui.child(PROGRESS, bar, Progress::new(*fraction).label(rendering)),
                    None => ui.child(PROGRESS, bar, Progress::indeterminate().label(rendering)),
                };
            }
            PreviewState::Failed(message) => {
                ui.child(MESSAGE, inside.shrink(gap), Text::new(message.clone()));
            }
            // An empty well names itself at its centre, small and muted, as an empty view's note does.
            PreviewState::Empty(placeholder) => {
                let room = inside.shrink(gap);
                let shown = ui.env.view().resolve(placeholder);
                let role = crate::style::TypeRole::Caption;
                let size = ui.draw().layout(&crate::primitives::TextRun::new(shown.as_str()).role(role), room.width()).size();
                let at = Rect::from_center_size(room.center(), size.min(room.size()));
                ui.child(MESSAGE, at, Text::new(placeholder.clone()).role(role).shade(Shade::Muted));
            }
            PreviewState::Ready(_) => {}
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PreviewOutput {
        let shown = PreviewView { transform: self.shown(cx.rect.size()), ..self.view.clone() };
        PreviewOutput {
            response: cx.response.clone(),
            view: self.moved,
            shown,
            double_clicked: self.double_clicked,
            single_clicked: self.single_clicked,
            clicked: self.clicked,
            pressed: self.pressed,
            hovered: self.hovered,
        }
    }
}

/// The picture's drawn bounds and transform. The well is the snap clip in both update and paint, so pointer
/// results use exactly the origin the user sees.
fn painted_picture(
    view: CanvasTransform,
    well: Rect,
    picture_size: Vec2,
    align: bool,
    pixels_per_point: f32,
    to_global: egui::emath::TSTransform,
) -> (Rect, CanvasTransform) {
    let size = picture_size * view.scale;
    let mut picture = Rect::from_center_size(well.center() + view.offset, size);
    if align {
        // Layer transforms are applied by the painter after this component lays out its local geometry. Snap the
        // final screen-space origin, then map it back so painting and pointer mapping share the same local transform.
        let global_picture = to_global * picture;
        let global_well = to_global * well;
        picture = to_global.inverse() * align_picture_origin(global_picture, global_well, pixels_per_point);
    }
    let painted = CanvasTransform::new(view.scale, picture.center() - well.center());
    (picture, painted)
}

/// Snaps the painted picture to the physical-pixel grid without changing the view transform. At a settled pan edge,
/// bias the snap away from the clip edge so rounding cannot expose a background seam.
fn align_picture_origin(picture: Rect, clip: Rect, pixels_per_point: f32) -> Rect {
    let snap = |origin: f32, size: f32, min: f32, max: f32| {
        let right = origin + size;
        let nearest = (origin * pixels_per_point).round() / pixels_per_point;
        if size > max - min && origin <= min && nearest > min {
            // Rounding would newly uncover the leading edge; bias outwards only in that case.
            (origin * pixels_per_point).floor() / pixels_per_point
        } else if size > max - min && right >= max && nearest + size < max {
            // Rounding would newly uncover the trailing edge; bias outwards only in that case.
            (origin * pixels_per_point).ceil() / pixels_per_point
        } else {
            nearest
        }
    };
    let origin =
        egui::pos2(snap(picture.min.x, picture.width(), clip.min.x, clip.max.x), snap(picture.min.y, picture.height(), clip.min.y, clip.max.y));
    Rect::from_min_size(origin, picture.size())
}

/// What a zoom row reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PreviewZoomOutput {
    /// The row's response.
    pub response: Response,
    /// The view after a button or a typed zoom of this pass, which no longer follows the well, or the zoom and the fit
    /// from before a typed zoom that was canceled or left empty; `None` when the row changed nothing.
    pub view: Option<PreviewView>,
}

impl Outcome for PreviewZoomOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The zoom row of a preview: a zoom-out button, the zoom as a percentage field and a zoom-in button. A typed zoom
/// applies at once, kept inside the view's zoom range. Escape, or a field left empty, puts back the zoom from before the
/// typing, and a view that followed the well then follows it again.
#[must_use = "show the zoom row with `show`"]
#[derive(crate::contract::Pattern)]
pub struct PreviewZoom {
    view: PreviewView,
}

impl PreviewZoom {
    /// A zoom row for `view`, the one the pane takes: the buttons stay inside its zoom range. While the pane fits,
    /// the caller has adopted the pane's `PreviewOutput::shown`, so the row steps from what is on screen.
    pub fn new(view: &PreviewView) -> Self {
        PreviewZoom { view: view.clone() }
    }

    /// Shows the row.
    pub fn show(self, ui: &mut Ui) -> PreviewZoomOutput {
        let env = Env::of(ui);
        let words = env.words::<PreviewWords>();
        let percent = |scale: f32| f64::from(scale) * 100.0;
        let range = percent(*self.view.range.start())..=percent(*self.view.range.end());
        let mut next = None;
        let row = Row::new().show(ui, |ui, cx| {
            let out = IconButton::new(IconId::new("minus")).label(words.zoom_out.clone()).enabled(self.view.can_zoom_out()).show(ui);
            let field = NumberField::new(words.zoom.clone(), Bind::given(Some(percent(self.view.transform.scale))))
                .codec(env.units().zoom_codec())
                .unit_kind(UnitKind::Percent)
                .range(range.clone())
                .enabled(!self.view.fixed)
                .show(ui);
            // The zoom and whether the view follows the well. The zoom of a view that follows it can lie outside the range.
            let mut zoom = (self.view.transform.scale, self.view.fit);
            let set = |zoom: &mut (f32, bool), typed: f64| {
                *zoom = (((typed / 100.0) as f32).clamp(*self.view.range.start(), *self.view.range.end()), false);
            };
            let edited = cx.memory::<EditedPart<(f32, bool)>>();
            if edited.land_whole(&field.edit.events, field.empty_draft, &mut zoom, set) {
                let (scale, fit) = zoom;
                let range = if fit { scale..=scale } else { self.view.range.clone() };
                let transform = PreviewPane::rescaled(self.view.transform, scale, &range, Vec2::ZERO);
                next = Some(PreviewView { transform, fit, ..self.view.clone() });
            }
            let into = IconButton::new(IconId::new("plus")).label(words.zoom_in.clone()).enabled(self.view.can_zoom_in()).show(ui);
            if crate::contract::clicked(&out) {
                next = Some(self.view.zoomed_out());
            }
            if crate::contract::clicked(&into) {
                next = Some(self.view.zoomed_in());
            }
        });
        PreviewZoomOutput { response: row.output, view: next }
    }
}

/// What a pager row counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PagerUnit {
    /// Pages: "Page {p} of {n}".
    #[default]
    Page,
    /// Sheets: "Sheet {p} of {n}".
    Sheet,
}

/// Which way a pager press steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagerStep {
    /// To the previous page or sheet.
    Back,
    /// To the next page or sheet.
    Next,
}

/// The pager row of a preview: a previous button, the caption ("Page {p} of {n}", "Sheet {p} of {n}"; "No pages" or
/// "No sheets" for a count of 0) and a next button. A press is reported in its own pass. The row is inline: each
/// caller places it.
#[must_use = "show the pager with `show`"]
#[derive(Clone, Debug, Default, PartialEq, crate::contract::Pattern)]
pub struct PanePager {
    /// The shown page or sheet, counted from 1.
    pub shown: usize,
    /// How many pages or sheets there are.
    pub count: usize,
    /// Stands in for the number in the caption, for a page label such as "iii".
    pub shown_label: Option<Label>,
    /// Whether the previous button is enabled.
    pub back: bool,
    /// Whether the next button is enabled.
    pub next: bool,
    /// What the pager counts.
    pub unit: PagerUnit,
    /// The automation keys of the previous and the next button; without them the buttons are unkeyed.
    pub keys: Option<(Arc<str>, Arc<str>)>,
}

impl PanePager {
    /// Gives the previous and the next button the automation keys `back` and `next`.
    pub fn key_buttons(mut self, back: impl Into<Arc<str>>, next: impl Into<Arc<str>>) -> Self {
        self.keys = Some((back.into(), next.into()));
        self
    }

    /// The caption: "Page {p} of {n}" or "Sheet {p} of {n}", or "No pages" or "No sheets" when `count` is 0.
    pub fn caption(&self, env: &Env) -> Label {
        self.caption_in(env, false)
    }

    /// [`caption`](PanePager::caption), as "Preview: page {p} of {n}" when `previewing`.
    pub fn caption_in(&self, env: &Env, previewing: bool) -> Label {
        let words = env.words::<PreviewWords>();
        if self.count == 0 {
            return match self.unit {
                PagerUnit::Page => words.no_pages.clone(),
                PagerUnit::Sheet => words.no_sheets.clone(),
            };
        }
        let shown = match &self.shown_label {
            Some(label) => label.as_str().to_owned(),
            None => env.format().integer(self.shown as u64),
        };
        let count = env.format().integer(self.count as u64);
        let template = match (self.unit, previewing) {
            (PagerUnit::Page, false) => &words.page_of,
            (PagerUnit::Sheet, false) => &words.sheet_of,
            (PagerUnit::Page, true) => &words.preview_page_of,
            (PagerUnit::Sheet, true) => &words.preview_sheet_of,
        };
        Label::from(template.fill(&[("p", &shown), ("n", &count)]))
    }

    /// Shows the row; the step a press made in this pass. A second pass of a frame finds no press, so a step is
    /// reported once.
    pub fn show(self, ui: &mut Ui) -> Option<PagerStep> {
        self.show_in(ui, false)
    }

    /// [`show`](PanePager::show), with the caption of [`caption_in`](PanePager::caption_in).
    pub fn show_in(self, ui: &mut Ui, previewing: bool) -> Option<PagerStep> {
        let env = Env::of(ui);
        let words = env.words::<PreviewWords>();
        let caption = self.caption_in(&env, previewing);
        let mut step = None;
        Row::new().show(ui, |ui, _| {
            let back = IconButton::new(IconId::new("chevron_left")).label(words.previous.clone()).enabled(self.back);
            let back = match &self.keys {
                Some((key, _)) => back.automation_key(key.clone()),
                None => back,
            }
            .show(ui);
            // An empty pager has no position to report: its caption says so.
            let text = Text::new(caption.clone());
            if self.count > 0 { text.numeric(self.shown as f64) } else { text }.show(ui);
            let next = IconButton::new(IconId::new("chevron_right")).label(words.next.clone()).enabled(self.next);
            let next = match &self.keys {
                Some((_, key)) => next.automation_key(key.clone()),
                None => next,
            }
            .show(ui);
            if crate::contract::clicked(&back) {
                step = Some(PagerStep::Back);
            }
            if crate::contract::clicked(&next) {
                step = Some(PagerStep::Next);
            }
        });
        step
    }
}

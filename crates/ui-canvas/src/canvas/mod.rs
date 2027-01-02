//! The `Canvas` container with its tool host, pasteboard, split views, rulers, navigator, cursors and raster display.
//!
//! `Canvas` is an arena root: the leaf components its body shows with `show_at(canvas_rect)` (canvas controls,
//! such as `CropOverlay`) join its arena, and a press away from all of their parts reaches the active tool through
//! the canvas's background part. A canvas given a view ([`Canvas::view`]) owns what happens to it in a pass: it
//! sets the view's rect to its own, fits a view never shown, folds in the wheel (eased under the eased wheel, gliding
//! on after a touchpad lift), a middle-button pan or latched scroll and the view commands routed to it
//! ([`ViewCommands`]), keeps the document in view with Overscroll off, eases a zoom under Animated Zoom, publishes the
//! view it shows as a [`CanvasSpace`] to its body, and reports the view the app copies.

pub(crate) mod crop;
// The full-window dialog family; `dialog` re-exports it.
mod display_part;
mod drawn_surround;
pub(crate) mod full_window;
pub(crate) mod full_window_parts;
mod march;
mod readout;
mod space;
#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "testing")]
pub(crate) mod testing;
mod words;

pub(crate) mod tool;
mod tool_groups;
mod tool_host;

pub use crate::canvas_data::{Guide, GuideColor, GuideDrag, GuideKey, GuideLine, NavigatorOptions, NavigatorSettings, ProxyColor};
pub use crate::contract::ghost::{ReadoutCorner, ReadoutLead};
pub use craft_behavior::{FRAME_STEP_MAX, frame_step};
pub use crop::{CropApply, CropOutside, CropOverlay, CropOverlayOutput, CropScope, CropShield, CropStyle, ShieldColor, paint_outside};
pub use display_part::CanvasBody;
pub(crate) use march::{MARCH_SECONDS, MARCH_TICK, march_shift};
pub use readout::{ShowReadouts, hud, readout, readout_rows};
pub use space::{CanvasSpace, RulerText, canvas_space, pixel_aligned, ruler_guide, with_canvas_space};
pub use words::CanvasWords;

#[doc(hidden)]
pub use tool::tool_probe;
pub use tool::{CanvasTool, NoTool, ToolAccess, ToolAction, ToolAnchor, ToolClaims, ToolContext, ToolKey, ToolPointer, ToolRegion, ViewEase};
pub use tool_groups::{PickStep, tool_pick};
pub use tool_host::{
    ContextRequest, ContextSource, StandInKey, ToolHost, ToolHostResponse, ToolInput, ToolReadout, ViewPan, ViewZoom, ViewZoomStep, tool_pass,
};

mod raster_source;
mod resized_raster;
pub use raster_source::{PixelRect, RasterSource};
pub use resized_raster::ResizedRaster;

pub(crate) mod pasteboard;
pub(crate) mod split;
pub use pasteboard::{ArtboardEdge, PageBorder, PageFill, PageFrame, Pasteboard, PasteboardColor, PasteboardOutput, PasteboardStyle};
pub use split::{
    ActiveMark, PanePress, SplitAt, SplitLayout, SplitPane, SplitPaneAt, SplitStyle, SplitViews, SplitViewsOutput, TabDrop, TabDropTarget,
};
pub use words::SplitWords;

mod app_paint;
pub(crate) mod raster;
pub use app_paint::AppPaint;
pub use raster::{DetailPlan, Extent, RasterDisplay, RasterDisplayOutput, RasterStyle, snap_to_texels};

// l4d-space
mod opacity_keys;
mod snap;
pub use opacity_keys::OpacityDigit;
pub use rulers::{NUDGE, NUDGE_FAR};
pub use snap::{GestureSnap, Snap, canvas_snap, snap_suspended, snap_tolerance};
pub(crate) use space::context_menu;
pub use space::{BackgroundPress, BodyKeys, CanvasRulers, context_click};
// End of l4d-space.

// canvas-navigate-a
mod momentary;
pub(crate) mod navigate;
pub(crate) mod rotate;
mod tools;
mod zoom_motion;

pub use momentary::{Momentary, MomentaryCommands, MomentaryKeys, MomentaryShift, MomentaryTool};
pub use navigate::{
    Autoscroll, BirdsEyeView, FlickPan, MiddleAutoscrollFeel, MiddleButton, MiddlePress, NavigateBar, NavigateBarOutput, NavigationOptions, PageKey,
    TurnAxis, WheelAction, WheelInput, WheelNavigation, WheelScheme, pan, wheel_turn,
};
pub use rotate::{RotateView, RotateViewOutput, RotateViewOverlay, RotateViewStyle, ViewTurn};
pub use tools::{CoveredEdges, HandTool, LayerBounds, RotateViewTool, ScrollBounds, ViewCommands, ViewFit, ViewRequest, ViewTarget, ZoomTool};
pub use zoom_motion::{EaseToken, HoldZoom, ZoomAnimation, ZoomDrag, easing_view};

pub(crate) mod rulers;
pub(crate) mod scrollbars;
pub use rulers::{
    CENTIMETRE_LABEL_STEP_MIN, INCH_EIGHTHS, INCH_SIXTEENTHS, LABEL_STEP_MIN, LockedZeroMark, OriginSnap, RulerCommands, RulerMargins, RulerNumbers,
    RulerPart, RulerStrip, RulerTick, Rulers, RulersOutput, RulersStyle, StepLadder, TickRule,
};
pub use scrollbars::{CanvasScrollbars, CanvasScrollbarsOutput, DocumentLook, ScrollbarsStyle, ShownBars};

// canvas-navigator-a
pub(crate) mod navigator;
pub use navigator::{
    Navigator, NavigatorCommands, NavigatorOutput, NavigatorPreview, NavigatorZoomRow, NavigatorZoomRowOutput, preview_rect, proxy_quad,
    view_center_for, zoom_to_document_rect,
};
// End of canvas-navigator-a.
// l4e-navprev
pub use navigator::NavigatorStyle;
// End of l4e-navprev.
// The Navigator panel pattern; `patterns::canvas` re-exports it.
#[doc(hidden)]
pub mod navigator_panel;

use crate::canvas_controls::{SmartGuides, SmartLine};
use crate::contract::{
    Bind, Common, Component, Container, ContainerProps, Cx, EditorHandle, EditorStep, Focus as _, NoValue, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Role, Sizing,
};
use crate::primitives::{EditorPurpose, ImeStamp};
use crate::runtime::commands::{self, CommandRef, CommandSet as _, CommandState, Commands as _, take_key_fired};
use crate::runtime::env::Label;
use crate::runtime::focus::{self, EditSet, FocusRequest, KeepKeys, KeyUse, NudgeMods};
use crate::runtime::frame;
use crate::runtime::lock_keys;
use crate::runtime::measure;
use crate::runtime::memory::{global, with_session};
use crate::runtime::motion::Animate as _;
use crate::runtime::overlay::{self, OpenFilter};
use crate::style::{ComponentStyle, Stateful, StyleColor, StyleCx, SurfaceKind, SurfaceLook};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{
    Buttons, CanvasTransform, CanvasView, CursorIcon, CursorPriority, EditEvent, EditorInput, HitLevel, HitPriority, HitShape, Input, Intent,
    Metrics, Mixed, MultiTap, PaintedCursor, PartKey, PointerButton, PointerEvent, PressPhase, PressState, Sense, Wheel, WheelNotch, WheelSource,
    WheelUnit, ZoomScheme,
};
use egui::{Context, Pos2, Rect, Response, Vec2};
use navigate::{MiddleAutoscroll, PanRest, turn_about};
use std::sync::Arc;
use zoom_motion::{MiddleContent, Steer, ViewMotion};

pub(crate) const BACKGROUND: PartKey = PartKey::new("background");

/// The editor part a canvas with [`Canvas::editor`] registers.
const EDITOR: PartKey = PartKey::new("editor");
/// The key the canvas shows its rulers under.
const RULERS: &str = "rulers";

/// The areas the active tool claims over the canvas controls ([`Canvas::tool_regions`]): `TOOL_REGION.at(i)` is the
/// region at `i`.
const TOOL_REGION: PartKey = PartKey::new("toolRegion");

/// Why the background part is pointer-only: the keyboard path of the running tool is its command form
/// ([`CanvasTool::command_form`]), the one owner of that fact.
const TOOL_PATH: &str = "the running tool's command form";

/// How a tool is reached without a pointer (8.3, owner question 15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolPath {
    /// The tool creates or selects geometry: a command form takes the same numbers. The text names the command
    /// ("the Crop To... command").
    Command(&'static str),
    /// The tool is freehand (brush, pencil, eraser, smudge, clone): pointer only. The text is the reason: it names
    /// the command that does the same job, or says there is none.
    Freehand(&'static str),
}

/// The style of a canvas.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CanvasStyle {
    /// The canvas surface. It paints in the paint step, before the canvas reserves its picture slot, so the picture
    /// lies on the surface and under every canvas control of the body.
    #[style(surface)]
    pub surface: Option<SurfaceLook>,
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "the view fills the canvas inside the rulers' strips")]
    metrics: Metrics,
    /// How far the rulers' strips push the view's rect in from the canvas's top-left corner, while they show.
    #[style(closed = "the rulers lay their strips out from the same tokens; a `TokenAdjust` changes both")]
    rulers: Vec2,
    /// The middle-button autoscroll mark's fill and ink: the overlay handle colours, so it reads on any page.
    pub mark: Option<(StyleColor, StyleColor)>,
    /// The room editor fitting leaves around the document at each side (`space.inset.fit`).
    pub fit_margin: f32,
}

impl CanvasStyle {
    /// The colour of a canvas at rest round its document, with the adjustments made app-wide or in a scope round `cx`, not
    /// those of one canvas (`Props::adjust`): what a tool paints to match it.
    pub fn ground(cx: &StyleCx<'_>) -> StyleColor {
        let canvas = cx.adjusts::<CanvasStyle>().then(|| cx.adjusted_style(Canvas::style(cx, CanvasStyleKey)));
        canvas.and_then(|canvas| canvas.surface).map_or_else(|| cx.color(cx.tokens.color.surface.canvas), |surface| surface.fill.off.rest)
    }
}

/// A canvas: a pasteboard the caller's canvas controls and the active tool share.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct Canvas<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// The view the canvas shows its document through ([`view`](Self::view)).
    view: Option<Bind<'a, CanvasView>>,
    /// The view the binding held when the pass began.
    given: Option<CanvasView>,
    /// The document the view shows: its size in document units (a `Size` is enough; [`ViewTarget::over`] gives a
    /// document that does not start at zero), and the artboard and resolution some view commands need
    /// ([`ViewTarget`]). With a view and a document, the canvas fits a view
    /// never shown or while `fitted` is set, keeps the wheel's zoom inside the document's zoom range, keeps the document in view with Overscroll
    /// off, and applies the view commands routed to it ([`ViewCommands`]); without either, the view commands are
    /// disabled for it, and so is each command whose fact the target lacks.
    #[prop(into)]
    document: Option<ViewTarget>,
    /// The bounds Fit Layers on Screen shows, asked only in the pass that runs the command. Without it Fit Layers is
    /// disabled for this canvas.
    #[prop]
    layer_bounds: Option<LayerBounds<'a>>,
    /// View commands the app asks of this canvas's view (a menu row or an action step it runs, a new document's fit):
    /// the canvas runs them in this pass, in order and before the ones fired to it, as it runs those. A
    /// [`ViewRequest::Command`] eases as a fired command does; a [`ViewRequest::Place`] that moves the view makes the
    /// pass's view jump. A measuring run runs none. The app asks for them until a pass that is not a measuring run
    /// showed the canvas, then drops them. A captured Hand overview ignores view commands until the gesture ends.
    #[prop]
    queued: &'a [ViewRequest],
    /// The user's navigation options: how the wheel and a pinch move the view ([`WheelNavigation`]), whether a zoom
    /// eases (Animated Zoom) and whether the view may leave the document (Overscroll).
    #[prop]
    navigation: NavigationOptions,
    /// The rulers along the top and left edges (View > Rulers), which the canvas shows itself: the view lies inside
    /// them ([`with_rulers`](Self::with_rulers)).
    strips: Option<Rulers<'a>>,
    /// Whether the strips show; the rulers' own output of this pass is [`CanvasOutput::rulers`].
    strips_shown: bool,
    /// What the rulers reported in this pass, from the paint step.
    ruler_output: Option<RulersOutput>,
    /// Whether the canvas leaves Page Up, Page Down, Home, End and the arrows to its body: it applies no page keys,
    /// which its body reads in [`CanvasSpace::keys`], and the arrows reach the body's tool host and session controls
    /// first, then the body with [`CanvasSpace::take_nudge`], in the same pass. For a body that pages its document
    /// itself (a page view).
    #[prop]
    keys_to_body: bool,
    /// The arrow modifiers the body acts on besides the plain and Shift steps every tool and control reads
    /// (`NudgeMods::STEPS`): with nothing in the window focused, those arrows are the canvas's alone, and an arrow with
    /// modifiers neither lists stays the app's shortcut (`KeyUse::nudge_mods`). A page view lists the Cmd and Ctrl
    /// arrows that turn its pages.
    #[prop]
    body_nudges: NudgeMods,
    /// Chords the canvas claims in addition to its own key policy while focused, through `KeyUse::with_claims`.
    /// An empty list leaves the existing policy unchanged.
    #[prop]
    key_claims: &'static [craft_keymap::Chord],
    /// The canvas registers one editor part of this purpose: the part's widget is the component's focus holder and the
    /// input-method owner, and keys arrive as editor input ([`ToolPass::editor_input`]); [`keys_to_body`](Self::keys_to_body)
    /// does not apply. The body reports its editor state through [`ToolPass::editor`].
    #[prop]
    editor: Option<EditorPurpose>,
    /// Edit commands the canvas's editor part cannot act on right now (for instance Cut and Copy with nothing
    /// selected, or Undo and Redo with no editor-local history). Applied to [`KeyUse::inactive`] while
    /// [`editor`](Self::editor) is set: Cut, Copy, Paste and Select All stay the editor's and resolve disabled; Undo
    /// and Redo fall through to the app command's state. Ignored without [`editor`](Self::editor).
    #[prop]
    inactive_edits: EditSet,
    /// While the editor part has the keys, chords with the platform's command modifier and function keys still run the
    /// app's commands, whatever its typing rule ([`KeyUse::command_keys`]): a type tool whose app runs its commands
    /// while typing. The editor keeps its text editing chords. Ignored without [`editor`](Self::editor).
    #[prop]
    editor_command_keys: bool,
    /// While the canvas has the keyboard it keeps Tab, as a node graph's `keeps_tab` does: the app's Tab binding in a
    /// scope around the canvas (a node search) runs instead of the focus moving on. With an editor part, Tab reaches the
    /// part as editor input (a word processor's tab).
    #[prop]
    keeps_tab: bool,
    /// The colour the canvas lies on, in place of the theme's `surface.canvas`: a graph editor's own ground, which
    /// stays one grey whatever the theme. `None`: the theme's canvas surface.
    #[prop]
    ground: Option<crate::style::DataColor>,
    /// The editor part's inputs of this pass, taken once in `update`: `tool_pass` is built from a shared `Cx`.
    editor_input: Arc<[EditorInput]>,
    /// Same inputs with their event order keys, for [`ToolPass::editor_steps`].
    placed_inputs: Arc<[((usize, u8), EditorInput)]>,
    /// The wheel share of a canvas without a view, taken once in `update` for its tool ([`CanvasTool::wheel`]), as
    /// `editor_input` is.
    tool_wheel: Option<Wheel>,
    /// The rulers' units and zero point, published to the body in its [`CanvasSpace`].
    rulers: Option<CanvasRulers>,
    /// The zero point of the rulers given to `with_rulers`, which the space publishes in `rulers`.
    ruler_zero: Point,
    /// The snapping of the coordinates the pointer sets on this canvas (View > Snap To), as data over the document's
    /// targets: the rulers snap their zero point with it, the guides snap a guide with it and the tool host hands it to
    /// the tool ([`ToolContext::snap`]). The canvas sets its tolerance each pass from the view it shows. Without it
    /// nothing snaps.
    #[prop]
    snap: Option<Snap>,
    /// The pasteboard colour, set once here; the pasteboard and the crop shield read it from the space.
    #[prop]
    pasteboard: PasteboardColor,
    /// Preferences > Cursors > Other Cursors is Precise. Caps Lock toggles it; the result is published in the
    /// [`CanvasSpace`] ([`CanvasSpace::precise`]), where the tool and the body's controls read it.
    #[prop]
    precise_cursors: bool,
    /// Whether a smart line one pixel wide is one opaque pixel wherever it lies, in place of a line centred on the edge
    /// it marks, half on the pixel on each side. For an app that wants that look on some of its canvases (one whose
    /// picture is drawn without the GPU); published in the [`CanvasSpace`] ([`CanvasSpace::whole_pixel_smart_lines`]).
    #[prop]
    whole_pixel_smart_lines: bool,
    /// Whether the view is fitted: the canvas fits it on this pass's content rect, inside the rulers, before input, as it
    /// fits a view never shown; the pass's input then moves from the fitted view.
    #[prop]
    fitted: bool,
    /// The view of this pass, after the canvas folded in its input.
    settled: Option<Settled>,
    /// The Menu key or Shift+F10 reached the focused canvas this pass.
    context_key: bool,
    /// The text of the paste the editor part takes this pass, taken in `update` with its inputs.
    pasted: Option<Arc<str>>,
    /// The ease the app asked for from the view it drew ([`ease_from`](Self::ease_from)).
    ease: Option<Steer>,
    /// The app's tool moves the view with the pointer this pass (an image-moving crop slides the view by fractional
    /// pointer distances under a frame that stays put): the shown view stays as given, not [`pixel_aligned`], so the
    /// picture and the frame do not jitter by part of a pixel as the pointer moves. P-15: the tool host passes the
    /// framework `CropTool`'s image mode.
    #[prop(name = "view_follows_pointer")]
    follows_pointer: bool,
    /// The areas where the active tool takes a press over every canvas control this pass, from
    /// [`CanvasTool::regions`], which the app asks before it shows the canvas. A press there is the canvas's background
    /// press, the one the tool host and the body's controls read. The canvas maps them to the screen through the view
    /// given this pass: while the canvas moves the view itself in a pass (the wheel, a middle-button pan, a zoom
    /// ease), the shapes the next press meets lag that pass's motion. Without a given view nothing is claimed.
    #[prop]
    tool_regions: Vec<ToolRegion>,
    /// The slot the body's paint reserved for the picture, published in the [`CanvasSpace`]; none in a measuring pass.
    picture: Option<crate::primitives::PaintSlot>,
    /// The slot the body's paint reserved over the picture and under every control, for the controls on the
    /// `CanvasLayer::UnderControls` layer; none in a measuring pass.
    underlay: Option<crate::primitives::PaintSlot>,
    /// What the canvas shows, as a key the app makes of it (the document, and the graph or page of it on view): in the
    /// first pass that shows a key and whenever it changes, the canvas takes the keyboard, so an opened document's keys
    /// work at once. It waits while a popup or modal layer it is not drawn in takes the keys (the dialog that opened
    /// the document), then takes it, and leaves the focus where it is when a text field or shortcut recorder holds it.
    #[prop(name = "focus_on_show")]
    shown: Option<u64>,
    /// Where [`MomentaryCommands`] keys go at this canvas when it runs no momentary set. `Some(keys)` overrides
    /// [`MomentaryKeys`] for this canvas (`Canvas::momentary_keys(MomentaryKeys::PassedOn)` lets Space reach the app's
    /// binding); `None` inherits from an enclosing `with_env` or `RootEnv::values` (default [`MomentaryKeys::Taken`]).
    #[prop]
    momentary_keys: Option<MomentaryKeys>,
}

/// The key a canvas with `focus_on_show` last showed, and whether it still owes itself the keyboard for it.
#[derive(Clone, Copy, Debug, Default)]
struct ShownFocus {
    key: Option<u64>,
    owed: bool,
}

/// Whether `command` steps the zoom as the Zoom tool's click does (Zoom In, Zoom Out, 100%), so it eases as one.
fn zoom_step(command: ViewCommands) -> bool {
    matches!(command, ViewCommands::ZoomIn | ViewCommands::ZoomOut | ViewCommands::ActualPixels)
}

/// How a pass's view commands move the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommandMotion {
    /// No command zoomed or placed it (a turn).
    Keep,
    /// A command zoomed it: the zoom eases under Animated Zoom, as a zoom `step` when every command that zoomed it was
    /// Zoom In, Zoom Out or 100%.
    Ease { step: bool },
    /// The app placed it: the view jumps.
    Jump,
}

/// A canvas's view in one pass.
#[derive(Clone, Copy, Debug)]
struct Settled {
    /// The view the app copies.
    target: CanvasView,
    /// The view on screen: the target, or a view part way to it while a zoom eases.
    shown: CanvasView,
    /// A zoom eases: `shown` is part way to `target`.
    easing: bool,
    /// The token of the tool's ease that runs, if a tool started it.
    ease_token: Option<zoom_motion::EaseToken>,
    /// This pass applied a wheel, pinch or command zoom, independently of fitting or placement.
    zoomed: bool,
    /// Reset Rotation was requested, including when the view was already upright.
    rotation_reset: bool,
    /// The keys the canvas leaves to its body.
    keys: BodyKeys,
    /// The wheel share the canvas took this pass, handed on to its body.
    wheel: Option<Wheel>,
    wheel_token: Option<crate::runtime::wheel::ClaimToken>,
    /// A middle-button autoscroll or a held middle pan runs.
    auto_scrolling: bool,
    /// The mark of a running middle-button autoscroll, in screen points.
    mark: Option<Pos2>,
    /// A press that stopped an autoscroll is down: it reaches no tool.
    swallowing: bool,
    /// The screen point a wheel or pinch zoom of this pass kept still and its accompanying pan.
    zoom_anchor: Option<ZoomAnchor>,
    /// The user moved the view this pass ([`CanvasOutput::navigated`]).
    navigated: bool,
}

impl<'a> Canvas<'a> {
    /// A canvas named `label`. The keyboard path of its tool is the tool's own
    /// ([`CanvasTool::command_form`]).
    pub fn new(label: impl Into<Label>) -> Self {
        let props = ContainerProps::new().arena(true).sizing(Sizing::Fill).command_scope(ViewCommands::SCOPE);
        Canvas {
            common: Common::new(),
            props,
            view: None,
            given: None,
            document: None,
            layer_bounds: None,
            queued: &[],
            navigation: NavigationOptions::default(),
            strips: None,
            strips_shown: false,
            ruler_output: None,
            keys_to_body: false,
            body_nudges: NudgeMods::NONE,
            key_claims: &[],
            editor: None,
            inactive_edits: EditSet::NONE,
            editor_command_keys: false,
            keeps_tab: false,
            ground: None,
            editor_input: Arc::from([]),
            placed_inputs: Arc::from([]),
            tool_wheel: None,
            pasteboard: PasteboardColor::Default,
            precise_cursors: false,
            whole_pixel_smart_lines: false,
            fitted: false,
            rulers: None,
            ruler_zero: Point::ZERO,
            snap: None,
            settled: None,
            context_key: false,
            pasted: None,
            ease: None,
            follows_pointer: false,
            tool_regions: Vec::new(),
            picture: None,
            underlay: None,
            shown: None,
            momentary_keys: None,
        }
        .label(label)
        .ltr_axis()
    }

    /// The view the canvas shows its document through, as a binding: the canvas writes the view of its pass through
    /// it (`Bind::bound` holds it in the app's variable, `Bind::kept` in the canvas's own memory). A given view
    /// (`Bind::given`, or a plain [`CanvasView`]) is only read: the app copies what a tool changed from
    /// [`ToolHostResponse::view`] (or [`CanvasOutput::view`] without a tool host) every pass.
    ///
    /// The canvas sets the view's rect to its own rect, inside the rulers while they show ([`with_rulers`](Self::with_rulers)),
    /// so the body and the reported view carry this pass's rect. A view whose rect has no area (`CanvasView::new(Rect::NOTHING, ..)`,
    /// a document never shown) opens fitted: Fit on Screen in the first pass the canvas has area and a document. A
    /// canvas with `fitted` set fits on every pass before input. A canvas with no area (a minimized window) leaves the view as it is.
    ///
    /// The body reads the view as a [`CanvasSpace`] with [`canvas_space`]: the view on screen, part way through a
    /// zoom that eases. Its controls register parts in the canvas root's screen space through
    /// `CanvasView::to_screen`. The view sets no body transform: a body of components that keep canvas-space geometry
    /// (a node graph) also sets `transform(view.layer_transform())`, which exists for an unrotated, unmirrored,
    /// square view only. That transform applies from the body's min, so a document point shown through it lands at
    /// `to_screen` of the point, and a collection in the body builds the items the transformed viewport shows.
    ///
    /// A canvas with a view is its body's scroll owner: the page keys a control focused in it leaves scroll the view
    /// as the canvas's own do, and focus arriving at a control off the view brings the control into view.
    ///
    /// A canvas without a view (a surface that draws its own scene, as a 3D view does) still publishes a
    /// [`CanvasSpace`]: the identity view of its content rect, whose document units are screen points, with the
    /// picture slot. Its wheel goes to the tool ([`CanvasTool::wheel`]) and a middle press is a tool press, since there
    /// is no view to move.
    #[must_use]
    pub fn view(mut self, view: impl Into<Bind<'a, CanvasView>>) -> Self {
        self.view = Some(view.into());
        self.props.scroll_owner = true;
        self
    }

    /// Eases from `from`, the view the app drew last, to the view given this pass, as the canvas eases its own zoom
    /// commands: an app's zoom step made outside the canvas (a menu row, a Zoom tool click before the app's tools run
    /// on the tool host). `anchor` keeps a document point under a screen point along the way. With Animated Zoom off,
    /// or when the wheel or a pan moves the view in the same pass, the view jumps.
    #[must_use]
    pub fn ease_from(mut self, from: CanvasView, anchor: Option<(Point, Pos2)>) -> Self {
        self.ease = Some(Steer::Ease { from, anchor, token: None, step: false });
        self
    }

    /// The app moved the view itself since its last pass (a pan of its own): an ease running stops at the view given
    /// this pass, as for a pan of the canvas's own.
    #[must_use]
    pub fn jumped(mut self) -> Self {
        self.ease = Some(Steer::Stop);
        self
    }

    /// Whether the app said it moved the view itself this pass ([`jumped`](Self::jumped)).
    fn app_jumped(&self) -> bool {
        matches!(self.ease, Some(Steer::Stop))
    }

    /// Leaves the view commands to the instance around the canvas that owns its view (a full-window dialog's): the
    /// canvas is no instance of them, so the chords reach that instance while the canvas has the focus.
    #[must_use]
    pub(crate) fn outer_view_commands(mut self) -> Self {
        self.props.command_scope = None;
        self
    }

    /// Publishes the view commands' state for this canvas and applies the ones the app queued, then the ones routed to
    /// it, in order, to `view`: the view they ask for, how the pass moves to it, whether it zoomed,
    /// whether a fired command changed it, and whether Reset Rotation was requested.
    fn view_commands(&self, cx: &mut Cx<'_, Self>, view: Option<CanvasView>) -> Option<(CanvasView, CommandMotion, bool, bool, bool)> {
        self.props.command_scope?;
        let pixels_per_point = cx.env.scale().0;
        let scheme = cx.env.get::<ZoomScheme>();
        let target = view.zip(self.target(cx));
        for command in ViewCommands::ALL {
            let enabled = target.is_some_and(|(view, document)| command.available(&view, &document, self.layer_bounds, pixels_per_point, &scheme));
            cx.publish(command, CommandState::new().enabled(enabled));
        }
        let (view, document) = target?;
        let (mut next, mut zoomed, mut placed) = (view, false, false);
        // A command that zoomed other than by a step (Fit on Screen, Fill Screen, 200%, Print Size) eases as it did.
        let mut leaped = false;
        let mut rotation_reset = false;
        let queued = if measure::active(&cx.core.ctx) { &[][..] } else { self.queued };
        for request in queued {
            let command = request.command();
            rotation_reset |= command == ViewCommands::ResetRotation;
            let changed = request.apply(&mut next, &document, self.layer_bounds, pixels_per_point, &scheme);
            match request {
                ViewRequest::Command(_) => {
                    zoomed |= changed && command.zooms();
                    leaped |= changed && command.zooms() && !zoom_step(command);
                }
                ViewRequest::Place(_) | ViewRequest::Open => placed |= changed,
            }
        }
        let mut fired = false;
        while let Some((command, _)) = cx.take_command::<ViewCommands>() {
            rotation_reset |= command == ViewCommands::ResetRotation;
            let changed = command.apply(&mut next, &document, self.layer_bounds, pixels_per_point, &scheme);
            fired |= changed;
            zoomed |= changed && command.zooms();
            leaped |= changed && command.zooms() && !zoom_step(command);
        }
        let motion = if placed {
            CommandMotion::Jump
        } else if zoomed {
            CommandMotion::Ease { step: !leaped }
        } else {
            CommandMotion::Keep
        };
        (next != view || zoomed || rotation_reset).then_some((next, motion, zoomed, fired, rotation_reset))
    }

    /// The target the app gave, fitted with the theme's margin (`space.inset.fit`).
    fn target(&self, cx: &Cx<'_, Self>) -> Option<ViewTarget> {
        let margin = f64::from(cx.style.fit_margin);
        self.document.map(|mut target| {
            target.fit_margin = target.fit_margin_override.unwrap_or(margin);
            target
        })
    }

    /// The document's bounds, from the target the app gave; `None` for a document with no edges
    /// ([`ViewTarget::unbounded`]), so nothing clamps the view to edges and no page key pages it.
    fn document_bounds(&self) -> Option<DocRect> {
        self.document.filter(|target| !target.is_unbounded()).map(|target| target.bounds())
    }

    /// What bounds the view with Overscroll off: the document's bounds and how far past its edges it may scroll.
    fn scroll_bounds(&self, cx: &Cx<'_, Self>) -> Option<ViewTarget> {
        self.target(cx)
    }

    /// Page keys and wheel scrolling opt into the bars' Overscroll-on range at their input steps.
    /// The limit is measured in the part of the view the chrome over it leaves ([`ViewTarget::covered`]), as the bars
    /// measure it.
    fn limit_scroll(&self, view: &mut CanvasView) {
        if self.navigation.overscroll
            && let Some(target) = self.document.filter(|target| !target.is_unbounded())
        {
            tools::in_uncovered(view, target.covered, |view| {
                CanvasScrollbars::clamp_overscroll(view, target.bounds());
            });
        }
    }

    /// The limit of a middle-button pan with Overscroll on: the Hand tool's ([`tools::clamp_hand_overscroll`]), in the
    /// part of the view the chrome over it leaves. Unlike [`limit_scroll`](Self::limit_scroll) it also bounds a turned
    /// view (photocraft#18745).
    fn limit_hand_pan(&self, view: &mut CanvasView) {
        if self.navigation.overscroll
            && let Some(target) = self.document.filter(|target| !target.is_unbounded())
        {
            tools::in_uncovered(view, target.covered, |view| {
                tools::clamp_hand_overscroll(view, target.bounds());
            });
        }
    }

    fn apply_page_key(&self, view: &mut CanvasView, key: PageKey, document: DocRect, bounds: Option<ViewTarget>) -> bool {
        let before = *view;
        let moved = key.apply_in(view, document);
        // End deliberately leaves an already-visible bottom-right corner where it is.
        if key == PageKey::End && !moved {
            return false;
        }
        if matches!(key, PageKey::Start | PageKey::End) {
            // Ordinary Home/End can coincide with an explicit limit placement for a fitting image.
            // Clamp before storing them; the idle clamp cannot recover which command produced that view.
            *view = clamped_scroll_bounds(*view, bounds, &self.navigation);
            return *view != before;
        }
        if moved && matches!(key, PageKey::Scroll(_)) {
            self.limit_scroll(view);
            *view = clamped_scroll_bounds(*view, bounds, &self.navigation);
            return *view != before;
        }
        moved
    }

    /// Gives `view` this pass's rect, and fits the document in it on its first show or while the canvas is
    /// [`fitted`](Self::fitted).
    fn place_view(&self, cx: &mut Cx<'_, Self>, view: &mut CanvasView, pixels_per_point: f32, scheme: &ZoomScheme) {
        let area = cx.content_rect;
        if area.width() > 0.0 && area.height() > 0.0 {
            let never_shown = !(view.rect.width() > 0.0 && view.rect.height() > 0.0);
            view.rect = area;
            if (never_shown || self.fitted)
                && let Some(document) = self.target(cx)
            {
                ViewCommands::FitOnScreen.apply(view, &document, None, pixels_per_point, scheme);
            }
        }
    }

    /// The view of this pass from the app's `given` view: this pass's rect, the first fit, the wheel with its ease and
    /// the touchpad glide, a middle-button pan or autoscroll, the view commands, the Overscroll clamp, and the zoom
    /// ease. `wheel` is the pass's wheel share the view reads, unless the tool took it (`update`).
    fn settle(&self, cx: &mut Cx<'_, Self>, given: CanvasView, wheel: Option<Wheel>) -> Settled {
        let ctx = cx.core.ctx.clone();
        let id = cx.core.id;
        let mut motion = ViewMotion::take(&ctx, id);
        let pixels_per_point = cx.env.scale().0;
        let document = self.document_bounds().unwrap_or(DocRect::ZERO);
        let scheme = cx.env.get::<ZoomScheme>();
        let mut view = given;
        self.place_view(cx, &mut view, pixels_per_point, &scheme);
        let at_start = view;
        // The pass clock. A later pass of the same frame reads the same time, so the glide and the autoscroll move the
        // view only in the pass that receives the frame's time.
        let now = frame::clock(&ctx);
        let (press, on_region) = self.pressed(cx);
        // A press, a zoom, a key move and a view command end the touchpad glide and the eased wheel's owed motion.
        let mut halt = matches!(press.phase, PressPhase::Down { .. });
        // A press, a key move and a view command also drop the eased wheel zoom's owed part; its own zoom does not.
        let mut stop_zoom_ease = halt;
        let mut jumped = false;
        let mut zoomed = false;
        let mut line_pan = Vec2::ZERO;
        // The screen point a wheel or pinch zoom of this pass kept still, before the clamp below can move the centre.
        let mut zoom_anchor = None;
        let wheeled = wheel.is_some();
        // A captured overview owns the transform until its gesture ends. Consume the share and
        // cancel any motion still owed so it cannot change the fitted view after the gesture.
        let freeze_wheel = ToolHost::freezes_wheel(&ctx, id);
        halt |= freeze_wheel;
        // A share of a gesture the body claimed (`CanvasSpace::claim_wheel`) goes to the body alone: the view stays, and
        // the motion the eased wheel and the eased wheel zoom still owe is dropped.
        if freeze_wheel || crate::runtime::wheel::claimed(&ctx, id) || wheel.as_ref().is_some_and(|wheel| wheel.claimed) {
            motion.glide.stop();
            cx.stop_wheel_ease();
            motion.wheel_zoom.stop_if(true);
            motion.wheel = WheelNavigation::default();
        }
        // The app's own move of the view ([`jumped`](Self::jumped)) ends the zoom still owed before this pass's wheel
        // reads it or pays any of it, as a pan of the canvas's own does.
        motion.wheel_zoom.stop_if(self.app_jumped());
        follow_touch_turn(&ctx, &mut motion);
        if let Some(wheel) = wheel.as_ref().filter(|wheel| !freeze_wheel && !wheel.claimed) {
            let read = self.read_wheel(cx, &mut motion, &mut view, wheel, now);
            line_pan = read.line_pan;
            // A wheel line that pans ends the zoom still owed, which would otherwise halt the eased wheel and drop it.
            motion.wheel_zoom.stop_if(line_pan != Vec2::ZERO);
            jumped |= read.jumped;
            zoom_anchor = read.zoom_anchor.or(zoom_anchor);
            halt |= read.zoomed;
            zoomed |= read.zoomed;
        }
        let paid = pay_wheel_zoom(&mut motion, &mut view, document, pixels_per_point, &scheme, &self.navigation, now);
        repaint_while_owed(&ctx, &motion);
        jumped |= paid.jumped;
        zoom_anchor = paid.zoom_anchor.or(zoom_anchor);
        halt |= paid.zoomed;
        zoomed |= paid.zoomed;
        // Every pass feeds the ease, the line pan or nothing, so owed motion keeps paying; the service takes the time
        // from its own clock, so a later pass of the same frame pays nothing.
        if self.navigation.eased_wheel && !halt {
            let step = cx.ease_wheel(line_pan);
            if step != Vec2::ZERO {
                motion.pan_rest.pan(&mut view, step, pixels_per_point);
                self.limit_scroll(&mut view);
                jumped = true;
            }
            if step != Vec2::ZERO || line_pan != Vec2::ZERO {
                frame::request_repaint(&ctx);
            }
        }
        let before_glide = view;
        let glide = if halt { Vec2::ZERO } else { motion.glide.step(now) };
        // Whether an axis of the glide waits for its rest this pass (a step under half a device pixel): the glide goes
        // on even where the other axis stops at a limit.
        let mut glide_waits = false;
        if glide != Vec2::ZERO {
            let glided = motion.pan_rest.pan(&mut view, glide, pixels_per_point);
            glide_waits = (glide.x != 0.0 && glided.x == 0.0) || (glide.y != 0.0 && glided.y == 0.0);
            self.limit_scroll(&mut view);
            jumped = true;
        }
        if motion.glide.gliding() {
            frame::request_repaint(&ctx);
        }
        // Under Autoscroll the middle button's press on the background (no tool region holds it) is the autoscroll's;
        // elsewhere a middle drag pans the view 1:1.
        let (middle_pan, held_pan) = self.middle_pan(cx, &press, on_region, &mut motion);
        if let Some(delta) = middle_pan {
            let before = view;
            motion.pan_rest.pan(&mut view, delta, pixels_per_point);
            // A middle-button drag is a Hand drag too: with Overscroll on it stops at the same limit as the tool's own
            // (photocraft#12025, a turned view's photocraft#18745), without pulling back a view that already lay past
            // it; with Overscroll off [`clamped`] stops it at the document's edges.
            tools::limit_drag(&before, &mut view, |view| self.limit_hand_pan(view));
            jumped = true;
        }
        let mut swallowing = false;
        if !measure::active(&ctx) {
            // An autoscroll whose canvas missed a frame (another tab showed) ends, so it never comes back with the canvas.
            let frame_nr = frame::running(&ctx).map_or(0, |pass| pass.frame_nr);
            let away = motion.scrolled_in.is_some_and(|last| frame_nr > last.saturating_add(1));
            let (moved, swallowed) = self.autoscroll(cx, &mut motion.autoscroll, &mut motion.pan_rest, &mut view, document, wheeled || away);
            jumped |= moved;
            swallowing = swallowed;
            motion.scrolled_in = motion.autoscroll.mark().map(|_| frame_nr);
        }
        let auto_scrolling = motion.autoscroll.mark().is_some() || held_pan;
        // The user's moves so far (the wheel, its ease and glide, a middle pan or autoscroll); the first fit is in
        // `at_start`, and a reveal for focus is not the user's move. A later pass of the frame takes no wheel and no
        // press and steps the clock by zero, so it navigates only by its own input. A tool's hand pan is not counted
        // here: it is reported on `ToolHostResponse::pan`.
        let mut navigated = view != at_start;
        // Active navigation leaves an explicit corner's idle exception, even when its
        // movement is within the one-point settling tolerance used by at_limit.
        if navigated {
            view = clamped_scroll_bounds(view, self.scroll_bounds(cx), &self.navigation);
        }
        // As its body's scroll owner the canvas shows a control focus arrives at, and applies the page keys a focused
        // control leaves as its own.
        if let Some(by) = cx.take_reveal(cx.content_rect) {
            motion.pan_rest.pan(&mut view, -by, pixels_per_point);
            jumped = true;
        }
        // Page Up and Down, Home and End scroll the view as in Photoshop; the arrows are the tool's nudges. A canvas
        // that leaves its keys to its body hands it the page keys; the arrows stay routed, for the body's tool host
        // first and then the body (`CanvasSpace::take_nudge`). With an editor part the keys are its input: they
        // reached the body as editor input before this step, so nothing is left to hand over.
        let to_body = self.keys_to_body && self.editor.is_none();
        let mut keys = BodyKeys::default();
        let mut moves = Vec::new();
        while let Some(mv) = cx.intents().take_move() {
            moves.push(mv);
        }
        moves.extend(cx.take_scroll_moves());
        halt |= !moves.is_empty();
        stop_zoom_ease |= !moves.is_empty();
        for (step, mods) in moves {
            if to_body {
                keys.page = Some((step, mods));
            } else if let (Some(document), Some(key)) =
                (self.document_bounds(), PageKey::of(step, mods, cx.content_rect.size(), PageKey::small_steps(&view, pixels_per_point)))
            {
                let paged = self.apply_page_key(&mut view, key, document, self.scroll_bounds(cx));
                jumped |= paged;
                navigated |= paged;
            }
        }
        // A pan or a scroll takes over from an ease, here or in a tool.
        let mut steer = motion.steer.take();
        if let Some(ease) = self.ease {
            steer = Some(ease);
        }
        // With Animated Zoom off no ease runs, whether the app passed one this pass or one was running.
        if jumped || !self.navigation.animated_zoom {
            steer = Some(Steer::Stop);
        }
        let before = view;
        let mut rotation_reset = false;
        // Publish view commands as disabled while the Hand overview owns this transform. Requests queued
        // by the app and commands routed to the canvas must both leave the captured view alone.
        let command_view = (!freeze_wheel).then_some(view);
        if let Some((next, motion, command_zoomed, fired, reset)) = self.view_commands(cx, command_view) {
            rotation_reset = reset;
            zoomed |= command_zoomed;
            navigated |= fired;
            // A view command's zoom keeps its own point (the centre), not the wheel's.
            if next.zoom != view.zoom {
                zoom_anchor = None;
            }
            // A reset at zero still notifies Rotate View, without stopping another tool's view motion.
            let command_changed = next != view || command_zoomed;
            view = next;
            halt |= command_changed;
            stop_zoom_ease |= command_changed;
            match motion {
                CommandMotion::Ease { step } if self.navigation.animated_zoom => {
                    // A zoom that keeps the centre eases about it; one that moves the centre (Fit on Screen) eases
                    // freely.
                    let anchor = (next.center == before.center).then_some((before.center, before.rect.center()));
                    steer = Some(Steer::Ease { from: before, anchor, token: None, step });
                }
                CommandMotion::Jump => steer = Some(Steer::Stop),
                _ => {}
            }
        }
        let bounds = self.scroll_bounds(cx);
        let target = clamped(view, bounds, &self.navigation);
        let navigated = navigated && target != at_start;
        if glide != Vec2::ZERO {
            motion.glide.moved(target != before_glide || glide_waits);
        }
        if halt {
            motion.glide.stop();
            cx.stop_wheel_ease();
        }
        motion.wheel_zoom.stop_if(stop_zoom_ease);
        // A view that moves during a wheel gesture marks it moved, so a body that turns pages at the edge does not turn
        // one after a pan or a go-to.
        if target != at_start {
            cx.mark_wheel_moved();
        }
        let mut progress = cx.anim("zoom", motion.animation.target(), motion.animation.spec());
        match steer {
            Some(Steer::Ease { mut from, anchor, token, step }) => {
                from.rect = target.rect;
                motion.animation.begin(&from, anchor, progress);
                motion.animation.own(token);
                motion.animation.as_step(step);
                progress = cx.anim("zoom", motion.animation.target(), motion.animation.spec());
            }
            Some(Steer::Stop) => motion.animation.stop(),
            None => {}
        }
        let shown = motion.animation.shown(&target, progress);
        // Zoom and centre interpolate independently: valid endpoints can still lose the image strip in between.
        // Constrain only the displayed image view; the requested target and other bounds policies stay as settled.
        let image_bounds = bounds.filter(|target| target.scroll == ScrollBounds::Image);
        let shown = clamped(shown, image_bounds, &self.navigation);
        motion.animation.record_shown(image_bounds.map(|_| shown));
        let easing = motion.animation.running();
        let ease_token = motion.animation.token();
        let mark = motion.autoscroll.mark();
        motion.restore(&ctx, id);
        let wheel_token = crate::runtime::wheel::claim_token(&ctx, id);
        Settled {
            target,
            shown,
            easing,
            ease_token,
            zoomed,
            rotation_reset,
            keys,
            wheel,
            wheel_token,
            auto_scrolling,
            mark,
            swallowing,
            zoom_anchor,
            navigated,
        }
    }

    /// One pass's wheel on `view`: a pan the eased wheel pays out later, or a pan, zoom or turn applied now, and the
    /// touchpad glide's reading of it.
    fn read_wheel(&self, cx: &mut Cx<'_, Self>, motion: &mut ViewMotion, view: &mut CanvasView, wheel: &Wheel, now: f64) -> WheelRead {
        let pixels_per_point = cx.env.scale().0;
        let document = self.document_bounds().unwrap_or(DocRect::ZERO);
        let (line, os) = (self.navigation.wheel_line, cx.env.shell().os);
        let mut read = WheelRead::default();
        motion.wheel.note_pass(wheel, now);
        let action = motion.wheel.read_for_view(wheel, line, os, &self.navigation, view);
        // Only the option's own Alt + vertical wheel pan is remapped sideways; its glide follows that pan, not the
        // device's vertical axis. Every other gesture, such as a touch pan, keeps gliding on its own `wheel.scroll`.
        let remapped_alt = self.navigation.alt_wheel_sideways
            && wheel.mods.alt
            && !wheel.mods.cmd
            && !wheel.mods.ctrl
            && !wheel.mods.shift
            && wheel.scroll.x.is_finite()
            && wheel.scroll.y.is_finite()
            && wheel.scroll.x == 0.0
            && wheel.scroll.y != 0.0
            && !(self.navigation.touch_gestures && wheel.touch_pan != Vec2::ZERO && wheel.touch_pan.is_finite());
        let glide_delta = match action {
            Some(WheelAction::Pan(delta)) if remapped_alt => delta,
            _ => wheel.scroll,
        };
        if let Some(action) = action {
            let current = craft_behavior::canvas::zoom::device(view, pixels_per_point);
            let scheme = cx.env.get::<ZoomScheme>();
            // The factors from the view's zoom to the scheme's limits, so the zoom owed never passes one. A zoom that is
            // not finite and positive, or so far from a limit that a factor's log is not finite, has none: its notch
            // applies at once and clamps.
            let limits = (current.is_finite() && current > 0.0)
                .then(|| scheme.min(document.size()) / current..=scheme.max_device() / current)
                .filter(|limits| limits.start().ln().is_finite() && limits.end().ln().is_finite());
            match action {
                // The eased wheel hands a line's pan to the wheel service, which pays it out over the passes after.
                WheelAction::Pan(delta) if self.navigation.eased_wheel && wheel.unit == WheelUnit::Line => read.line_pan = delta,
                // The eased wheel zoom owes a notch's zoom, which `settle` pays over this pass and the ones after.
                WheelAction::Zoom(factor)
                    if self.navigation.eased_wheel_zoom && limits.is_some() && eases_zoom(wheel, motion.wheel.fine_gesture()) =>
                {
                    let at = wheel.at.unwrap_or_else(|| view.rect.center());
                    let frame_dt = f64::from(cx.core.ctx.input(|input| input.stable_dt));
                    if let Some(limits) = limits {
                        motion.wheel_zoom.feed(factor, at, now, frame_dt, limits);
                    }
                    read.zoomed = true;
                }
                // A pan moves by whole device pixels and keeps the part of a pixel for the next one.
                WheelAction::Pan(delta) => {
                    // Cancel the zoom still owed so it cannot clear the glide samples.
                    motion.wheel_zoom.stop_if(true);
                    let before = *view;
                    motion.pan_rest.pan(view, delta, pixels_per_point);
                    read.jumped |= *view != before;
                }
                // A Shift + wheel page is a pan along the screen's height (production's #12029): it neither zooms nor
                // halts the eased wheel, and the overscroll limit below holds it as it holds a wheel line or a Page key.
                // It ends the eased zoom still owed, whose payment would otherwise take the page's place.
                page @ WheelAction::Page(..) => {
                    motion.wheel_zoom.stop_if(true);
                    let at = wheel.at.unwrap_or_else(|| view.rect.center());
                    let scheme = cx.env.get::<ZoomScheme>();
                    read.jumped |= WheelNavigation::apply_in(view, page, at, document, pixels_per_point, &scheme, &self.navigation);
                }
                action => {
                    read.zoomed = true;
                    let action = match action {
                        WheelAction::Zoom(factor)
                            if wheel.zoom == 1.0
                                && wheel.touch_zoom == 1.0
                                && !wheel.pinch_zoom
                                && wheel.unit == WheelUnit::Line
                                && wheel.source != WheelSource::Trackpad
                                && !wheel.source.fingers() =>
                        {
                            // Apply the remaining notch together with the fine wheel factor about this event's anchor.
                            WheelAction::Zoom(motion.wheel_zoom.take_factor() * factor)
                        }
                        _ => {
                            // An independent zoom or ladder step drops the remaining notch.
                            motion.wheel_zoom.stop_if(true);
                            action
                        }
                    };
                    // The pointer the wheel came at: the canvas's own widget is not hovered where an app widget in
                    // its body covers it.
                    let at = wheel.at.unwrap_or_else(|| view.rect.center());
                    let (anchor, zoom) = (WheelNavigation::zoom_anchor_in(view, action, at, document, &self.navigation), view.zoom);
                    let scheme = cx.env.get::<ZoomScheme>();
                    read.jumped |= WheelNavigation::apply_in(view, action, at, document, pixels_per_point, &scheme, &self.navigation);
                    if view.zoom != zoom {
                        read.zoom_anchor = anchor.map(|at| ZoomAnchor { at, pinch_pan: Vec2::ZERO });
                    }
                }
            }
            // The classifier picks zoom when a touch-screen pinch also moves its contact centre.
            // Apply the translation after the zoom. A pure touch pan already moved the view above.
            if matches!(action, WheelAction::Zoom(_))
                && self.navigation.touch_gestures
                && wheel.touch_pan != Vec2::ZERO
                && wheel.touch_pan.is_finite()
            {
                pan(view, wheel.touch_pan);
                read.jumped = true;
                if let Some(anchor) = &mut read.zoom_anchor {
                    anchor.pinch_pan = wheel.touch_pan;
                }
            }
        }
        // A trackpad rotation turns the view about the pointer, a twist of touch fingers about their middle, which the
        // pan above has moved the document under. Off the document both turn about its nearest point, as a pinch zooms,
        // so the document does not swing out of the window.
        // Fingers that rest on a touch screen while the trackpad turns are not the ones turning.
        let fingers = wheel.touch_center.filter(|_| wheel.rotation == 0.0);
        if let Some(degrees) = motion.wheel.turn(&WheelInput::of(wheel, line, os), fingers.is_some(), &self.navigation, now) {
            let at = fingers.or(wheel.at).unwrap_or_else(|| view.rect.center());
            let anchor = motion.wheel.turn_anchor(view, at, fingers.is_some(), document, &self.navigation);
            turn_about(view, anchor, degrees);
            read.jumped = true;
            read.zoomed = true;
        }
        if read.jumped && !read.zoomed {
            self.limit_scroll(view);
        }
        motion.glide.read(wheel, glide_delta, now, !read.zoomed && self.navigation.touchpad_glide);
        read
    }

    /// One pass of the middle button's autoscroll over `view`: a middle press on the background starts it under
    /// [`MiddleButton::AutoScroll`] (away from the tool regions, and the press focuses the canvas); while it runs each
    /// pass scrolls toward the pointer (the other way under Invert Middle) and asks for the next pass; any input ends
    /// it, and the pass that ends it applies no step. A drag while the button is held scrolls the same way, and its
    /// release ends the run; a click leaves it running. `ended` is whether a wheel or a zoom reached the canvas this
    /// pass, or the canvas missed a frame. Returns whether the view moved, and whether a press that stopped the run is down (it and its
    /// release belong to the autoscroll, not to the tool).
    ///
    /// Every end signal is read in the pass that gets the input (a rerun pass of a frame reads no key and no press,
    /// and shares the frame's clock, so it steps zero): `keyed` for any key (`runtime/keys/input.rs`), the background
    /// press or the frame's press for a press, egui's window focus (winit `Focused`, the web's blur) and a pointer
    /// position of `None` (winit `CursorLeft`, egui `PointerGone`) for leaving the window.
    fn autoscroll(
        &self,
        cx: &mut Cx<'_, Self>,
        run: &mut MiddleAutoscroll,
        rest: &mut PanRest,
        view: &mut CanvasView,
        document: DocRect,
        ended: bool,
    ) -> (bool, bool) {
        let ctx = cx.core.ctx.clone();
        let input = crate::runtime::pointer::frame(&ctx);
        let (press, on_region) = self.pressed(cx);
        let phase = press.phase;
        let down = matches!(phase, PressPhase::Down { .. });
        let swallowing = run.swallowing();
        if swallowing && matches!(phase, PressPhase::Release { .. } | PressPhase::Cancel { .. }) {
            run.stop_swallowing();
        }
        let moved = 'pass: {
            if run.mark().is_some() {
                let keyed = crate::runtime::keys::keyed(&ctx);
                // The window's blur reaches the pass as its event (`PassPointer::focus_lost`) before egui's focus flag
                // follows it, and a pointer gone from the window as its event: either ends the run in that pass.
                let left = crate::runtime::pointer::with_pass_pointer(&ctx, |pointer| {
                    pointer.focus_lost || pointer.events.iter().any(|event| matches!(event, craft_behavior::PointerEvent::Gone))
                });
                let feel = self.navigation.middle_autoscroll;
                // The reader's run lives while the canvas holds the focus: a modal over it or another control taking
                // the keys ends it once the button is up.
                let canvas_left = feel == MiddleAutoscrollFeel::Reader && !run.held() && !cx.is_focused();
                let unfocused = left || !ctx.input(|i| i.focused) || canvas_left;
                let off = !self.middle_autoscrolls(false);
                if keyed || ended || down || input.press.is_some() || unfocused || input.pos.is_none() || off {
                    // Escape only stops the scroll; any other key also does its own job.
                    if keyed {
                        let _ = cx.intents().take(Intent::Cancel);
                    }
                    run.end();
                    if down {
                        run.swallow_press();
                    }
                    break 'pass false;
                }
                if phase.start().is_some_and(|start| start.button == PointerButton::Middle) {
                    match phase {
                        PressPhase::DragStart { .. } | PressPhase::Drag { .. } => run.drag(),
                        PressPhase::Release { .. } | PressPhase::Cancel { .. } => run.release(feel),
                        _ => {}
                    }
                }
            } else if self.middle_autoscrolls(on_region)
                && let PressPhase::Down { start, .. } = phase
                && start.button == PointerButton::Middle
            {
                run.press(start.origin);
                // The autoscroll lives while the canvas holds the focus, and the focus service moves focus on primary
                // presses only: the middle press that starts it takes the focus itself.
                cx.focus_own();
            }
            let Some(pointer) = input.pos.filter(|_| run.mark().is_some()) else { break 'pass false };
            let step = run.step(pointer, frame::clock(&ctx), self.navigation.middle_autoscroll);
            let step = if self.navigation.invert_middle { -step } else { step };
            crate::runtime::cursor::request(&ctx, run.cursor(Some(pointer)).into(), CursorPriority::Drag);
            frame::request_repaint(&ctx);
            // The scroll moves the view the other way from a pan by the same step; the rest is kept as a pan's.
            let pixels_per_point = cx.env.scale().0;
            let step = -rest.take(view, -step, pixels_per_point);
            let moved = Autoscroll::scroll_in(view, step, document).is_some();
            rest.left(view, pixels_per_point);
            moved
        };
        (moved, swallowing || run.swallowing())
    }

    /// Shows `rulers` along the top and left edges of the canvas, which the view lies inside (View > Rulers); none shows
    /// no strips. The canvas hands them its space and snap, and the body (guides) reads the guide a drag out of them
    /// places with [`ruler_guide`]. What they report comes back in [`CanvasOutput::rulers`].
    #[must_use]
    pub fn with_rulers(mut self, rulers: Option<Rulers<'a>>) -> Self {
        self.ruler_zero = rulers.as_ref().map_or(Point::ZERO, Rulers::zero);
        self.strips_shown = rulers.is_some();
        self.strips = rulers;
        self
    }

    /// Measures the document's axes in `x` and `y`, counted from the zero point of the [`Rulers`] given to
    /// [`with_rulers`](Self::with_rulers) (the document's origin without them). The rulers, the guides and the
    /// measures of the body read the units and the zero from the canvas's [`CanvasSpace`], so the app states the zero
    /// once. A canvas that publishes none measures in pixels from the document's origin. Whether the strips show, and
    /// so where the view lies, is [`with_rulers`](Self::with_rulers).
    #[must_use]
    pub fn rulers(mut self, x: RulerText, y: RulerText) -> Self {
        self.rulers = Some(CanvasRulers::new(x, y, Point::ZERO));
        self
    }

    /// The space the body and the tool see in this pass; `caps_lock` is whether Caps Lock is on in it.
    fn space(&self, id: egui::Id, pixels_per_point: f32, background: BackgroundPress, caps_lock: bool, scheme: ZoomScheme) -> Option<CanvasSpace> {
        let (shown, target, easing, ease_token, keys, wheel, zoom_anchor) = match self.settled {
            Some(settled) => (settled.shown, settled.target, settled.easing, settled.ease_token, settled.keys, settled.wheel, settled.zoom_anchor),
            None => (self.given?, self.given?, false, None, BodyKeys::default(), None, None),
        };
        let mut space = CanvasSpace::new(target, pixels_per_point)
            .with_follows_pointer(self.follows_pointer)
            .with_zoom_anchor(zoom_anchor.map(|anchor| anchor.at))
            .with_pinch_pan(zoom_anchor.map_or(Vec2::ZERO, |anchor| anchor.pinch_pan));
        space.set_view(target);
        if easing {
            space.ease_through(shown, ease_token);
        }
        let space = space
            .with_keys(keys)
            .with_rotation_reset(self.settled.is_some_and(|settled| settled.rotation_reset))
            .with_document_bounds(self.document_bounds())
            .with_covered(self.document.map(|target| target.covered).unwrap_or_default())
            .with_rulers(self.rulers.map(|rulers| CanvasRulers::new(rulers.x, rulers.y, self.ruler_zero)))
            .with_pasteboard(self.pasteboard)
            .with_background(background)
            .with_precise(self.precise_cursors != caps_lock)
            .with_whole_pixel_smart_lines(self.whole_pixel_smart_lines)
            .with_zoom_scheme(scheme)
            .with_wheel(wheel)
            .with_wheel_token(self.settled.and_then(|settled| settled.wheel_token))
            .with_canvas(id);
        Some(match self.picture {
            Some(slot) => space.with_picture(slot),
            None => space,
        })
    }

    /// The snap of this pass: the app's with the tolerance of the view on screen and the OS the pass runs on.
    fn snapped(&self, os: craft_keymap::Platform) -> Option<Snap> {
        let view = self.settled.map(|settled| settled.shown).or(self.given)?;
        self.snap.clone().map(|snap| snap.at(&view, os))
    }

    /// Pans a captured middle press or one that began over content. The second value reports a held pan of either.
    fn middle_pan(&self, cx: &mut Cx<'_, Self>, press: &PressState, on_region: bool, motion: &mut ViewMotion) -> (Option<Vec2>, bool) {
        let middle = press.phase.start().is_some_and(|start| start.button == PointerButton::Middle);
        let captured = middle && self.middle_pans(on_region);
        let held_pan = captured && press.phase.is_drag();
        let previous = motion.middle_drag.take();
        let (delta, held_content) = if !middle {
            self.middle_drag_over_content(cx, motion)
        } else {
            motion.middle_content = None;
            let map = cx.response.ctx.layer_transform_to_global(cx.response.layer_id);
            let delta = match press.phase {
                PressPhase::DragStart { start, pos, .. } if captured => {
                    motion.middle_drag = Some((start.time, map.map_or(pos, |map| map * pos)));
                    pos - start.origin
                }
                PressPhase::Drag { start, pos, delta, .. } if captured => {
                    motion.middle_drag = Some((start.time, map.map_or(pos, |map| map * pos)));
                    delta
                }
                // The release can share a pass with the last move or with later moves after the drag ended.
                PressPhase::Release { start, pos, .. } if captured => previous
                    .filter(|(time, _)| *time == start.time)
                    .map_or(Vec2::ZERO, |(_, last)| pos - map.map_or(last, |map| map.inverse() * last)),
                _ => Vec2::ZERO,
            };
            (delta, false)
        };
        if self.navigation.grabbing_hand {
            // Bridge the release pass until the tool host can show its cursor again.
            let released_here = matches!(press.phase, PressPhase::Release { .. }) && cx.parts_hover_pos().is_some();
            if held_content || (captured && (press.phase.button_down() || released_here)) {
                cx.cursor(PaintedCursor::Grabbing, CursorPriority::Drag);
            }
        } else if held_pan || held_content {
            cx.cursor(CursorIcon::Grabbing, CursorPriority::Drag);
        }
        let sign = if self.navigation.invert_middle { -1.0 } else { 1.0 };
        ((delta != Vec2::ZERO || held_pan).then_some(delta * sign), held_pan || held_content)
    }

    /// A middle press over content may not reach the background arena. The innermost canvas at the press
    /// origin can own the fallback, but not a bar or a control that actually holds the middle press.
    fn middle_drag_over_content(&self, cx: &Cx<'_, Self>, motion: &mut ViewMotion) -> (Vec2, bool) {
        let ctx = &cx.response.ctx;
        let input = crate::runtime::pointer::frame(ctx);
        if self.view.is_none() || !self.middle_pans(false) || measure::active(ctx) {
            motion.middle_content = None;
            return (Vec2::ZERO, false);
        }
        let start = input.press.filter(|start| start.button == PointerButton::Middle);
        if motion.middle_content.is_none() && start.is_none() {
            return (Vec2::ZERO, false);
        }
        let (release, focus_lost) = crate::runtime::pointer::with_pass_pointer(ctx, |pointer| {
            let release = pointer.events.iter().find_map(|event| match *event {
                PointerEvent::Released { button: PointerButton::Middle, pos, .. } => Some(pos),
                _ => None,
            });
            (release, pointer.focus_lost)
        });
        if focus_lost {
            motion.middle_content = None;
            return (Vec2::ZERO, false);
        }
        let released = release.and_then(|at| motion.middle_content.take()?.last_drag_pos.map(|last| at - last)).unwrap_or_default();
        let scale = ctx.layer_transform_to_global(cx.response.layer_id).map_or(1.0, |map| map.scaling);
        if !input.buttons.contains(Buttons::MIDDLE) {
            motion.middle_content = None;
            return (released / scale, false);
        }
        if let Some(start) = start {
            let hits = crate::runtime::pointer::shapes_at(ctx, start.origin);
            let on_bar = hits.iter().any(|(_, part)| part.is_some_and(scrollbars::is_bar_part));
            let top = ctx.layer_id_at(start.origin);
            let owner = with_session(ctx, middle_canvases_key(ctx), |canvases: &mut MiddleCanvases| {
                canvases
                    .last
                    .iter()
                    .rev()
                    .find(|canvas| {
                        hits.iter().any(|(owner, _)| *owner == canvas.id)
                            || (canvas.screen.contains(start.origin) && top.is_some_and(|layer| canvas.transformed_children.contains(&layer.id)))
                    })
                    .map(|canvas| canvas.id)
            });
            motion.middle_content = (!on_bar && owner == Some(cx.core.id)).then(|| MiddleContent {
                origin: start.origin,
                last_drag_pos: None,
                hit_owners: hits.into_iter().map(|(id, _)| id).collect(),
            });
        }
        let Some(content) = motion.middle_content.as_mut() else {
            return (released / scale, false);
        };
        let Some(at) = input.pos else {
            return (released / scale, content.last_drag_pos.is_some());
        };
        // A part holding this button owns it even when it doesn't belong to the canvas background.
        if content.last_drag_pos.is_none() && content.hit_owners.iter().any(|id| crate::runtime::pointer::pressed_part(ctx, *id).is_some()) {
            motion.middle_content = None;
            return (released / scale, false);
        }
        let delta = if content.last_drag_pos.is_some() {
            content.last_drag_pos = Some(at);
            input.delta
        } else if at.distance(content.origin) >= input.slop {
            content.last_drag_pos = Some(at);
            at - content.origin
        } else {
            Vec2::ZERO
        };
        // A pan that began holds the view until the release, also in a pass in which the pointer rests.
        ((released + delta) / scale, content.last_drag_pos.is_some())
    }

    /// The press on the background part, or on the tool region that holds it, and whether a tool region holds it.
    fn pressed(&self, cx: &Cx<'_, Self>) -> (PressState, bool) {
        let region = (0..self.tool_regions.len() as u64)
            .filter_map(|i| cx.part_if_declared(TOOL_REGION.at(i)))
            .map(|result| result.press)
            .find(|press| !matches!(press.phase, PressPhase::Idle));
        match region {
            Some(press) => (press, true),
            None => (cx.part(BACKGROUND).press, false),
        }
    }

    /// Whether a middle drag of a press on the background, or on a tool region when `on_region`, pans the view of a
    /// canvas with a view: under [`MiddleButton::AutoScroll`] a press away from the tool regions belongs to the
    /// autoscroll instead, and under [`MiddlePress::Tool`] every middle press is the tool's. Only `settle` asks, which
    /// runs for a canvas with a view only, so a canvas without one never pans and never starts an autoscroll.
    fn middle_pans(&self, on_region: bool) -> bool {
        self.navigation.middle_press == MiddlePress::Canvas && (on_region || self.navigation.middle_button != MiddleButton::AutoScroll)
    }

    /// Whether a middle press on the background, or on a tool region when `on_region`, starts the autoscroll: under
    /// [`MiddleButton::AutoScroll`], away from the tool regions, while the middle button is the canvas's.
    fn middle_autoscrolls(&self, on_region: bool) -> bool {
        self.navigation.middle_press == MiddlePress::Canvas && !on_region && self.navigation.middle_button == MiddleButton::AutoScroll
    }

    /// The tool press on the background part or on the tool region that holds it.
    /// On a canvas with a view a middle press pans the view ([`middle_pans`](Self::middle_pans)),
    /// or belongs to the autoscroll, and is never a tool press. On a canvas without a view there is nothing to pan:
    /// a middle press is a tool press, and so it is under [`MiddlePress::Tool`].
    fn background_press(&self, cx: &Cx<'_, Self>) -> PressState {
        let (press, _) = self.pressed(cx);
        let middle = self.view.is_some()
            && self.navigation.middle_press == MiddlePress::Canvas
            && press.phase.start().is_some_and(|start| start.button == PointerButton::Middle);
        if middle { PressState::IDLE } else { press }
    }

    /// The tool host's input of this pass: settled in `update`, so the body and `finish` read the same.
    /// The smart kinds of the snap lines the body's canvas controls snapped to in this pass, over the body, while the
    /// canvas's snap shows smart guides: the one drawing of a control's snapped lines, as the tool host draws a tool's.
    fn paint_snapped(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let lines = space::take_snapped(&cx.response.ctx, cx.response.id);
        if lines.is_empty() {
            return;
        }
        let pass = self.tool_pass(cx);
        let (Some(space), Some(snap)) = (pass.space, pass.snap) else { return };
        if !snap.options().smart_guides {
            return;
        }
        let visible = space.view.visible();
        let smart: Vec<SmartLine> = lines.iter().filter(|line| line.kind.is_smart()).map(|line| SmartLine::of(line, visible)).collect();
        if !smart.is_empty() {
            ui.child("snapped", cx.content_rect, SmartGuides::new(&smart, &[]).on_canvas(space));
        }
    }

    fn tool_pass(&self, cx: &Cx<'_, Self>) -> ToolPass {
        // A press that stopped an autoscroll is the autoscroll's until its release.
        let press = if self.settled.is_some_and(|settled| settled.swallowing) { PressState::IDLE } else { self.background_press(cx) };
        let caps_lock = lock_keys::caps_lock(&cx.response.ctx);
        let scheme = cx.env.get::<ZoomScheme>();
        let space = self
            .space(cx.response.id, cx.env.scale().0, BackgroundPress::of(&press, self.context_key), caps_lock, scheme)
            .map(|space| space.with_space_held(tool_host::space_held(&cx.response.ctx)));
        ToolPass {
            id: cx.response.id,
            rect: cx.response.rect,
            press,
            space,
            view: self.settled.map(|settled| settled.target).filter(|target| Some(*target) != self.given),
            snap: self.snapped(cx.env.shell().os),
            scroll_bounds: self.scroll_bounds(cx),
            navigation: self.navigation,
            wheel: self.tool_wheel,
            editor_input: self.editor_input.clone(),
            placed_inputs: self.placed_inputs.clone(),
            editor: cx.editor_handle(),
            pasted: self.pasted.clone(),
            momentary_keys: self.effective_momentary_keys(cx),
        }
    }

    /// This canvas's [`MomentaryKeys`]: its own, else the one it inherits from outside.
    fn effective_momentary_keys(&self, cx: &Cx<'_, Self>) -> MomentaryKeys {
        self.momentary_keys.unwrap_or_else(|| cx.env.get::<MomentaryKeys>())
    }

    /// Shows the body zoomed and moved by `transform`, so controls and members keep canvas-space geometry.
    #[must_use]
    pub fn transform(mut self, transform: CanvasTransform) -> Self {
        self.props = self.props.transform(transform);
        self
    }

    /// Takes the keyboard for a key [`focus_on_show`](Self::focus_on_show) shows for the first time, once no popup or
    /// modal layer the canvas is not drawn in takes the keys. A text field or shortcut recorder that holds the focus
    /// then keeps it. A measuring run decides nothing.
    fn focus_on_show_step(&self, cx: &mut Cx<'_, Self>) {
        let Some(key) = self.shown else { return };
        let ctx = cx.core.ctx.clone();
        if measure::active(&ctx) {
            return;
        }
        let slot = global("craft-ui canvas focus on show", cx.core.id);
        let mut held = with_session(&ctx, slot, |held: &mut ShownFocus| *held);
        if held.key != Some(key) {
            held = ShownFocus { key: Some(key), owed: true };
        }
        // Read only while owed, so a settled canvas does not rerun for every layer that opens
        let covered = || overlay::any_open(&ctx, OpenFilter::Keys) && !overlay::drawing_top_modal(&ctx);
        if held.owed && !covered() {
            held.owed = false;
            if !focus::focused_rec(&ctx).is_some_and(|rec| focus::takes_letters(&rec.stop.keys)) {
                cx.request_focus(FocusRequest::Take);
            }
        }
        with_session(&ctx, slot, |slot: &mut ShownFocus| *slot = held);
    }
}

/// What a canvas reports: its response and the press the tool got.
#[derive(Debug)]
#[non_exhaustive]
pub struct CanvasOutput {
    /// True when this pass's wheel, pinch or zoom command zoomed.
    pub zoomed: bool,
    /// The canvas's response.
    pub response: Response,
    /// The press on the background part: a press no canvas control claimed. On a canvas with a view a middle-button
    /// press pans the view and is never a tool press, so this is idle while one runs; on a canvas without a view it
    /// is reported as any other press.
    pub press: PressState,
    /// The view on screen and the interface scale: the identity view of the content rect for a canvas without a view.
    /// `None` in a run that settled no view (a measuring run).
    pub space: Option<CanvasSpace>,
    /// The canvas's view of this pass, when it differs from the view the app gave: this pass's rect, the first fit,
    /// the wheel, a middle-button pan, the view commands and the Overscroll clamp. A zoom that eases reports its
    /// target; the canvas shows the way there itself. [`ToolHost::run`] carries it in [`ToolHostResponse::view`]
    /// when no tool set a view, so an app with a tool host copies that one view.
    pub view: Option<CanvasView>,
    /// The multi-finger tap this pass ended, from the pointer pass; `None` when there was none.
    pub multi_tap: Option<MultiTap>,
    /// True while a middle-button autoscroll or a held middle pan runs this pass.
    pub auto_scrolling: bool,
    /// The mark of a running middle-button autoscroll, for captures.
    pub autoscroll: Option<Pos2>,
    /// What the rulers given to [`Canvas::with_rulers`] reported in this pass.
    pub rulers: Option<RulersOutput>,
    /// True when the user moved the view this pass (wheel, pinch, middle or hand pan, a view command, the overscroll
    /// settle of those); false for queued requests and the first-show fit.
    pub navigated: bool,
}

impl CanvasOutput {
    /// Where a primary press on the background was released without a drag. A tool that creates geometry opens its
    /// command form at this point.
    pub fn click_at(&self) -> Option<Pos2> {
        match self.press.phase {
            PressPhase::Release { start, pos, click: true, .. } if start.button == PointerButton::Primary => Some(pos),
            _ => None,
        }
    }
}

/// What the tool host of a canvas runs on in one pass: the canvas's id and rect, the press its background part got,
/// its space, view, snapping and navigation. The canvas settles these before its body runs and publishes them to the
/// body ([`tool_pass`]), so the body runs the host after its canvas controls (whose parts take a press first) and
/// before its picture, and the picture shows what this pass's press and moves did. A measuring run publishes none:
/// the host never runs in one.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToolPass {
    /// The canvas's id, which keys the host's state.
    pub id: egui::Id,
    /// The canvas's rect.
    pub rect: Rect,
    /// The press on the background part, as [`CanvasOutput::press`].
    pub press: PressState,
    /// The view on screen and the interface scale, as [`CanvasOutput::space`]. The host hands it to the tool.
    pub space: Option<CanvasSpace>,
    /// The canvas's view of this pass, when it differs from the view the app gave, as [`CanvasOutput::view`].
    pub view: Option<CanvasView>,
    pub(crate) snap: Option<Snap>,
    pub(crate) scroll_bounds: Option<ViewTarget>,
    /// The wheel share of a canvas without a view, which the host offers its tool ([`CanvasTool::wheel`]).
    pub(crate) wheel: Option<Wheel>,
    pub(crate) navigation: NavigationOptions,
    /// The editor part's inputs of this pass, in the order they arrived; the body applies them to its own document.
    pub editor_input: Arc<[EditorInput]>,
    /// Same inputs with their event order keys, used by [`ToolPass::editor_steps`].
    placed_inputs: Arc<[((usize, u8), EditorInput)]>,
    /// The editor part of this pass, through which the body reports its editor state; `None` without an editor.
    pub editor: Option<EditorHandle>,
    /// The text of the paste the editor part takes this pass (its [`EditorInput::Edit`] of
    /// [`EditCommand::Paste`](craft_behavior::EditCommand::Paste)), as the platform's paste event carried it: Ctrl+V's,
    /// or the one a Paste command asks the platform for. The framework takes that event out of egui's input, and the
    /// platform's read can succeed where the installed clipboard can't be opened. `None` in a pass without one.
    pub pasted: Option<Arc<str>>,
    /// The canvas's own [`MomentaryKeys`]: its [`Canvas::momentary_keys`] or else the one it inherits. It is not
    /// published to the body's env, so it never reaches a canvas nested in the body.
    pub(crate) momentary_keys: MomentaryKeys,
}

impl ToolPass {
    /// The editor part's inputs of this pass and the app-scope commands that keys fired in the same pass, as one
    /// stream in the order their events arrived (`EditorStep::Input` and `EditorStep::Command`).
    ///
    /// A command a key fired comes between the inputs typed before and after its chord, so a shortcut that closes
    /// the window or switches the active document stops later same-frame typing from reaching the editor. Key-fired
    /// app commands taken here are marked delivered and omitted from the next `FrameOutput::fired`; `QuitCommand`,
    /// `ToolWindowCommand` and non-key commands remain in `FrameOutput::fired` and never appear in this stream. Because this drains all matching key-fired app commands into
    /// the returned vector, a caller that stops iterating early must either handle or accept dropping any later
    /// `EditorStep::Command` items in the stream.
    ///
    /// When the editor part does not hold focus this pass, no app commands are taken and only the pass's inputs are
    /// returned.
    pub fn editor_steps(&self, ctx: &Context) -> Vec<EditorStep<CommandRef>> {
        let commands = if self.editor.as_ref().is_some_and(EditorHandle::focused) { take_key_fired(ctx) } else { Vec::new() };
        EditorStep::interleave(self.placed_inputs.iter().cloned(), commands.into_iter().map(|fired| (fired.command.clone(), fired)))
    }

    /// Notes the input-method receipt between the stamps `before` and `after` for the canvas's editor part; true when the
    /// stamps prove the engine applied it.
    /// A canvas without an editor part notes nothing and proves nothing.
    pub fn ime_receipt(&self, ctx: &Context, before: ImeStamp, after: ImeStamp) -> bool {
        self.editor.as_ref().is_some_and(|editor| editor.ime_receipt(ctx, before, after))
    }

    /// Notes an input-method application change (an edit the app made, not the input method) for the canvas's editor
    /// part. A canvas without an editor part notes nothing.
    pub fn ime_application_change(&self, ctx: &Context) {
        if let Some(editor) = &self.editor {
            editor.ime_application_change(ctx);
        }
    }

    /// Asks for the OS composition to be interrupted this pass because the body refused an input method's edit, as
    /// [`EditorHandle::ime_interrupt`]: a commit the body applied after the refusal keeps its `InputMethod` cause. A
    /// canvas without an editor part asks nothing.
    pub fn ime_interrupt(&self, ctx: &Context) {
        if let Some(editor) = &self.editor {
            editor.ime_interrupt(ctx);
        }
    }

    /// `view` as the canvas keeps it: inside the document's scroll bounds with Overscroll off. The tool host passes a
    /// tool's view through it. An actual pan resumes ordinary bounds rather than retaining a corner jump.
    pub(crate) fn clamped(&self, view: CanvasView, panned: bool) -> CanvasView {
        if panned { clamped_scroll_bounds(view, self.scroll_bounds, &self.navigation) } else { clamped(view, self.scroll_bounds, &self.navigation) }
    }

    /// Hides the pointer for this pass while it is over the canvas, over every other request, links and the tool's
    /// cursor included (`CursorPriority::Hidden`): a body that hides a still pointer (a full-screen presentation) asks
    /// in each pass the pointer should stay hidden, and stops asking when it moves. A measuring run publishes no pass,
    /// so only the real run asks.
    pub fn hide_pointer(&self, ui: &egui::Ui) {
        if crate::runtime::pointer::hover_point_in(ui.ctx(), self.rect).is_some() {
            let hidden = craft_behavior::Cursor::Painted(craft_behavior::PaintedCursor::Hidden);
            crate::runtime::cursor::request(ui.ctx(), hidden, CursorPriority::Hidden);
        }
    }
}

impl Outcome for CanvasOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for Canvas<'_> {
    const ROLE: Role = Role::CANVAS;
    const KEYS: KeyUse = KeyUse::CANVAS.with_moves();
    type Style = CanvasStyle;
    type Output = CanvasOutput;

    fn style(cx: &StyleCx<'_>, _: CanvasStyleKey) -> CanvasStyle {
        let surface = SurfaceLook::new(Stateful::new(cx.color(cx.tokens.color.surface.canvas))).kind(SurfaceKind::Canvas);
        // The rulers' own layout says where the view lies inside them. The autoscroll mark takes the overlay handle
        // colours, not the window fill and text ink: the canvas has no window fill, and the overlay pair is the one
        // that reads on any page.
        let overlay = &cx.tokens.color.overlay;
        CanvasStyle {
            surface: Some(surface),
            rulers: Rulers::content_rect(cx, Rect::ZERO).min.to_vec2(),
            mark: Some((cx.color(overlay.handle_fill), cx.color(overlay.stroke))),
            fit_margin: cx.tokens.space.inset.fit,
            ..CanvasStyle::default()
        }
    }

    /// With an editor part the canvas keeps an editor's keys: typed text, the arrows as moves and Delete reach the part
    /// as editor input, where the canvas's own keys would leave the text unrouted and make the arrows the tool's
    /// nudges. It still marks its window as showing a document.
    fn keys(&self) -> KeyUse {
        let keys = match self.editor {
            Some(_) => {
                let keys = KeyUse::of(Input::Editor).with_chrome_key(true).with_moves().with_inactive(self.inactive_edits);
                let keys = if self.keeps_tab { keys.with_keep(KeepKeys::Tab) } else { keys };
                if self.editor_command_keys { keys.with_command_keys() } else { keys }
            }
            None => {
                let keys = Self::KEYS.with_nudge_mods(NudgeMods::STEPS.union(self.body_nudges));
                if self.keeps_tab { keys.with_keep(KeepKeys::Tab) } else { keys }
            }
        };
        keys.with_claims(self.key_claims)
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::TAKE_FOCUS | Sense::WHEEL
    }

    fn wheel_notch(&self) -> WheelNotch {
        WheelNotch::Points(self.navigation.wheel_line)
    }

    /// The rulers' strips lie outside the view the body is clipped to.
    fn padding(&self, _rect: Rect, style: &CanvasStyle) -> craft_behavior::Insets {
        if self.strips_shown { craft_behavior::Insets::new(style.rulers.x, 0.0, style.rulers.y, 0.0) } else { style.metrics().padding }
    }

    /// Reserves the slot the picture paints into, under every canvas control of the body (`CanvasSpace::paint_picture`),
    /// then the slot of the controls on the `CanvasLayer::UnderControls` layer, and shows the rulers over the canvas's rect.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(ground) = self.ground {
            ui.draw().data_fill(&crate::primitives::PaintShape::Rect(cx.content_rect, egui::CornerRadius::ZERO), ground);
        }
        self.picture = Some(ui.reserve_slot(cx.content_rect));
        self.underlay = Some(ui.reserve_slot(cx.content_rect));
        if let Some(rulers) = self.strips.take() {
            let strips = self.padding(cx.rect, cx.style);
            let pass = self.tool_pass(cx);
            self.ruler_output = Some(ui.child(RULERS, cx.rect, rulers.on_canvas(pass.space, pass.snap, strips)));
        }
    }

    /// The mark of a running middle-button autoscroll, over the body's picture and controls, clipped to the canvas.
    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        // Only a run that painted the canvas says what the body no longer shows.
        if self.picture.is_some() {
            drawn_surround::end_body(&cx.response.ctx, cx.response.id);
        }
        self.paint_snapped(ui, cx);
        let (Some(at), Some((fill, ink))) = (self.settled.and_then(|settled| settled.mark), cx.style.mark) else { return };
        ui.clipped(cx.content_rect, |ui| navigate::paint_mark(&ui.draw(), at, fill, ink));
    }

    /// The view of this pass, kept for the body and `finish`: the settled view with a view binding, else the identity
    /// view of the content rect.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // The body hands its controls' snap lines to this pass afresh.
        let _ = space::take_snapped(&cx.response.ctx, cx.response.id);
        let ctx = &cx.response.ctx;
        let screen = ctx.layer_transform_to_global(cx.response.layer_id).map_or(cx.visible, |map| map * cx.visible);
        remember_middle_canvas(ctx, cx.core.id, screen);
        // Taken once: `Cx::placed_editor_inputs` empties the pass's inputs, and the body reads them from the `ToolPass`.
        let placed: Vec<((usize, u8), EditorInput)> = cx.placed_editor_inputs().collect();
        self.editor_input = placed.iter().map(|(_, input)| input.clone()).collect::<Vec<_>>().into();
        self.placed_inputs = placed.into();
        self.pasted = match cx.clipboard().paste() {
            crate::runtime::pending::Pending::Ready(content) => content.text.clone(),
            _ => None,
        };
        // Left untaken: the canvas's generic context request is recorded as for a secondary click.
        self.context_key = cx.intents().untaken(&Intent::ContextMenu);
        // The canvas is no value component: it reads and writes its view's binding itself, as a container does.
        self.given = self.view.as_mut().and_then(|view| view.reborrow().read(cx)).and_then(|held| held.same().copied());
        self.settled = if self.view.is_some() {
            // A view never shown has no rect: the canvas fits it in the first pass it has area and a document.
            let given = self.given.unwrap_or_else(|| CanvasView::new(Rect::NOTHING, Point::ZERO, 1.0));
            // A wheel turned with Shift, Ctrl or Cmd held is the tool's while it claims it (a brush's size and
            // hardness); every other share moves the view.
            let wheel = cx.take_wheel();
            let tool_takes = wheel.as_ref().is_some_and(|wheel| {
                !wheel.claimed && (wheel.mods.shift || wheel.mods.ctrl || wheel.mods.cmd) && ToolHost::takes_modified_wheel(&cx.core.ctx, cx.core.id)
            });
            let (tool_wheel, view_wheel) = if tool_takes { (wheel, None) } else { (None, wheel) };
            self.tool_wheel = tool_wheel;
            let settled = self.settle(cx, given, view_wheel);
            if Some(settled.target) != self.given
                && let Some(view) = self.view.as_mut()
            {
                let event = EditEvent::set(Mixed::Same(given), settled.target, cx.label_arc(), None);
                let _ = view.reborrow().write(cx, &event);
            }
            Some(settled)
        } else {
            // Without a view the document units are the canvas's screen points: the identity view of this pass's
            // content rect, which `space` publishes with the picture slot. It is no view request (`tool_pass` reports
            // a settled view only).
            let rect = cx.content_rect;
            self.given = Some(CanvasView::new(rect, Point::new(f64::from(rect.center().x), f64::from(rect.center().y)), 1.0));
            self.view_commands(cx, None);
            // With a view `settle` takes the wheel; without one it is the tool's, taken once here as `editor_input` is.
            self.tool_wheel = cx.take_wheel();
            None
        };
        self.focus_on_show_step(cx);
    }

    /// The canvas's [`CanvasSpace`] and [`ToolPass`] for its body; a canvas without a view publishes the identity space
    /// of its content rect, which hides an outer canvas's space.
    fn content_env(&self, cx: &Cx<'_, Self>, values: &mut crate::runtime::env::AppValues) {
        let pass = self.tool_pass(cx);
        space::publish(values, pass.space);
        crate::contract::publish_canvas_underlay(values, self.underlay);
        snap::publish(values, pass.snap.clone());
        space::publish_ruler_guide(values, self.ruler_output.as_ref().and_then(|output| output.guide));
        tool_host::publish(values, (!measure::active(&cx.response.ctx)).then_some(pass));
    }

    /// The background part the active tool gets. It sits in the canvas root's space, the parent layer's. A press on it
    /// focuses the canvas, so the keys the tool reads reach it. It has a context menu, so the press machine tells a
    /// secondary click from a secondary drag on it as it does for the primary button.
    ///
    /// The tool's regions are parts of the same kind, `over` the body, so they rank above every canvas control.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let sense = Sense::CLICK | Sense::CONTEXT_CLICK | Sense::DRAG | Sense::TAKE_FOCUS;
        cx.part(BACKGROUND, rect).priority(HitPriority::new(HitLevel::Background, 0)).sense(sense).pointer_only(TOOL_PATH);
        // The editor part's widget is the canvas's focus holder, so the press that focuses the canvas focuses it.
        if let Some(purpose) = self.editor {
            cx.editor(EDITOR, rect, purpose);
        }
        if self.tool_regions.is_empty() {
            return;
        }
        // `parts` runs before `update` settles this pass's view: the regions map through the view given. Without a view
        // the regions' points are screen points, as the identity space `update` publishes has them.
        let view = match self.view.as_mut() {
            Some(view) => match view.reborrow().get().and_then(|held| held.same().copied()) {
                Some(view) => Some(view),
                None => return,
            },
            None => None,
        };
        if !view.map_or(rect, |view| view.rect).is_positive() {
            return;
        }
        let to_screen = |p: Point| view.map_or_else(|| Pos2::new(p.x as f32, p.y as f32), |view| view.to_screen(p));
        for (i, region) in self.tool_regions.iter().enumerate() {
            let points: Vec<Pos2> = region.points.iter().map(|&p| to_screen(p)).collect();
            if points.len() < 3 {
                continue;
            }
            let part = cx
                .part(TOOL_REGION.at(i as u64), HitShape::Polygon(points))
                .priority(HitPriority::new(HitLevel::Background, 0))
                .sense(sense)
                .pointer_only(TOOL_PATH)
                .over();
            if let Some(mods) = region.primary_modifiers {
                part.primary_modifiers(mods);
            }
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> CanvasOutput {
        if !measure::active(&cx.response.ctx) && !tool_host::ran_in_pass(&cx.response.ctx, cx.core.id) {
            commands::follow_held::<MomentaryCommands>(&cx.response.ctx, cx.core.id, cx.env.command_chain(), None);
            if self.effective_momentary_keys(&cx) == MomentaryKeys::PassedOn {
                for command in MomentaryCommands::ALL {
                    let state = CommandState::new().enabled(false);
                    commands::publish_around(&cx.response.ctx, cx.core.id, cx.env.command_chain(), &command.into(), state);
                }
            }
        }
        let children = crate::runtime::pointer::transformed_sublayers(&cx.response.ctx, cx.response.layer_id);
        remember_middle_canvas_children(&cx.response.ctx, cx.core.id, children);
        let pass = self.tool_pass(&cx);
        let multi_tap = cx.take_multi_tap();
        let autoscroll = self.settled.and_then(|settled| settled.mark);
        let auto_scrolling = self.settled.is_some_and(|settled| settled.auto_scrolling);
        CanvasOutput {
            zoomed: self.settled.is_some_and(|settled| settled.zoomed),
            response: cx.response.clone(),
            press: pass.press,
            space: pass.space,
            view: pass.view,
            multi_tap,
            auto_scrolling,
            autoscroll,
            rulers: self.ruler_output,
            navigated: self.settled.is_some_and(|settled| settled.navigated),
        }
    }
}

/// Canvas registration follows container order: outer canvases before nested ones. The pointer's hit record
/// is from the last pass, so its matching canvas list must be from that same pass.
#[derive(Clone, Default)]
struct MiddleCanvases {
    pass: Option<u64>,
    last: Vec<MiddleCanvas>,
    current: Vec<MiddleCanvas>,
}

#[derive(Clone)]
struct MiddleCanvas {
    id: egui::Id,
    screen: Rect,
    /// The ids of the transformed layers under the canvas (`pointer::transformed_sublayers`).
    transformed_children: Vec<egui::Id>,
}

fn middle_canvases_key(ctx: &Context) -> egui::Id {
    global("craft-ui middle content canvases", ctx.viewport_id())
}

fn remember_middle_canvas(ctx: &Context, id: egui::Id, screen: Rect) {
    if measure::active(ctx) {
        return;
    }
    let Some(pass) = frame::running(ctx) else { return };
    with_session(ctx, middle_canvases_key(ctx), |canvases: &mut MiddleCanvases| {
        if canvases.pass != Some(pass.pass_nr) {
            canvases.last = std::mem::take(&mut canvases.current);
            canvases.pass = Some(pass.pass_nr);
        }
        canvases.current.push(MiddleCanvas { id, screen, transformed_children: Vec::new() });
    });
}

/// A node graph's transformed body sits on its own egui layer and hides the canvas's background hit.
/// Remember child layers at the end of the canvas, while egui still has this pass's sublayer hierarchy.
/// An untransformed child (for example a popup) is not canvas content.
fn remember_middle_canvas_children(ctx: &Context, id: egui::Id, children: Vec<egui::Id>) {
    if measure::active(ctx) {
        return;
    }
    with_session(ctx, middle_canvases_key(ctx), |canvases: &mut MiddleCanvases| {
        if let Some(canvas) = canvases.current.iter_mut().rev().find(|canvas| canvas.id == id) {
            canvas.transformed_children = children;
        }
    });
}

impl Container for Canvas<'_> {}

/// `view` inside the document's scroll bounds, keeping explicit Ctrl/Cmd corner placements across idle passes.
fn clamped(view: CanvasView, bounds: Option<ViewTarget>, navigation: &NavigationOptions) -> CanvasView {
    let next = clamped_scroll_bounds(view, bounds, navigation);
    // The normal clamp must not undo a deliberate corner jump in its release or next idle pass.
    if next != view && bounds.is_some_and(|target| PageKey::at_limit(&view, target.bounds())) { view } else { next }
}

/// The ordinary scroll clamp, including main's uncovered-chrome bounds and image/standard policy.
fn clamped_scroll_bounds(mut view: CanvasView, bounds: Option<ViewTarget>, navigation: &NavigationOptions) -> CanvasView {
    if let Some(target) = bounds
        && !target.is_unbounded()
        && !navigation.overscroll
        && view.rect.width() > 0.0
        && view.rect.height() > 0.0
    {
        tools::in_uncovered(&mut view, target.covered, |view| {
            let document = target.bounds();
            if target.scroll == ScrollBounds::Image {
                CanvasScrollbars::clamp_image(view, document);
            } else {
                let margin = target.scroll_margin((f64::from(view.rect.width()), f64::from(view.rect.height())));
                CanvasScrollbars::clamp_with_margin(view, document, margin, false);
            }
        });
    }
    view
}

/// Pays this pass's part of what the eased wheel zoom's notches owe (`NavigationOptions::eased_wheel_zoom`) on `view`
/// under `navigation`: whether it zoomed, whether the view moved and the point the zoom kept still. The caller asks for
/// the next pass while more is owed.
fn pay_wheel_zoom(
    motion: &mut ViewMotion,
    view: &mut CanvasView,
    document: DocRect,
    pixels_per_point: f32,
    scheme: &ZoomScheme,
    navigation: &NavigationOptions,
    now: f64,
) -> WheelRead {
    let paid = motion.wheel_zoom.step(now).map(|(factor, at)| {
        let action = WheelAction::Zoom(factor);
        let (anchor, zoom) = (WheelNavigation::zoom_anchor_in(view, action, at, document, navigation), view.zoom);
        // End the ease when the payment is clamped or reaches the limit it travels toward, so the remaining zoom
        // cannot move the view off the limit or offset the next notch.
        let wanted = craft_behavior::canvas::zoom::device(view, pixels_per_point) * factor;
        let next = scheme.clamp(wanted, document.size());
        let at_limit = next != wanted || if factor > 1.0 { next >= scheme.max_device() } else { next <= scheme.min(document.size()) };
        let jumped = WheelNavigation::apply_in(view, action, at, document, pixels_per_point, scheme, navigation);
        motion.wheel_zoom.stop_if(at_limit);
        let zoom_anchor = anchor.filter(|_| view.zoom != zoom).map(|at| ZoomAnchor { at, pinch_pan: Vec2::ZERO });
        WheelRead { jumped, zoom_anchor, zoomed: true, ..WheelRead::default() }
    });
    paid.unwrap_or_default()
}

/// Ends the rotation gesture of touch fingers that have lifted, as this pass or the frames the canvas missed show it.
fn follow_touch_turn(ctx: &Context, motion: &mut ViewMotion) {
    // Fingers that lift and land again in one pass never leave the touch: their landing starts a new gesture.
    let down = crate::runtime::pointer::with_pass_pointer(ctx, |pointer| {
        !pointer.gesture && pointer.frame.as_ref().is_some_and(|frame| frame.multi_touch.is_some())
    });
    motion.wheel.follow_touch_turn(down, frame::running(ctx).map_or(0, |pass| pass.frame_nr));
}

/// Asks for the next pass while the eased wheel zoom still owes part of a notch.
fn repaint_while_owed(ctx: &Context, motion: &ViewMotion) {
    if motion.wheel_zoom.owes() {
        frame::request_repaint(ctx);
    }
}

/// Whether the eased wheel zoom takes `wheel`'s zoom. Two kinds of mouse-wheel notch ease:
/// - a notch under the zoom modifier (Cmd or Ctrl), whose deltas the wheel service turns into the share's zoom;
/// - whole wheel lines that the wheel scheme reads as a zoom: Alt + wheel under the Scroll scheme, and a plain wheel
///   under the Zoom scheme.
///
/// A pinch, two fingers, a trackpad's steps, page and point scroll, fine lines and a zoom-modifier step under 8 points
/// of egui's wheel zoom speed (which egui leaves unsmoothed too) zoom at once. A gesture's fine motion
/// (`fine_gesture`, [`WheelNavigation::fine_gesture`]) also keeps whole lines immediate unless their source is a known
/// mouse wheel.
fn eases_zoom(wheel: &Wheel, fine_gesture: bool) -> bool {
    /// The log of the factor of 8 points at egui's default wheel zoom speed (1/200 a point).
    const SMALLEST: f32 = 8.0 / 200.0;
    let modifier_notch = (wheel.mods.cmd || wheel.mods.ctrl) && wheel.source != WheelSource::Trackpad && wheel.zoom.ln().abs() >= SMALLEST;
    let line_notch = wheel.unit == WheelUnit::Line
        && !wheel.scroll_fine
        && (!fine_gesture || wheel.source == WheelSource::Wheel)
        && wheel.zoom == 1.0
        && wheel.touch_zoom == 1.0
        && !wheel.pinch_zoom
        && wheel.source != WheelSource::Trackpad
        && !wheel.source.fingers();
    modifier_notch || line_notch
}

/// What a pass's wheel did to the view ([`Canvas::read_wheel`]).
#[derive(Default)]
struct WheelRead {
    /// A line's pan the eased wheel pays out over the passes after.
    line_pan: Vec2,
    /// Whether the view moved at once.
    jumped: bool,
    /// The screen point a zoom kept still.
    zoom_anchor: Option<ZoomAnchor>,
    /// Whether the wheel zoomed or turned the view.
    zoomed: bool,
}

/// The anchor selected before clamping and the accepted translation from the same sample.
#[derive(Clone, Copy, Debug)]
struct ZoomAnchor {
    at: Pos2,
    pinch_pan: Vec2,
}

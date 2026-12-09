//! Stories of the brush overlays: each control on a canvas with a view, as a freehand tool shows it, and a brush run
//! live by the tool story host: its cursor follows the story's tip and cursor preferences, and Ctrl + Alt + drag or
//! Alt + right-drag resizes it with the falloff preview; Play runs either drag. A second live brush plays the
//! Command-drag chords: Command + right-drag sets the size and hardness, Command + drag the flow and angle.

use super::{
    BrushCursor, BrushCursorOptions, BrushDimensions, BrushLevel, BrushResize, BrushResizeOptions, BrushTip, BrushTipOutline, CoverageMask,
    FalloffPreview, PaintingCursor, ResizeAxes, ResizeChords, SourceMarker, StrokeTrail, TipCell, TipFalloff, TipPose, TipRings, TrailTone,
};
use crate::canvas::testing::canvas_story::{StoryDocument, on_canvas_view, story_view};
use crate::canvas::testing::tool_story::{StoryHost, ToolScript, ToolStory, tool_story};
use crate::canvas::{CanvasTool, ToolAction, ToolContext, ToolPath, ToolPointer};
use crate::canvas_controls::CanvasControlWords;
use crate::contract::Show as _;
use crate::primitives::{Draw, Serials};
use crate::runtime::env::Env;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2};
use craft_behavior::{CancelReason, CanvasView, Cursor, PaintedCursor, PointerButton};
use craft_keymap::Mods;
use egui::{Rect, Ui};

/// The zoom, in percent of one device pixel per document pixel.
const ZOOM: f64 = 400.0;
/// The document point at the middle of the canvas.
const CENTRE: Point = Point::new(100.0, 100.0);
/// The radius of the soft tip, in document units.
const RADIUS: f64 = 40.0;
/// The hardness of the soft tip.
const SOFT: f64 = 0.4;
/// The live brush starts at this diameter and hardness, in document units and a share.
const START: BrushDimensions = BrushDimensions::new(80.0, 0.5);
/// The Command-drag brush starts turned by this many degrees, so its thin tip shows the angle from the start.
const START_ANGLE: f64 = 30.0;
/// The live brush's starting flow, a share.
const START_FLOW: f64 = 0.5;
/// The largest diameter the resize accepts, in document units.
const MAX_DIAMETER: f64 = 400.0;
/// The thin ellipse tip's height over its width.
const THIN: f64 = 0.25;
/// The star tip's inner points, in radius units.
const STAR_INNER: f32 = 0.4;
/// The aliased tip's cell: its corners in document units.
const CELL: DocRect = DocRect::new(96.0, 96.0, 104.0, 104.0);

/// The view of a freehand canvas over `room` that shows `CENTRE` in its middle.
fn brush_view(room: Rect, pixels_per_point: f32) -> CanvasView {
    story_view(room, pixels_per_point, CENTRE, ZOOM)
}

#[story(FalloffPreview<'static>, covers = [Default])]
fn soft_tip(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let falloff = TipFalloff::from_hardness(RADIUS, SOFT);
    on_canvas_view(ui, brush_view, Some(&StoryDocument::STANDARD), |ui, rect, _| FalloffPreview::new(&falloff, CENTRE, RADIUS).show_at(ui, rect))
}

#[story(FalloffPreview<'static>, covers = [Default])]
fn hard_tip(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let falloff = TipFalloff::hard(RADIUS);
    on_canvas_view(ui, brush_view, Some(&StoryDocument::STANDARD), |ui, rect, _| FalloffPreview::new(&falloff, CENTRE, RADIUS).show_at(ui, rect))
}

/// A drag-shaped mask whose stroke runs at height `y`.
fn stamped(serials: &mut Serials, y: f64) -> CoverageMask {
    let mut mask = CoverageMask::new(serials, DocRect::new(40.0, 60.0, 160.0, 140.0), 256);
    mask.begin_stroke();
    mask.stamp_capsule(Point::new(60.0, y), Point::new(100.0, y + 6.0), 5.0);
    mask.stamp_capsule(Point::new(100.0, y + 6.0), Point::new(140.0, y - 4.0), 5.0);
    mask
}

/// The footprint of one tone. The mask is kept across passes (stamped once), so the trail uploads only what changed.
fn footprint_of(ui: &mut Ui, data: &mut StoryData, label: &'static str, tone: TrailTone, y: f64) -> StoryOutput {
    let (serials, mask) = data.note::<(Serials, Option<CoverageMask>)>("footprint", (Serials::default(), None));
    let mask = mask.get_or_insert_with(|| stamped(serials, y));
    on_canvas_view(ui, brush_view, Some(&StoryDocument::STANDARD), |ui, rect, _| StrokeTrail::new(label, mask).tone(tone).show_at(ui, rect))
}

#[story(StrokeTrail<'static>, covers = [Default])]
fn footprint_light(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    footprint_of(ui, data, "Light footprint", TrailTone::Light, 100.0)
}

#[story(StrokeTrail<'static>, covers = [Default])]
fn footprint_shade(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    footprint_of(ui, data, "Shade footprint", TrailTone::Shade, 100.0)
}

#[story(StrokeTrail<'static>, covers = [Default])]
fn footprint_danger(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    footprint_of(ui, data, "Danger footprint", TrailTone::Danger, 100.0)
}

#[story(SourceMarker, covers = [Default])]
fn source(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    on_canvas_view(ui, brush_view, Some(&StoryDocument::STANDARD), |ui, rect, _| SourceMarker::new("Clone source", CENTRE).show_at(ui, rect))
}

#[story(TipCell, covers = [Default])]
fn square_cell(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    on_canvas_view(ui, brush_view, Some(&StoryDocument::STANDARD), |ui, rect, _| TipCell::new(CELL, false).show_at(ui, rect))
}

#[story(TipCell, covers = [Default])]
fn round_cell(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    on_canvas_view(ui, brush_view, Some(&StoryDocument::STANDARD), |ui, rect, _| TipCell::new(CELL, true).show_at(ui, rect))
}

craft_ui::words! {
    /// The readout of the live brush story.
    #[non_exhaustive]
    pub(crate) struct BrushStoryWords {
        /// The brush's values: `{diameter}` in document pixels, `{level}` the hardness in percent.
        values: template "brushStory.values" = "Diameter {diameter} px, hardness {level} %";
        /// The Command-drag brush's values: `{diameter}` in document pixels, `{level}` the hardness and `{flow}` the
        /// flow in percent, `{angle}` in degrees.
        flow_values: template "brushStory.flowValues" = "Diameter {diameter} px, hardness {level} %, flow {flow} %, angle {angle}°";
    }
}

/// The tips the live brush story offers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum StoryTip {
    Round,
    Star,
    ThinEllipse,
    Pixel,
}

<<<<<<< HEAD
/// The values the live brush paints with: its tip, whose level is the hardness, and its flow.
#[derive(Clone, Copy, PartialEq)]
struct StoryValues {
    tip: BrushDimensions,
    flow: f64,
}

/// The brush the story keeps: its resize gesture and the axes it was begun with, whether a stroke is being painted,
/// and where the pointer is.
=======
/// The brush the story keeps: its resize gesture, whether a stroke is being painted, where the pointer is, and whether
/// the last cursor hid the pointer (the tip cell shows only then, as in an app; a small tip draws the cell itself).
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
#[derive(Default)]
struct StoryBrush {
    resize: BrushResize,
    axes: ResizeAxes,
    painting: bool,
    pointer: Option<Point>,
    hidden: std::cell::Cell<bool>,
}

/// The cursor preferences the story sets.
#[derive(Clone, Copy)]
struct Look {
    tip: StoryTip,
    options: BrushCursorOptions,
    centre: bool,
    second_ring: bool,
}

/// A five-pointed star of radius 1 with its inner points at `inner`, point up.
fn star(inner: f32) -> TipRings {
    let ring = (0..10)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
            let radius = if i % 2 == 0 { 1.0 } else { inner };
            [radius * angle.cos(), radius * angle.sin()]
        })
        .collect();
    TipRings::new(vec![ring])
}

/// The falloff of a round tip of `dimensions`.
fn falloff(dimensions: BrushDimensions) -> TipFalloff {
    TipFalloff::from_hardness(dimensions.diameter / 2.0, dimensions.level)
}

/// The tip `tip` of `dimensions` with its pose; a pixel tip fills the whole-pixel cell at `pointer`. The thin ellipse
/// turns by the angle, anticlockwise on screen.
fn tip_of(tip: StoryTip, dimensions: BrushDimensions, pointer: Option<Point>) -> (BrushTip, TipPose) {
    let full = dimensions.diameter / 2.0;
    let edge = falloff(dimensions);
    let normal = (edge.core() + edge.reach()) / 2.0;
    match tip {
        StoryTip::Round => (BrushTip::round(dimensions.diameter, normal), TipPose::upright()),
        StoryTip::ThinEllipse => {
            let (sin, cos) = dimensions.angle.to_radians().sin_cos();
            (BrushTip::round(dimensions.diameter, normal), TipPose::new(Vec2::new(cos, -sin), Vec2::new(sin * THIN, cos * THIN)))
        }
        StoryTip::Star => {
            let share = (normal / full.max(f64::EPSILON)) as f32;
            let scaled =
                TipRings::new(star(STAR_INNER).rings().iter().map(|ring| ring.iter().map(|[x, y]| [x * share, y * share]).collect()).collect());
            (BrushTip::new(dimensions.diameter, BrushTipOutline::traced(scaled, star(STAR_INNER))), TipPose::upright())
        }
        StoryTip::Pixel => {
            let side = dimensions.diameter.round().max(1.0);
            let at = pointer.unwrap_or(CENTRE);
            let (x0, y0) = ((at.x - side / 2.0).round(), (at.y - side / 2.0).round());
            (BrushTip::new(dimensions.diameter, BrushTipOutline::pixels(DocRect::new(x0, y0, x0 + side, y0 + side), false)), TipPose::upright())
        }
    }
}

/// The brush for one pass: the kept brush, the story's values, the tip they make and the resize options it plays.
struct BrushPass<'a> {
    brush: &'a mut StoryBrush,
    values: &'a mut StoryValues,
    look: Look,
    tip: BrushTip,
    pose: TipPose,
    options: BrushResizeOptions,
}

impl BrushPass<'_> {
    /// Writes a resize step to the values its axes move.
    fn apply(&mut self, stepped: BrushDimensions) {
        match self.brush.axes {
            ResizeAxes::DiameterLevel => self.values.tip = stepped,
            ResizeAxes::LevelAngle => {
                self.values.flow = stepped.level;
                self.values.tip.angle = stepped.angle;
            }
        }
    }
}

impl CanvasTool for BrushPass<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let Some(space) = cx.space() else { return ToolAction::Ignored };
        self.brush.pointer = Some(space.view.to_doc(pointer.pos));
        if let Some(axes) = self.options.chords.axes(pointer.button, pointer.mods) {
            // The level is the hardness beside the diameter and the flow beside the angle.
            let (options, level) = match axes {
                ResizeAxes::DiameterLevel => (self.options, self.values.tip.level),
                ResizeAxes::LevelAngle => (self.options.level(BrushLevel::Flow), self.values.flow),
            };
            let start = BrushDimensions { level, ..self.values.tip };
            if self.brush.resize.begin(&space.view, pointer.pos, axes, start, &options).is_none() {
                return ToolAction::Ignored;
            }
            self.brush.axes = axes;
        } else {
            self.brush.painting = true;
        }
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(space) = cx.space() else { return };
        if !self.brush.resize.active() {
            self.brush.pointer = Some(space.view.to_doc(pointer.pos));
            return;
        }
        if let Some(step) = self.brush.resize.track(&space.view, pointer.pos, pointer.mods) {
            self.apply(step.dimensions);
        }
        let rows = self.brush.resize.readout_rows(&cx.units(), &cx.words::<CanvasControlWords>());
        cx.hud(rows);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.brush.painting = false;
        let Some(space) = cx.space() else { return };
        if let Some(step) = self.brush.resize.finish(&space.view, pointer.pos, pointer.mods) {
            self.apply(step.dimensions);
        }
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.brush.pointer = cx.space().map(|space| space.view.to_doc(pointer.pos));
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {
        self.brush.painting = false;
        if let Some(step) = self.brush.resize.cancel() {
            self.apply(step.dimensions);
        }
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        let Some(space) = cx.space().filter(|_| !self.brush.resize.active()) else { return Cursor::Painted(PaintedCursor::Hidden) };
        let mut cursor = BrushCursor::new(&self.tip).pose(self.pose).centre(self.look.centre).painting(self.brush.painting);
        if self.look.second_ring {
            cursor = cursor.inner_ring(falloff(self.values.tip).core());
        }
        let cursor = cursor.cursor(cx, &self.look.options, &space.view);
        self.brush.hidden.set(cursor == Cursor::Painted(PaintedCursor::Hidden));
        cursor
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        self.options.chords.takes(button, mods)
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("a stroke follows the pointer; the bracket keys set the size and the hardness")
    }
}

#[story(FalloffPreview<'static>, covers = [], drive = Drive::Never)]
fn brush(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tips = [("Round", StoryTip::Round), ("Star", StoryTip::Star), ("Thin ellipse", StoryTip::ThinEllipse), ("Pixel", StoryTip::Pixel)];
    let tip = *data.choice("tip", StoryTip::Round, &tips);
    let cursors = [
        ("Normal Brush Tip", PaintingCursor::NormalBrushTip),
        ("Full Size Brush Tip", PaintingCursor::FullSizeBrushTip),
        ("Precise", PaintingCursor::Precise),
        ("Standard", PaintingCursor::Standard),
    ];
    let painting = *data.choice("cursor", PaintingCursor::NormalBrushTip, &cursors);
    let options = BrushCursorOptions::new(painting).show_only_crosshair_while_painting(*data.value("crosshair while painting", false));
    let look = Look { tip, options, centre: *data.value("centre", false), second_ring: *data.value("second ring", false) };
    let rotation = *data.ranged("rotation", 0.0_f64, -180.0..=180.0);
    let flip = *data.value("flip", false);
    let aspect = *data.ranged("aspect", 1.0_f64, 0.5..=2.0);
    let words = Env::of(ui).words::<BrushStoryWords>();
    let drags = [("Ctrl + Alt + drag", PointerButton::Primary), ("Alt + right-drag", PointerButton::Secondary)];
    let button = *data.choice("play", PointerButton::Primary, &drags);
    let seconds = *data.ranged("play seconds", 2.0_f64, 0.5..=10.0);
    let document = StoryDocument::STANDARD;
    let held = if button == PointerButton::Primary { Mods { ctrl: true, ..Mods::ALT } } else { Mods::ALT };
    let (from, rect) = (document.centre(), document.rect());
    // The old story's drag: right and down by a share of the document.
    let to = from + Vec2::new(rect.width() * 0.15, rect.height() * 0.15);
    let script = ToolScript::new(seconds).stroke(button, &[from, to], held, held);
    let story = ToolStory::new("Document", &document).turned(rotation, flip, aspect).play(script);
    let start = StoryValues { tip: START, flow: START_FLOW };
    live_brush(ui, data, story, look, BrushResizeOptions::new(MAX_DIAMETER), start, |values| {
        let (diameter, level) = (format!("{:.0}", values.tip.diameter), format!("{:.0}", values.tip.level * 100.0));
        craft_i18n::fmt(words.values.as_str(), &[("diameter", &diameter), ("level", &level)])
    })
}

#[story(FalloffPreview<'static>, covers = [], drive = Drive::Never)]
fn brush_resize_command_drag(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let seconds = *data.ranged("play seconds", 3.0_f64, 0.5..=10.0);
    let words = Env::of(ui).words::<BrushStoryWords>();
    let document = StoryDocument::STANDARD;
    let (from, rect) = (document.centre(), document.rect());
    // Command + right-drag: right and down, a larger and harder brush. Command + drag: right and up, more flow and
    // a turn anticlockwise.
    let sized = from + Vec2::new(rect.width() * 0.15, rect.height() * 0.15);
    let turned = from + Vec2::new(rect.width() * 0.1, -rect.height() * 0.2);
    let script = ToolScript::new(seconds).stroke(PointerButton::Secondary, &[from, sized], Mods::CMD, Mods::CMD).stroke(
        PointerButton::Primary,
        &[from, turned],
        Mods::CMD,
        Mods::CMD,
    );
    let story = ToolStory::new("Document", &document).play(script);
    let look =
        Look { tip: StoryTip::ThinEllipse, options: BrushCursorOptions::new(PaintingCursor::NormalBrushTip), centre: false, second_ring: false };
    let options = BrushResizeOptions::new(MAX_DIAMETER).chords(ResizeChords::CommandDrag);
    let start = StoryValues { tip: START.with_angle(START_ANGLE), flow: START_FLOW };
    live_brush(ui, data, story, look, options, start, |values| {
        let diameter = format!("{:.0}", values.tip.diameter);
        let level = format!("{:.0}", values.tip.level * 100.0);
        let flow = format!("{:.0}", values.flow * 100.0);
        let angle = format!("{:.0}", values.tip.angle);
        craft_i18n::fmt(words.flow_values.as_str(), &[("diameter", &diameter), ("level", &level), ("flow", &flow), ("angle", &angle)])
    })
}

/// The live brush on `story` from `start`, resized under `options`, with `readout` of its values as the story's
/// readout. The resize preview and the tip cell show the tool's state, so the tool runs first.
fn live_brush(
    ui: &mut Ui,
    data: &mut StoryData,
    story: ToolStory<'_>,
    look: Look,
    options: BrushResizeOptions,
    start: StoryValues,
    readout: impl FnOnce(StoryValues) -> String,
) -> StoryOutput {
    let body = move |ui: &mut Ui, at: Rect, _: &CanvasView, brush: &mut StoryBrush, values: &mut StoryValues, host: &StoryHost| {
        let (tip, pose) = tip_of(look.tip, values.tip, brush.pointer);
        let _ = host.run(ui, &mut BrushPass { brush: &mut *brush, values: &mut *values, look, tip, pose, options });
        let edge = falloff(values.tip);
        if let Some(preview) = brush.resize.preview(&edge) {
            let _ = preview.show_at(ui, at);
<<<<<<< HEAD
        } else if let Some(cell) = BrushCursor::new(&tip_of(look.tip, values.tip, brush.pointer).0).tip_cell().filter(|_| brush.pointer.is_some()) {
=======
        } else if let Some(cell) =
            BrushCursor::new(&tip_of(look.tip, *dimensions, brush.pointer).0).tip_cell().filter(|_| brush.pointer.is_some() && brush.hidden.get())
        {
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
            let _ = cell.show_at(ui, at);
        }
    };
    tool_story(ui, data, story, StoryBrush::default, start, body, |run| StoryOutput::default().readout(readout(*run.document)))
}

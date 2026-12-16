//! [`ShapeDragTool`]: the Shape tools' press, drag and release on the tool host.

use std::sync::Arc;

use crate::ui::pen::PathOptionsSettings;
use craft_behavior::geometry::{SnapKind, SnapKinds, axis_or_diagonal};
use craft_behavior::{CancelReason, Cursor, CursorIcon, EditEvent, GestureId, Mixed};
use craft_keymap::{Key, Mods};
use craft_ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::canvas_controls::{line_run, path_runs};
use craft_ui::primitives::{DataWidth, Draw, PaintShape, StrokeWidth};
use craft_ui::runtime::env::Label;
use craft_ui::style::DataColor;
use kurbo::{Point, Vec2};

use super::words::ShapeDragWords;
use super::{BoxConstraint, ShapeDragEvent, ShapeDragOptions, ShapeDragRules, ShapeFrame, ShapeKind};
use crate::geometry::shape::{BoxPixels, BoxRule, MIN_SIDE, RadialFrame, SIDES, ShapeGeometry, box_drag, equilateral_in, line_drag};
use crate::ui::shape::VectorMode;

/// The flattening tolerance of the outline being drawn, in screen points.
const OUTLINE_TOLERANCE: f32 = 0.25;

/// A Shape tool on the canvas: drag to draw, click to ask for a size. The app owns one value for
/// all Shape tools, sets [`options`](Self::options) (the kind from the selected tool) each pass,
/// shows it on the canvas's `ToolHost` and drains [`take_events`](Self::take_events) after. The tool
/// never changes the document.
///
/// Pointer (Box frame, Photoshop's rules):
/// - The press starts at the snapped point; past the press slop the drag begins and each pass reports
///   the shape it would draw; release commits it.
/// - A side under 1 px makes nothing: the gesture is cancelled as `Dismissed`.
/// - A press and release inside the slop is a [`Click`](ShapeDragEvent::Click) at the press; a Rectangle in
///   Shape mode has a slop of 1 screen point, so a 2 × 1 point drag draws.
/// - ⇧ makes a square or circle from the drag's shorter side (a Line: onto the axis within 30° of it, keeping the
///   offset along it, else onto the diagonal at the shorter offset); ⌥ draws from the centre.
///   Both may go down or up mid-drag; the shape follows the modifiers held now.
/// - The modifiers held at the press stay with the gesture: [`press_mods`](Self::press_mods) reads them back after the
///   commit, for an app that decides what a committed drag adds to from the press.
/// - The options' [`BoxConstraints`](super::BoxConstraints) (the Rectangle tool's gear) keep a box drag square, at a
///   fixed size at the release, or at a ratio, and From Center draws from the press as the centre; with Square or
///   From Center on, ⇧ or ⌥ turns it off.
/// - Space held moves the shape being drawn without resizing it: every move while Space is down, the first one
///   included, moves the press point by the pointer's motion, and the box snaps as a whole.
/// - Esc cancels (the host calls [`cancel`](CanvasTool::cancel)); so does a tool switch: `Cancel`
///   goes out when a drag had begun.
///
/// Radial frame ([`ShapeDragRules::ILLUSTRATOR`] for Polygon and Star): the press is the centre;
/// ↑ and ↓ change the sides or points (3 to 100) while the button is down; Ctrl/Cmd holds a
/// star's inner radius; ⌥ straightens a star's shoulders (five points or more). ⇧ keeps the base
/// orientation.
///
/// Keyboard: with the canvas focused, Enter reports a `Click` at the view centre (the keyboard
/// route to Create Shape). The tool has no parts and no Tab stop of its own.
///
/// Paint: the outline of the shape being drawn over a halo; none when [`preview`](Self::preview) is
/// off (the app previews the shape in the document from `Update` events).
#[derive(Debug)]
pub struct ShapeDragTool {
    options: ShapeDragOptions,
    rules: ShapeDragRules,
    /// What the press and the pointer snap to.
    snap: SnapKinds,
    preview: bool,
    /// How a box drag lands on the pixel grid.
    box_pixels: BoxPixels,
    path_options: Option<PathOptionsSettings>,
    events: Vec<ShapeDragEvent>,
    drag: Option<Drag>,
    /// The id the next gesture takes.
    next: GestureId,
    /// The modifiers held at the press of the current or most recent gesture.
    press_mods: Mods,
}

impl Default for ShapeDragTool {
    fn default() -> Self {
        ShapeDragTool {
            options: ShapeDragOptions::default(),
            rules: ShapeDragRules::default(),
            snap: SnapKinds::ALL,
            preview: true,
            box_pixels: BoxPixels::default(),
            path_options: None,
            events: Vec::new(),
            drag: None,
            next: GestureId::default(),
            press_mods: Mods::default(),
        }
    }
}

/// A drag between passes.
#[derive(Clone, Debug)]
struct Drag {
    id: GestureId,
    label: Arc<str>,
    /// The options of the press: a drag keeps its kind and values.
    options: ShapeDragOptions,
    /// Pixel alignment chosen for the press; changing options mid-drag does not change it.
    box_pixels: BoxPixels,
    /// The press on screen, for the press slop.
    press: egui::Pos2,
    /// How far the pointer may move from the press, in screen points, before the drag begins.
    click_slop: f32,
    /// The press as the pointer made it, snapped.
    origin: Point,
    /// The press, moved by Space.
    start: Point,
    /// The last pointer.
    at: Point,
    /// The last target-snapped pointer, which can differ from `at` after outward Space translation.
    last_pointer: Point,
    /// The offset from the actual pointer to the translated box end after Space hands back to sizing.
    pointer_offset: Vec2,
    /// The pointer at the Space handoff, while a stationary update must keep its translated endpoint.
    handoff_pointer: Option<Point>,
    /// The box and pointer when Space began, so outward snapping moves the whole-pixel box without changing its size.
    space: Option<SpaceMove>,
    /// Past the press slop: `Begin` went out.
    began: bool,
    /// A radial star's inner radius held by Ctrl/Cmd.
    inner: Option<f64>,
    /// Sides or points as changed by ↑ and ↓ during this drag.
    sides: u32,
    /// The shape of the last `Update`, for the commit and the paint.
    shape: Option<ShapeGeometry>,
}

#[derive(Clone, Copy, Debug)]
struct SpaceMove {
    pointer: Point,
    start: Point,
    at: Point,
}

fn uses_outward_box_pixels(options: &ShapeDragOptions, pixels: BoxPixels, mods: Mods) -> bool {
    if !options.whole_pixels || pixels != BoxPixels::Outward {
        return false;
    }
    let constraints = &options.constraints;
    let square = mods.shift != (constraints.constraint == BoxConstraint::Square);
    let pair = |(width, height): (Option<f64>, Option<f64>)| width.zip(height);
    let positive =
        |pair: Option<(f64, f64)>| pair.is_some_and(|(width, height)| width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0);
    let fixed = (constraints.constraint == BoxConstraint::FixedSize).then(|| pair(constraints.fixed)).flatten();
    let ratio = (constraints.constraint == BoxConstraint::Proportional).then(|| pair(constraints.ratio)).flatten();
    !square && !positive(fixed) && !positive(ratio)
}

impl ShapeDragTool {
    /// A tool with Photoshop's rules and default options.
    pub fn new() -> Self {
        Self::default()
    }

    /// The kind and options of this pass. A drag in progress keeps the kind it started with.
    pub fn options(&mut self, options: ShapeDragOptions) -> &mut Self {
        self.options = options;
        self
    }

    /// Which product's rules the drag follows; Photoshop's by default.
    pub fn rules(&mut self, rules: ShapeDragRules) -> &mut Self {
        self.rules = rules;
        self
    }

    /// The View > Snap To kinds Photoshop's shape tools snap a drawn shape to: every kind but other layers' edges and
    /// centres.
    pub const PHOTOSHOP_SNAP: SnapKinds = SnapKinds::ALL.without(SnapKind::LayerEdge).without(SnapKind::LayerCenter);

    /// The View > Snap To kinds the press and the pointer snap to; every kind by default,
    /// [`PHOTOSHOP_SNAP`](Self::PHOTOSHOP_SNAP) for Photoshop's.
    pub fn snapping(&mut self, kinds: SnapKinds) -> &mut Self {
        self.snap = kinds;
        self
    }

    /// Whether the tool paints the outline being drawn; on by default.
    pub fn preview(&mut self, on: bool) -> &mut Self {
        self.preview = on;
        self
    }

    /// How a box drag (every kind but a Line and the radial frame) lands on the pixel grid while the options'
    /// `whole_pixels` (Align Edges) is on; [`BoxPixels::Nearest`] by default. With it off the box keeps its fractions.
    /// The preview, the W/H readout and the commit all take the box it gives.
    pub fn box_pixels(&mut self, pixels: BoxPixels) -> &mut Self {
        self.box_pixels = pixels;
        self
    }

    /// Optional line styling for the live outline only. None preserves the themed default;
    /// this never changes geometry, drag rules or emitted events. Hosts may update it during a drag.
    pub fn path_options(&mut self, options: Option<PathOptionsSettings>) -> &mut Self {
        self.path_options = options;
        self
    }

    /// The kind this pass draws (the options bar shows its fields).
    pub fn kind(&self) -> ShapeKind {
        self.options.kind
    }

    /// The shape of the last `Update` while a drag has begun; `None` otherwise.
    pub fn shape(&self) -> Option<&ShapeGeometry> {
        self.drag.as_ref().filter(|drag| drag.began).and_then(|drag| drag.shape.as_ref())
    }

    /// The modifiers held when the button went down for the current gesture, or for the most recent
    /// one that ended: read it in `drain` beside the events of that gesture. The drag's shape follows
    /// the modifiers held during the drag, so this answers a different question: what the press itself
    /// asked for. None held before the first press.
    #[must_use]
    pub fn press_mods(&self) -> Mods {
        self.press_mods
    }

    /// The events since the last call, in order.
    pub fn take_events(&mut self) -> Vec<ShapeDragEvent> {
        std::mem::take(&mut self.events)
    }

    /// Whether the drag draws a Polygon or Star from its centre.
    fn radial(&self, kind: ShapeKind) -> bool {
        self.rules.frame(kind) == ShapeFrame::Radial
    }

    /// The shape a drag from `start` to `at` with `mods` draws under the options and rules, or `None`
    /// when a side is under 1 px: [`box_drag`] for the box kinds under the options' constraints, ⇧
    /// toggling Square and ⌥ From Center (Rectangle with four equal radii when
    /// `corner_radius` > 0, Rounded Rectangle always with them, Triangle filling the box (⇧: the equilateral
    /// triangle in the square's circle) with its corners rounded by `corner_radius`, Polygon and
    /// Star with the options' sides and ratio, Custom a `Custom` box keeping proportions with ⇧),
    /// [`line_drag`] for a Line (weight at least 0, ⇧ snapping the end by [`line_shift`]), and
    /// [`RadialFrame::drag`] in the radial frame.
    fn shape_of(&self, drag: &Drag, mods: Mods) -> Option<ShapeGeometry> {
        // pc: crates/ui-egui/src/tools/vector_ui/shapes.rs:50-82 `shape_geometry`.
        // inv-vectorcraft: crates/tools/src/shape.rs:131-145 (the radial kinds).
        let o = &drag.options;
        let radii = [o.corner_radius.max(0.0); 4];
        if o.kind == ShapeKind::Line {
            // The drag's own length decides whether a line is drawn, before ⇧ shortens a diagonal.
            line_drag(drag.start, drag.at)?;
            let to = if mods.shift { line_shift(drag.start, drag.at) } else { drag.at };
            return Some(ShapeGeometry::Line { from: drag.start, to, weight: o.line_weight.max(0.0) });
        }
        if self.radial(o.kind) {
            let frame = RadialFrame::drag(drag.start, drag.at, mods.shift)?;
            let star_ratio = if o.kind == ShapeKind::Star {
                match drag.inner {
                    Some(inner) => frame.ratio_holding(inner),
                    None => (self.rules.straight_shoulders && mods.alt)
                        .then(|| RadialFrame::straight_shoulders(drag.sides))
                        .flatten()
                        .unwrap_or(o.star_ratio),
                }
            } else {
                1.0
            };
            return Some(frame.geometry(drag.sides, star_ratio));
        }
        let c = &o.constraints;
        let pair = |(w, h): (Option<f64>, Option<f64>)| w.zip(h);
        let rule = BoxRule {
            square: mods.shift != (c.constraint == BoxConstraint::Square),
            from_centre: mods.alt != c.from_center,
            fixed: (c.constraint == BoxConstraint::FixedSize).then(|| pair(c.fixed)).flatten(),
            ratio: (c.constraint == BoxConstraint::Proportional).then(|| pair(c.ratio)).flatten(),
            // Align Edges off keeps the drag's fractions whatever the host's grid rule.
            pixels: if o.whole_pixels { drag.box_pixels } else { BoxPixels::Exact },
        };
        let rect = box_drag(drag.start, drag.at, rule)?;
        Some(match o.kind {
            ShapeKind::Rectangle if o.corner_radius > 0.0 => ShapeGeometry::Rect { rect, radii },
            ShapeKind::Rectangle => ShapeGeometry::Rect { rect, radii: [0.0; 4] },
            ShapeKind::RoundedRectangle => ShapeGeometry::Rect { rect, radii },
            ShapeKind::Ellipse => ShapeGeometry::Ellipse { rect },
            ShapeKind::Triangle => ShapeGeometry::Triangle { rect: if rule.square { equilateral_in(rect) } else { rect }, corner_radius: radii[0] },
            ShapeKind::Polygon => ShapeGeometry::Polygon { rect, sides: drag.sides, star_ratio: 1.0 },
            ShapeKind::Star => ShapeGeometry::Polygon { rect, sides: drag.sides, star_ratio: o.star_ratio },
            ShapeKind::Custom | ShapeKind::Line => ShapeGeometry::Custom { rect, keep_proportions: mods.shift },
        })
    }

    /// Takes the pointer at screen `pos` with `mods`: begins the drag past the press slop, moves the
    /// press with Space, and reports the shape when it changed.
    fn update(&mut self, pos: egui::Pos2, mods: Mods, cx: &mut ToolContext<'_>) {
        let Some(mut drag) = self.drag.take() else { return };
        let Some(space) = cx.space() else {
            self.drag = Some(drag);
            return;
        };
        let point = space.view.to_doc(pos);
        let outward_pixels = uses_outward_box_pixels(&drag.options, drag.box_pixels, mods);
        let at = if outward_pixels { cx.snap_to_without_pixel_rounding(point, self.snap) } else { cx.snap_to(point, self.snap) };
        if !at.is_finite() {
            self.drag = Some(drag);
            return;
        }
        // pc: #13867 (the Frame tool: every move with Space held, the first included, moves the box by the motion).
        if outward_pixels {
            if cx.held(Key::Space) {
                drag.handoff_pointer = None;
                let space = *drag.space.get_or_insert(SpaceMove { pointer: drag.last_pointer, start: drag.start, at: drag.at });
                let delta = at - space.pointer;
                let delta = Vec2::new(delta.x.round(), delta.y.round());
                drag.start = space.start + delta;
                drag.at = space.at + delta;
            } else if let Some(space) = drag.space.take() {
                let delta = at - space.pointer;
                let delta = Vec2::new(delta.x.round(), delta.y.round());
                drag.start = space.start + delta;
                drag.at = space.at + delta;
                drag.pointer_offset = drag.at - point;
                drag.handoff_pointer = Some(point);
            } else if drag.handoff_pointer != Some(point) {
                // Keep the translated endpoint while the pointer is stationary. A fresh snap here can
                // pull it onto a different nearby guide before sizing has resumed.
                drag.handoff_pointer = None;
                drag.at = cx.snap_to_without_pixel_rounding(point + drag.pointer_offset, self.snap);
            }
        } else if cx.held(Key::Space) {
            drag.start += at - drag.at;
            drag.at = at;
        } else {
            drag.at = at;
        }
        drag.last_pointer = at;
        if !drag.began {
            if pos.distance(drag.press) < drag.click_slop {
                self.drag = Some(drag);
                return;
            }
            drag.began = true;
            self.events.push(ShapeDragEvent::Draw(EditEvent::begin(drag.id, Mixed::Mixed, Arc::clone(&drag.label), None)));
        }
        // Ctrl/Cmd holds the star's inner radius as it was when the key went down.
        let holds = self.rules.hold_inner && (mods.cmd || mods.ctrl) && drag.options.kind == ShapeKind::Star && self.radial(ShapeKind::Star);
        if !holds {
            drag.inner = None;
        } else if drag.inner.is_none() {
            drag.inner = match &drag.shape {
                Some(ShapeGeometry::RadialPolygon { radius, star_ratio, .. }) => Some(radius * star_ratio),
                _ => RadialFrame::drag(drag.start, at, mods.shift).map(|f| f.radius * drag.options.star_ratio),
            };
        }
        let shape = self.shape_of(&drag, mods);
        if let Some(shape) = &shape {
            if drag.shape.as_ref() != Some(shape) {
                self.events.push(ShapeDragEvent::Draw(EditEvent::update(drag.id, shape.clone())));
            }
            let size = shape.bounds();
            let words = cx.words::<ShapeDragWords>();
            let units = cx.units();
            cx.readout(vec![
                (Label::from(words.width.as_str().to_owned()), units.pixels(size.width())),
                (Label::from(words.height.as_str().to_owned()), units.pixels(size.height())),
            ]);
        }
        drag.shape = shape;
        self.drag = Some(drag);
    }
}

/// The end of a ⇧ Line drag from `from` to `to`: [`axis_or_diagonal`], with a line on an axis at least
/// [`MIN_SIDE`] long (a drag of a pixel can keep less than that along its axis).
fn line_shift(from: Point, to: Point) -> Point {
    // pc: crates/ui-egui/src/tools/vector_ui/shapes.rs `shape_geometry` (#13243: `dx.abs().max(1.0).copysign(dx)` on
    // an axis).
    let d = axis_or_diagonal(from, to) - from;
    if d.x != 0.0 && d.y != 0.0 {
        return from + d;
    }
    let at_least = |v: f64| if v == 0.0 { 0.0 } else { v.abs().max(MIN_SIDE).copysign(v) };
    from + Vec2::new(at_least(d.x), at_least(d.y))
}

impl CanvasTool for ShapeDragTool {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        // pc: crates/ui-egui/src/canvas/gesture.rs:84 (a shape drag that stays inside
        // `shape_dialog::is_click` opens the dialog).
        let Some(space) = cx.space() else { return ToolAction::Ignored };
        // The press's modifiers stay with the tool: the shape follows the ones held during the drag.
        self.press_mods = pointer.mods;
        let options = self.options;
        let box_pixels = if options.kind == ShapeKind::Line || self.radial(options.kind) { BoxPixels::Nearest } else { self.box_pixels };
        let point = space.view.to_doc(pointer.pos);
        let origin = if uses_outward_box_pixels(&options, box_pixels, pointer.mods) {
            cx.snap_to_without_pixel_rounding(point, self.snap)
        } else {
            cx.snap_to(point, self.snap)
        };
        // pc: crates/ui-egui/src/dialogs/shape_dialog.rs `is_tool_click` (#13340).
        let click_slop = if options.kind == ShapeKind::Rectangle && options.mode == VectorMode::Shape { 1.0 } else { cx.slop };
        self.next = self.next.next();
        self.drag = Some(Drag {
            id: self.next,
            label: Arc::from(cx.words::<ShapeDragWords>().draw.as_str()),
            options,
            box_pixels,
            press: pointer.pos,
            click_slop,
            origin,
            start: origin,
            at: origin,
            last_pointer: origin,
            pointer_offset: Vec2::ZERO,
            handoff_pointer: None,
            space: None,
            began: false,
            inner: None,
            sides: options.sides.clamp(*SIDES.start(), *SIDES.end()),
            shape: None,
        });
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        // pc: crates/ui-egui/src/tools/vector_ui/shapes.rs:85-96 (Space moves the box, which snaps).
        self.update(pointer.pos, pointer.mods, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        // pc: crates/ui-egui/src/tools/vector_ui/shapes.rs:99-112 `finish_shape`;
        // crates/ui-egui/src/dialogs/shape_dialog.rs:50-53 `is_click`.
        self.update(pointer.pos, pointer.mods, cx);
        let Some(drag) = self.drag.take() else { return };
        let event = if !drag.began {
            ShapeDragEvent::Click { at: drag.origin, kind: drag.options.kind, mods: pointer.mods }
        } else if let Some(shape) = drag.shape {
            ShapeDragEvent::Draw(EditEvent::commit(drag.id, Mixed::Mixed, shape))
        } else {
            ShapeDragEvent::Draw(EditEvent::cancel(drag.id, CancelReason::Dismissed, None))
        };
        self.events.push(event);
    }

    fn cancel(&mut self, reason: CancelReason, _cx: &mut ToolContext<'_>) {
        if let Some(drag) = self.drag.take()
            && drag.began
        {
            self.events.push(ShapeDragEvent::Draw(EditEvent::cancel(drag.id, reason, None)));
        }
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        // inv-vectorcraft: crates/tools/src/shape.rs:5-7 (↑/↓ change the count during a drag).
        match key {
            ToolKey::Nudge { direction, mods, .. } if self.rules.arrow_sides && direction.x == 0.0 => {
                let Some(drag) = self.drag.as_mut() else { return false };
                if !matches!(drag.options.kind, ShapeKind::Polygon | ShapeKind::Star) || !self.rules.radial_polygons {
                    return false;
                }
                let sides = if direction.y < 0.0 { drag.sides.saturating_add(1) } else { drag.sides.saturating_sub(1) };
                drag.sides = sides.clamp(*SIDES.start(), *SIDES.end());
                let (mods, pos) = (*mods, cx.space().map(|space| space.view.to_screen(drag.at)));
                if let Some(pos) = pos {
                    self.update(pos, mods, cx);
                }
                true
            }
            ToolKey::Submit if self.drag.is_none() => {
                let Some(space) = cx.space() else { return false };
                let at = space.view.to_doc(space.view.rect.center());
                self.events.push(ShapeDragEvent::Click { at, kind: self.options.kind, mods: cx.mods });
                true
            }
            _ => false,
        }
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        // pc: crates/ui-egui/src/tools/vector_ui/shapes.rs:148-166 `draw_shape_preview` (the path over
        // a halo, :164 `contrast_path`), in the ghost ink of a draft not yet committed.
        if !self.preview {
            return;
        }
        let (Some(space), Some(style)) = (cx.space(), cx.style()) else { return };
        let Some(shape) = self.drag.as_ref().filter(|d| d.began).and_then(|d| d.shape.as_ref()) else { return };
        let overlay = &style.tokens.color.overlay;
        let (halo, line) = (style.color(overlay.halo), style.color(overlay.ghost));
        let tolerance = space.view.doc_len(OUTLINE_TOLERANCE);
        let runs: Vec<_> = path_runs(&space.view, &shape.to_path(tolerance)).into_iter().map(|(points, closed)| line_run(points, closed)).collect();
        let options = self.path_options;
        // Preferences can be hand-edited: keep nonfinite or unbounded widths out of tessellation.
        let width = options
            .and_then(|o| o.thickness)
            .filter(|w| w.is_finite())
            .map(|w| w.clamp(*PathOptionsSettings::THICKNESS_RANGE.start(), *PathOptionsSettings::THICKNESS_RANGE.end()));
        let color = options.and_then(|o| o.color).map(|[r, g, b]| DataColor::new(egui::Color32::from_rgb(r, g, b)));
        for (points, closed) in &runs {
            let shape = if *closed { PaintShape::Polygon(points.clone()) } else { PaintShape::Path(points.clone()) };
            // Keep the theme's halo clearance around a wider user-selected preview line.
            if let Some(width) = width {
                let halo_width = width + (draw.width(StrokeWidth::Thick) - draw.width(StrokeWidth::Medium)).max(0.0);
                draw.stroke(&shape, DataWidth::points(halo_width), halo);
            } else {
                draw.stroke(&shape, StrokeWidth::Thick, halo);
            }
        }
        for (points, closed) in &runs {
            let shape = if *closed { PaintShape::Polygon(points.clone()) } else { PaintShape::Path(points.clone()) };
            if let Some(width) = width {
                draw.stroke(&shape, DataWidth::points(width), color.unwrap_or_else(|| DataColor::new(line.egui())));
            } else if let Some(color) = color {
                draw.stroke(&shape, StrokeWidth::Medium, color);
            } else {
                draw.stroke(&shape, StrokeWidth::Medium, line);
            }
        }
    }

    fn cursor(&self, _cx: &ToolContext<'_>) -> Cursor {
        Cursor::System(CursorIcon::Crosshair)
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        // "Rectangle 120 × 80 px" while a shape is drawn.
        let drag = self.drag.as_ref().filter(|d| d.began)?;
        let bounds = drag.shape.as_ref()?.bounds();
        let words = cx.words::<ShapeDragWords>();
        let name = match drag.options.kind {
            ShapeKind::Rectangle => &words.rectangle,
            ShapeKind::RoundedRectangle => &words.rounded_rectangle,
            ShapeKind::Ellipse => &words.ellipse,
            ShapeKind::Triangle => &words.triangle,
            ShapeKind::Polygon => &words.polygon,
            ShapeKind::Star => &words.star,
            ShapeKind::Line => &words.line,
            ShapeKind::Custom => &words.custom,
        };
        let units = cx.units();
        let size = words.size.fill(&[("width", &units.pixels(bounds.width())), ("height", &units.pixels(bounds.height()))]);
        Some(ToolAccess::new(name.as_str()).value(size).bounds(bounds))
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Create Shape dialog (Enter or a click)")
    }
}

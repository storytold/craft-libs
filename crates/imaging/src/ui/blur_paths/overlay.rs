//! [`BlurPathsOverlay`]: the Blur Gallery's blur paths over a canvas, a canvas control (20.6), and the commands of the
//! paths.

use craft_behavior::kurbo::Point;
use craft_behavior::{
    CanvasView, CursorIcon, Granularity, HitLevel, HitPriority, HitShape, Intent, NavShape, PartKey, PartRef, PointerButton, PressPhase, Roving,
    Sense,
};
use craft_ui::canvas::{ToolPointer, canvas_space};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Numeric, Outcome, PaintUi, PartsCx,
    Pointer as _, Props as _, Remember as _, Role, WordSetCx as _,
};
use craft_ui::primitives::{ContentPainterCx, Draw, FocusKind, FocusRing, HandleShape, Marker, PaintShape, StrokeWidth, outline_with};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::StyleCx;
use egui::{CornerRadius, Pos2, Rect, Response, Stroke, Vec2};

use super::model::{BlurPath, BlurPaths, MAX_POINTS};
use super::style::BlurPathsStyle;
use super::words::BlurPathsWords;

/// One point of a path: `POINT.at(slot(path, point))`.
pub(super) const POINT: PartKey = PartKey::new("point");
/// The line from one point of a path to the next: `LINE.at(slot(path, point))` starts at that point.
const LINE: PartKey = PartKey::new("line");
/// The canvas behind the paths: a drag there draws a path.
const DRAW: PartKey = PartKey::new("draw");

/// The distance an arrow key moves the focused point, in document pixels.
const NUDGE: f64 = 1.0;
/// The distance an arrow key moves it with Shift held.
const NUDGE_FAR: f64 = 10.0;

/// The index of point `point` of path `path` among the parts: a path has at most [`MAX_POINTS`] points.
pub(super) fn slot(path: usize, point: usize) -> u64 {
    (path * MAX_POINTS + point) as u64
}

/// The path and point of a part's index.
fn unslot(index: u64) -> Option<(usize, usize)> {
    let index = usize::try_from(index).ok()?;
    Some((index / MAX_POINTS, index % MAX_POINTS))
}

/// The commands of the paths. They are app commands: the app owns the paths and runs them with
/// [`BlurPathsCommand::apply`]; they are the keyboard path to what the pointer does on the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::CommandSet)]
#[command(prefix = "blurPaths")]
#[non_exhaustive]
pub enum BlurPathsCommand {
    /// Add the straight path a Path Blur starts with, across the middle of the bounds.
    #[command(label = "Add Path")]
    AddPath,
    /// Remove the selected path.
    #[command(label = "Delete Path")]
    DeletePath,
    /// Add a point at the middle of the line after the selected point (before it for the path's end; the first line
    /// when no point is selected).
    #[command(label = "Add Point")]
    AddPoint,
    /// Remove the selected point; a path keeps two.
    #[command(label = "Delete Point")]
    DeletePoint,
}

impl BlurPathsCommand {
    /// Runs the command on `paths`. Returns whether the paths changed.
    pub fn apply(self, paths: &mut BlurPaths) -> bool {
        match self {
            BlurPathsCommand::AddPath => {
                let line = BlurPath::straight();
                let (Some(&from), Some(&to)) = (line.points.first(), line.points.last()) else { return false };
                paths.add(paths.to_document(from), paths.to_document(to))
            }
            BlurPathsCommand::DeletePath => paths.remove_selected(),
            BlurPathsCommand::AddPoint => {
                let Some((index, path)) = paths.selected.and_then(|index| Some((index, paths.paths.get(index)?))) else { return false };
                let after = paths.point.unwrap_or(0).min(path.points.len().saturating_sub(2));
                let (Some(a), Some(b)) = (path.points.get(after), path.points.get(after + 1)) else { return false };
                let middle = paths.to_document([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
                paths.insert_point(index, after, middle).is_some()
            }
            BlurPathsCommand::DeletePoint => match (paths.selected, paths.point) {
                (Some(path), Some(point)) => paths.remove_point(path, point),
                _ => false,
            },
        }
    }
}

/// What a press grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grab {
    /// A point: a drag moves it.
    Point { path: usize, point: usize },
    /// The line of the selected path after its point `after`: a press adds a point there.
    Line { path: usize, after: usize },
    /// The line of another path: a press selects that path.
    Path { path: usize },
    /// The canvas: a drag draws a path.
    Draw,
    /// Nothing a drag changes.
    Nothing,
}

impl Grab {
    /// The cursor over this grab: Grab for a point, Copy for the line that takes a new point, PointingHand for a path
    /// a press selects, Crosshair over the canvas.
    fn cursor(self) -> CursorIcon {
        match self {
            Grab::Point { .. } => CursorIcon::Grab,
            Grab::Line { .. } => CursorIcon::Copy,
            Grab::Path { .. } => CursorIcon::PointingHand,
            Grab::Draw => CursorIcon::Crosshair,
            Grab::Nothing => CursorIcon::Default,
        }
    }
}

/// The press the overlay holds: what it grabbed and the paths it works from.
#[derive(Clone)]
struct Held {
    grab: Grab,
    /// The paths at the press, with the point a press on a line added or the path a press selected.
    start: BlurPaths,
    /// What a release without a drag sets: `start` when the press added, removed or selected.
    pending: Option<BlurPaths>,
    /// The press in document pixels.
    from: Point,
    began: bool,
}

#[derive(Clone, Default)]
struct HeldSlot(Option<Held>);

/// One mark of the paths that takes the pointer.
struct Mark {
    part: PartRef,
    grab: Grab,
    shape: HitShape,
    priority: HitPriority,
}

/// A path's points on screen.
fn screen_points(paths: &BlurPaths, view: &CanvasView, path: &BlurPath) -> Vec<Pos2> {
    path.points.iter().map(|point| view.to_screen(paths.to_document(*point))).collect()
}

/// The marks in grab order: the selected path's points, its lines, the other paths' points and lines, the canvas.
fn marks(paths: &BlurPaths, view: &CanvasView, grab: f32, canvas: Rect) -> Vec<Mark> {
    let mut out = Vec::new();
    for (index, path) in paths.paths.iter().enumerate() {
        let selected = paths.selected == Some(index);
        let points = screen_points(paths, view, path);
        // The selected path is on top: within a tier its points and lines rank above any other path's.
        let order = u8::from(selected);
        for (point, at) in points.iter().enumerate() {
            out.push(Mark {
                part: POINT.at(slot(index, point)),
                grab: Grab::Point { path: index, point },
                shape: HitShape::circle(*at, grab),
                priority: HitPriority::new(HitLevel::Handle, order),
            });
        }
        for (after, ends) in points.windows(2).enumerate() {
            let &[a, b] = ends else { continue };
            out.push(Mark {
                part: LINE.at(slot(index, after)),
                grab: if selected { Grab::Line { path: index, after } } else { Grab::Path { path: index } },
                shape: HitShape::segment(a, b),
                priority: HitPriority::new(HitLevel::Edge, order),
            });
        }
    }
    out.push(Mark { part: DRAW.into(), grab: Grab::Draw, shape: HitShape::Rect(canvas), priority: HitPriority::new(HitLevel::Background, 0) });
    out
}

/// The Blur Gallery's blur paths over a canvas: every path a line through its points with an arrowhead at its end,
/// the way the blur runs; the selected path also shows its points.
///
/// - A drag on the canvas outside the paths draws a straight path from the press to the release, with the selected
///   path's speed and taper; a click there draws none. A press on a point selects its path and a drag moves the point,
///   which bends the path. A press on the selected path's line adds a point there, and a drag moves it; a press on
///   another path's line selects that path. A press on a point with Alt held removes it; a path keeps two points.
///   A press that moves is one gesture; a click that only adds, removes or selects is a set. Escape cancels the drag.
///   A press with Cmd (Ctrl) held is the host's: the paths change nothing and report it as
///   [`BlurPathsOutput::ignored_press`], for the app's tool.
/// - The points are one Tab stop. Page Up and Page Down go to the previous or next point, which selects it and its
///   path; the arrow keys move it one document pixel (Shift ten), and Delete or Backspace remove the selected path.
///   [`BlurPathsCommand`] adds a path or a point and removes the selected point.
/// - Show it at the canvas's rect in the canvas body, after the document.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct BlurPathsOverlay<'a> {
    #[common]
    common: Common,
    paths: Bind<'a, BlurPaths>,
    ignored_press: Option<ToolPointer>,
}

impl<'a> BlurPathsOverlay<'a> {
    /// The paths named `label` over `paths`.
    pub fn new(label: impl Into<Label>, paths: Bind<'a, BlurPaths>) -> Self {
        BlurPathsOverlay { common: Common::new(), paths, ignored_press: None }.label(label)
    }

    /// The pointer on the paths: a press grabs, a drag shapes or draws, the release commits.
    fn run_pointer(&mut self, cx: &mut Cx<'_, Self>, view: &CanvasView, paths: &BlurPaths) {
        let grab = cx.style.grab;
        let mut held = cx.memory::<HeldSlot>().0.take();
        for mark in marks(paths, view, grab, cx.rect) {
            let Some(result) = cx.part_if_declared(mark.part) else { continue };
            let press = result.press;
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary && press.mods.cmd => {
                    self.ignored_press = Some(ToolPointer::new(start.origin, start.button, start.time).mods(press.mods).clicks(start.clicks));
                }
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    let from = view.to_doc(start.origin);
                    held = Some(pressed(paths, mark.grab, from, press.mods.alt));
                }
                PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary => {
                    let Some(h) = held.as_mut() else { continue };
                    let Some(next) = dragged(h, view.to_doc(pos)) else { continue };
                    if !h.began {
                        cx.begin();
                        h.began = true;
                    }
                    cx.propose(next);
                }
                PressPhase::Release { start, .. } if start.button == PointerButton::Primary => {
                    if let Some(mut h) = held.take() {
                        if h.began {
                            cx.commit();
                        } else if let Some(pending) = h.pending.take() {
                            cx.set(pending);
                        }
                    }
                }
                PressPhase::Cancel { .. } => {
                    held = None;
                }
                _ => {}
            }
        }
        cx.memory::<HeldSlot>().0 = held;
    }

    /// The keys of the focused point: selection follows the focus, the arrows move the point, Delete removes its path.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, view: &CanvasView, paths: &BlurPaths) {
        let focused = cx.active_part().filter(|part| part.key == POINT).and_then(|part| part.index).and_then(unslot);
        // Focus arriving on a point by a key selects it; a press selects by its own rule.
        let arrived = cx.focus_arrived_by_key().is_some_and(|part| part.key == POINT && part.index.is_some());
        let Some((path, point)) = focused.filter(|(path, point)| paths.paths.get(*path).is_some_and(|held| *point < held.points.len())) else {
            return;
        };
        let mut next = paths.clone();
        if arrived {
            (next.selected, next.point) = (Some(path), Some(point));
        }
        if let Some((direction, mods)) = cx.intents().take_nudge() {
            (next.selected, next.point) = (Some(path), Some(point));
            let step = if mods.shift { NUDGE_FAR } else { NUDGE };
            let by = view.unmap_vec(direction);
            let length = by.x.hypot(by.y);
            if length > 0.0
                && let Some(place) = next.paths.get(path).and_then(|held| held.points.get(point)).copied()
            {
                let at = next.to_document(place);
                let moved = next.from_document(Point::new(at.x + by.x / length * step, at.y + by.y / length * step));
                if let Some(place) = next.paths.get_mut(path).and_then(|held| held.points.get_mut(point)) {
                    *place = moved;
                }
            }
        }
        let forward = cx.intents().take_exact(&Intent::delete(true, Granularity::Unit));
        let backward = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
        if forward || backward {
            next.selected = Some(path);
            if next.remove_selected()
                && let Some(now) = next.selected
            {
                next.point = Some(0);
                cx.focus_part(POINT.at(slot(now, 0)));
            }
        }
        if next != *paths {
            cx.set(next);
        }
    }

    /// A point's accessible name: "Path 2, point 1 of 3".
    fn name_of(cx: &Cx<'_, Self>, path: usize, point: usize, count: usize) -> String {
        let words = cx.words::<BlurPathsWords>();
        let units = cx.env.units();
        let number = |value: usize| units.number(value as f64, 0..=0);
        words.point_part.fill(&[("path", number(path + 1).as_str()), ("n", number(point + 1).as_str()), ("count", number(count).as_str())])
    }
}

/// What a press of `grab` at the document point `from` holds: the paths with what the press itself did, which a
/// release without a drag sets.
fn pressed(paths: &BlurPaths, grab: Grab, from: Point, alt: bool) -> Held {
    let mut at = paths.clone();
    let (mut grab, mut pending) = (grab, None);
    match grab {
        Grab::Point { path, point } if alt => {
            // A press with Alt removes the point; a drag then moves nothing.
            if at.remove_point(path, point) {
                pending = Some(at.clone());
            }
            grab = Grab::Nothing;
        }
        Grab::Point { path, point } => {
            if (at.selected, at.point) != (Some(path), Some(point)) {
                (at.selected, at.point) = (Some(path), Some(point));
                pending = Some(at.clone());
            }
        }
        Grab::Line { path, after } => match at.insert_point(path, after, from) {
            Some(point) => {
                grab = Grab::Point { path, point };
                pending = Some(at.clone());
            }
            // A full path takes no more points.
            None => grab = Grab::Nothing,
        },
        Grab::Path { path } => {
            (at.selected, at.point) = (Some(path), None);
            pending = Some(at.clone());
            grab = Grab::Nothing;
        }
        Grab::Draw | Grab::Nothing => {}
    }
    Held { grab, start: at, pending, from, began: false }
}

/// The paths a drag to the document point `to` proposes; `None` when the press grabbed nothing a drag changes.
fn dragged(held: &Held, to: Point) -> Option<BlurPaths> {
    let mut next = held.start.clone();
    match held.grab {
        Grab::Point { path, point } => {
            // The point keeps its offset from the pointer, so it does not jump to it.
            let origin = next.to_document(*next.paths.get(path)?.points.get(point)?);
            let moved = next.from_document(Point::new(origin.x + to.x - held.from.x, origin.y + to.y - held.from.y));
            *next.paths.get_mut(path)?.points.get_mut(point)? = moved;
            (next.selected, next.point) = (Some(path), Some(point));
        }
        Grab::Draw => {
            if !next.add(held.from, to) {
                return None;
            }
        }
        Grab::Line { .. } | Grab::Path { .. } | Grab::Nothing => return None,
    }
    Some(next)
}

/// What the paths report: the edit of the paths.
#[derive(Debug)]
#[non_exhaustive]
pub struct BlurPathsOutput {
    /// The edit of the paths: a press that moves is one `Begin` to `Commit`; a click that adds or removes a point or
    /// selects, a nudge and a delete are a `Set`.
    pub edit: EditResponse<BlurPaths>,
    /// A press with Cmd (Ctrl) held, which the paths leave to the host: its tool acts on it (the momentary Zoom).
    pub ignored_press: Option<ToolPointer>,
}

impl Outcome for BlurPathsOutput {
    type Value = BlurPaths;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl Component for BlurPathsOverlay<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_deletes();
    type Style = BlurPathsStyle;
    type Output = BlurPathsOutput;

    fn style(cx: &StyleCx<'_>, _: BlurPathsOverlayStyleKey) -> BlurPathsStyle {
        BlurPathsStyle::of(cx)
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn bind(&mut self) -> Option<BindMut<'_, BlurPaths>> {
        Some(self.paths.reborrow())
    }

    /// The marks in grab order; the points are one roving group, Page Up and Page Down move its arrival.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let (Some(space), Some(paths)) = (canvas_space(&cx.env), cx.value()) else { return };
        if !paths.usable() {
            return;
        }
        let chosen = paths.selected.zip(paths.point);
        let mut any = false;
        for mark in marks(paths, &space.view, cx.style.grab, rect) {
            let cursor = mark.grab.cursor();
            let sense = Sense::DRAG | Sense::CLICK;
            match mark.grab {
                Grab::Point { path, point } => {
                    let part = cx
                        .part(mark.part, mark.shape)
                        .sense(sense | Sense::TAKE_FOCUS)
                        .priority(mark.priority)
                        .cursor(cursor)
                        .drag_cursor(cursor)
                        .focusable()
                        .deletes();
                    if chosen == Some((path, point)) {
                        part.selected();
                    }
                    any = true;
                }
                Grab::Draw => {
                    cx.part(mark.part, mark.shape)
                        .sense(sense)
                        .priority(mark.priority)
                        .cursor(cursor)
                        .drag_cursor(cursor)
                        .pointer_only("BlurPathsCommand::AddPath adds a path across the middle of the bounds");
                }
                _ => {
                    cx.part(mark.part, mark.shape).sense(sense).priority(mark.priority).cursor(cursor).drag_cursor(cursor).pointer_only(
                        "BlurPathsCommand::AddPoint adds a point to the selected path; Page Up and Page Down reach every path's points",
                    );
                }
            }
        }
        if any {
            cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let (Some(space), Some(paths)) = (canvas_space(&cx.env), cx.value().cloned()) else { return };
        if !paths.usable() {
            return;
        }
        self.run_pointer(cx, &space.view, &paths);
        let paths = cx.value().cloned().unwrap_or(paths);
        self.run_keys(cx, &space.view, &paths);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (Some(space), Some(paths)) = (canvas_space(&cx.env), cx.value()) else { return };
        if !paths.usable() {
            return;
        }
        let painter = ui.content_painter(cx);
        let draw = ui.draw();
        let (style, view, ppp) = (&cx.style, space.view, painter.pixels_per_point());
        let focused = cx.focus_visible().then(|| cx.active_part()).flatten().filter(|part| part.key == POINT).and_then(|part| part.index);
        let scene = Scene { painter: &painter, draw: &draw, style };
        // The selected path last, over the others.
        let order = (0..paths.paths.len()).filter(|index| paths.selected != Some(*index)).chain(paths.selected);
        for index in order {
            let Some(path) = paths.paths.get(index) else { continue };
            let points = screen_points(paths, &view, path);
            let selected = paths.selected == Some(index);
            scene.path(&points, selected);
            for (point, at) in points.iter().enumerate() {
                if selected {
                    if paths.point == Some(point) {
                        draw.marker(&style.marker, &Marker::filled(*at, style.marker.ring.egui()));
                    } else {
                        scene.handle(*at);
                    }
                }
                if focused == Some(slot(index, point)) {
                    let footprint = PaintShape::Rect(Rect::from_center_size(*at, Vec2::splat(2.0 * style.grab)), CornerRadius::from(style.grab));
                    painter.painter.extend(FocusRing::shapes(&style.focus, FocusKind::Halo, &footprint, ppp));
                }
            }
        }
    }

    /// One node per point, named by its path and its number, with its place as its value.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(paths) = cx.value() else { return };
        let words = cx.words::<BlurPathsWords>();
        let units = cx.env.units();
        for (index, path) in paths.paths.iter().enumerate() {
            for (point, place) in path.points.iter().enumerate() {
                let at = paths.to_document(*place);
                let value = words.position.fill(&[("x", units.pixels(at.x.round()).as_str()), ("y", units.pixels(at.y.round()).as_str())]);
                let node = access.node(POINT.at(slot(index, point)), Role::GRAPHICS_OBJECT);
                node.name = Name::Text(Self::name_of(cx, index, point, path.points.len()));
                node.numeric = Some(Numeric::empty(0.0..=0.0).settable(false).text(value));
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> BlurPathsOutput {
        BlurPathsOutput { edit: cx.edit_response(), ignored_press: self.ignored_press }
    }
}

/// What the paths are drawn with.
#[derive(Clone, Copy)]
struct Scene<'a> {
    painter: &'a ContentPainterCx<'a>,
    draw: &'a Draw<'a>,
    style: &'a BlurPathsStyle,
}

impl Scene<'_> {
    /// A point's handle: the marker's ring colour inside an edge of its halo.
    fn handle(&self, at: Pos2) {
        let shape = self.style.handle.outline(HandleShape::Circle, at, self.style.handle.side);
        self.draw.fill(&shape, self.style.marker.ring);
        self.draw.stroke(&shape, StrokeWidth::Thin, self.style.marker.halo);
    }

    /// A line along `points`: the marker's ring colour over its halo, thinner for a path that is not selected.
    fn line(&self, points: Vec<Pos2>, selected: bool) {
        let marker = &self.style.marker;
        let (over, under) = if selected { (StrokeWidth::Medium, StrokeWidth::Thick) } else { (StrokeWidth::Thin, StrokeWidth::Medium) };
        let halo = Stroke::new(self.draw.width(under), marker.halo.egui());
        let line = Stroke::new(self.draw.width(over), marker.ring.egui());
        self.painter.painter.extend(outline_with(halo, line, &[PaintShape::Path(points)]));
    }

    /// A path through `points` with the arrowhead at its end: the blur runs along the path, toward the arrow.
    fn path(&self, points: &[Pos2], selected: bool) {
        self.line(points.to_vec(), selected);
        let arrow = self.style.arrow;
        // The direction of the last line that has a length.
        let Some(&tip) = points.last() else { return };
        let along = points.iter().rev().skip(1).map(|from| tip - *from).find(|by| by.length() > f32::EPSILON).map(Vec2::normalized);
        let Some(along) = along.filter(|_| arrow.is_finite() && arrow > 0.0) else { return };
        let across = along.rot90() * (arrow / 2.0);
        self.line(vec![tip - along * arrow + across, tip, tip - along * arrow - across], selected);
    }
}

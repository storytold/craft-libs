//! [`CornerWidgets`]: the round widgets inside the corners of the host's shapes, a canvas control.

use super::geometry::{self, Widget};
use super::style::{CornerStyle, MIN_SIDE};
use super::words::CornerWords;
use super::{CornerEdit, CornerRef, CornerTarget};
use crate::geometry::fillet::fillet;
use crate::ui::object_view::ObjectView;
use crate::ui::transform::TransformReach;
use craft_behavior::kurbo::{Affine, Point, Vec2 as DocVec};
use craft_behavior::{
    CanvasView, HitLevel, HitPriority, HitShape, NavShape, PartKey, PointerButton, PressPhase, ResolveFor, Roving, Sense, Shape, resolve,
};
use craft_ui::canvas::{CanvasSpace, NUDGE, NUDGE_FAR, canvas_space, readout};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Remember as _, Role, WordSetCx as _,
};
use craft_ui::primitives::{Draw, PaintShape, StrokeWidth};
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeyUse};
use craft_ui::style::{DataColor, StyleCx};
use egui::{Pos2, Rect, Response, Vec2};

/// The part of one widget: `WIDGET.at(i)`, `i` counted over the shown widgets in target order, then corner order.
pub(super) const WIDGET: PartKey = PartKey::new("widget");

/// What a widget's part senses.
const WIDGET_SENSE: Sense = Sense::DRAG.union(Sense::CLICK).union(Sense::TAKE_FOCUS);

/// Where a widget's part stands among the parts under the pointer.
const WIDGET_PRIORITY: HitPriority = HitPriority::new(HitLevel::Handle, 0);

/// What the widgets report beyond the edit.
#[derive(Clone, Debug, Default)]
struct Report {
    change: Option<CornerEdit>,
    cycle_kind: Option<CornerRef>,
    activate: Option<CornerRef>,
}

/// The press being dragged: the widget it began on, the radius and the corner's step there, and the targets as they
/// were, so a host that applies the values live still gets every changed target's radii from the press.
#[derive(Clone, Debug, Default)]
struct Grab {
    corner: Option<CornerRef>,
    from: f64,
    step: Option<DocVec>,
    press: Point,
    targets: Vec<CornerTarget>,
}

/// One round widget inside each corner of the host's shapes, dragged to round them.
///
/// - Look: per shown corner a circle in `overlay.handle_fill`, outlined in `overlay.line`, with a dot in
///   `overlay.line`, at the centre of the corner's arc and at least the inset inside the corner. Hidden when a side
///   is shorter than the least side on screen or the corner's angle is wider than [`hide_above`](Self::hide_above).
/// - Pointer: a press within reach of a widget takes it (the nearest; of equal distances the first target's, so list
///   the topmost shape first). A drag sets the radius at the press plus the move projected on the corner's centre
///   step; every target takes that radius, each capped at its own maximum; ⌥ changes only the dragged corner of
///   `individual` targets. A click without movement changes nothing. While dragging the readout "R: 25.0 px" (in the
///   canvas's ruler units) follows the pointer; Escape puts the radii back. ⌥-click reports
///   [`cycle_kind`](CornerWidgetsOutput::cycle_kind) with [`kinds`](Self::kinds); a double press reports
///   [`activate`](CornerWidgetsOutput::activate).
/// - Keyboard: one Tab stop. Page Down and Page Up pick the next and previous widget; the arrows change the radius of
///   the picked widget's corner on every target by 1 (⇧ 10; up and right grow it), ⌥ that corner only; Enter reports
///   `activate`.
/// - AccessKit: one object per widget named "Corner i of n", valued "radius 12 px".
/// - Reach: with [`reach`](Self::reach) other than the whole box (`Shown`, or `MoveOnly`, which the widgets have no
///   move reach for) the widgets only paint, in the host's [`color`](Self::color) if it gives one: no part, no key, no
///   AccessKit object.
/// - Geometry is in document space and does not mirror right to left.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control)]
pub struct CornerWidgets<'a> {
    #[common]
    common: Common,
    targets: Bind<'a, Vec<CornerTarget>>,
    /// Whether ⌥-click cycles the corner kind.
    #[prop]
    kinds: bool,
    /// The widest inner angle whose corner shows a widget.
    #[prop(quantity = "degrees")]
    hide_above: f64,
    /// What of the widgets takes the pointer: `TransformReach::Shown` draws them and declares no part and takes no key,
    /// so the press reaches the tool; `MoveOnly`, with no move reach in the widgets, takes no press either.
    #[prop]
    reach: TransformReach,
    /// The widgets' outline and dot in the host's colour, else `overlay.line`.
    #[prop]
    color: Option<DataColor>,
    /// The targets are in an object's own coordinates (a clip's), which `transform` maps to the document: the corners,
    /// their radii and the drags are measured there, and the widgets are drawn and hit through it.
    #[prop(name = "object_transform")]
    object: Affine,
    report: Report,
}

impl<'a> CornerWidgets<'a> {
    /// The widgets of the host's `targets`, topmost first, named `label`.
    pub fn new(label: impl Into<Label>, targets: Bind<'a, Vec<CornerTarget>>) -> Self {
        CornerWidgets {
            common: Common::new(),
            targets,
            kinds: false,
            hide_above: Self::HIDE_ABOVE,
            reach: TransformReach::Box,
            color: None,
            object: Affine::IDENTITY,
            report: Report::default(),
        }
        .label(label)
    }

    /// The widest inner angle, in degrees, a widget shows at unless [`hide_above`](Self::hide_above) says otherwise.
    pub const HIDE_ABOVE: f64 = 180.0;

    /// The least distance, in screen points along each side of a right angle, a widget sits inside its corner, at every
    /// density.
    pub const INSET: f32 = 10.0;

    /// The corner of `targets` whose widget a press at the screen point `at` takes, with `reach` how far from a widget's
    /// centre a press still takes it (`ToolCx::reach`): none outside the canvas. It follows [`hide_above`](Self::hide_above) and
    /// [`object_transform`](Self::object_transform), and answers for a shown set too, without taking input.
    pub fn hit_corner(&self, targets: &[CornerTarget], view: &CanvasView, at: Pos2, reach: f32) -> Option<CornerRef> {
        if !view.rect.contains(at) {
            return None;
        }
        let widgets = geometry::widgets(targets, &ObjectView::new(*view, self.object), Self::INSET, MIN_SIDE, self.hide_above);
        let shapes: Vec<Shape<()>> = widgets
            .iter()
            .enumerate()
            .map(|(index, widget)| Shape::new(hit_shape(widget, reach), WIDGET_SENSE, (), Some(WIDGET.at(index as u64)), WIDGET_PRIORITY, 0))
            .collect();
        resolve(&shapes, at, ResolveFor::Press).map(|winner| widgets[winner.index].corner)
    }
}

/// Where a press takes `widget`, `reach` points around its centre.
fn hit_shape(widget: &Widget, reach: f32) -> HitShape {
    HitShape::circle(widget.at, reach)
}

/// What the widgets report: the edit of the targets and what the widgets ask the host to do.
#[derive(Debug)]
#[non_exhaustive]
pub struct CornerWidgetsOutput {
    /// The edit of the targets: a drag is one `Begin` to `Commit`; an arrow key is a `Set`. The host makes one
    /// history step for every target the value changes.
    pub edit: EditResponse<Vec<CornerTarget>>,
    /// The radii of every target the pass changed, for a host that applies the operation to its own types.
    pub change: Option<CornerEdit>,
    /// ⌥-click without drag on a widget, with [`kinds`](CornerWidgets::kinds) on: the corner whose
    /// [`CornerKind::next`](super::CornerKind::next) the host applies.
    pub cycle_kind: Option<CornerRef>,
    /// A double press on a widget, or Enter on the picked one: the host opens its Corners dialog for that corner.
    pub activate: Option<CornerRef>,
}

impl Outcome for CornerWidgetsOutput {
    type Value = Vec<CornerTarget>;

    fn response(&self) -> &Response {
        &self.edit.response
    }
}

impl CornerWidgets<'_> {
    /// Whether the widgets take presses and keys: only with the whole reach. The widgets have no move reach, so
    /// `MoveOnly` is a display as `Shown` is.
    fn takes_input(&self) -> bool {
        self.reach == TransformReach::Box
    }

    /// The widgets of the targets now, on screen.
    fn shown(&self, style: &CornerStyle, targets: Option<&Vec<CornerTarget>>, space: &CanvasSpace) -> Vec<Widget> {
        let view = self.view_of(space);
        targets.map_or_else(Vec::new, |targets| geometry::widgets(targets, &view, style.inset, style.min_side, self.hide_above))
    }

    /// The canvas view the targets are seen through.
    fn view_of(&self, space: &CanvasSpace) -> ObjectView {
        ObjectView::new(space.view, self.object)
    }

    /// The pointer on the widgets: grab, drag and the click reports.
    fn run_pointer(&mut self, cx: &mut Cx<'_, Self>, widgets: &[Widget], view: &ObjectView) {
        for (at, widget) in widgets.iter().enumerate() {
            let Some(result) = cx.part_if_declared(WIDGET.at(at as u64)) else { continue };
            let press = result.press;
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary && !press.mods.cmd => {
                    let targets = cx.value().cloned().unwrap_or_default();
                    let step = targets
                        .iter()
                        .find(|t| t.key == widget.corner.target)
                        .and_then(|t| t.corners.get(widget.corner.corner))
                        .and_then(|c| fillet(c.prev, c.vertex, c.next, 1.0))
                        .map(|f| f.step());
                    *cx.memory::<Grab>() =
                        Grab { corner: Some(widget.corner), from: widget.radius, step, press: view.to_object(start.origin), targets };
                }
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                    let grab = cx.memory::<Grab>().clone();
                    let (Some(corner), Some(step)) = (grab.corner, grab.step) else { continue };
                    if corner != widget.corner {
                        continue;
                    }
                    if matches!(press.phase, PressPhase::DragStart { .. }) {
                        cx.begin();
                    }
                    let radius = geometry::dragged_radius(grab.from, step, grab.press, view.to_object(pos));
                    let edit = geometry::drag_edit(&grab.targets, corner, radius, press.mods.alt);
                    cx.propose(geometry::apply(&grab.targets, &edit));
                    self.show_readout(cx, pos, radius);
                    self.report.change = Some(edit);
                }
                PressPhase::Release { start, pos, click, .. } if start.button == PointerButton::Primary => {
                    let grab = cx.memory::<Grab>().clone();
                    if grab.corner != Some(widget.corner) {
                        continue;
                    }
                    if click {
                        if press.mods.alt && self.kinds {
                            self.report.cycle_kind = Some(widget.corner);
                        } else if start.clicks >= 2 {
                            self.report.activate = Some(widget.corner);
                        }
                    } else {
                        // The release point is the gesture's last move: propose it and report it before the commit, so a
                        // host that applies `change` to its own types gets the last move too.
                        if let Some(step) = grab.step {
                            let radius = geometry::dragged_radius(grab.from, step, grab.press, view.to_object(pos));
                            let edit = geometry::drag_edit(&grab.targets, widget.corner, radius, press.mods.alt);
                            cx.propose(geometry::apply(&grab.targets, &edit));
                            self.report.change = Some(edit);
                        }
                        cx.commit();
                    }
                    *cx.memory::<Grab>() = Grab::default();
                }
                _ => {}
            }
        }
    }

    /// The readout beside the pointer while dragging: the radius in the canvas's ruler units.
    fn show_readout(&self, cx: &Cx<'_, Self>, at: egui::Pos2, radius: f64) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let words = cx.words::<CornerWords>();
        let text = space.rulers().x.format_value(&cx.env.units(), radius, 0.0);
        readout(cx, at, &[(Label::from(words.readout.as_str().to_owned()), text)]);
    }

    /// The keys of the focused widget: the arrows step the radius, Enter activates.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, widgets: &[Widget]) {
        let Some(at) = cx.active_part().filter(|part| part.key == WIDGET).and_then(|part| part.index) else { return };
        let Some(widget) = widgets.get(at as usize) else { return };
        let targets = cx.value().cloned().unwrap_or_default();
        if let Some((direction, mods)) = cx.intents().take_nudge() {
            let step = if mods.shift { NUDGE_FAR } else { NUDGE };
            // Up and right grow the radius; the screen's y axis points down.
            let radius = (widget.radius + f64::from(direction.x - direction.y) * step).max(0.0);
            let edit = geometry::drag_edit(&targets, widget.corner, radius, mods.alt);
            if !edit.targets.is_empty() {
                cx.set(geometry::apply(&targets, &edit));
                self.report.change = Some(edit);
            }
        }
        if matches!(cx.part_activated(WIDGET.at(at)), Some(FireSource::Key | FireSource::Access)) {
            self.report.activate = Some(widget.corner);
        }
    }
}

impl Component for CornerWidgets<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_moves().with_activate(ActivateKeys::Enter);
    type Style = CornerStyle;
    type Output = CornerWidgetsOutput;

    fn style(cx: &StyleCx<'_>, _: CornerWidgetsStyleKey) -> CornerStyle {
        CornerStyle::from_cx(cx)
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn bind(&mut self) -> Option<BindMut<'_, Vec<CornerTarget>>> {
        Some(self.targets.reborrow())
    }

    /// One drag part per shown widget at handle priority, in one roving group; Page Up and Page Down move the group's
    /// arrival and the arrows are the widget's nudge.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        if !self.takes_input() {
            return;
        }
        let widgets = self.shown(cx.style, cx.value(), &space);
        let reach = cx.style.reach;
        for (at, widget) in widgets.iter().enumerate() {
            cx.part(WIDGET.at(at as u64), hit_shape(widget, reach)).sense(WIDGET_SENSE).priority(WIDGET_PRIORITY).focusable();
        }
        if !widgets.is_empty() {
            cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        if !self.takes_input() {
            return;
        }
        let widgets = self.shown(cx.style, cx.value(), &space);
        self.run_pointer(cx, &widgets, &self.view_of(&space));
        self.run_keys(cx, &widgets);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let widgets = self.shown(cx.style, cx.value(), &space);
        let draw = ui.draw();
        for widget in &widgets {
            paint_widget(&draw, widget.at, cx.style, self.color);
        }
    }

    /// One object per widget, named "Corner i of n" and valued with its radius; under the control's automation key the
    /// widget at `i` (from 0, as the parts count them) is `<key>.widget.<i>`.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        if !self.takes_input() {
            return;
        }
        let widgets = self.shown(cx.style, cx.value(), &space);
        let (words, units) = (cx.words::<CornerWords>(), cx.env.units());
        let n = widgets.len().to_string();
        for (at, widget) in widgets.iter().enumerate() {
            let radius = space.rulers().x.format_value(&units, widget.radius, 0.0);
            let node = access.node(WIDGET.at(at as u64), Role::BUTTON);
            node.automation_key(&format!("widget.{at}"));
            node.name = Name::Text(words.corner.fill(&[("i", &(at + 1).to_string()), ("n", &n)]));
            node.value(words.value.fill(&[("radius", &radius)]));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> CornerWidgetsOutput {
        let Report { change, cycle_kind, activate } = self.report;
        CornerWidgetsOutput { edit: cx.edit_response(), change, cycle_kind, activate }
    }
}

/// Paints one round widget centred at `at`: the filled ring and its dot, the outline and dot in the host's `color`
/// else the style's. The one painter of the look, which the transform box's live-line midpoint shares.
// PLAN: the sheet's `CornerStyle::with_color(StyleColor)` cannot hold a host's `DataColor` (`StyleColor` has no public
// constructor from a colour), so the override is a parameter and `corner/style.rs` stays as it was.
pub(crate) fn paint_widget(draw: &Draw<'_>, at: Pos2, style: &CornerStyle, color: Option<DataColor>) {
    let ring = PaintShape::Circle(at, style.widget / 2.0);
    let dot = PaintShape::Circle(at, style.dot / 2.0);
    draw.fill(&ring, style.fill);
    match color {
        None => {
            draw.stroke(&ring, StrokeWidth::Medium, style.color);
            draw.fill(&dot, style.color);
        }
        Some(color) => {
            draw.stroke(&ring, StrokeWidth::Medium, color);
            draw.data_fill(&dot, color);
        }
    }
}

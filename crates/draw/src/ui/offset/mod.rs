//! [`OffsetHandles`]: draggable offsets of a closed outline, as a canvas control.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::kurbo::{Affine, Point, Vec2 as DocVec};
use craft_behavior::{AccessAction, HitLevel, HitPriority, HitShape, Metrics, NavShape, PartKey, PointerButton, PressPhase, Roving, Sense};
use craft_ui::canvas::{GestureSnap, canvas_snap, canvas_space, readout};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Numeric, Outcome, PaintUi, PartsCx,
    Pointer as _, Props as _, Remember as _, Role,
};
use craft_ui::primitives::{Dashes, FocusKind, FocusRing, PaintShape, StrokeWidth};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{FocusShape, KeyUse};
use craft_ui::style::{ComponentStyle, FocusLook, StyleColor, StyleCx};
use egui::{Pos2, Rect, Response, Vec2};

use crate::ui::object_view::ObjectView;

/// Each handle's part, indexed by its key.
pub(crate) const HANDLE: PartKey = PartKey::new("offset handle");

/// How much an Increment or a Decrement request of assistive technology changes a handle's value.
const STEP: f64 = 1.0;

/// The mark an offset handle is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OffsetMark {
    /// A circle.
    Circle,
    /// A diamond.
    Diamond,
}

/// Which side of the outline an offset handle's stem stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OffsetPlace {
    /// The top of the outline.
    Top,
    /// The bottom of the outline.
    Bottom,
}

/// One offset of a closed outline: a drag along the outward normal makes the value `value + rate × along`, clamped at
/// `min`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct OffsetHandle {
    /// The handle's key.
    pub key: u64,
    /// The handle's accessible name.
    pub name: Label,
    /// The offset's value.
    pub value: f64,
    /// The distance of the handle from the outline, in document units.
    pub distance: f64,
    /// How much the value changes per document unit along the normal; 1 by default.
    pub rate: f64,
    /// The least the value takes, if any.
    pub min: Option<f64>,
    /// The mark the handle is drawn with.
    pub mark: OffsetMark,
    /// The side its stem stands on.
    pub place: OffsetPlace,
}

impl OffsetHandle {
    /// A handle `key` named `name` with `value` at `distance` from the outline; `rate` 1 and no `min`.
    pub fn new(key: u64, name: impl Into<Label>, value: f64, distance: f64, mark: OffsetMark, place: OffsetPlace) -> Self {
        Self { key, name: name.into(), value, distance, rate: 1.0, min: None, mark, place }
    }

    /// The change of the value per document unit along the normal.
    pub fn rate(mut self, rate: f64) -> Self {
        self.rate = rate;
        self
    }

    /// The least the value takes.
    pub fn min(mut self, min: f64) -> Self {
        self.min = Some(min);
        self
    }
}

/// The style of the offset handles.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct OffsetHandlesStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The dashed offset contours, the stems and the handles: `overlay.line`.
    pub line: StyleColor,
    /// The radius of a handle's circle or diamond, in points.
    pub radius: f32,
    /// How far a handle stands out from the path, in points: the length of its stem.
    pub stem: f32,
    /// The hit radius of a handle: `size.hit.target`. Change it with `radius`.
    pub hit: f32,
    /// The length of a dash of an offset contour, and of the gap after it: `stroke.dash_gap`.
    pub dash: f32,
}

/// What [`OffsetHandles`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct OffsetHandlesOutput {
    /// This pass's edit of the handles.
    pub edit: EditResponse<Vec<OffsetHandle>>,
    /// The handle a drag changed this pass, with its new value.
    pub changed: Option<(u64, f64)>,
}

impl Outcome for OffsetHandlesOutput {
    type Value = Vec<OffsetHandle>;

    fn response(&self) -> &Response {
        &self.edit.response
    }
}

/// Dashed contours and handles on stems over the outline of a closed path. A drag is one gesture with a readout; Escape
/// restores; each handle is one slider node.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct OffsetHandles<'a> {
    #[common]
    common: Common,
    outline: &'a [Point],
    handles: Bind<'a, Vec<OffsetHandle>>,
    /// The outline is in an object's own coordinates (a clip's), which `transform` maps to the document: the offsets and
    /// their drags are measured there, and the handles are drawn and hit through it. Snapping stays the canvas's.
    #[prop(name = "object_transform")]
    object: Affine,
    changed: Option<(u64, f64)>,
}

#[derive(Clone, Debug, Default)]
struct Grip {
    key: u64,
    from: Point,
    normal: DocVec,
    start: Vec<OffsetHandle>,
    began: bool,
}

impl<'a> OffsetHandles<'a> {
    /// Handles named `label` over `outline`, editing `handles`.
    pub fn new(label: impl Into<Label>, outline: &'a [Point], handles: Bind<'a, Vec<OffsetHandle>>) -> Self {
        Self { common: Common::new(), outline, handles, object: Affine::IDENTITY, changed: None }.label(label)
    }
}

fn place(points: &[Point], handle: &OffsetHandle, view: &ObjectView, stem: f32) -> Option<(Point, DocVec, Pos2, Pos2)> {
    if points.len() < 3 {
        return None;
    }
    let index = match handle.place {
        OffsetPlace::Top => (0..points.len()).min_by(|&a, &b| points[a].y.total_cmp(&points[b].y)),
        OffsetPlace::Bottom => (0..points.len()).max_by(|&a, &b| points[a].y.total_cmp(&points[b].y)),
    }?;
    let unit = offset_contour(points, 1.0)[index] - points[index];
    let base = offset_contour(points, handle.distance)[index];
    let screen = view.to_screen(base);
    let direction = (view.to_screen(base + unit) - screen).normalized();
    Some((base, unit, screen, screen + direction * stem))
}

impl Component for OffsetHandles<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_moves();
    type Style = OffsetHandlesStyle;
    type Output = OffsetHandlesOutput;

    fn style(cx: &StyleCx<'_>, key: OffsetHandlesStyleKey) -> OffsetHandlesStyle {
        let _ = key;
        let handle = &cx.tokens.size.handle;
        let (radius, stem) = match cx.env::<crate::ui::PathHandles>() {
            crate::ui::PathHandles::Fine => (handle.md / 2.0, handle.md + handle.sm),
            _ => (handle.sm / 2.0, handle.md * 3.0),
        };
        OffsetHandlesStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            line: cx.color(cx.tokens.color.overlay.line),
            radius,
            stem,
            hit: cx.tokens.size.hit.target,
            dash: cx.tokens.stroke.dash_gap,
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn bind(&mut self) -> Option<BindMut<'_, Vec<OffsetHandle>>> {
        Some(self.handles.reborrow())
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let (Some(space), Some(handles)) = (canvas_space(&cx.env), cx.value().cloned()) else { return };
        let view = ObjectView::new(space.view, self.object);
        for handle in &handles {
            if let Some((_, _, _, at)) = place(self.outline, handle, &view, cx.style.stem) {
                cx.part(HANDLE.at(handle.key), HitShape::circle(at, cx.style.hit))
                    .sense(Sense::DRAG | Sense::TAKE_FOCUS)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    .focus_shape(FocusShape::Circle)
                    .focusable()
                    .nudges();
            }
        }
        cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let (Some(space), Some(shown)) = (canvas_space(&cx.env), cx.value().cloned()) else { return };
        let view = ObjectView::new(space.view, self.object);
        // PressStep emits drag phases from pointer events (behavior/src/press.rs); a second pass applies only its input.
        let mut held = cx.press_slot::<Grip>().clone();
        for handle in &shown {
            let Some(result) = cx.part_if_declared(HANDLE.at(handle.key)) else { continue };
            let press = result.press;
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    if let Some((_, normal, _, _)) = place(self.outline, handle, &view, cx.style.stem) {
                        held = Some(Grip { key: handle.key, from: view.to_object(start.origin), normal, start: shown.clone(), began: false });
                    }
                }
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                    let Some(grip) = held.as_mut().filter(|grip| grip.key == handle.key) else { continue };
                    if !grip.began {
                        cx.begin();
                        grip.began = true;
                    }
                    let mut to = space.view.to_doc(pos);
                    if let Some(snap) = canvas_snap(&cx.env) {
                        to = snap.point(to, press.mods, GestureSnap::default()).0;
                    }
                    let to = view.document_to_object(to);
                    let along = (to - grip.from).dot(grip.normal);
                    let mut next = grip.start.clone();
                    if let Some(target) = next.iter_mut().find(|target| target.key == grip.key) {
                        let value = target.value + target.rate * along;
                        target.value = target.min.map_or(value, |min| value.max(min));
                        self.changed = (target.value != handle.value).then_some((target.key, target.value));
                        readout(&*cx, pos, &[(target.name.clone(), format!("{:.1}", target.value))]);
                    }
                    cx.propose(next);
                }
                PressPhase::Release { .. } => {
                    if held.take().is_some_and(|grip| grip.began) {
                        cx.commit();
                    }
                }
                PressPhase::Cancel { .. } => held = None,
                _ => {}
            }
        }
        *cx.press_slot::<Grip>() = held;
        // Assistive technology sets a handle's value or steps it, whichever handle has the focus. A request during a drag
        // is dropped, and so is one for a handle that is no longer over the outline.
        let open = cx.resolved.enabled && !cx.resolved.read_only && cx.gesture().is_none();
        let mut next = None;
        for (at, handle) in shown.iter().enumerate() {
            let part = HANDLE.at(handle.key);
            let least = |value: f64| handle.min.map_or(value, |min| value.max(min));
            let mut asked = cx.intents().take_set_value_at(part).filter(|value| *value != handle.value).map(least);
            while let Some(request) = cx.intents().take_access_where(|request| {
                matches!(request.action, AccessAction::Increment | AccessAction::Decrement) && request.target == Some(part)
            }) {
                let from = asked.unwrap_or(handle.value);
                asked = Some(if request.action == AccessAction::Increment { least(from + STEP) } else { least(from - STEP).min(from) });
            }
            if let Some(value) = asked.filter(|value| open && *value != handle.value)
                && cx.part_if_declared(part).is_some()
            {
                next.get_or_insert_with(|| shown.clone())[at].value = value;
            }
        }
        if let Some(next) = next {
            cx.set(next);
            return;
        }
        if let Some(key) = cx.active_part().filter(|part| part.key == HANDLE).and_then(|part| part.index)
            && let Some((direction, mods)) = cx.intents().take_nudge()
            && let Some(handle) = shown.iter().find(|handle| handle.key == key)
            && let Some((_, normal, _, _)) = place(self.outline, handle, &view, cx.style.stem)
        {
            let doc = view.unmap_vec(direction);
            let sign = doc.dot(normal).signum();
            if sign != 0.0 {
                let mut next = shown.clone();
                if let Some(target) = next.iter_mut().find(|target| target.key == key) {
                    let value = target.value + sign * target.rate * if mods.shift { 10.0 } else { 1.0 };
                    target.value = target.min.map_or(value, |min| value.max(min));
                }
                cx.set(next);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (Some(space), Some(handles)) = (canvas_space(&cx.env), cx.value()) else { return };
        let painter = ui.content_painter(cx);
        let view = ObjectView::new(space.view, self.object);
        for handle in handles {
            let Some((_, _, base, at)) = place(self.outline, handle, &view, cx.style.stem) else { continue };
            if handle.distance != 0.0 {
                let mut points: Vec<_> = offset_contour(self.outline, handle.distance).into_iter().map(|p| view.to_screen(p)).collect();
                if let Some(first) = points.first().copied() {
                    points.push(first);
                }
                painter.dashed(&points, Dashes::even(cx.style.dash), StrokeWidth::Thin, cx.style.line.egui());
            }
            let draw = ui.draw();
            draw.stroke(&PaintShape::Path(vec![base, at]), StrokeWidth::Thin, cx.style.line);
            let radius = cx.style.radius;
            let shape = match handle.mark {
                OffsetMark::Circle => PaintShape::Circle(at, radius),
                OffsetMark::Diamond => PaintShape::Polygon(vec![
                    at + Vec2::new(0.0, -radius),
                    at + Vec2::new(radius, 0.0),
                    at + Vec2::new(0.0, radius),
                    at + Vec2::new(-radius, 0.0),
                ]),
            };
            draw.fill(&shape, cx.style.line);
            if cx.focus_visible() && cx.active_part().is_some_and(|part| part == HANDLE.at(handle.key)) {
                painter.painter.extend(FocusRing::shapes(&cx.style.focus, FocusKind::Halo, &shape, painter.pixels_per_point()));
            }
        }
    }

    /// A slider per handle over the outline; under the control's automation key the handle at `i` in the list is
    /// `<key>.offset.<i>`.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(handles) = cx.value() else { return };
        for (i, handle) in handles.iter().enumerate().filter(|(_, handle)| cx.part_if_declared(HANDLE.at(handle.key)).is_some()) {
            let node = access.node(HANDLE.at(handle.key), Role::SLIDER);
            node.automation_key(&format!("offset.{i}"));
            node.name = Name::Text(handle.name.as_str().to_owned());
            let numeric = Numeric::new(handle.value, handle.min.unwrap_or(f64::MIN)..=f64::MAX).step(STEP).text(format!("{:.1}", handle.value));
            node.numeric = Some(numeric);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> OffsetHandlesOutput {
        OffsetHandlesOutput { edit: cx.edit_response(), changed: self.changed }
    }
}

/// The contour of `points` moved outward by `by`.
pub(crate) fn offset_contour(points: &[Point], by: f64) -> Vec<Point> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    // Measured from the first point, so a small outline far from the origin keeps its turn direction.
    let area: f64 = points.windows(2).map(|pair| (pair[0] - points[0]).cross(pair[1] - points[0])).sum();
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    (0..n)
        .map(|i| {
            let tangent = points[(i + 1) % n] - points[(i + n - 1) % n];
            let length = tangent.hypot();
            if length == 0.0 { points[i] } else { points[i] + DocVec::new(tangent.y, -tangent.x) * (sign * by / length) }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{Point, offset_contour};
    use craft_ui::testing::trial;

    #[trial]
    fn a_small_contour_far_from_the_origin_moves_outward_for_either_winding() {
        for at in [0.0, 1e9] {
            let mut square = [(0.0, 0.0), (5.0, 0.0), (5.0, 5.0), (0.0, 5.0)].map(|(x, y)| Point::new(at + x, at + y));
            let centre = Point::new(at + 2.5, at + 2.5);
            for winding in ["clockwise", "counter-clockwise"] {
                for (point, moved) in square.iter().zip(offset_contour(&square, 1.0)) {
                    assert!(moved.distance(centre) > point.distance(centre) + 0.5, "{winding} at {at}: {point:?} to {moved:?}");
                }
                square.reverse();
            }
        }
    }
}

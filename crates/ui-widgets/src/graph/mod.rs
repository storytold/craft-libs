//! `NodeGraph`, `Node` and `NodeKind`.
//!
//! `NodeGraph` is a collection over a free layout: its items are `Node`s at positions the app stores, and it owns
//! the wires, which it draws under the nodes and registers as parts, with a selection of their own. Backdrops paint
//! under the nodes and notes and markers over them, apart from the node selection. Apps add kinds of node by
//! implementing `NodeKind`.

mod annotation;
#[cfg(feature = "suite")]
pub(crate) mod annotation_stories;
mod kind;
pub(crate) mod node;
#[cfg(feature = "suite")]
pub(crate) mod stories;

mod geometry;
#[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
#[doc(hidden)]
pub mod timings;
pub use annotation::{AnnotationEvent, AnnotationKey, AnnotationRect, Backdrop, Marker, Note};
use geometry::GeometryStore;
pub use kind::{
    NodeEvent, NodeFooter, NodeHeader, NodeId, NodeKind, NodeShape, NodeTextBounds, PortDirection, PortLabels, PortRef, PortSide, Wire, WireDrag,
    WireLook, WireRoute,
};
pub use node::{Node, NodeOutput, NodeStyle};

use crate::contract::{
    Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, DropKind, DropMark,
    DropOperation, DropTarget, Focus as _, LeadSource, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Remember as _, Role, RowState, SelectMode,
    Sizing, WordSetCx as _,
};
use crate::primitives::{DataWidth, HAlign, PaintShape, StrokeWidth, TextRun};
use crate::runtime::commands::FireSource;
use crate::runtime::focus::{KeepKeys, KeyUse};
use crate::style::{ComponentStyle, Flags, Stateful, States, StyleColor, StyleCx, TypeRole, UiTokens};
use annotation::Layers;
use craft_behavior::{
    Buttons, CanvasTransform, EditEvent, GestureId, HitLevel, HitPriority, HitShape, Intent, ItemLayout, ItemSource, KeyRole, Metrics, Mixed,
    NavShape, PartKey, PartRef, PointerButton, PressPhase, PressState, Roving, ScrollPos, Selection, SelectionChange, SelectionModel, Sense,
    SpatialLayout, Value,
};
use craft_keymap::Mods;
use craft_theme::Opacity;
use egui::{CornerRadius, Pos2, Rect, Response, Vec2};
use node::{port_center, port_reach, wire_ends};
use std::cell::{Cell, RefCell};

const WIRE: PartKey = PartKey::new("wire");
const WIRE_KEYS: KeyRole = KeyRole::new().moves(true).space(true).multi_select(true);

craft_ui::words! {
    /// Accessible graph wire names.
    struct GraphWords {
        wire: template "nodeGraph.wire" = "Wire {number}";
        named_wire: template "nodeGraph.namedWire" = "Wire from {source} to {target}";
    }
}

/// How many straight segments a wire's curve is cut into: its hit shape and its paint are the same polyline.
const CURVE_SEGMENTS: usize = 16;

/// How far a wire's control points reach along its side's normal, as a share of the span between its ends on that
/// axis.
const TENSION: f32 = 0.5;

/// The least reach of a wire's control points, in points, so a short or folded-back wire still leaves its port
/// along the side's normal.
const MIN_LEAD: f32 = 30.0;

/// How close in height, in points, the ends of an orthogonal wire that feeds back count as one row (`runs`).
const ONE_ROW: f32 = 1.0;

/// The outward normal of `side`.
fn normal(side: PortSide) -> Vec2 {
    match side {
        PortSide::Left => -Vec2::X,
        PortSide::Right => Vec2::X,
        PortSide::Top => -Vec2::Y,
        PortSide::Bottom => Vec2::Y,
    }
}

/// The side facing `side`: the side a loose wire's free end enters by.
fn opposite(side: PortSide) -> PortSide {
    match side {
        PortSide::Left => PortSide::Right,
        PortSide::Right => PortSide::Left,
        PortSide::Top => PortSide::Bottom,
        PortSide::Bottom => PortSide::Top,
    }
}

/// The cubic of `controls` cut into `CURVE_SEGMENTS` straight segments: the wire's hit shape and its paint.
/// Whether a primary press of the graph's own landed on a node, held for the press (`NodeGraph::sweep_marquee`).
#[derive(Clone, Copy, Default)]
struct MarqueeFrom {
    gesture: Option<GestureId>,
    on_node: bool,
}

/// Whether the polyline through `points` touches `rect`: a point inside it or a segment through it.
fn crosses(points: &[Pos2], rect: Rect) -> bool {
    points.iter().any(|point| rect.contains(*point)) || points.windows(2).any(|pair| segment_crosses(pair[0], pair[1], rect))
}

/// Whether the segment from `a` to `b` passes through `rect` (Liang-Barsky clipping).
fn segment_crosses(a: Pos2, b: Pos2, rect: Rect) -> bool {
    let d = b - a;
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for (p, q) in [(-d.x, a.x - rect.min.x), (d.x, rect.max.x - a.x), (-d.y, a.y - rect.min.y), (d.y, rect.max.y - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                low = low.max(t);
            } else {
                high = high.min(t);
            }
        }
    }
    low <= high
}

fn sampled([from, c1, c2, to]: [Pos2; 4]) -> Vec<Pos2> {
    (0..=CURVE_SEGMENTS)
        .map(|at| {
            let t = at as f32 / CURVE_SEGMENTS as f32;
            let u = 1.0 - t;
            (from.to_vec2() * (u * u * u) + c1.to_vec2() * (3.0 * u * u * t) + c2.to_vec2() * (3.0 * u * t * t) + to.to_vec2() * (t * t * t))
                .to_pos2()
        })
        .collect()
}

/// The four points a wire of `route` from `from` to `to` is built on: a curve's control points (`wire_controls`), or
/// for an orthogonal wire its ends and the points `MIN_LEAD` out from each along its side's normal. Every point of a
/// curve lies in their bounds; an orthogonal wire whose ends sit on one row detours past them (`runs`), so its bounds
/// take its corners as well (`geometry`).
fn route_controls(route: WireRoute, from: Pos2, from_side: PortSide, to: Pos2, to_side: PortSide) -> [Pos2; 4] {
    match route {
        WireRoute::Curve => wire_controls(from, from_side, to, to_side),
        WireRoute::Orthogonal => [from, from + normal(from_side) * MIN_LEAD, to + normal(to_side) * MIN_LEAD, to],
    }
}

/// The polyline of a wire of `route` on `controls` (`route_controls`): the wire's hit shape and its paint.
fn route_points(route: WireRoute, controls: [Pos2; 4]) -> Vec<Pos2> {
    match route {
        WireRoute::Curve => sampled(controls),
        WireRoute::Orthogonal => elbows(controls),
    }
}

/// The corners of an orthogonal wire from `from` to `to`, `out` and `into` being the points `MIN_LEAD` out from each
/// end along its side's normal. Ends on the left or right run horizontally out and in, with a vertical run between
/// (`runs`); ends on the top or bottom are the same turned a quarter. An end on a side of each kind takes one corner
/// where its runs meet, when that corner lies strictly ahead of both ends; otherwise (also when the corner is level
/// with an end, which would leave that end no run along its normal) it leaves along the first end's normal, turns
/// once to run level with the second end's lead point, and enters along its normal.
fn elbows([from, out, into, to]: [Pos2; 4]) -> Vec<Pos2> {
    let flip = |p: Pos2| Pos2::new(p.y, p.x);
    let ahead = |corner: Pos2, end: Pos2, lead: Pos2| (corner - end).dot(lead - end) > 0.0;
    let mut points = match ((out - from).y == 0.0, (into - to).y == 0.0) {
        (true, true) => runs([from, out, into, to]),
        (false, false) => runs([from, out, into, to].map(flip)).into_iter().map(flip).collect(),
        (true, false) => {
            let corner = Pos2::new(to.x, from.y);
            if ahead(corner, from, out) && ahead(corner, to, into) {
                vec![from, corner, to]
            } else {
                vec![from, out, Pos2::new(out.x, into.y), into, to]
            }
        }
        (false, true) => {
            let corner = Pos2::new(from.x, to.y);
            if ahead(corner, from, out) && ahead(corner, to, into) {
                vec![from, corner, to]
            } else {
                vec![from, out, Pos2::new(into.x, out.y), into, to]
            }
        }
    };
    // Ends at one height leave a middle run of no length.
    points.dedup();
    points
}

/// The corners of an orthogonal wire between ends on the left or right side, as `elbows` takes them.
///
/// When both ends face the same way, the vertical run stands at the lead point further out, so ends stacked at one x
/// still leave their nodes. When the middle between the ends lies strictly ahead of both, the wire runs horizontally
/// out of `from`, vertically at that middle, and horizontally into `to`. Otherwise the input lies behind the output (a
/// wire that feeds back to the left) or at its very x, where the middle would leave neither end a run: the wire leaves the
/// output along its normal to its lead point, runs vertically to the middle height between the ends, across to the
/// input's lead point, and vertically to the input's height before it enters. The detour keeps both ends leaving and
/// entering their ports the way a forward wire does, instead of running back through the output's own node. Ends on
/// one row (less than `ONE_ROW` apart) have no middle height of their own: the across run would lie on their row and
/// double back over both leads, so it runs `MIN_LEAD` below the lower end instead (right of the column, turned a
/// quarter). The wire does not route around nodes.
fn runs([from, out, into, to]: [Pos2; 4]) -> Vec<Pos2> {
    let middle = (from.x + to.x) / 2.0;
    let ahead = |x: f32, end: Pos2, lead: Pos2| (x - end.x) * (lead.x - end.x) > 0.0;
    if (out.x - from.x) * (into.x - to.x) > 0.0 {
        let x = if out.x > from.x { out.x.max(into.x) } else { out.x.min(into.x) };
        vec![from, Pos2::new(x, from.y), Pos2::new(x, to.y), to]
    } else if ahead(middle, from, out) && ahead(middle, to, into) {
        vec![from, Pos2::new(middle, from.y), Pos2::new(middle, to.y), to]
    } else {
        let height = if (from.y - to.y).abs() < ONE_ROW { from.y.max(to.y) + MIN_LEAD } else { (from.y + to.y) / 2.0 };
        vec![from, out, Pos2::new(out.x, height), Pos2::new(into.x, height), into, to]
    }
}

/// Writes `edit` of the value `bind` holds as one set event, when it changes the value. A given binding is not
/// written (`BindMut::write`).
fn edit_selection<T: Value + Clone + Default + PartialEq, C: Component>(mut bind: BindMut<'_, T>, cx: &mut Cx<'_, C>, edit: impl FnOnce(&mut T)) {
    let before = match bind.read(cx) {
        Some(Mixed::Same(held)) => held,
        _ => T::default(),
    };
    let mut after = before.clone();
    edit(&mut after);
    if after != before {
        let label = cx.label_arc();
        let _ = bind.write(cx, &EditEvent::set(Mixed::Same(before), after, label, None));
    }
}

/// The one value `bind` holds, read through `cx` so a kept binding reads what its memory holds; `None` without a
/// binding, for a mixed value, and for a kept binding that holds nothing yet.
fn read_held<T: Value + Clone, C: Component>(bind: Option<&mut Bind<'_, T>>, cx: &mut Cx<'_, C>) -> Option<T> {
    match bind?.reborrow().read(cx) {
        Some(Mixed::Same(held)) => Some(held),
        _ => None,
    }
}

/// The selections the graph's bindings hold this pass. `update` reads them, kept bindings included, and leaves a copy
/// in the graph's shown slot, where `parts`, which runs before `update` and cannot read a kept binding, finds them.
/// The node selection is not among them: the collection reads and writes it only where the caller holds it.
#[derive(Clone, Debug, Default)]
struct Held {
    wires: Option<Selection<u64>>,
    active_wire: Option<u64>,
    annotation: Option<AnnotationKey>,
    /// The port a wire released in the last pass goes to, which delivers it in this one (`NearPorts::aimed`).
    aimed: Option<PortRef>,
}

/// The one value `bind` holds when the caller holds it, else `kept`: what `update` last read from a kept binding.
/// `None` without a binding and for a mixed value.
fn shown<T: Value + Clone>(bind: Option<&mut Bind<'_, T>>, kept: Option<T>) -> Option<T> {
    match bind?.reborrow().get() {
        Some(Mixed::Same(held)) => Some(held),
        Some(Mixed::Mixed) => None,
        None => kept,
    }
}

/// The style of a node graph: the wires' colour at rest, under the pointer and selected, the colour of a wire that
/// touches a selected node, and the annotations' looks.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NodeGraphStyle {
    #[style(metrics)]
    metrics: Metrics,
    wire: Stateful<StyleColor>,
    /// The wire a drag is making.
    loose: StyleColor,
    /// The edge of a backdrop.
    backdrop_edge: Stateful<StyleColor>,
    /// The type role of a node's title.
    title_role: TypeRole,
    /// The type role of an annotation's text.
    text_role: TypeRole,
    /// The ink of a note's text.
    note_text: Stateful<StyleColor>,
    /// The ink of a marker.
    marker: StyleColor,
    /// The corners of a selected marker's outline.
    marker_radius: CornerRadius,
    /// The ink of a backdrop's resize grip.
    grip: StyleColor,
    /// How far from a port's centre the port's own node takes a wire, in document units.
    port_reach: f32,
    /// How far from a port's centre a wire released near it still connects, in screen points at any zoom.
    drop_reach: f32,
    /// The least size a backdrop resizes to.
    backdrop_min: Vec2,
    /// The side of a backdrop's resize grip.
    grip_side: f32,
    /// The ink of a wire that touches a selected node and is not itself selected.
    hot: StyleColor,
    /// The ink of a dimmed wire (`WireLook::dimmed`): the resting wire's tone, faded toward whatever lies under it.
    dimmed: StyleColor,
    /// How far an outside port name stands from its port, and the plate's margin around it.
    label_gap: f32,
    label_pad: f32,
    /// The size of a footer's caption role, which `NodeTextBounds` keeps on screen.
    caption_size: f32,
    /// The ink of a footer's caption.
    caption: StyleColor,
}

/// A graph of nodes at stored positions, joined by wires. `positions` and `kinds` are indexed by `NodeId`.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(collection, probe(NodeGraph<'static, ()>))]
pub struct NodeGraph<'a, E: 'static = ()> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    drops: Vec<DropKind<'a, NodeId>>,
    wires: &'a [Wire],
    kinds: &'a [&'a dyn NodeKind<E>],
    positions: &'a [Rect],
    geometry: GeometryStore,
    geometry_changes: Option<(u64, &'a [NodeId])>,
    /// Reuse a spatial layout in collection source order. The host can update individual rows between frames.
    #[prop]
    row_layout: Option<SpatialLayout>,
    /// Collect frame phase durations in the fixture that owns this graph.
    #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
    #[prop]
    frame_timings: Option<&'a Cell<timings::FrameWork>>,
    declared_wires: Vec<usize>,
    /// The selection, owned by the app.
    #[prop]
    selection: Option<Bind<'a, Selection<NodeId>>>,
    /// The wires selected, by `Wire::id`: a plain click selects one alone and clears the nodes; Shift adds, Cmd
    /// toggles; a secondary press on an unselected wire selects it alone; a plain press on a node or on empty space
    /// clears the wires. With the graph focused, Tab can enter the wire group, arrows move between its wires, and
    /// Space or Enter selects the focused wire alone and clears the nodes; Control+Space toggles it on every platform and
    /// keeps the nodes. Without this binding no wire is selected.
    #[prop]
    wire_selection: Option<Bind<'a, Selection<u64>>>,
    /// When the ports' names show; it reaches every node.
    #[prop]
    port_labels: PortLabels,
    /// The sizes on screen the nodes' titles and footers stay between at any zoom; it reaches every node.
    #[prop]
    text_bounds: NodeTextBounds,
    zoom: CanvasTransform,
    /// A bare Tab on the focused graph stays in it instead of moving focus to the next stop, so a command around the
    /// graph bound to Tab (a node search) runs; Shift+Tab still moves focus back.
    #[prop]
    keeps_tab: bool,
    /// The path every wire takes between its ports: a curve by default, or straight runs at right angles. A wire's
    /// paint and its hit shape are the same polyline either way, and so is the wire a drag is making.
    #[prop]
    wire_route: WireRoute,
    /// The backdrops, which paint first under the items.
    #[prop]
    backdrops: &'a [Backdrop<'a>],
    /// The notes, over the parts.
    #[prop]
    notes: &'a [Note<'a>],
    /// The markers, one sub-level above the notes.
    #[prop]
    markers: &'a [Marker<'a>],
    /// The selected annotation, apart from the node selection: one at a time.
    #[prop]
    annotation_selection: Option<Bind<'a, Option<AnnotationKey>>>,
    /// What the wires reported this pass.
    wire_events: Vec<WireEvent>,
    /// What the annotations reported this pass.
    annotation_events: Vec<AnnotationEvent>,
    /// Where the annotations' parts lie this pass, as `parts` declared them.
    annotation_rects: Vec<AnnotationRect>,
    /// The selections the bindings hold, as `parts` and then `update` read them this pass.
    held: Held,
    /// The marquee a drag from empty space sweeps this pass, on screen, and the nodes it selects with the drag's
    /// modifiers: `finish` reports them as the pointer's selection.
    marquee: Option<(Rect, Option<Vec<NodeId>>, Mods)>,
    /// The node the pointer is over this pass, as `dress` saw it: its outside port names show.
    hovered: Cell<Option<NodeId>>,
    /// The wire dropped near a port this pass (`NearPorts`): `finish` reports it as its node's own event.
    near_drop: Option<NearDrop>,
    /// Whether the source of this pass shows each node, by `NodeId`; `None` when it shows them all. `filtered` records it.
    shown: RefCell<Option<Vec<bool>>>,
}

/// What a wire released near a port connects.
struct NearDrop {
    from: PortRef,
    to: PortRef,
    /// The port the wire was dropped near.
    port: PortRef,
    op: DropOperation,
    detached: Option<u64>,
}

/// The graph takes a wire no port lies under, for the nearest port that can take it within `drop_reach` on screen: a
/// port's own reach shrinks with the zoom, so at a distant zoom only a release on its very centre would connect. A
/// port under the pointer is its node's to accept or refuse (`PortsTarget`). A node the source leaves out has no ports
/// here.
struct NearPorts<'g, 'a, E: 'static> {
    graph: &'g NodeGraph<'a, E>,
    origin: Pos2,
    /// The reach of a port's own node, in screen points.
    port_reach: f32,
    drop_reach: f32,
    /// The port the release picked. The drop comes a pass after the release, when the app may have moved the nodes: it
    /// goes to this port or to none.
    aimed: Option<PortRef>,
    /// The port this pass picked.
    picked: Cell<Option<PortRef>>,
}

impl<E: 'static> DropTarget<WireDrag> for NearPorts<'_, '_, E> {
    type Drop = NearDrop;

    fn accept(&self, wire: &WireDrag, at: Pos2, op: DropOperation) -> Option<NearDrop> {
        let mut nearest: Option<(f32, NearDrop)> = None;
        let shown = self.graph.shown.borrow();
        for (index, kind) in self.graph.kinds.iter().enumerate() {
            if shown.as_ref().is_some_and(|shown| !shown.get(index).copied().unwrap_or(false)) {
                continue;
            }
            let node = NodeId::new(u32::try_from(index).ok()?);
            for port in 0..kind.port_count() {
                let here = PortRef::new(node, port);
                if self.aimed.is_some_and(|aimed| aimed != here) {
                    continue;
                }
                let Some(center) = self.graph.port_in_body(self.origin, here) else { continue };
                let distance = self.graph.to_layer(self.origin, center).distance(at);
                if self.aimed.is_none() && distance <= self.port_reach {
                    return None;
                }
                if distance > self.drop_reach || nearest.as_ref().is_some_and(|(least, _)| *least <= distance) {
                    continue;
                }
                if let Some((from, to)) = wire_ends(wire, here, kind.port_direction(port)) {
                    nearest = Some((distance, NearDrop { from, to, port: here, op, detached: wire.detached }));
                }
            }
        }
        let nearest = nearest.map(|(_, drop)| drop);
        self.picked.set(nearest.as_ref().map(|drop| drop.port));
        nearest
    }

    fn mark(&self, drop: &NearDrop) -> DropMark {
        let center = self.graph.port_in_body(self.origin, drop.port).map_or(self.origin, |center| self.graph.to_layer(self.origin, center));
        DropMark::Into(Rect::from_center_size(center, Vec2::splat(2.0 * self.port_reach)))
    }
}

/// What a `NodeGraph` reports: each family's events, in order.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the graph's events"]
pub struct NodeGraphResponse<E> {
    /// The collection's response and its events, with the nodes' own.
    pub collection: CollectionResponse<NodeId, NodeEvent<E>>,
    /// What the wires reported.
    pub wires: Vec<WireEvent>,
    /// What the annotations reported.
    pub annotations: Vec<AnnotationEvent>,
    /// Where the part of each annotation shown lies, backdrops, then notes, then markers, in slice order.
    pub annotation_rects: Vec<AnnotationRect>,
}

impl<E> Outcome for NodeGraphResponse<E> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.collection.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.collection.story_facts()
    }
}

/// What a wire of the graph reports.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum WireEvent {
    /// A double click on the wire, at a point in document units.
    #[non_exhaustive]
    DoubleClicked {
        /// The wire's id.
        wire: u64,
        /// Where, in document units.
        at: Pos2,
    },
    /// The context menu was asked for on the wire, at a screen point.
    #[non_exhaustive]
    ContextMenu {
        /// The wire's id.
        wire: u64,
        /// Where the menu opens.
        at: Pos2,
    },
    /// A primary press on the wire moved past the slop; reported once, at a point in document units.
    #[non_exhaustive]
    Pulled {
        /// The wire's id.
        wire: u64,
        /// Where, in document units.
        at: Pos2,
    },
}

/// The control points of the cubic from `from` to `to`: each end leads along its side's outward normal by the span
/// between the ends on that normal's axis times the tension, and never less than `MIN_LEAD` points.
pub fn wire_controls(from: Pos2, from_side: PortSide, to: Pos2, to_side: PortSide) -> [Pos2; 4] {
    let lead = |side: PortSide| {
        let normal = normal(side);
        normal * ((to - from).dot(normal).abs() * TENSION).max(MIN_LEAD)
    };
    [from, from + lead(from_side), to + lead(to_side), to]
}

impl<'a, E: 'static> NodeGraph<'a, E> {
    /// A graph of the nodes at `positions` (their rects from the graph's top left, in document units) of the
    /// `kinds`, joined by `wires`.
    pub fn new(positions: &'a [Rect], kinds: &'a [&'a dyn NodeKind<E>], wires: &'a [Wire]) -> Self {
        let zoom = CanvasTransform::new(1.0, Vec2::ZERO);
        // No ground of its own: the graph lies on its host's surface, so a canvas's grid under it shows through.
        let props = ContainerProps::new().arena(true).sizing(Sizing::Fill);
        let items = CollectionProps::new().select(SelectMode::Multi);
        NodeGraph {
            common: Common::new(),
            props,
            items,
            drops: Vec::new(),
            wires,
            kinds,
            positions,
            geometry: Default::default(),
            geometry_changes: None,
            row_layout: None,
            #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
            frame_timings: None,
            declared_wires: Vec::new(),
            selection: None,
            wire_selection: None,
            port_labels: PortLabels::default(),
            text_bounds: NodeTextBounds::default(),
            zoom,
            keeps_tab: false,
            wire_route: WireRoute::Curve,
            backdrops: &[],
            notes: &[],
            markers: &[],
            annotation_selection: None,
            wire_events: Vec::new(),
            annotation_events: Vec::new(),
            annotation_rects: Vec::new(),
            held: Held::default(),
            marquee: None,
            hovered: Cell::new(None),
            near_drop: None,
            shown: RefCell::new(None),
        }
    }

    /// Retain the endpoint index across frames. Increment the revision when wiring, stable keys
    /// or node order change. Include every moved, resized or port-edited node in the dirty list.
    #[must_use]
    pub fn geometry_changes(mut self, topology_revision: u64, dirty_nodes: &'a [NodeId]) -> Self {
        self.geometry_changes = Some((topology_revision, dirty_nodes));
        self
    }

    /// Takes the drops of `kind` from drags that did not start in the graph; kinds given earlier come first. A kind
    /// at `DropPlace::Spot` reports where in the graph it was dropped.
    #[must_use]
    pub fn takes_drop(mut self, kind: DropKind<'a, NodeId>) -> Self {
        self.drops.push(kind);
        self
    }

    /// Shows the nodes zoomed and moved by `zoom`, so their inline controls keep working at any scale. Inside a
    /// `Canvas`, pass the canvas space's `view.layer_transform()`, so the nodes sit where the canvas draws.
    #[must_use]
    pub fn zoom(mut self, zoom: CanvasTransform) -> Self {
        self.props = self.props.transform(zoom);
        self.zoom = zoom;
        self
    }

    /// A port's position in the rows' space: the node's place from the graph's top left at `origin` plus the kind's
    /// `port_offset`, in document units. The one function behind the wires' parts, their paint and the loose wire.
    fn port_in_body(&self, origin: Pos2, port: PortRef) -> Option<Pos2> {
        let rect = self.positions.get(port.node.0 as usize)?;
        let kind = self.kinds.get(port.node.0 as usize).filter(|kind| port.port < kind.port_count())?;
        Some(origin + port_center(*kind, *rect, port.port).to_vec2())
    }

    /// A point of the rows' space in the graph's layer, where the pointer and the loose wire are: through the zoom.
    fn to_layer(&self, origin: Pos2, at: Pos2) -> Pos2 {
        origin + self.zoom.to_layer((at - origin).to_pos2()).to_vec2()
    }

    /// The side of its node a port sits on, as the node's kind places it.
    fn port_side(&self, port: PortRef) -> Option<PortSide> {
        Some(self.kinds.get(port.node.0 as usize).filter(|kind| port.port < kind.port_count())?.port_side(port.port))
    }

    fn local_clip(&self, origin: Pos2, clip: Rect) -> Rect {
        let scale = self.zoom.scale.max(f32::MIN_POSITIVE);
        let local = |p: Pos2| ((p - origin - self.zoom.offset) / scale).to_pos2();
        // Keep the hit halo and the one-device-pixel minimum stroke at overview zoom.
        Rect::from_two_pos(local(clip.min), local(clip.max)).expand((12.0 / scale).max(craft_behavior::hit::LINE_REACH))
    }

    /// A primary drag from empty space sweeps a marquee: the nodes it touches and the wires it crosses become the
    /// selection, or join it with Shift or Cmd held. The collection's own press reads on screen; the nodes and wires lie
    /// in the rows' space, through the zoom. A drag that starts on a node moves it and sweeps nothing.
    fn sweep_marquee(&mut self, cx: &mut Cx<'_, Self>, own: PressState) {
        let (PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. }) = own.phase else { return };
        let origin = cx.rect.min;
        let to_rows = |at: Pos2| origin + ((at - origin - self.zoom.offset) / self.zoom.scale.max(f32::MIN_POSITIVE));
        let (from, to) = (to_rows(start.origin), to_rows(pos));
        let local_from = (from - origin).to_pos2();
        if start.button != PointerButton::Primary {
            return;
        }
        // Whether the press landed on a node is read where the nodes lay at the drag's start and held for the press:
        // the app moves a dragged node under the pointer, so a later pass may find its start point outside it.
        let gesture = GestureId::new(start.time.to_bits());
        let on_node = self.geometry.get().nodes.hit(local_from, ScrollPos::default()).is_some();
        let held = cx.press_slot::<MarqueeFrom>();
        if matches!(own.phase, PressPhase::DragStart { .. }) || held.is_none_or(|kept| kept.gesture != Some(gesture)) {
            *held = Some(MarqueeFrom { gesture: Some(gesture), on_node });
        }
        if held.is_some_and(|kept| kept.on_node) {
            return;
        }
        let swept = Rect::from_two_pos(from, to).translate(-origin.to_vec2());
        let keep = own.mods.shift || own.mods.cmd;
        let mut nodes: Vec<NodeId> =
            if keep { self.selection.as_ref().and_then(Bind::value).map(|held| held.items.clone()).unwrap_or_default() } else { Vec::new() };
        let mut hits = Vec::new();
        self.geometry.get().nodes.intersecting(swept, &mut hits);
        for at in hits {
            let id = NodeId::new(at as u32);
            if !nodes.contains(&id) {
                nodes.push(id);
            }
        }
        let held = self.selection.as_ref().and_then(Bind::value).map(|held| held.items.clone()).unwrap_or_default();
        let changed = (held != nodes).then(|| nodes.clone());
        if let Some(bind) = self.selection.as_mut() {
            let picked = nodes.clone();
            edit_selection(bind.reborrow(), cx, |all: &mut Selection<NodeId>| *all = Selection::new(picked, None, None));
        }
        self.marquee = Some((Rect::from_two_pos(start.origin, pos), changed, own.mods));
        let crossed: Vec<u64> = {
            let cache = self.geometry.get();
            cache.wires_in(swept).into_iter().filter(|&i| cache.points(i).is_some_and(|p| crosses(p, swept))).map(|i| self.wires[i].id).collect()
        };
        // A kept wire selection reads what its memory holds, as `press_wire` reads it.
        let before = read_held(self.wire_selection.as_mut(), cx).unwrap_or_default();
        let Some(bind) = self.wire_selection.as_mut() else { return };
        let mut wires = if keep { before.clone() } else { Selection::default() };
        for id in crossed {
            if !wires.contains(&id) {
                wires.items.push(id);
            }
        }
        if before != wires {
            edit_selection(bind.reborrow(), cx, |all: &mut Selection<u64>| *all = wires);
        }
    }

    /// The annotation layers, handed the graph's own slices.
    fn layers(&self) -> Layers<'a> {
        Layers::of(self)
    }

    /// A press on wire `id`, with `mods`: a plain primary press selects it alone, Shift adds it, Cmd toggles it; a
    /// secondary press selects an unselected wire alone and keeps a selected one's selection. The nodes are cleared
    /// unless a primary press holds Shift or Cmd or a secondary press keeps the selection.
    fn press_wire(&mut self, cx: &mut Cx<'_, Self>, id: u64, mods: Mods, secondary: bool) {
        let held = read_held(self.wire_selection.as_mut(), cx).is_some_and(|wires| wires.contains(&id));
        let (adds, toggles) = (!secondary && mods.shift, !secondary && mods.cmd);
        if let Some(bind) = self.wire_selection.as_mut() {
            edit_selection(bind.reborrow(), cx, |wires: &mut Selection<u64>| {
                if toggles || (adds && !held) {
                    wires.apply(SelectionChange::Toggle(id));
                } else if !(adds || (secondary && held)) {
                    wires.apply(SelectionChange::Set(vec![id]));
                }
            });
        }
        if !(adds || toggles || (secondary && held))
            && let Some(nodes) = self.selection()
        {
            edit_selection(nodes, cx, |nodes: &mut Selection<NodeId>| *nodes = Selection::default());
        }
    }

    fn wire_name(&self, wire: &Wire, words: &GraphWords) -> String {
        let endpoint = |port: PortRef| {
            self.kinds.get(port.node.0 as usize).map(|kind| {
                let name = kind.port_name(port.port);
                if name.is_empty() { kind.title().to_owned() } else { name }
            })
        };
        match (endpoint(wire.from), endpoint(wire.to)) {
            (Some(source), Some(target)) if !source.is_empty() && !target.is_empty() => {
                words.named_wire.fill(&[("source", &source), ("target", &target)])
            }
            _ => words.wire.fill(&[("number", &wire.id.to_string())]),
        }
    }

    fn wire_activation(cx: &mut Cx<'_, Self>, part: PartRef) -> Option<Mods> {
        let enter = cx.take_part_key_activation(part).map(|activation| activation.mods);
        let mut space = None;
        if cx.active_part() == Some(part) {
            let select = cx.intents().take(Intent::Space);
            let toggle = cx.intents().take(Intent::TogglePick);
            space = if toggle { Some(Mods::CMD) } else { select.then_some(Mods::NONE) };
        }
        if !cx.resolved.enabled {
            return None;
        }
        enter.or(space).or_else(|| (cx.part_activated(part) == Some(FireSource::Access)).then_some(Mods::NONE))
    }
}

impl<E: 'static> Component for NodeGraph<'_, E> {
    const ROLE: Role = Role::GROUP;
    type Style = NodeGraphStyle;
    type Output = NodeGraphResponse<E>;

    fn keys(&self) -> KeyUse {
        if self.keeps_tab { Self::KEYS.with_keep(KeepKeys::Tab) } else { Self::KEYS }
    }

    fn style(cx: &StyleCx<'_>, _: NodeGraphStyleKey<E>) -> NodeGraphStyle {
        let color = &cx.tokens.color;
        let (rest, hover, accent) = (cx.color(color.line.mark), cx.color(color.text.normal), cx.color(color.accent.indicator));
        let edge = cx.color(color.line.border);
        NodeGraphStyle {
            metrics: Metrics::new(),
            wire: Stateful::new(rest).off(States::new(rest, hover, hover, rest)).when(Flags::SELECTED, accent).when(Flags::FOCUS_VISIBLE, hover),
            loose: accent,
            backdrop_edge: Stateful::new(edge).when(Flags::SELECTED, accent),
            title_role: TypeRole::Heading,
            text_role: TypeRole::Body,
            note_text: Stateful::new(cx.color(color.text.normal)).when(Flags::SELECTED, accent),
            marker: accent,
            marker_radius: UiTokens::corner(cx.tokens.shape.radius.sm),
            grip: cx.color(color.text.muted),
            port_reach: port_reach(cx),
            drop_reach: cx.tokens.size.hit.target,
            backdrop_min: Vec2::splat(2.0 * cx.tokens.size.hit.target),
            grip_side: cx.tokens.size.handle.md,
            hot: accent,
            dimmed: cx.color(color.line.mark.faded(Opacity::DISABLED)),
            label_gap: cx.handle().side / 2.0 + cx.control().pad_x,
            label_pad: cx.control().pad_x / 2.0,
            caption_size: cx.tokens.typography.get(TypeRole::Caption).size,
            caption: cx.color(color.text.muted),
        }
    }

    /// The annotations' parts, then each wire as a polyline part in the rows' space at `Edge` priority, through the
    /// zoom with the nodes: a press on a port beats the wire, which sits under the nodes and over the backdrops, so a
    /// press inside a backdrop reaches it. A wire in `wire_selection` carries `Flags::SELECTED`, so it resolves to its
    /// on look.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let origin = rect.min;
        self.geometry = cx.recall::<GeometryStore>();
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        let geometry = timings::span(self.frame_timings, |work| &mut work.geometry);
        self.geometry.get().sync(self);
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        drop(geometry);
        let kept = cx.recall::<Held>();
        self.held = Held {
            active_wire: kept.active_wire,
            wires: shown(self.wire_selection.as_mut(), kept.wires),
            annotation: shown(self.annotation_selection.as_mut(), Some(kept.annotation)).flatten(),
            aimed: kept.aimed,
        };
        let shown = self.layers().parts(origin, cx);
        self.annotation_rects = shown
            .into_iter()
            .map(|(key, body)| AnnotationRect {
                key,
                graph: body.translate(-origin.to_vec2()),
                screen: Rect::from_two_pos(self.to_layer(origin, body.min), self.to_layer(origin, body.max)),
            })
            .collect();
        let selected = self.held.wires.as_ref();
        let words = self.wire_selection.is_some().then(|| cx.words::<GraphWords>());
        let sense = Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK;
        let sense = if words.is_some() { sense | Sense::FOCUS } else { sense };
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        let wires = timings::span(self.frame_timings, |work| &mut work.wire_hits);
        let cache = self.geometry.get();
        self.declared_wires = cache.wires_in(self.local_clip(origin, cx.clip));
        if let Some(i) = self.held.active_wire.and_then(|id| cache.by_id.get(&id)).copied()
            && self.declared_wires.binary_search(&i).is_err()
        {
            self.declared_wires.push(i);
        }
        for &i in &self.declared_wires {
            let wire = &self.wires[i];
            let Some(local) = cache.points(i) else { continue };
            let flags = if selected.is_some_and(|wires| wires.contains(&wire.id)) { Flags::SELECTED } else { Flags::empty() };
            let part = cx
                .in_body(WIRE.at(wire.id), HitShape::shared_path(local.clone(), origin.to_vec2()))
                .sense(sense)
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .flags(flags);
            if let Some(words) = &words {
                let part = part.focusable().key_role(WIRE_KEYS).node(Role::BUTTON, self.wire_name(wire, words));
                if selected.and_then(|wires| wires.lead) == Some(wire.id) {
                    part.selected();
                }
            } else {
                part.pointer_only("the graph has no wire selection binding");
            }
        }
        if words.is_some() && !self.declared_wires.is_empty() {
            cx.roving(Roving::new(NavShape::Flat));
        }
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        drop(wires);
    }

    /// Reads each wire's press, which reads in the rows' space: document units from the graph's top left. It selects
    /// wires, and a double click, a secondary press, a context-menu key on a focused wire and a primary press past
    /// the slop report `WireEvent`s. A plain primary press on a node or on empty space (the collection's own press)
    /// clears the wires. `Down` and `DragStart` come once per press, in the pass that applies that input. Then the
    /// annotation layers read the pointer.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let origin = cx.rect.min;
        let document = |at: Pos2| (at - origin).to_pos2();
        for at in 0..self.declared_wires.len() {
            let i = self.declared_wires[at];
            let wire = &self.wires[i];
            let part = WIRE.at(wire.id);
            let Some(press) = cx.part_if_declared(part).map(|result| result.press) else { continue };
            if self.wire_selection.is_some() {
                if let Some(mods) = Self::wire_activation(cx, part) {
                    self.press_wire(cx, wire.id, mods, false);
                }
                // Keep a focused disabled wire's menu key from reaching the node lead.
                if !cx.resolved.enabled {
                    if cx.active_part() == Some(part) {
                        cx.intents().take(Intent::ContextMenu);
                    }
                } else if cx.part_context_menu(part).is_some_and(|(_, pointer)| !pointer) {
                    let midpoint = self.geometry.get().points(i).map(|points| points[points.len() / 2]);
                    if let Some(midpoint) = midpoint {
                        self.press_wire(cx, wire.id, Mods::NONE, true);
                        let at = self.to_layer(origin, origin + midpoint.to_vec2());
                        self.wire_events.push(WireEvent::ContextMenu { wire: wire.id, at });
                    }
                }
            }
            match press.phase {
                PressPhase::Down { start, .. } => {
                    self.held.active_wire = Some(wire.id);
                    if press.double_pressed() {
                        self.wire_events.push(WireEvent::DoubleClicked { wire: wire.id, at: document(start.origin) });
                    }
                    if start.button == PointerButton::Secondary {
                        self.wire_events.push(WireEvent::ContextMenu { wire: wire.id, at: self.to_layer(origin, start.origin) });
                    }
                    if matches!(start.button, PointerButton::Primary | PointerButton::Secondary) {
                        self.press_wire(cx, wire.id, press.mods, start.button == PointerButton::Secondary);
                    }
                }
                PressPhase::DragStart { start, pos, .. } if start.button == PointerButton::Primary => {
                    self.wire_events.push(WireEvent::Pulled { wire: wire.id, at: document(pos) });
                }
                _ => {}
            }
            if matches!(press.phase, PressPhase::Release { .. } | PressPhase::Cancel { .. }) && self.held.active_wire == Some(wire.id) {
                self.held.active_wire = None;
            }
            if let Some(at) = press.context {
                self.wire_events.push(WireEvent::ContextMenu { wire: wire.id, at: self.to_layer(origin, at) });
            }
        }
        let own = *cx.press();
        if let PressPhase::Down { start, .. } = own.phase
            && start.button == PointerButton::Primary
            && !(own.mods.shift || own.mods.cmd)
            && let Some(bind) = self.wire_selection.as_mut()
        {
            edit_selection(bind.reborrow(), cx, |wires: &mut Selection<u64>| *wires = Selection::default());
        }
        self.sweep_marquee(cx, own);
        let near = NearPorts {
            graph: self,
            origin,
            port_reach: cx.style.port_reach * self.zoom.scale,
            drop_reach: cx.style.drop_reach,
            aimed: self.held.aimed,
            picked: Cell::new(None),
        };
        let near_drop = cx.drop_target::<WireDrag, _>(&near);
        // While the button is down the wire goes to the nearest port anew in each pass.
        let aimed = near.picked.get().filter(|_| !crate::runtime::pointer::frame(&cx.core.ctx).buttons.contains(Buttons::PRIMARY));
        self.near_drop = near_drop;
        let layers = self.layers();
        self.annotation_events = layers.update(self.zoom, origin, cx, self.annotation_selection.as_mut(), self.selection.as_mut());
        self.held = Held {
            active_wire: self.held.active_wire,
            wires: read_held(self.wire_selection.as_mut(), cx),
            annotation: read_held(self.annotation_selection.as_mut(), cx).flatten(),
            aimed,
        };
        *cx.memory::<Held>() = self.held.clone();
        *cx.memory::<GeometryStore>() = self.geometry.clone();
    }

    /// The loose wire from the port a drag started on to the pointer, in the graph's layer. Its free end enters by the
    /// side facing the start port's.
    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some((rect, ..)) = &self.marquee {
            let draw = ui.draw();
            let outline = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
            draw.dashed(&outline, draw.dashes(), StrokeWidth::Thin, cx.style.loose);
        }
        let Some((wire, at)) = cx.dragging::<WireDrag>() else { return };
        let origin = cx.rect.min;
        let from = self.port_in_body(origin, wire.from).map(|port| self.to_layer(origin, port));
        if let (Some(from), Some(side)) = (from, self.port_side(wire.from)) {
            let points = route_points(self.wire_route, route_controls(self.wire_route, from, side, at, opposite(side)));
            ui.draw().stroke(&PaintShape::Path(points), StrokeWidth::Medium, cx.style.loose);
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> NodeGraphResponse<E> {
        let mut collection = cx.collection_response();
        // A marquee's selection reaches a host that gives the selection (`Bind::given`) as a pick of the pointer's.
        if let Some((_, Some(nodes), mods)) = self.marquee {
            let change = if nodes.is_empty() { SelectionChange::Clear } else { SelectionChange::Set(nodes) };
            collection.events.push(CollectionEvent::Selection { change, by: LeadSource::Pointer, mods });
        }
        if let Some(NearDrop { from, to, port, op, detached }) = self.near_drop {
            collection.events.push(CollectionEvent::Item(port.node, NodeEvent::Wired { from, to, op, detached }));
        }
        NodeGraphResponse { collection, wires: self.wire_events, annotations: self.annotation_events, annotation_rects: self.annotation_rects }
    }
}

impl<E: 'static> Collection for NodeGraph<'_, E> {
    type Key = NodeId;
    type ItemLayout = SpatialLayout;
    type Selection = Selection<NodeId>;
    type Item<'r> = Node<'r, E>;
    type ItemEvent = NodeEvent<E>;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<NodeId>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    /// Hands each node the wires that feed its inputs, by id and source port, and when its ports' names show. The
    /// node owns what it is given, since the graph's `wires` cannot be lent for the item's `'r`.
    fn dress<'r>(&self, node: Self::Item<'r>, state: &RowState) -> Self::Item<'r> {
        let id = node.id();
        if state.pointer_over {
            self.hovered.set(Some(id));
        } else if self.hovered.get() == Some(id) {
            self.hovered.set(None);
        }
        let place = self.positions.get(id.0 as usize).map_or(Pos2::ZERO, |rect| rect.min);
        let fed = self.geometry.get().incoming.get(&id).cloned();
        node.in_graph(fed, self.port_labels, (self.text_bounds, self.zoom.scale)).placed(place)
    }

    /// The wires and annotations lie where the graph places them, as the nodes do.
    fn body_is_document(&self) -> bool {
        true
    }

    /// The backdrops, then the wires over them, under the nodes and through the zoom with them. A selected wire is its
    /// on look and a hovered one its hover look, both thick; otherwise a dimmed wire is the `dimmed` tone, a wire with an
    /// ink of its own is that ink, and a wire that only touches a selected node is `hot`. A dashed wire is dashes in
    /// every state. The wire a drag detaches is not drawn.
    fn paint_body_under(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.layers().paint_under(cx.rect.min, ui, cx);
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        let _wire_paint = timings::span(self.frame_timings, |work| &mut work.wire_paint);
        let detached = cx.dragging::<WireDrag>().and_then(|(drag, _)| drag.detached);
        let selected = self.held.wires.as_ref();
        let nodes = self.selection.as_ref().and_then(Bind::value);
        let draw = ui.draw();
        let cache = self.geometry.get();
        let origin = cx.rect.min.to_vec2();
        for &i in &self.declared_wires {
            let wire = &self.wires[i];
            if Some(wire.id) == detached {
                continue;
            }
            let Some(local) = cache.points(i) else { continue };
            let points: Vec<Pos2> = local.iter().map(|p| *p + origin).collect();
            let picked = selected.is_some_and(|wires| wires.contains(&wire.id));
            let hovered = cx.part(WIRE.at(wire.id)).hovered;
            // `parts` declared the wire's flags before `update` changed the selection, so the look reads it as it is now.
            let mut state = cx.part_state(WIRE.at(wire.id));
            state.flags.set(Flags::SELECTED, picked);
            let focused = state.flags.contains(Flags::FOCUS_VISIBLE);
            let hot = !picked && !hovered && !focused && nodes.is_some_and(|nodes| nodes.contains(&wire.from.node) || nodes.contains(&wire.to.node));
            let width = draw.width(if picked || hovered || focused { StrokeWidth::Thick } else { StrokeWidth::Medium });
            let look = wire.look;
            let color = match look.ink {
                _ if picked || hovered || focused => state.resolve(&cx.style.wire),
                _ if look.dimmed => cx.style.dimmed,
                Some(ink) => draw.role(|colors| colors.get(ink)),
                None if hot => cx.style.hot,
                None => state.resolve(&cx.style.wire),
            };
            // The zoom scales the stroke with the nodes; zoomed out, a wire still keeps one device pixel.
            let width = width.max(draw.width(StrokeWidth::Hairline) / self.zoom.scale.max(f32::MIN_POSITIVE));
            if look.dashed {
                // The dashes scale with the zoom, as the stroke does.
                draw.dashed(&points, draw.dashes(), DataWidth::points(width), color);
            } else {
                draw.stroke_path(points, DataWidth::points(width), color);
            }
        }
    }

    /// The footers below their cards and the hovered node's outside port names, then the notes and markers, over the
    /// nodes and through the zoom with them: outside a card, where the node's own paint is clipped away.
    fn paint_body_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let origin = cx.rect.min.to_vec2();
        let style = cx.style;
        {
            let draw = ui.draw();
            let scale = self.text_bounds.scale(self.text_bounds.footer, style.caption_size, self.zoom.scale);
            for (kind, rect) in self.kinds.iter().zip(self.positions) {
                let Some(footer) = kind.footer().filter(|footer| footer.below) else { continue };
                let band = Rect::from_min_size(rect.left_bottom() + origin, Vec2::new(rect.width(), footer.height));
                let caption = TextRun::new(footer.text).role(TypeRole::Caption).size_scale(scale).color(style.caption).align(HAlign::Center);
                draw.text(band, &caption.elide());
            }
            if self.port_labels == PortLabels::Outside
                && let Some(id) = self.hovered.get()
                && let (Some(kind), Some(rect)) = (self.kinds.get(id.0 as usize), self.positions.get(id.0 as usize))
            {
                node::paint_port_names(*kind, &draw, rect.translate(origin), (style.label_gap, style.label_pad), true);
            }
        }
        self.layers().paint_over(cx.rect.min, ui, cx);
    }

    fn drops(&self) -> &[DropKind<'_, NodeId>] {
        &self.drops
    }

    fn moves_from_part(&self, part: PartRef) -> bool {
        part.key == WIRE
    }

    /// Every row of the source shows; this records which nodes those are, for a wire dropped near a port (`NearPorts`).
    /// Keys are unique, so a source as long as the graph shows every node.
    fn filtered<'s>(
        &self,
        source: &'s dyn ItemSource<NodeId>,
        _: &crate::runtime::env::Env,
        _: Option<&NodeId>,
    ) -> Option<Box<dyn ItemSource<NodeId> + 's>> {
        *self.shown.borrow_mut() = (source.len() != self.kinds.len()).then(|| {
            let mut shown = vec![false; self.kinds.len()];
            for at in 0..source.len() {
                if let Some(node) = shown.get_mut(source.key(at).0 as usize) {
                    *node = true;
                }
            }
            shown
        });
        None
    }

    fn item_layout(&self, source: &dyn ItemSource<NodeId>, _width: f32, _cx: &StyleCx<'_>) -> SpatialLayout {
        if let Some(layout) = &self.row_layout
            && layout.rows().len() == source.len()
        {
            return layout.clone();
        }
        let row = |at| self.positions.get(source.key(at).0 as usize).copied().unwrap_or(Rect::NOTHING);
        let geometry = self.geometry.get();
        if geometry.nodes.rows().len() == source.len() && geometry.nodes.rows().iter().enumerate().all(|(at, rect)| *rect == row(at)) {
            return geometry.nodes.clone();
        }
        SpatialLayout::new((0..source.len()).map(row).collect())
    }

    fn item_layout_in_room(
        &self,
        previous: Option<SpatialLayout>,
        source: &dyn ItemSource<NodeId>,
        room: Vec2,
        _: Option<Vec2>,
        cx: &StyleCx<'_>,
    ) -> SpatialLayout {
        if self.row_layout.is_none()
            && let Some(mut layout) = previous
            && layout.rows().len() == source.len()
        {
            for at in 0..source.len() {
                layout.set(at, self.positions.get(source.key(at).0 as usize).copied().unwrap_or(Rect::NOTHING));
            }
            return layout;
        }
        self.item_layout(source, room.x, cx)
    }
}

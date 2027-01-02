//! `NodeGraph` and `Node` as a user drives them: wire drags from outputs and inputs (reverse wires, detaching a fed
//! input, refused drops, loose ends in document units), wire selection beside the node selection, node moves and their
//! cancel, Dots that move from their body and wire from just outside it, the port names, tooltip and footer
//! description a node's kind gives, and the wires' looks and routes.

use craft_behavior::keys::COLLECTION_TOGGLE_CHORD;
use craft_behavior::{CanvasTransform, EditEvent, IconId, Selection, keyed};
use craft_host::target::Os;
use craft_keymap::{Chord, Key as ChordKey, Mods};
use craft_theme::{ColorToken, ColorTokens, Contrast, Mode, Rgba, contrast_ratio, non_text_contrast_min, text_contrast_min};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, CollectionEvent, PaintUi, Props as _, Show as _, ShowCollection as _, SpaceAction, TooltipSpec, lead_position};
use craft_ui::controls::disclosure::Disclosure;
use craft_ui::display::Text;
use craft_ui::graph::{
    Node, NodeEvent, NodeFooter, NodeGraph, NodeHeader, NodeId, NodeKind, NodeShape, NodeTextBounds, PortDirection, PortLabels, PortRef, PortSide,
    Wire, WireEvent, WireLook, WireRoute,
};
use craft_ui::primitives::{Draw, IconSpec};
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandScope};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::frame::take_output;
use craft_ui::style::{DataColor, StyleCx};
use craft_ui::testing::focus::{AccessActionKind, key_release};
use craft_ui::testing::{Fixture, input, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A card's size, in document units.
const CARD: Vec2 = Vec2::new(100.0, 60.0);

#[trial]
fn default_ports_are_placed_on_the_side_the_wire_uses() {
    struct InputAndOutput;

    impl NodeKind for InputAndOutput {
        fn port_count(&self) -> usize {
            2
        }

        fn port_direction(&self, port: usize) -> PortDirection {
            if port == 0 { PortDirection::Input } else { PortDirection::Output }
        }
    }

    assert_eq!(InputAndOutput.port_offset(0, CARD), Vec2::new(0.0, 20.0));
    assert_eq!(InputAndOutput.port_offset(1, CARD), Vec2::new(CARD.x, 40.0));
}

/// A kind with an input on the left and an output on the right, or on the top and the bottom.
#[derive(Clone)]
struct Kind {
    title: &'static str,
    ports: [&'static str; 2],
    takes_many: bool,
    /// Whether a drag from its fed input detaches the wire (`NodeKind::port_detaches`).
    detaches: bool,
    shape: NodeShape,
    tooltip: Option<&'static str>,
    rich_tip: Option<&'static str>,
    footer: Option<&'static str>,
    /// Whether its left port pairs with either direction (`PortDirection::Any`) instead of being an input.
    any: bool,
    /// Its header band lies over its body (`NodeHeader::overlay`).
    overlay: bool,
    /// Its footer sits under the card (`NodeFooter::below`).
    below: bool,
    /// Its overlay header is a light band whose title is white, centred and kept while hovered
    /// (`NodeHeader::ink`, `centered`, `keeps_title`).
    white_title: bool,
    /// Its header shows an icon at its end (`NodeHeader::icon`).
    icon: bool,
    /// Its input sits on the top and its output on the bottom (`NodeKind::port_side`).
    column: bool,
    /// It shows a disclosure control with no fill of its own, named "Details" (`NodeKind::controls`).
    folds: bool,
    /// Lets a test tell a live paint of this card from playback of its recorded shapes.
    painted: Option<Rc<Cell<bool>>>,
}

impl Kind {
    fn new(title: &'static str, ports: [&'static str; 2]) -> Self {
        Kind {
            title,
            ports,
            takes_many: false,
            detaches: true,
            shape: NodeShape::Card,
            tooltip: None,
            rich_tip: None,
            footer: None,
            any: false,
            overlay: false,
            below: false,
            white_title: false,
            icon: false,
            column: false,
            folds: false,
            painted: None,
        }
    }
}

impl NodeKind for Kind {
    fn title(&self) -> &str {
        self.title
    }

    fn port_count(&self) -> usize {
        2
    }

    fn port_name(&self, port: usize) -> String {
        self.ports[port].to_owned()
    }

    fn port_offset(&self, port: usize, size: Vec2) -> Vec2 {
        let end = if port == 0 { 0.0 } else { 1.0 };
        if self.column { Vec2::new(size.x / 2.0, size.y * end) } else { Vec2::new(size.x * end, size.y / 2.0) }
    }

    fn port_side(&self, port: usize) -> PortSide {
        match (self.column, port) {
            (true, 0) => PortSide::Top,
            (true, _) => PortSide::Bottom,
            (false, 0) => PortSide::Left,
            (false, _) => PortSide::Right,
        }
    }

    fn port_direction(&self, port: usize) -> PortDirection {
        match port {
            0 if self.any => PortDirection::Any,
            0 => PortDirection::Input,
            _ => PortDirection::Output,
        }
    }

    fn port_takes_many(&self, port: usize) -> bool {
        port == 0 && self.takes_many
    }

    fn port_detaches(&self, _port: usize) -> bool {
        self.detaches
    }

    fn shape(&self) -> NodeShape {
        self.shape
    }

    fn paint_body(&self, _: &Draw<'_>, _: Rect, _: &StyleCx<'_>) {
        if let Some(painted) = &self.painted {
            painted.set(true);
        }
    }

    fn controls(&self, ui: &mut PaintUi<'_>, rect: Rect) -> Option<()> {
        let side = Rect::from_min_size(rect.min, Vec2::splat(16.0));
        let edits = self.folds.then(|| ui.child("fold", side, Disclosure::new(Bind::given(true)).label("Details")).events)?;
        (!edits.is_empty()).then_some(())
    }

    fn tooltip(&self) -> Option<String> {
        self.tooltip.map(str::to_owned)
    }

    fn footer(&self) -> Option<NodeFooter<'_>> {
        self.footer.map(|text| if self.below { NodeFooter::new(text, 14.0).below() } else { NodeFooter::new(text, 14.0) })
    }

    fn header(&self, _cx: &StyleCx<'_>) -> Option<NodeHeader> {
        if self.white_title {
            let band = NodeHeader::new(DataColor::new(egui::Color32::from_rgb(240, 220, 120)), 18.0).overlay();
            let band = band.ink(DataColor::new(egui::Color32::WHITE)).centered().keeps_title();
            return Some(if self.icon { band.icon(IconSpec::svg(IconId::new("pin"))) } else { band });
        }
        self.overlay.then(|| NodeHeader::new(DataColor::new(egui::Color32::from_rgb(40, 120, 140)), 18.0).overlay())
    }
}

type Events = Rc<RefCell<Vec<CollectionEvent<NodeId, NodeEvent>>>>;

/// A graph in a fixture, with what it reported and the selections the test owns.
struct Rig {
    fixture: Fixture,
    events: Events,
    wire_events: Rc<RefCell<Vec<WireEvent>>>,
    nodes: Rc<RefCell<Selection<NodeId>>>,
    wired: Rc<RefCell<Selection<u64>>>,
    /// The theme's colours the graph was last shown in.
    colors: Rc<RefCell<Option<ColorTokens>>>,
    enabled: Rc<Cell<bool>>,
    read_only: Rc<Cell<bool>>,
}

/// How a rig's graph is shown.
struct Setup {
    kinds: Vec<Kind>,
    places: Vec<Pos2>,
    sizes: Vec<Vec2>,
    wires: Vec<Wire>,
    zoom: f32,
    /// How far the zoom moves the nodes, in points.
    pan: Vec2,
    labels: PortLabels,
    bounds: NodeTextBounds,
    /// A wire pulled in a pass inserts this node at the pull and selects it, in that pass.
    on_pull: Option<Kind>,
    /// The graph keeps its wire selection in its own memory (`Bind::kept`) instead of the rig's.
    kept_wires: bool,
    /// The route the graph is given, if any (`NodeGraph::wire_route`).
    route: Option<WireRoute>,
    /// The nodes shown dimmed (`Node::dimmed`).
    dimmed: Vec<u32>,
    /// The one node eligible for idle replay.
    retain: Option<NodeId>,
    deletable: bool,
}

impl Setup {
    fn cards(kinds: Vec<Kind>, places: Vec<Pos2>) -> Self {
        let sizes = vec![CARD; places.len()];
        Setup {
            kinds,
            places,
            sizes,
            wires: Vec::new(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            labels: PortLabels::Hidden,
            bounds: NodeTextBounds::default(),
            on_pull: None,
            kept_wires: false,
            route: None,
            dimmed: Vec::new(),
            retain: None,
            deletable: false,
        }
    }
}

fn rig(setup: Setup) -> Rig {
    graph_rig(setup, false)
}

fn graph_rig(setup: Setup, batch: bool) -> Rig {
    let events: Events = Rc::default();
    let wire_events = Rc::new(RefCell::new(Vec::new()));
    let nodes = Rc::new(RefCell::new(Selection::default()));
    let wired = Rc::new(RefCell::new(Selection::default()));
    let enabled = Rc::new(Cell::new(true));
    let enabled_in = enabled.clone();
    let read_only = Rc::new(Cell::new(false));
    let read_only_in = read_only.clone();
    let colors = Rc::new(RefCell::new(None));
    let (events_in, wires_in, nodes_in, wired_in, colors_in) = (events.clone(), wire_events.clone(), nodes.clone(), wired.clone(), colors.clone());
    let Setup { mut kinds, places, sizes, wires, zoom, pan, labels, bounds, on_pull, kept_wires, route, dimmed, retain, deletable } = setup;
    let retained = retain.map(|id| (id, std::sync::Arc::new(())));
    let mut rects: Vec<Rect> = places.iter().zip(&sizes).map(|(place, size)| Rect::from_min_size(*place, *size)).collect();
    let mut fixture = Fixture::new(move |ui| {
        *colors_in.borrow_mut() = Some(Env::of(ui).tokens.tokens().color);
        let pulled = {
            let shown: Vec<&dyn NodeKind> = kinds.iter().map(|kind| kind as &dyn NodeKind).collect();
            let ids: Vec<NodeId> = (0..rects.len() as u32).map(NodeId::new).collect();
            let source = keyed(&ids, |id: &NodeId| *id);
            let (mut nodes, mut wired) = (nodes_in.borrow_mut(), wired_in.borrow_mut());
            let graph = NodeGraph::new(&rects, &shown, &wires)
                .batch_nodes(batch)
                .label("Graph")
                .enabled(enabled_in.get())
                .read_only(read_only_in.get())
                .tooltip(TooltipSpec::new("Graph editor").disabled_text("Graph unavailable"))
                .deletable(deletable)
                .selection(Bind::bound(&mut *nodes))
                .wire_selection(if kept_wires { Bind::kept() } else { Bind::bound(&mut *wired) })
                .port_labels(labels)
                .text_bounds(bounds)
                .zoom(CanvasTransform::new(zoom, pan));
            let graph = match route {
                Some(route) => graph.wire_route(route),
                None => graph,
            };
            let out = graph.show_items(ui, &source, &mut |id, cx| {
                let index = id.0 as usize;
                if let Some((owner, token)) = &retained
                    && owner == id
                    && !cx.row.pointer_over
                {
                    cx.retain_idle_leaf(token);
                }
                if let Some(tip) = kinds[index].rich_tip {
                    cx.tip(move |ui| {
                        Text::new(tip).show(ui);
                    });
                }
                Node::new(*id, shown[index]).dimmed(dimmed.contains(&id.0))
            });
            events_in.borrow_mut().extend(out.collection.events);
            let pulled = out.wires.iter().find_map(|event| match event {
                WireEvent::Pulled { at, .. } => Some(*at),
                _ => None,
            });
            wires_in.borrow_mut().extend(out.wires);
            pulled
        };
        if let (Some(at), Some(kind)) = (pulled, &on_pull) {
            kinds.push(kind.clone());
            rects.push(Rect::from_center_size(at, CARD));
            *nodes_in.borrow_mut() = Selection::single(NodeId::new(rects.len() as u32 - 1));
        }
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    Rig { fixture, events, wire_events, nodes, wired, colors, enabled, read_only }
}

impl Rig {
    /// The centre of the node or port named `name` on screen.
    fn at(&self, name: &str) -> Pos2 {
        self.fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect.center()
    }

    /// A drag from `from` to `to` in a fresh gesture: no double click with the one before.
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.events.borrow_mut().clear();
        self.fixture.advance(1.0).idle(1);
        self.fixture.drag_at(from, to - from).settle();
    }

    /// A primary click at `at` in a fresh gesture, with `mods` held.
    fn click(&mut self, at: Pos2, mods: Modifiers) {
        self.fixture.advance(1.0).idle(1);
        self.fixture.hold(mods).click_at(at).settle();
        self.fixture.hold(Modifiers::NONE);
    }

    /// A secondary click at `at` in a fresh gesture.
    fn secondary_click(&mut self, at: Pos2) {
        self.fixture.advance(1.0).idle(1);
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame(vec![pointer::secondary(at, true)]);
        self.fixture.frame(vec![pointer::secondary(at, false)]).settle();
    }

    fn wired(&self) -> Vec<(PortRef, PortRef, Option<u64>)> {
        let events = self.events.borrow();
        events
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Item(_, NodeEvent::Wired { from, to, detached, .. }) => Some((*from, *to, *detached)),
                _ => None,
            })
            .collect()
    }

    fn ended(&self) -> Vec<(PortRef, Option<u64>, Option<Pos2>)> {
        let events = self.events.borrow();
        events
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Item(_, NodeEvent::WireEnded { from, detached, loose, .. }) => Some((*from, *detached, *loose)),
                _ => None,
            })
            .collect()
    }

    /// The refusing port each `WireEnded` reported.
    fn refused(&self) -> Vec<Option<PortRef>> {
        let events = self.events.borrow();
        events
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Item(_, NodeEvent::WireEnded { refused, .. }) => Some(*refused),
                _ => None,
            })
            .collect()
    }

    /// How many `Move` events of each step the graph reported: begins, updates, commits and cancels.
    fn moves(&self) -> [usize; 4] {
        let mut counts = [0; 4];
        for event in self.events.borrow().iter() {
            if let CollectionEvent::Move(step) = event {
                let at = match step {
                    EditEvent::Begin { .. } => 0,
                    EditEvent::Update { .. } => 1,
                    EditEvent::Commit { .. } => 2,
                    EditEvent::Cancel { .. } => 3,
                    _ => continue,
                };
                counts[at] += 1;
            }
        }
        counts
    }

    fn wires_selected(&self) -> Vec<u64> {
        let mut items = self.wired.borrow().items.clone();
        items.sort_unstable();
        items
    }
}

fn port(node: u32, port: usize) -> PortRef {
    PortRef::new(NodeId::new(node), port)
}

/// Text bounds hold a node's title and footer caption on screen: zoomed far out they stop shrinking, zoomed far in
/// they stop growing, while the unbounded text follows the zoom. Both texts are short enough never to elide.
#[trial]
fn bounded_node_text_keeps_its_screen_size_at_any_zoom() {
    let kind = Kind { footer: Some("Flat"), ..Kind::new("Blend", ["in", "out"]) };
    let bounds = NodeTextBounds::default().title(9.0, 14.0).footer(8.0, 12.0);
    let heights = |zoom: f32, bounds: NodeTextBounds| {
        let rig = rig(Setup { zoom, bounds, sizes: vec![CARD / zoom.min(1.0)], ..Setup::cards(vec![kind.clone()], vec![Pos2::new(20.0, 20.0)]) });
        let height = |text: &str| rig.fixture.texts().iter().find(|run| run.text == text).map_or(0.0, |run| run.rect.height());
        (height("Blend"), height("Flat"))
    };
    let (free, held) = (heights(0.25, NodeTextBounds::default()), heights(0.25, bounds));
    assert!(held.0 > free.0 && held.1 > free.1, "zoomed out, bounded text is larger than zoomed text: {held:?} against {free:?}");
    let (held, limited) = (heights(0.05, bounds), heights(0.05, bounds.max_local_size(96.0)));
    assert!(held.0 > limited.0 && held.1 > limited.1, "overview shaping limits apply when requested: {held:?} against {limited:?}");
    let (free, held) = (heights(3.0, NodeTextBounds::default()), heights(3.0, bounds));
    assert!(held.0 < free.0 && held.1 < free.1, "zoomed in, bounded text is smaller than zoomed text: {held:?} against {free:?}");
}

/// A drag from the fed input of a kind that keeps its wires starts no wire: nothing detaches, connects or ends. Beside
/// it, a fed input of a kind that detaches still gives its wire up.
#[trial]
fn a_kind_that_keeps_its_wires_leaves_a_press_on_its_fed_input_alone() {
    let keeps = Kind { detaches: false, ..Kind::new("B", ["B in", "B out"]) };
    let kinds = vec![Kind::new("A", ["A in", "A out"]), keeps, Kind::new("C", ["C in", "C out"]), Kind::new("D", ["D in", "D out"])];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0), Pos2::new(40.0, 180.0), Pos2::new(240.0, 180.0)];
    let wires = vec![Wire::new(7, port(0, 1), port(1, 0)), Wire::new(8, port(0, 1), port(3, 0))];
    let mut graph = rig(Setup { wires, ..Setup::cards(kinds, places) });

    graph.drag(graph.at("B in"), graph.at("C in"));
    assert!(graph.wired().is_empty() && graph.ended().is_empty(), "the wire stays: {:?} {:?}", graph.wired(), graph.ended());

    graph.drag(graph.at("D in"), graph.at("C in"));
    assert_eq!(graph.wired(), [(port(0, 1), port(2, 0), Some(8))], "a kind that detaches gives its wire up");
}

/// A drag from an unfed input is a reverse wire reported output end first; one from a fed input carries the wire it
/// detaches from its source; one from an input that takes many wires leaves them and starts a reverse wire. A drop on
/// the same node or on a port of the drag's own direction is refused, and a release that no port takes reports where,
/// in document units, at any zoom.
#[trial]
fn a_wire_from_an_input_connects_to_an_output_and_detaches_when_connected() {
    let many = Kind { takes_many: true, ..Kind::new("C", ["C in", "C out"]) };
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"]), many];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0), Pos2::new(40.0, 180.0)];
    let wires = vec![Wire::new(7, port(0, 1), port(1, 0)), Wire::new(8, port(0, 1), port(2, 0))];
    let mut graph = rig(Setup { wires: wires.clone(), ..Setup::cards(kinds.clone(), places.clone()) });

    graph.drag(graph.at("A in"), graph.at("B out"));
    assert_eq!(graph.wired(), [(port(1, 1), port(0, 0), None)], "a reverse wire connects output end first");

    graph.drag(graph.at("B in"), graph.at("C in"));
    assert_eq!(graph.wired(), [(port(0, 1), port(2, 0), Some(7))], "a fed input gives its wire up to the drag, from its source");
    assert!(graph.ended().iter().all(|(from, detached, _)| *from == port(0, 1) && *detached == Some(7)), "{:?}", graph.ended());

    graph.drag(graph.at("C in"), graph.at("B out"));
    assert_eq!(graph.wired(), [(port(1, 1), port(2, 0), None)], "an input that takes many keeps its wires and starts a reverse wire");

    for (to, refuser, why) in [("A out", port(0, 1), "a port of the same node"), ("B in", port(1, 0), "a port of the drag's own direction")] {
        graph.drag(graph.at("A in"), graph.at(to));
        assert!(graph.wired().is_empty(), "{why} refuses the wire: {:?}", graph.wired());
        assert!(matches!(graph.ended().as_slice(), [(_, None, Some(_))]), "{why}: the release is loose: {:?}", graph.ended());
        assert_eq!(graph.refused(), [Some(refuser)], "{why}: the end names the port that refused");
    }

    // The output of A sits at (140, 70) in the document; the release lands (60, 60) document units past it.
    let past = Vec2::new(60.0, 60.0);
    for zoom in [1.0, 0.5] {
        let mut zoomed = rig(Setup { wires: wires.clone(), zoom, ..Setup::cards(kinds.clone(), places.clone()) });
        let from = zoomed.at("A out");
        zoomed.drag(from, from + past * zoom);
        let ended = zoomed.ended();
        let [(start, None, Some(loose))] = ended.as_slice() else { panic!("at {zoom}: one loose end: {ended:?}") };
        assert_eq!(*start, port(0, 1), "at {zoom}");
        assert!(loose.distance(Pos2::new(140.0, 70.0) + past) < 1.0, "at {zoom}: the loose end is in document units: {loose:?}");
        assert!(zoomed.wired().is_empty(), "at {zoom}: nothing connected");
        assert_eq!(zoomed.refused(), [None], "at {zoom}: no port refused a release over empty space");
    }
}

/// A wire dragged from a port of either direction to an output connects output end first, as a reverse wire does.
#[trial]
fn a_wire_from_an_any_port_to_an_output_connects_output_end_first() {
    let kinds = vec![Kind { any: true, ..Kind::new("A", ["A any", "A out"]) }, Kind::new("B", ["B in", "B out"])];
    let mut graph = rig(Setup::cards(kinds, vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0)]));
    graph.drag(graph.at("A any"), graph.at("B out"));
    assert_eq!(graph.wired(), [(port(1, 1), port(0, 0), None)]);
}

/// A port's handle is centred on its node's edge,so half of it lies outside the node: a wire released there, or on
/// the port's centre, connects as one released on the inner half does, at a small and a large zoom alike.
#[trial]
fn a_wire_released_on_the_outer_half_of_a_port_connects() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    // B's input sits at (130, 40) in the document, inside the fixture's room at both zooms.
    let places = vec![Pos2::new(10.0, 10.0), Pos2::new(130.0, 10.0)];
    for zoom in [0.5, 2.0] {
        let mut graph = rig(Setup { zoom, ..Setup::cards(kinds.clone(), places.clone()) });
        let target = graph.at("B in");
        for (to, where_) in [(target - Vec2::new(2.0, 0.0), "outside the node"), (target, "on the port's centre")] {
            graph.drag(graph.at("A out"), to);
            assert_eq!(graph.wired(), [(port(0, 1), port(1, 0), None)], "at {zoom}: a release {where_} connects: {:?}", graph.ended());
        }
    }
}

/// A refusing port names itself only when its node is the topmost target under the release: a node shown over it
/// takes the release, and with no port of its own there, the end names none.
#[trial]
fn a_refusing_port_under_another_node_is_not_reported() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"]), Kind::new("C", ["C in", "C out"])];
    // C, shown last, covers B's input at (240, 70), 40 units from C's own input and 60 from its output.
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0), Pos2::new(200.0, 40.0)];
    let mut graph = rig(Setup::cards(kinds, places));
    graph.drag(graph.at("A in"), graph.at("B in"));
    assert!(graph.wired().is_empty(), "nothing connected: {:?}", graph.wired());
    assert_eq!(graph.refused(), [None], "the node over the refusing port takes the release");
}

/// A Dot's ports reach around its circle and into it only as far as their own handle: a drag from inside the circle
/// moves the Dot, one from just outside it or from the port's centre, on the circle's edge, wires from the port, at a
/// small and a large zoom alike.
#[trial]
fn a_dot_moves_from_its_body_and_wires_from_just_outside_at_any_zoom() {
    let dot = Kind { shape: NodeShape::Dot, ..Kind::new("Dot", ["Dot in", "Dot out"]) };
    for zoom in [0.5, 2.0] {
        let mut setup = Setup { zoom, ..Setup::cards(vec![dot.clone()], vec![Pos2::new(60.0, 60.0)]) };
        setup.sizes = vec![Vec2::splat(14.0)];
        let mut rig = rig(setup);
        let centre = rig.at("Dot");
        // The output port sits on the circle's right edge, 7 document units from the centre.
        let inside = centre + Vec2::new(3.0, 0.0) * zoom;
        rig.drag(inside, inside + Vec2::new(40.0, 0.0));
        assert_eq!(rig.moves()[2], 1, "at {zoom}: a drag from inside the circle moves the Dot: {:?}", rig.events.borrow());
        assert!(rig.ended().is_empty(), "at {zoom}: and starts no wire");

        let outside = centre + Vec2::new(9.0, 0.0) * zoom;
        rig.drag(outside, outside + Vec2::new(0.0, 60.0));
        assert!(matches!(rig.ended().as_slice(), [(from, None, Some(_))] if *from == port(0, 1)), "at {zoom}: {:?}", rig.ended());
        assert_eq!(rig.moves(), [0; 4], "at {zoom}: a drag from just outside the circle moves nothing");

        let on_port = rig.at("Dot out");
        rig.drag(on_port, on_port + Vec2::new(0.0, 60.0));
        assert!(matches!(rig.ended().as_slice(), [(from, None, Some(_))] if *from == port(0, 1)), "at {zoom}: {:?}", rig.ended());
        assert_eq!(rig.moves(), [0; 4], "at {zoom}: a drag from the port's centre moves nothing");
    }
}

/// q151 for a part that moves its item: a drag from the body of a Dot outside the selection picks the Dot and moves
/// it, not the node selected before.
#[trial]
fn a_drag_from_an_unselected_dots_body_picks_it_and_moves_it() {
    let dot = Kind { shape: NodeShape::Dot, ..Kind::new("Dot", ["Dot in", "Dot out"]) };
    let mut setup = Setup::cards(vec![Kind::new("A", ["A in", "A out"]), dot], vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 60.0)]);
    setup.sizes = vec![CARD, Vec2::splat(14.0)];
    let mut rig = rig(setup);
    rig.click(rig.at("A"), Modifiers::NONE);
    assert_eq!(rig.nodes.borrow().items, [NodeId::new(0)], "the card is picked first");

    let centre = rig.at("Dot");
    rig.drag(centre, centre + Vec2::new(40.0, 0.0));
    assert_eq!(rig.nodes.borrow().items, [NodeId::new(1)], "the drag from the Dot's body picks the Dot alone");
    assert_eq!(rig.moves()[2], 1, "and moves it: {:?}", rig.events.borrow());
}

/// A node panned into view from above the graph's top left (a negative document y) takes presses like any other: a
/// Shift-click adds it to the selection, and a drag of a Dot there picks and moves it.
#[trial]
fn nodes_panned_in_from_above_the_origin_take_clicks_and_drags() {
    let dot = Kind { shape: NodeShape::Dot, ..Kind::new("Dot", ["Dot in", "Dot out"]) };
    let places = vec![Pos2::new(40.0, -60.0), Pos2::new(240.0, -40.0), Pos2::new(40.0, 120.0)];
    let mut setup =
        Setup { pan: Vec2::new(0.0, 100.0), ..Setup::cards(vec![Kind::new("A", ["A in", "A out"]), dot, Kind::new("C", ["C in", "C out"])], places) };
    setup.sizes = vec![CARD, Vec2::splat(14.0), CARD];
    let mut rig = rig(setup);
    let nodes = |rig: &Rig| {
        let mut items = rig.nodes.borrow().items.clone();
        items.sort_unstable_by_key(|id| id.0);
        items
    };

    rig.click(rig.at("C"), Modifiers::NONE);
    rig.click(rig.at("A") + Vec2::new(-30.0, -20.0), Modifiers::SHIFT);
    assert_eq!(nodes(&rig), [NodeId::new(0), NodeId::new(2)], "Shift adds the node above the origin");

    let centre = rig.at("Dot");
    rig.drag(centre, centre + Vec2::new(40.0, 0.0));
    assert_eq!(nodes(&rig), [NodeId::new(1)], "a drag of the Dot above the origin picks it");
    assert_eq!(rig.moves()[2], 1, "and moves it: {:?}", rig.events.borrow());
}

/// A primary drag of a node moves it; Escape cancels the move once and the release then commits nothing; the release
/// of another button during the move changes nothing, and the primary release commits it.
#[trial]
fn a_node_move_ignores_other_buttons_and_escape_cancels_it() {
    let mut rig = rig(Setup::cards(vec![Kind::new("A", ["A in", "A out"])], vec![Pos2::new(40.0, 40.0)]));
    let body = rig.at("A");
    let by = Vec2::new(40.0, 0.0);

    rig.drag(body, body + by);
    let [begins, updates, commits, cancels] = rig.moves();
    assert!(begins == 1 && updates > 0 && commits == 1 && cancels == 0, "a drag moves the node: {:?}", rig.moves());

    rig.events.borrow_mut().clear();
    rig.fixture.advance(1.0).idle(1);
    rig.fixture.drag_at_pausing(body, by, |fixture| {
        fixture.key(Key::Escape, Modifiers::NONE);
    });
    rig.fixture.settle();
    assert_eq!(rig.moves()[2..], [0, 1], "Escape cancels the move once and the release commits nothing");

    rig.events.borrow_mut().clear();
    rig.fixture.advance(1.0).idle(1);
    rig.fixture.drag_hold_at(body, by);
    rig.fixture.frame(vec![pointer::secondary(body + by, true)]);
    rig.fixture.frame(vec![pointer::secondary(body + by, false)]).idle(1);
    assert_eq!(rig.moves()[2..], [0, 0], "another button's release leaves the move running");
    rig.fixture.release_at(body + by).settle();
    assert_eq!(rig.moves()[2..], [1, 0], "the primary release commits it");
}

/// With names on hover, the ports' names show while the pointer is over their node and not otherwise; the ports
/// show either way.
#[trial]
fn hovered_node_shows_its_port_labels() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0)];
    let mut rig = rig(Setup { labels: PortLabels::OnHover, ..Setup::cards(kinds, places) });
    let (body, input) = (rig.at("A"), rig.at("A in"));
    let painted = |rig: &Rig, text: &str| rig.fixture.texts().iter().any(|run| run.text == text);
    let port_drawn = |shapes: &[egui::Shape]| {
        let square = Rect::from_center_size(input, Vec2::splat(24.0));
        shapes.iter().any(|shape| square.contains_rect(shape.visual_bounding_rect()))
    };

    rig.fixture.frame(vec![pointer::moved(body)]).settle();
    assert!(painted(&rig, "A in") && painted(&rig, "A out"), "the hovered node names its ports");
    assert!(!painted(&rig, "B in"), "a node the pointer is not over does not");
    assert!(port_drawn(rig.fixture.frame_shapes().as_slice()), "the port shows under its name");

    let away = rig.fixture.by_label("Graph").expect("the graph shows").rect.left_bottom() + Vec2::new(20.0, -20.0);
    rig.fixture.frame(vec![pointer::moved(away)]).settle();
    assert!(!painted(&rig, "A in") && !painted(&rig, "A out"), "with the pointer away the names hide");
    assert!(port_drawn(rig.fixture.frame_shapes().as_slice()), "and the port still shows");
}

/// A plain click on a wire selects it alone and clears the nodes; Shift adds a wire and Cmd toggles one, both keeping
/// the nodes; a secondary click selects an unselected wire alone and keeps a selected one; a plain press on a node or
/// on empty space clears the wires.
#[trial]
fn wire_clicks_select_wires_beside_the_node_selection() {
    let kinds = vec![
        Kind::new("A", ["A in", "A out"]),
        Kind::new("B", ["B in", "B out"]),
        Kind::new("C", ["C in", "C out"]),
        Kind::new("D", ["D in", "D out"]),
    ];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0), Pos2::new(40.0, 180.0), Pos2::new(240.0, 180.0)];
    let wires = vec![Wire::new(1, port(0, 1), port(1, 0)), Wire::new(2, port(2, 1), port(3, 0))];
    let mut rig = rig(Setup { wires, ..Setup::cards(kinds, places) });
    // Each wire runs level between ports at one height, so its middle lies halfway between them.
    let first = rig.at("A out").lerp(rig.at("B in"), 0.5);
    let second = rig.at("C out").lerp(rig.at("D in"), 0.5);
    let nodes = |rig: &Rig| rig.nodes.borrow().items.clone();

    rig.click(rig.at("A"), Modifiers::NONE);
    assert_eq!(nodes(&rig), [NodeId::new(0)], "the node is picked");
    rig.click(first, Modifiers::NONE);
    assert_eq!(rig.wires_selected(), [1], "a plain click selects the wire");
    assert!(nodes(&rig).is_empty(), "and clears the nodes");

    rig.click(rig.at("B"), Modifiers::NONE);
    assert!(rig.wires_selected().is_empty(), "a plain press on a node clears the wires");
    rig.click(first, Modifiers::SHIFT);
    rig.click(second, Modifiers::SHIFT);
    assert_eq!(rig.wires_selected(), [1, 2], "Shift adds wires");
    rig.click(first, Modifiers::COMMAND);
    assert_eq!(rig.wires_selected(), [2], "Cmd toggles a wire");
    assert_eq!(nodes(&rig), [NodeId::new(1)], "Shift and Cmd keep the nodes");

    rig.secondary_click(first);
    assert_eq!(rig.wires_selected(), [1], "a secondary click selects an unselected wire alone");
    rig.secondary_click(first);
    assert_eq!(rig.wires_selected(), [1], "and keeps a selected one");

    let empty = rig.fixture.by_label("Graph").expect("the graph shows").rect.left_bottom() + Vec2::new(20.0, -20.0);
    rig.click(empty, Modifiers::NONE);
    assert!(rig.wires_selected().is_empty(), "a plain press on empty space clears the wires");
}

/// A graph that keeps its wire selection itself reads it back: a secondary click on a wire it holds keeps that
/// selection, so the nodes stay picked, while a secondary click on a wire it does not hold clears them.
#[trial]
fn a_kept_wire_selection_reads_back_the_wires_it_holds() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0)];
    let wires = vec![Wire::new(1, port(0, 1), port(1, 0))];
    let mut rig = rig(Setup { wires, kept_wires: true, ..Setup::cards(kinds, places) });
    let middle = rig.at("A out").lerp(rig.at("B in"), 0.5);
    let nodes = |rig: &Rig| rig.nodes.borrow().items.clone();

    rig.click(middle, Modifiers::NONE);
    rig.click(rig.at("A"), Modifiers::SHIFT);
    assert_eq!(nodes(&rig), [NodeId::new(0)], "Shift picks the node beside the wire");
    rig.secondary_click(middle);
    assert_eq!(nodes(&rig), [NodeId::new(0)], "a secondary click on the held wire keeps the selection");

    rig.click(rig.at("B"), Modifiers::NONE);
    rig.secondary_click(middle);
    assert!(nodes(&rig).is_empty(), "a secondary click on a wire the graph does not hold selects it alone");
}

#[trial]
fn keyboard_focus_can_move_between_and_select_visible_wires() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"]), Kind::new("C", ["C in", "C out"])];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0), Pos2::new(440.0, 180.0)];
    let wires = vec![Wire::new(11, port(0, 1), port(1, 0)), Wire::new(12, port(1, 1), port(2, 0))];
    let mut rig = rig(Setup { wires, zoom: 0.75, pan: Vec2::new(15.0, 20.0), deletable: true, ..Setup::cards(kinds, places) });
    *rig.nodes.borrow_mut() = Selection::single(NodeId::new(0));
    rig.fixture.settle();
    let wire = craft_behavior::PartKey::new("wire");
    let focused = |rig: &Rig| rig.fixture.focused_stop().and_then(|(_, part)| part);
    for _ in 0..8 {
        if focused(&rig) == Some(wire.at(11)) {
            break;
        }
        rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert_eq!(focused(&rig), Some(wire.at(11)), "Tab reaches the wire group");
    assert!(rig.fixture.by_label("Wire from A out to B in").is_some(), "the focused wire names both ports");
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(focused(&rig), Some(wire.at(12)), "an arrow moves to the next wire");
    assert!(rig.wires_selected().is_empty(), "moving focus does not select a wire");
    let (owner, _) = rig.fixture.focused_stop().expect("the graph owns the focused wire");
    let ends = Rect::from_two_pos(rig.at("B out"), rig.at("C in"));
    for (before, after, by_access) in [(&[11, 12][..], &[11, 12][..], false), (&[11][..], &[12][..], true)] {
        *rig.wired.borrow_mut() = Selection::new(before.to_vec(), None, None);
        rig.fixture.settle();
        assert_eq!(lead_position(rig.fixture.ctx(), owner), Some(0), "the graph still has a node lead");
        rig.events.borrow_mut().clear();
        rig.wire_events.borrow_mut().clear();
        if by_access {
            let target = rig.fixture.by_label("Wire from B out to C in").expect("the wire has an accessibility node");
            rig.fixture.access(AccessActionKind::ShowContextMenu, &target).settle();
        } else {
            rig.fixture.key(Key::F10, Modifiers::SHIFT).settle();
        }
        let events = rig.wire_events.borrow();
        let [WireEvent::ContextMenu { wire: 12, at, .. }] = events.as_slice() else {
            panic!("the context request asks for the wire's menu once: {events:?}");
        };
        assert!(ends.contains(*at), "the menu opens between the displayed wire's ports, at {at:?}");
        assert!(!rig.events.borrow().iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_))), "the node lead gets no menu");
        assert_eq!(rig.wires_selected().as_slice(), after, "the menu uses secondary wire selection");
        assert_eq!(rig.nodes.borrow().contains(&NodeId::new(0)), before.contains(&12), "the node stays selected when the wire was selected");
    }
    for key in [Key::Enter, Key::Space] {
        *rig.nodes.borrow_mut() = Selection::single(NodeId::new(0));
        *rig.wired.borrow_mut() = Selection::default();
        rig.fixture.settle();
        rig.events.borrow_mut().clear();
        rig.fixture.key(key, Modifiers::NONE).settle();
        assert_eq!(rig.wires_selected(), [12], "{key:?} selects the focused wire");
        assert!(rig.nodes.borrow().items.is_empty(), "{key:?} clears the node selection");
        assert!(!rig.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(_))), "{key:?} does not activate the node lead");
    }
    for key in [Key::Delete, Key::Backspace] {
        assert_eq!(focused(&rig), Some(wire.at(12)), "the selected wire still has focus");
        assert_eq!(lead_position(rig.fixture.ctx(), owner), Some(0), "the node lead survives wire selection");
        rig.events.borrow_mut().clear();
        rig.fixture.key(key, Modifiers::NONE).settle();
        assert!(!rig.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Delete(_))), "{key:?} on a wire leaves the nodes alone");
    }

    *rig.nodes.borrow_mut() = Selection::single(NodeId::new(0));
    *rig.wired.borrow_mut() = Selection::default();
    rig.enabled.set(false);
    rig.fixture.settle();
    assert_eq!(focused(&rig), Some(wire.at(12)), "the disabled reason keeps the wire focusable");
    for chord in [Chord::plain(ChordKey::Enter), Chord::plain(ChordKey::Space), COLLECTION_TOGGLE_CHORD] {
        rig.fixture.chord(chord).settle();
        assert!(rig.wires_selected().is_empty(), "{chord:?} leaves the disabled graph's wire selection alone");
        assert!(rig.nodes.borrow().contains(&NodeId::new(0)), "{chord:?} leaves the disabled graph's node selection alone");
    }
    rig.events.borrow_mut().clear();
    rig.wire_events.borrow_mut().clear();
    rig.fixture.key(Key::F10, Modifiers::SHIFT).settle();
    assert!(rig.wire_events.borrow().is_empty(), "the disabled wire has no menu");
    assert!(!rig.events.borrow().iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_))), "the node lead gets no menu either");
    rig.enabled.set(true);
    rig.fixture.settle();

    rig.click(rig.at("A"), Modifiers::NONE);
    rig.events.borrow_mut().clear();
    rig.fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert!(
        rig.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Delete(keys) if keys.as_slice() == [NodeId::new(0)])),
        "Delete on a node requests deletion of that node"
    );
}

/// Read-only prevents edits, while selection through each wire input remains available.
/// Full frame passes exercise four input routes across the enabled/read-only state combinations, with the macOS and
/// Windows key tables.
#[trial]
fn wire_selection_stays_available_in_read_only_graphs() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0)];
    let wires = vec![Wire::new(11, port(0, 1), port(1, 0))];
    let mut rig = rig(Setup { wires, ..Setup::cards(kinds, places) });
    let part = craft_behavior::PartKey::new("wire").at(11);
    for _ in 0..8 {
        if rig.fixture.focused_stop().is_some_and(|(_, focused)| focused == Some(part)) {
            break;
        }
        rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert_eq!(rig.fixture.focused_stop().and_then(|(_, focused)| focused), Some(part));
    for os in [Os::Mac, Os::Windows] {
        rig.fixture.os(os);
        for read_only in [false, true] {
            rig.read_only.set(read_only);
            for enabled in [true, false] {
                rig.enabled.set(enabled);
                for action in 0..4 {
                    *rig.nodes.borrow_mut() = Selection::single(NodeId::new(0));
                    *rig.wired.borrow_mut() = Selection::default();
                    rig.fixture.settle();
                    rig.events.borrow_mut().clear();
                    match action {
                        0 => {
                            rig.fixture.key(Key::Enter, Modifiers::NONE);
                        }
                        1 => {
                            rig.fixture.key(Key::Space, Modifiers::NONE);
                        }
                        2 => {
                            rig.fixture.chord(COLLECTION_TOGGLE_CHORD);
                        }
                        _ => {
                            let target = rig.fixture.by_label("Wire from A out to B in").expect("the wire node");
                            rig.fixture.access(AccessActionKind::Click, &target);
                        }
                    }
                    rig.fixture.settle();
                    let case = format!("{os:?}, input {action}, read_only {read_only}, enabled {enabled}");
                    assert_eq!(rig.wires_selected(), if enabled { vec![11] } else { vec![] }, "{case}");
                    let keeps_nodes = !enabled || action == 2;
                    assert_eq!(rig.nodes.borrow().contains(&NodeId::new(0)), keeps_nodes, "only a plain enabled selection clears nodes: {case}");
                    assert!(
                        !rig.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(_))),
                        "wire input never activates a node: {case}"
                    );
                    if action == 2 && enabled {
                        rig.fixture.chord(COLLECTION_TOGGLE_CHORD).settle();
                        assert!(rig.wires_selected().is_empty(), "toggle removes an already selected wire: {case}");
                        if os == Os::Mac {
                            rig.fixture.chord(Chord::new(Mods::CMD, ChordKey::Space)).settle();
                            assert!(rig.wires_selected().is_empty(), "Cmd+Space does not toggle the wire on macOS: {case}");
                        }
                    }
                }
            }
        }
    }
}

/// The chords that toggle the focused wire toggle it once however long they are held, so the wire is not left picked or
/// not by chance.
#[trial]
fn a_held_toggle_chord_toggles_the_focused_wire_once() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0)];
    let wires = vec![Wire::new(11, port(0, 1), port(1, 0))];
    let part = craft_behavior::PartKey::new("wire").at(11);
    for chord in [COLLECTION_TOGGLE_CHORD, Chord::new(Mods::CMD, ChordKey::Enter)] {
        for marked in [true, false] {
            let mut rig = rig(Setup { wires: wires.clone(), ..Setup::cards(kinds.clone(), places.clone()) });
            rig.fixture.os(Os::Windows).settle();
            for _ in 0..8 {
                if rig.fixture.focused_stop().is_some_and(|(_, focused)| focused == Some(part)) {
                    break;
                }
                rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
            }
            assert_eq!(rig.fixture.focused_stop().and_then(|(_, focused)| focused), Some(part), "Tab reaches the wire");
            let (key, mods) = chord.to_egui_input(craft_keymap::egui::platform(rig.fixture.ctx()));
            let repeat = if marked { input::key_repeat(key, mods) } else { input::key_press(key, mods) };
            rig.fixture.hold(mods).frame(vec![input::key_press(key, mods)]);
            assert_eq!(rig.wires_selected(), [11], "{chord:?} picks the wire at its press");
            rig.fixture.frame(vec![repeat.clone()]).settle();
            assert_eq!(rig.wires_selected(), [11], "{chord:?} leaves a repeat out, marked: {marked}");
            rig.fixture.frame(vec![repeat.clone(), repeat.clone()]).frame(vec![repeat]).settle();
            assert_eq!(rig.wires_selected(), [11], "{chord:?} leaves the later repeats out, marked: {marked}");
            rig.fixture.frame(vec![key_release(key, mods)]).hold(Modifiers::NONE).chord(chord).settle();
            assert!(rig.wires_selected().is_empty(), "the next press of {chord:?} toggles the wire again");
        }
    }
}

/// A press on a wire that moves past the slop reports `Pulled` once; a node the app inserts and selects in that pass
/// follows the pointer, as the graph's one free move, which commits once.
#[trial]
fn a_press_on_a_wire_past_the_slop_reports_pulled_and_the_selection_follows_the_pointer() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0)];
    let wires = vec![Wire::new(1, port(0, 1), port(1, 0))];
    let mut rig = rig(Setup { wires, on_pull: Some(Kind::new("Reroute", ["R in", "R out"])), ..Setup::cards(kinds, places) });
    let middle = rig.at("A out").lerp(rig.at("B in"), 0.5);

    rig.drag(middle, middle + Vec2::new(0.0, 80.0));
    let pulls = rig.wire_events.borrow().iter().filter(|event| matches!(event, WireEvent::Pulled { wire: 1, .. })).count();
    assert_eq!(pulls, 1, "the pull is reported once: {:?}", rig.wire_events.borrow());
    assert_eq!(rig.nodes.borrow().items, [NodeId::new(2)], "the inserted node is the selection");
    let [_, updates, commits, cancels] = rig.moves();
    assert!(updates > 0 && commits == 1 && cancels == 0, "the inserted node follows the pointer in one move: {:?}", rig.moves());
}

/// The scope of a node editor's canvas, whose search opens on Space and on Tab.
const CANVAS_SCOPE: CommandScope = CommandScope::new("graphTrial.canvas");
const ON_SPACE: &str = "graphTrial.space";
const ON_TAB: &str = "graphTrial.tab";

/// What Space and then Tab fire with the focus on a graph that is an instance of `CANVAS_SCOPE`, with Space left to
/// the app and Tab kept when `leaves`; and whether the graph still has the focus after them.
fn space_and_tab(leaves: bool) -> (Vec<String>, bool) {
    let scope = CANVAS_SCOPE.scope().expect("the trial's scope name is valid");
    let def =
        |id: &'static str, chord: &str| CommandDef::new(id, id, scope.clone()).with_default(Binding::parse(chord).expect("the trial's chord parses"));
    let catalog = AppCatalog::new(vec![def(ON_SPACE, "Space"), def(ON_TAB, "Tab")], 1).expect("the trial's catalog is taken");
    let kinds = [Kind::new("A", ["A in", "A out"])];
    let rects = vec![Rect::from_min_size(Pos2::new(40.0, 40.0), CARD)];
    let mut fixture = Fixture::new(move |ui| {
        let shown: Vec<&dyn NodeKind> = kinds.iter().map(|kind| kind as &dyn NodeKind).collect();
        let ids = [NodeId::new(0)];
        let source = keyed(&ids, |id: &NodeId| *id);
        let graph = NodeGraph::new(&rects, &shown, &[]).label("Graph").command_scope(CANVAS_SCOPE);
        let graph = if leaves { graph.space(SpaceAction::None).keeps_tab(true) } else { graph };
        let _ = graph.show_items(ui, &source, &mut |id, _| Node::new(*id, shown[id.0 as usize]));
    });
    fixture.room(Vec2::new(400.0, 300.0)).commands(CommandInput::new().catalog(catalog)).settle();
    let empty = fixture.by_label("Graph").expect("the graph shows").rect.left_bottom() + Vec2::new(20.0, -20.0);
    fixture.click_at(empty).settle();
    let graph = fixture.focused();
    take_output(fixture.ctx());
    fixture.key(Key::Space, Modifiers::NONE).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let fired = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect();
    (fired, graph.is_some() && fixture.focused() == graph)
}

/// A graph whose Space is the app's (`SpaceAction::None`) and that keeps Tab leaves both keys to the commands of the
/// scope around it, and keeps the focus; by default neither key reaches them.
#[trial]
fn a_graph_leaves_space_and_a_kept_tab_to_the_commands_around_it() {
    assert_eq!(space_and_tab(false).0, Vec::<String>::new(), "by default Space is the graph's and Tab moves the focus");
    assert_eq!(space_and_tab(true), (vec![ON_SPACE.to_owned(), ON_TAB.to_owned()], true), "both keys run the scope's commands");
}

/// A kind's tooltip shows on a rest over its node and a kind without one shows none; a kind's footer is its node's
/// accessible description and a node without a footer has none.
#[trial]
fn a_node_shows_its_kinds_tooltip_and_publishes_its_footer_as_its_description() {
    const TIP: &str = "Previews are limited in size while editing";
    const FOOTER: &str = "512x512 Preview";
    let tipped = Kind { tooltip: Some(TIP), footer: Some(FOOTER), ..Kind::new("A", ["A in", "A out"]) };
    let kinds = vec![tipped, Kind::new("B", ["B in", "B out"])];
    let mut rig = rig(Setup::cards(kinds, vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0)]));
    let shows_tip = |rig: &mut Rig, at: Pos2| {
        rig.fixture.frame(vec![pointer::moved(at)]);
        rig.fixture.advance(DELAY);
        rig.fixture.settle();
        rig.fixture.texts().iter().any(|run| run.text == TIP)
    };
    let (a, b) = (rig.at("A"), rig.at("B"));
    assert!(shows_tip(&mut rig, a), "the kind's tooltip shows on a rest over its node");
    assert!(!shows_tip(&mut rig, b), "a kind without a tooltip shows none");

    let description = |rig: &Rig, name: &str| {
        let node = rig.fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).node;
        rig.fixture.tree().description_of(node).map(str::to_owned)
    };
    assert_eq!(description(&rig, "A").as_deref(), Some(FOOTER), "the footer is the node's description");
    assert_eq!(description(&rig, "B"), None, "a node without a footer has no description");
}

/// A drag from empty space sweeps a marquee: the nodes it touches become the selection, and so do the wires it crosses,
/// without the box holding a whole node or a whole wire; Shift adds to what was selected. A drag from a node still moves
/// the node and selects no wire. The same holds zoomed and panned.
#[trial]
fn a_drag_from_empty_space_selects_the_nodes_and_wires_its_marquee_touches() {
    for (zoom, pan) in [(1.0, Vec2::ZERO), (0.5, Vec2::new(30.0, 10.0))] {
        let kinds = vec![
            Kind::new("A", ["A in", "A out"]),
            Kind::new("B", ["B in", "B out"]),
            Kind::new("C", ["C in", "C out"]),
            Kind::new("D", ["D in", "D out"]),
        ];
        let places = vec![Pos2::new(20.0, 20.0), Pos2::new(270.0, 20.0), Pos2::new(20.0, 200.0), Pos2::new(270.0, 200.0)];
        let wires = vec![Wire::new(1, port(0, 1), port(1, 0)), Wire::new(2, port(2, 1), port(3, 0))];
        let mut rig = rig(Setup { wires, zoom, pan, ..Setup::cards(kinds, places) });
        let nodes = |rig: &Rig| {
            let mut items = rig.nodes.borrow().items.clone();
            items.sort_unstable_by_key(|id| id.0);
            items
        };

        // A box over the corner of A only: A is selected, no wire.
        let a = rig.fixture.by_label("A").expect("A shows").rect;
        rig.drag(a.left_top() - Vec2::new(6.0, 6.0), a.center());
        assert_eq!(nodes(&rig), [NodeId::new(0)], "zoom {zoom}: the marquee over part of A selects it");
        assert!(rig.wires_selected().is_empty(), "zoom {zoom}: and no wire");

        // A small box across the first wire's middle: the wire alone.
        let first = rig.at("A out").lerp(rig.at("B in"), 0.5);
        rig.drag(first - Vec2::new(10.0, 10.0), first + Vec2::new(10.0, 10.0));
        assert_eq!(rig.wires_selected(), [1], "zoom {zoom}: the marquee across a wire selects it");
        assert!(nodes(&rig).is_empty(), "zoom {zoom}: and no node");

        // Shift adds the second wire and keeps the first.
        let second = rig.at("C out").lerp(rig.at("D in"), 0.5);
        rig.fixture.hold(Modifiers::SHIFT);
        rig.drag(second - Vec2::new(10.0, 10.0), second + Vec2::new(10.0, 10.0));
        rig.fixture.hold(Modifiers::NONE);
        assert_eq!(rig.wires_selected(), [1, 2], "zoom {zoom}: Shift adds the crossed wire");

        // A drag from a node moves it: no marquee, no wire.
        rig.click(first + Vec2::new(0.0, 60.0), Modifiers::NONE);
        rig.drag(rig.at("A"), rig.at("A") + Vec2::new(0.0, 40.0));
        assert!(rig.wires_selected().is_empty(), "zoom {zoom}: a node drag selects no wire");
        let [_, _, commits, _] = rig.moves();
        assert_eq!(commits, 1, "zoom {zoom}: the node drag is a move");
    }
}

/// Shift keeps the original picks first, even when the box crosses them again. New wires follow drawing order.
#[trial]
fn a_large_marquee_adds_each_wire_once_in_order() {
    let count = 160_u32;
    let kinds = vec![Kind::new("Card", ["In", "Out"]); count as usize + 1];
    let places: Vec<_> = (0..=count).map(|i| Pos2::new(40.0 + i as f32 * 200.0, 40.0)).collect();
    let end = places[count as usize] + CARD;
    let wires: Vec<_> = (0..count).map(|i| Wire::new(u64::from(count - i), port(i, 1), port(i + 1, 0))).collect();
    let mut expected: Vec<_> = wires.iter().map(|wire| wire.id).collect();
    let mut rig = rig(Setup { wires, ..Setup::cards(kinds, places) });

    // Pick the last two wires before dragging across the chain, well beyond the viewport.
    expected.rotate_right(2);
    let (anchor, lead) = (Some(expected[0]), Some(expected[1]));
    *rig.wired.borrow_mut() = Selection::new(expected[..2].to_vec(), lead, anchor);
    let origin = rig.fixture.by_label("Graph").expect("the graph shows").rect.min;
    rig.fixture.hold(Modifiers::SHIFT);
    rig.drag(origin + Vec2::splat(5.0), origin + end.to_vec2());

    assert_eq!(*rig.wired.borrow(), Selection::new(expected, lead, anchor));
}

/// The text `text` painted last frame, whole and not clipped away.
fn shown_text(rig: &Rig, text: &str) -> Option<Rect> {
    rig.fixture.texts().iter().find(|run| run.text == text && run.clip.contains_rect(run.rect)).map(|run| run.rect)
}

/// With names outside, the hovered node's port names show whole outside its card, inputs left of it and outputs right
/// of it, and hide with the pointer away; a footer below the card shows whole under the card's bottom edge, hovered or
/// not.
#[trial]
fn outside_port_names_and_a_footer_below_show_past_the_card() {
    let footed = Kind { footer: Some("2048x2048 - C16"), below: true, ..Kind::new("A", ["Primary input", "Output"]) };
    let kinds = vec![footed, Kind::new("B", ["B in", "B out"])];
    let places = vec![Pos2::new(120.0, 60.0), Pos2::new(300.0, 60.0)];
    let mut rig = rig(Setup { labels: PortLabels::Outside, ..Setup::cards(kinds, places) });
    let card = rig.fixture.by_label("A").expect("A shows").rect;

    let footer = shown_text(&rig, "2048x2048 - C16").expect("the footer shows whole");
    // The caption centres in its band under the card; its line may stand a rounding above the band.
    let under = card.bottom() - 1.0;
    assert!(footer.top() >= under, "the footer {footer:?} lies under the card {card:?}");
    assert!(shown_text(&rig, "Primary input").is_none(), "no names with the pointer away");

    rig.fixture.frame(vec![pointer::moved(card.center())]).settle();
    let input = shown_text(&rig, "Primary input").expect("the input's name shows whole");
    let output = shown_text(&rig, "Output").expect("the output's name shows whole");
    assert!(input.right() <= card.left(), "the input's name {input:?} lies left of the card {card:?}");
    assert!(output.left() >= card.right(), "the output's name {output:?} lies right of the card {card:?}");
    assert!(shown_text(&rig, "B in").is_none(), "a node the pointer is not over names no port");
    assert!(shown_text(&rig, "2048x2048 - C16").is_some(), "the footer still shows");
}

/// An overlay header shows its title over the top of the body at rest and clears while the pointer is over the node,
/// so the whole body shows.
#[trial]
fn an_overlay_header_clears_while_the_pointer_is_over_its_node() {
    let kinds = vec![Kind { overlay: true, ..Kind::new("Blur", ["Blur in", "Blur out"]) }];
    let mut rig = rig(Setup::cards(kinds, vec![Pos2::new(120.0, 60.0)]));
    let card = rig.fixture.by_label("Blur").expect("the node shows").rect;
    let title = shown_text(&rig, "Blur").expect("the title shows at rest");
    // The kind's band is 18 high, from the card's top.
    let band = Rect::from_min_size(card.min, Vec2::new(card.width(), 18.0)).expand(1.0);
    assert!(band.contains_rect(title), "the title {title:?} lies in the band at the card's top {card:?}");

    rig.fixture.frame(vec![pointer::moved(card.center())]).settle();
    assert!(shown_text(&rig, "Blur").is_none(), "the band and its title clear while hovered");
}

/// The inks of the text runs reading `text` that a new frame paints.
fn inks_of(rig: &mut Rig, text: &str) -> Vec<egui::Color32> {
    let ink = |shape: &egui::epaint::TextShape| {
        shape
            .galley
            .job
            .sections
            .first()
            .map(|section| section.format.color)
            .filter(|color| *color != egui::Color32::PLACEHOLDER)
            .unwrap_or(shape.fallback_color)
    };
    rig.fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(run) if run.galley.text() == text => Some(ink(run)),
            _ => None,
        })
        .collect()
}

/// A header asked for a white, centred title that it keeps paints it white and centred on a light band, where the
/// theme's ink would be dark, and keeps it white over a dark shadow while the band clears under the pointer.
#[trial]
fn a_header_that_keeps_a_white_title_shows_it_centred_and_shadowed_while_hovered() {
    for icon in [false, true] {
        a_kept_white_title_shows_centred_and_shadowed(icon);
    }
}

/// The header trial's checks, with or without an icon at the band's end: an icon must not pull a centred title off
/// the band's centre, at rest or while hovered.
fn a_kept_white_title_shows_centred_and_shadowed(icon: bool) {
    let kinds = vec![Kind { white_title: true, icon, ..Kind::new("Blur", ["Blur in", "Blur out"]) }];
    let mut rig = rig(Setup::cards(kinds, vec![Pos2::new(120.0, 60.0)]));
    let card = rig.fixture.by_label("Blur").expect("the node shows").rect;
    let title = shown_text(&rig, "Blur").expect("the title shows at rest");
    assert!((title.center().x - card.center().x).abs() < 1.0, "icon {icon}: the title {title:?} centres on the card {card:?}");
    assert_eq!(inks_of(&mut rig, "Blur"), vec![egui::Color32::WHITE], "one white title on the light band");

    // The band's fill shows at rest, so its absence while hovered is the header's doing.
    let band = egui::Color32::from_rgb(240, 220, 120);
    let fills = |rig: &mut Rig| {
        let shapes = rig.fixture.frame_shapes();
        shapes.iter().filter(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == band)).count()
    };
    assert!(fills(&mut rig) > 0, "icon {icon}: the band's fill shows at rest");

    rig.fixture.frame(vec![pointer::moved(card.center())]).settle();
    let title = shown_text(&rig, "Blur").expect("the title stays while hovered");
    // The first run reading the title may be a shadow copy, a unit off the title.
    assert!((title.center().x - card.center().x).abs() < 1.5, "icon {icon}: the title {title:?} stays centred");
    let inks = inks_of(&mut rig, "Blur");
    assert_eq!(inks.last(), Some(&egui::Color32::WHITE), "the title is painted white, over its shadow: {inks:?}");
    assert_eq!(fills(&mut rig), 0, "icon {icon}: the band's fill clears while hovered, and only the title stays");
    let dark = |ink: &&egui::Color32| egui::Rgba::from(**ink).intensity() < 0.5;
    assert!(inks.iter().filter(dark).count() > 1, "a dark shadow rings the title: {inks:?}");
}

#[trial]
fn a_wire_with_both_ends_outside_the_view_can_be_selected_and_marqueed() {
    let kinds = vec![Kind::new("Source", ["in", "out"]), Kind::new("Destination", ["in", "out"])];
    let mut setup = Setup::cards(kinds, vec![Pos2::new(-2300.0, 120.0), Pos2::new(2700.0, 120.0)]);
    setup.wires.push(Wire::new(40, port(0, 1), port(1, 0)));
    let mut rig = rig(setup);
    let graph = rig.fixture.by_label("Graph").expect("graph");
    let crossing = graph.rect.min + Vec2::new(150.0, 120.0 + CARD.y * 0.5);
    rig.click(crossing, Modifiers::NONE);
    assert_eq!(rig.wires_selected(), [40]);
    rig.click(crossing - Vec2::splat(16.0), Modifiers::NONE);
    assert!(rig.wires_selected().is_empty());
    rig.drag(crossing - Vec2::splat(8.0), crossing + Vec2::splat(8.0));
    assert_eq!(rig.wires_selected(), [40]);
}

#[trial]
fn a_high_port_instance_detaches_the_wire_at_its_last_input_after_a_move() {
    use std::cell::Cell;
    struct Wide;
    impl NodeKind for Wide {
        fn port_direction(&self, _port: usize) -> PortDirection {
            PortDirection::Input
        }
        fn title(&self) -> &str {
            "Wide instance"
        }
        fn port_count(&self) -> usize {
            320
        }
        fn port_name(&self, i: usize) -> String {
            format!("Input {i}")
        }
        fn port_offset(&self, i: usize, size: Vec2) -> Vec2 {
            Vec2::new(0.0, if i == 319 { 0.5 * size.y } else { -2000.0 - i as f32 * 16.0 })
        }
    }
    let offset = Rc::new(Cell::new(0.0));
    let position = offset.clone();
    let detached = Rc::new(Cell::new(None));
    let result = detached.clone();
    let source_kind = Kind::new("Source", ["first", "out"]);
    let wide = Wide;
    let mut fixture = Fixture::new(move |ui| {
        let kinds: [&dyn NodeKind; 2] = [&source_kind, &wide];
        let rects = [Rect::from_min_size(Pos2::new(15.0, 20.0), CARD), Rect::from_min_size(Pos2::new(260.0, 50.0 + position.get()), CARD)];
        let wires = [Wire::new(77, port(0, 1), port(1, 319))];
        let ids = [NodeId::new(0), NodeId::new(1)];
        let source = keyed(&ids, |id: &NodeId| *id);
        let out = NodeGraph::new(&rects, &kinds, &wires).geometry_changes(1, &[NodeId::new(1)]).label("Wide graph").show_items(
            ui,
            &source,
            &mut |id, _| Node::new(*id, kinds[id.0 as usize]),
        );
        for event in out.collection.events {
            if let CollectionEvent::Item(_, NodeEvent::WireEnded { detached, .. }) = event {
                result.set(detached);
            }
        }
    });
    fixture.settle();
    let before = fixture.by_label("Input 319").expect("last input").center();
    offset.set(65.0);
    fixture.frame(vec![]).settle();
    let from = fixture.by_label("Input 319").expect("moved last input").center();
    assert!(from.y > before.y);
    fixture.frame(vec![pointer::moved(from), pointer::press(from)]);
    let to = from - Vec2::splat(25.0);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::release(to)]).settle();
    assert_eq!(detached.get(), Some(77));
}

/// A stroke's ink and the segments of its line: what a wire paints.
type Stroke = ([Pos2; 2], egui::Color32);

/// The straight segments of the open lines a new frame paints, each with its ink.
fn strokes(rig: &mut Rig) -> Vec<Stroke> {
    let mut out = Vec::new();
    for shape in rig.fixture.frame_shapes() {
        match shape {
            egui::Shape::LineSegment { points, stroke } => out.push((points, stroke.color)),
            egui::Shape::Path(path) if !path.closed => {
                if let egui::epaint::ColorMode::Solid(ink) = path.stroke.color {
                    out.extend(path.points.windows(2).map(|pair| ([pair[0], pair[1]], ink)));
                }
            }
            _ => {}
        }
    }
    out
}

/// The band along the level wire from `from` to `to`, clear of the port handles at its ends.
fn band_between(from: Pos2, to: Pos2) -> Rect {
    Rect::from_two_pos(from + Vec2::new(16.0, -3.0), to + Vec2::new(-16.0, 3.0))
}

/// The runs along x of the segments a new frame paints across `band`, each with its ink.
fn strokes_across(rig: &mut Rig, band: Rect) -> Vec<((f32, f32), egui::Color32)> {
    strokes(rig)
        .into_iter()
        .map(|([a, b], ink)| (Rect::from_two_pos(a, b), ink))
        .filter(|(bounds, _)| bounds.intersects(band))
        .map(|(bounds, ink)| ((bounds.min.x, bounds.max.x), ink))
        .collect()
}

/// The first x across `band` that none of `runs` reaches, if there is one.
fn gap_in(runs: &[((f32, f32), egui::Color32)], band: Rect) -> Option<f32> {
    let steps = (band.width() * 4.0) as usize;
    (0..=steps).map(|step| band.min.x + step as f32 / 4.0).find(|x| !runs.iter().any(|((low, high), _)| (*low..=*high).contains(x)))
}

/// Whether a line a new frame paints passes within a point of `at`.
fn painted_through(rig: &mut Rig, at: Pos2) -> bool {
    strokes(rig).iter().any(|([a, b], _)| {
        let along = *b - *a;
        let t = if along.length_sq() > 0.0 { ((at - *a).dot(along) / along.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
        at.distance(*a + along * t) <= 1.0
    })
}

/// A wire given no look in a graph given no route paints as a wire given the default look on a curve does: unbroken
/// between its nodes. A wire that touches a selected node still takes another ink.
#[trial]
fn a_wire_in_the_default_look_and_route_paints_as_before() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0)];
    let plain = vec![Wire::new(1, port(0, 1), port(1, 0))];
    let given = vec![Wire::new(1, port(0, 1), port(1, 0)).look(WireLook::new())];
    let mut graph = rig(Setup { wires: plain, ..Setup::cards(kinds.clone(), places.clone()) });
    let mut explicit = rig(Setup { wires: given, route: Some(WireRoute::Curve), ..Setup::cards(kinds, places) });
    let band = band_between(graph.at("A out"), graph.at("B in"));

    let runs = strokes_across(&mut graph, band);
    assert!(!runs.is_empty() && gap_in(&runs, band).is_none(), "the wire runs unbroken: {runs:?}");
    assert_eq!(runs, strokes_across(&mut explicit, band), "no look and no route are the default look on a curve");

    graph.click(graph.at("A"), Modifiers::NONE);
    let hot = strokes_across(&mut graph, band);
    assert!(!hot.is_empty() && hot.iter().all(|(_, ink)| *ink != runs[0].1), "a wire touching a selected node changes its ink: {hot:?}");
}

/// An orthogonal wire is painted along its vertical run and takes a click there, away from the straight line between
/// its ends, and is neither painted nor clicked on that line. A curve between the same ports misses the point on the
/// vertical run.
#[trial]
fn an_orthogonal_wire_takes_clicks_on_its_vertical_run_and_not_on_the_straight_line() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    // B lies far right of and below A, so the vertical run is long and stands well away from the curve and the diagonal.
    let places = vec![Pos2::new(20.0, 20.0), Pos2::new(280.0, 220.0)];
    let wires = vec![Wire::new(1, port(0, 1), port(1, 0))];
    for route in [WireRoute::Orthogonal, WireRoute::Curve] {
        let orthogonal = route == WireRoute::Orthogonal;
        let mut rig = rig(Setup { wires: wires.clone(), route: Some(route), ..Setup::cards(kinds.clone(), places.clone()) });
        let (out, into) = (rig.at("A out"), rig.at("B in"));
        let on_vertical = Pos2::new((out.x + into.x) / 2.0, out.y + 30.0);
        let on_straight = out.lerp(into, 0.25);

        assert_eq!(painted_through(&mut rig, on_vertical), orthogonal, "{route:?}: the wire is painted on the vertical run's point");
        rig.click(on_vertical, Modifiers::NONE);
        assert_eq!(rig.wires_selected(), if orthogonal { vec![1] } else { vec![] }, "{route:?}: a click on the vertical run's point");
        if orthogonal {
            assert!(!painted_through(&mut rig, on_straight), "the wire is not painted on the straight line between its ends");
            rig.click(on_straight, Modifiers::NONE);
            assert!(rig.wires_selected().is_empty(), "a click on the straight line between the ends misses the wire");
        }
    }
}

/// An orthogonal wire that feeds back between ports on one row (or, turned a quarter, one column) detours off that row
/// between the nodes instead of doubling back along it over its leads. The detour is painted, takes a click and a
/// marquee there, and still shows when the view leaves the row out.
#[trial]
fn an_orthogonal_wire_back_between_ports_on_one_row_detours_off_the_row() {
    for column in [false, true] {
        let mut kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
        for kind in &mut kinds {
            kind.column = column;
        }
        // B lies before A on A's row or column, with a gap between the cards: the wire from A's output feeds back into B.
        let places =
            if column { vec![Pos2::new(150.0, 160.0), Pos2::new(150.0, 30.0)] } else { vec![Pos2::new(240.0, 100.0), Pos2::new(40.0, 100.0)] };
        let wires = vec![Wire::new(1, port(0, 1), port(1, 0))];
        let setup = || Setup { wires: wires.clone(), route: Some(WireRoute::Orthogonal), ..Setup::cards(kinds.clone(), places.clone()) };
        let mut graph = rig(setup());
        let (out, into) = (graph.at("A out"), graph.at("B in"));
        assert!(if column { out.x == into.x } else { out.y == into.y }, "{column}: the ports share a row");
        // The middle of the gap between the cards, on the ports' row, and where the wire crosses the line across it.
        let gap = out.lerp(into, 0.5);
        let across = |p: Pos2| if column { p.x } else { p.y };
        let along = |p: Pos2| if column { p.y } else { p.x };
        let crossings: Vec<f32> = strokes(&mut graph)
            .into_iter()
            .filter(|([a, b], _)| along(*a).min(along(*b)) <= along(gap) && along(gap) <= along(*a).max(along(*b)) && along(*a) != along(*b))
            .map(|([a, b], _)| across(a.lerp(b, (along(gap) - along(a)) / (along(b) - along(a)))))
            .collect();
        assert!(!crossings.is_empty(), "{column}: the wire crosses the gap between the cards");
        assert!(crossings.iter().all(|at| (at - across(gap)).abs() > 8.0), "{column}: it crosses away from the row: {crossings:?}");
        assert!(!painted_through(&mut graph, gap), "{column}: it does not run back along the row");
        let detour = if column { Pos2::new(crossings[0], gap.y) } else { Pos2::new(gap.x, crossings[0]) };
        let clear = gap - (detour - gap);

        graph.click(detour, Modifiers::NONE);
        assert_eq!(graph.wires_selected(), [1], "{column}: a click on the detour takes the wire");
        graph.click(clear, Modifiers::NONE);
        assert!(graph.wires_selected().is_empty(), "{column}: a click on the other side of the row misses it");
        // A box around the detour that does not reach the row.
        graph.drag(detour - Vec2::splat(6.0), detour + Vec2::splat(6.0));
        assert_eq!(graph.wires_selected(), [1], "{column}: the marquee across the detour takes the wire");

        // Panned so the view's near edge lies between the row and the detour, only the detour is in view.
        let view = graph.fixture.by_label("Graph").expect("graph").rect;
        let edge = if column { Vec2::new(view.min.x - (out.x + detour.x) / 2.0, 0.0) } else { Vec2::new(0.0, view.min.y - (out.y + detour.y) / 2.0) };
        let mut panned = rig(Setup { pan: edge, ..setup() });
        assert!(painted_through(&mut panned, detour + edge), "{column}: the detour is painted with the row out of view");
        panned.click(detour + edge, Modifiers::NONE);
        assert_eq!(panned.wires_selected(), [1], "{column}: and takes a click");
    }
}

/// An orthogonal wire whose ends leave no room between them on the axis it runs along (facing ports at one x, or at one
/// y turned a quarter), or whose one corner would be level with an end, still leaves its output and enters its input
/// along each port's normal: the wire is painted on both leads, and takes a click and a marquee on them.
#[trial]
fn an_aligned_orthogonal_wire_leaves_and_enters_along_its_ports_normals() {
    // Whether each node's ports sit on the top and bottom, where they stand, and each lead's way out of its port.
    let cases = [
        // Facing ports at one x: B's input lies straight below A's output.
        ([false, false], [Pos2::new(40.0, 40.0), Pos2::new(140.0, 180.0)], [Vec2::X, -Vec2::X]),
        // The same turned a quarter: B's input lies level with A's output, to its right.
        ([true, true], [Pos2::new(40.0, 40.0), Pos2::new(160.0, 100.0)], [Vec2::Y, -Vec2::Y]),
        // A side of each kind, the corner level with the output: B's top input lies straight below A's output.
        ([false, true], [Pos2::new(40.0, 40.0), Pos2::new(90.0, 180.0)], [Vec2::X, -Vec2::Y]),
        // A side of each kind, the corner level with the input: B's top input lies level with A's output.
        ([false, true], [Pos2::new(40.0, 40.0), Pos2::new(240.0, 70.0)], [Vec2::X, -Vec2::Y]),
    ];
    for (column, places, [departs, enters]) in cases {
        let mut kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
        for (kind, column) in kinds.iter_mut().zip(column) {
            kind.column = column;
        }
        let wires = vec![Wire::new(1, port(0, 1), port(1, 0))];
        let mut graph = rig(Setup { wires, route: Some(WireRoute::Orthogonal), ..Setup::cards(kinds, places.to_vec()) });
        let (out, into) = (graph.at("A out"), graph.at("B in"));
        let departure = out + departs * 15.0;
        let approach = into + enters * 15.0;

        assert!(painted_through(&mut graph, departure), "{places:?}: the wire leaves along the output's normal");
        assert!(painted_through(&mut graph, approach), "{places:?}: the wire enters along the input's normal");
        graph.click(departure, Modifiers::NONE);
        assert_eq!(graph.wires_selected(), [1], "{places:?}: a click on the lead out takes the wire");
        graph.click(departure + departs * 40.0 - enters * 40.0, Modifiers::NONE);
        assert!(graph.wires_selected().is_empty(), "{places:?}: a click on empty canvas clears it");
        graph.drag(approach - Vec2::splat(5.0), approach + Vec2::splat(5.0));
        assert_eq!(graph.wires_selected(), [1], "{places:?}: the marquee across the lead in takes the wire");
    }
}

/// A dimmed wire paints in a tone of lower contrast with the canvas than a wire in the default look, and takes a click;
/// a dimmed node stays in the accessibility tree and takes a click. A wire with an ink of its own keeps that ink when it
/// touches a selected node.
#[trial]
fn a_dimmed_wire_paints_quieter_and_dimmed_wires_and_nodes_stay_interactive() {
    let kinds = vec![
        Kind::new("A", ["A in", "A out"]),
        Kind::new("B", ["B in", "B out"]),
        Kind::new("C", ["C in", "C out"]),
        Kind::new("D", ["D in", "D out"]),
        Kind::new("E", ["E in", "E out"]),
        Kind::new("F", ["F in", "F out"]),
    ];
    let places = vec![
        Pos2::new(40.0, 20.0),
        Pos2::new(240.0, 20.0),
        Pos2::new(40.0, 120.0),
        Pos2::new(240.0, 120.0),
        Pos2::new(40.0, 220.0),
        Pos2::new(240.0, 220.0),
    ];
    let wires = vec![
        Wire::new(1, port(0, 1), port(1, 0)),
        Wire::new(2, port(2, 1), port(3, 0)).look(WireLook::new().dimmed(true)),
        Wire::new(3, port(4, 1), port(5, 0)).look(WireLook::new().ink(ColorToken::TextNormal)),
    ];
    let mut rig = rig(Setup { wires, dimmed: vec![3], ..Setup::cards(kinds, places) });
    let colors = (*rig.colors.borrow()).expect("the graph was shown");
    let canvas = colors.surface.canvas;
    let contrast = |ink: egui::Color32| craft_theme::contrast_ratio(craft_theme::over(Rgba::from(ink), canvas), canvas);
    let ink_across = |rig: &mut Rig, from: &str, to: &str| {
        let band = band_between(rig.at(from), rig.at(to));
        strokes_across(rig, band).first().map(|(_, ink)| *ink).unwrap_or_else(|| panic!("the wire from {from} is painted"))
    };

    let (plain, dimmed) = (ink_across(&mut rig, "A out", "B in"), ink_across(&mut rig, "C out", "D in"));
    assert!(contrast(dimmed) < contrast(plain), "the dimmed wire {dimmed:?} stands out less from the canvas than {plain:?}");

    rig.click(rig.at("E"), Modifiers::NONE);
    let inked = ink_across(&mut rig, "E out", "F in");
    assert_eq!(Rgba::from(inked), colors.get(ColorToken::TextNormal), "the wire's own ink wins over the selected node's");

    rig.click(rig.at("D"), Modifiers::NONE);
    assert_eq!(rig.nodes.borrow().items, [NodeId::new(3)], "the dimmed node is in the tree and takes a click");
    rig.click(rig.at("C out").lerp(rig.at("D in"), 0.5), Modifiers::NONE);
    assert_eq!(rig.wires_selected(), [2], "the dimmed wire takes a click");
}

/// A dashed wire leaves gaps along its path where a solid wire runs unbroken, and a click in a gap still takes it.
#[trial]
fn a_dashed_wire_leaves_gaps_along_its_path_and_takes_clicks_in_them() {
    let kinds = vec![
        Kind::new("A", ["A in", "A out"]),
        Kind::new("B", ["B in", "B out"]),
        Kind::new("C", ["C in", "C out"]),
        Kind::new("D", ["D in", "D out"]),
    ];
    let places = vec![Pos2::new(40.0, 40.0), Pos2::new(240.0, 40.0), Pos2::new(40.0, 180.0), Pos2::new(240.0, 180.0)];
    let wires = vec![Wire::new(1, port(0, 1), port(1, 0)), Wire::new(2, port(2, 1), port(3, 0)).look(WireLook::new().dashed(true))];
    let mut rig = rig(Setup { wires, ..Setup::cards(kinds, places) });
    let (solid_band, dashed_band) = (band_between(rig.at("A out"), rig.at("B in")), band_between(rig.at("C out"), rig.at("D in")));

    let solid = strokes_across(&mut rig, solid_band);
    assert!(!solid.is_empty() && gap_in(&solid, solid_band).is_none(), "the solid wire runs unbroken: {solid:?}");
    let dashed = strokes_across(&mut rig, dashed_band);
    let gap = gap_in(&dashed, dashed_band).filter(|_| !dashed.is_empty()).expect("the dashed wire is painted with gaps");

    rig.click(Pos2::new(gap, dashed_band.center().y), Modifiers::NONE);
    assert_eq!(rig.wires_selected(), [2], "a click in a gap takes the dashed wire");
}

/// `shape`'s fill where it covers `at`.
fn fill_at(shape: &egui::Shape, at: Pos2) -> Option<egui::Color32> {
    match shape {
        egui::Shape::Rect(rect) if rect.blur_width == 0.0 && rect.rect.contains(at) => Some(rect.fill),
        egui::Shape::Circle(circle) if circle.center.distance(at) <= circle.radius => Some(circle.fill),
        _ => None,
    }
}

/// What shows at `at` on `canvas` once `shapes` are painted, with the pixel `ink` painted there after the first `index`
/// of them when one is given: whatever is painted over an ink changes the ink too.
fn shown_at(shapes: &[egui::Shape], canvas: Rgba, at: Pos2, ink: Option<(usize, egui::Color32)>) -> Rgba {
    let mut shown = egui::Color32::from_rgb(canvas.0[0], canvas.0[1], canvas.0[2]);
    for (index, shape) in shapes.iter().enumerate() {
        match ink {
            Some((inked, ink)) if inked == index => shown = shown.blend(ink),
            _ => shown = fill_at(shape, at).map_or(shown, |fill| shown.blend(fill)),
        }
    }
    Rgba::from(shown)
}

/// The contrast of the ink of shape `index` with what shows beside it at `at`.
fn shown_contrast(shapes: &[egui::Shape], canvas: Rgba, at: Pos2, index: usize, ink: egui::Color32) -> f64 {
    contrast_ratio(shown_at(shapes, canvas, at, Some((index, ink))), shown_at(shapes, canvas, at, None))
}

/// The text run `text` among `shapes`: its index, centre and ink.
fn text_in(shapes: &[egui::Shape], text: &str) -> (usize, Pos2, egui::Color32) {
    let found = shapes.iter().enumerate().find_map(|(index, shape)| match shape {
        egui::Shape::Text(run) if run.galley.job.text == text => {
            let ink = run.override_text_color.unwrap_or(run.galley.job.sections[0].format.color);
            let ink = if ink == egui::Color32::PLACEHOLDER { run.fallback_color } else { ink };
            Some((index, run.visual_bounding_rect().center(), ink))
        }
        _ => None,
    });
    found.unwrap_or_else(|| panic!("{text} is painted"))
}

/// The topmost outline among `shapes` that runs along `around`, within a point: its index and ink.
fn outline_in(shapes: &[egui::Shape], around: Rect) -> Option<(usize, egui::Color32)> {
    let along = |rect: Rect| rect.min.distance(around.min) <= 1.5 && rect.max.distance(around.max) <= 1.5;
    shapes.iter().enumerate().rev().find_map(|(index, shape)| match shape {
        egui::Shape::Rect(rect) if along(rect.rect) && rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 => Some((index, rect.stroke.color)),
        _ => None,
    })
}

/// The selected node of a disabled graph keeps the edge that tells it from the others.
#[trial]
fn a_disabled_graph_shows_which_node_is_selected() {
    let kinds = vec![Kind::new("A", ["A in", "A out"]), Kind::new("B", ["B in", "B out"])];
    let mut rig = rig(Setup::cards(kinds, vec![Pos2::new(20.0, 20.0), Pos2::new(220.0, 20.0)]));
    *rig.nodes.borrow_mut() = Selection::single(NodeId::new(0));
    let mut edges = |enabled: bool| {
        rig.enabled.set(enabled);
        rig.fixture.settle();
        let shapes = rig.fixture.frame_shapes();
        ["A", "B"].map(|name| {
            let card = rig.fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect;
            outline_in(&shapes, card).map(|(_, ink)| ink)
        })
    };
    let ([selected, plain], [off_selected, off_plain]) = (edges(true), edges(false));
    assert_ne!(selected, plain, "premise: the selected node's edge stands out");
    assert_eq!(off_selected, selected, "the selected node of the disabled graph");
    assert_ne!(off_selected, off_plain, "the other node of the disabled graph");
}

/// In every built-in theme's high contrast, a dimmed node's card shows darker than a plain node's, while its title,
/// footer, port names and selected edge, and its inline control with the control's focus ring, keep the theme's contrast
/// minimums against what is painted behind and over them. The control still takes a click.
#[trial]
fn a_dimmed_node_stays_readable_in_high_contrast() {
    let modes = [Mode::Light, Mode::Dark];
    for (theme, mode) in craft_theme::builtins().iter().flat_map(|theme| modes.map(|mode| (theme.id.clone(), mode))) {
        let dim = Kind { folds: true, footer: Some("48 kHz"), ..Kind::new("Dim", ["B in", "B out"]) };
        let kinds = vec![Kind::new("Plain", ["A in", "A out"]), dim];
        let size = Vec2::new(160.0, 120.0);
        let places = vec![Pos2::new(20.0, 20.0), Pos2::new(220.0, 20.0)];
        let setup = Setup { sizes: vec![size; 2], labels: PortLabels::OnHover, dimmed: vec![1], ..Setup::cards(kinds, places) };
        let mut rig = rig(setup);
        rig.fixture.theme_id(theme.clone()).theme(mode, Contrast::High).settle();
        let case = format!("{theme:?} {mode:?}");
        let canvas = (*rig.colors.borrow()).expect("the graph was shown").surface.canvas;
        let (text_least, mark_least) = (text_contrast_min(Contrast::High), non_text_contrast_min(Contrast::High));

        let details = rig.fixture.by_label("Details").expect("the control shows");
        rig.click(details.center(), Modifiers::NONE);
        let edits = rig.events.borrow().iter().filter(|event| matches!(event, CollectionEvent::Item(_, NodeEvent::Edit(())))).count();
        assert_eq!(edits, 1, "{case}: the control of a dimmed node takes a click");

        let card = rig.fixture.by_label("Dim").expect("the node shows").rect;
        rig.click(card.right_top() + Vec2::new(-20.0, 40.0), Modifiers::NONE);
        assert_eq!(rig.nodes.borrow().items, [NodeId::new(1)], "{case}: the dimmed node takes a click");
        let shapes = rig.fixture.frame_shapes();

        let luminance = |at: Pos2| craft_theme::relative_luminance(shown_at(&shapes, canvas, at, None));
        let blank = Vec2::new(-20.0, 20.0);
        let plain = rig.fixture.by_label("Plain").expect("the node shows").rect;
        assert!(luminance(card.right_top() + blank) < luminance(plain.right_top() + blank), "{case}: the dimmed card shows darker");

        for text in ["Dim", "48 kHz", "B in", "B out"] {
            let (index, at, ink) = text_in(&shapes, text);
            let ratio = shown_contrast(&shapes, canvas, at, index, ink);
            assert!(ratio >= text_least, "{case}: {text} reads at {ratio:.2}:1");
        }
        let (index, ink) = outline_in(&shapes, card).expect("the selected edge is painted");
        let ratio = shown_contrast(&shapes, canvas, card.left_top() + Vec2::new(20.0, 4.0), index, ink);
        assert!(ratio >= mark_least, "{case}: the selected edge shows at {ratio:.2}:1");

        rig.fixture.key(Key::Tab, Modifiers::NONE).access(AccessActionKind::Focus, &details).settle();
        let shapes = rig.fixture.frame_shapes();
        let (index, ink) = outline_in(&shapes, details.rect).unwrap_or_else(|| panic!("{case}: the focused control is ringed"));
        let ratio = shown_contrast(&shapes, canvas, details.rect.left_top() + Vec2::splat(1.0), index, ink);
        assert!(ratio >= mark_least, "{case}: the control's focus ring shows at {ratio:.2}:1");
        let glyph = shapes.iter().enumerate().find_map(|(index, shape)| match shape {
            // A polygon's fill is a mesh whose edge fades out: its ink is its most opaque vertex's.
            egui::Shape::Mesh(mesh) if details.rect.contains_rect(mesh.calc_bounds()) => {
                mesh.vertices.iter().map(|vertex| vertex.color).max_by_key(|color| color.a()).map(|ink| (index, ink))
            }
            _ => None,
        });
        let (index, ink) = glyph.unwrap_or_else(|| panic!("{case}: the control paints its glyph"));
        let ratio = shown_contrast(&shapes, canvas, details.center(), index, ink);
        assert!(ratio >= mark_least, "{case}: the control's glyph shows at {ratio:.2}:1");
    }
}

/// Accessible bounds on a clipped, zoomed card still point to the parts a user can drag from and onto.
#[trial]
fn batched_ports_at_the_clip_edge_keep_their_screen_position_and_actions() {
    let kinds = vec![Kind::new("First", ["A in", "A out"]), Kind::new("Second", ["B in", "B out"])];
    let places = vec![Pos2::new(40., 40.), Pos2::new(280., 40.)];
    let setup = Setup { zoom: 0.5, pan: Vec2::new(-21., 65.), ..Setup::cards(kinds, places) };
    let mut graph = graph_rig(setup, true);
    let card = graph.fixture.by_label("First").unwrap().rect;
    let input = graph.fixture.by_label("A in").unwrap().rect;
    assert!(input.is_positive() && input.min.x >= card.min.x && input.intersects(card));
    graph.drag(graph.at("A out"), graph.at("B in"));
    assert_eq!(graph.wired(), [(port(0, 1), port(1, 0), None)]);

    let target = graph.fixture.by_label("Second").unwrap();
    graph.fixture.access(AccessActionKind::Click, &target).settle();
    assert_eq!(graph.nodes.borrow().items, [NodeId::new(1)]);
}

/// A card between two batched neighbours can show rich content and still route clicks to its own controls.
#[trial]
fn a_batched_graph_keeps_a_cards_rich_tip_and_inline_control() {
    const TIP: &str = "Preview settings";
    let middle = Kind { rich_tip: Some(TIP), folds: true, ..Kind::new("Middle", ["B in", "B out"]) };
    let kinds = vec![Kind::new("First", ["A in", "A out"]), middle, Kind::new("Last", ["C in", "C out"])];
    let places = vec![Pos2::new(20., 40.), Pos2::new(180., 40.), Pos2::new(340., 40.)];
    let setup = Setup { sizes: vec![Vec2::new(140., 100.); 3], zoom: 0.75, pan: Vec2::new(10., 20.), ..Setup::cards(kinds, places) };
    let mut graph = graph_rig(setup, true);
    let titles = ["First", "Middle", "Last"];
    let runs = graph.fixture.texts();
    let painted = runs.iter().map(|run| run.text.as_str()).filter(|text| titles.contains(text)).collect::<Vec<_>>();
    assert_eq!(painted, titles, "the independent card paints between its neighbours");
    let card = graph.fixture.by_label("Middle").unwrap();
    graph.fixture.frame(vec![pointer::moved(card.center())]).advance(DELAY).settle();
    assert!(graph.fixture.texts().iter().any(|run| run.text == TIP), "the rich tooltip paints over the zoomed graph");

    let details = graph.fixture.by_label("Details").unwrap();
    assert!(card.rect.contains(details.center()));
    graph.click(details.center(), Modifiers::NONE);
    let edits = graph
        .events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Item(id, NodeEvent::Edit(())) => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(edits, [NodeId::new(1)]);
    graph.fixture.key(Key::Tab, Modifiers::NONE).access(AccessActionKind::Focus, &details).settle();
    assert_eq!(graph.fixture.tree().focused_key(), details.node, "focus reaches the inline control");

    for (id, name) in titles.into_iter().enumerate() {
        let target = graph.fixture.by_label(name).unwrap();
        graph.fixture.access(AccessActionKind::Click, &target).settle();
        assert_eq!(graph.nodes.borrow().items, [NodeId::new(id as u32)], "accessibility click on {name}");
    }
}

/// A port extends past the row. Entering it must reveal the label, and leaving it must not replay a hovered card.
#[trial]
fn a_retained_card_tracks_hover_on_the_overhanging_part_of_a_port() {
    for zoom in [1.0, 0.75] {
        let check = |batch: bool, retain: Option<NodeId>| {
            let kinds = vec![Kind::new("First", ["A in", "A out"]), Kind::new("Middle", ["B in", "B out"]), Kind::new("Last", ["C in", "C out"])];
            let places = vec![Pos2::new(20., 40.), Pos2::new(140., 40.), Pos2::new(260., 40.)];
            let setup = Setup { zoom, labels: PortLabels::OnHover, retain, ..Setup::cards(kinds, places) };
            let mut graph = graph_rig(setup, batch);
            let card = graph.fixture.by_label("Middle").unwrap().rect;
            let port = graph.at("B out") + Vec2::new(2., 0.);
            assert!(!card.contains(port));
            let away = graph.fixture.by_label("Graph").unwrap().rect.left_bottom() + Vec2::new(20., -20.);
            graph.fixture.frame(vec![pointer::moved(away)]).settle().idle(4);
            let idle = craft_ui::testing::last_pass_access_builds(graph.fixture.ctx());
            for (point, visible) in [(port, true), (card.center(), true), (port, true), (away, false)] {
                graph.fixture.frame(vec![pointer::moved(point)]).settle();
                let shown = graph.fixture.texts().iter().any(|run| run.text == "B out");
                assert_eq!(shown, visible, "{zoom}× at {point:?}, batch {batch}, retain {retain:?}");
            }
            graph.fixture.idle(4);
            assert_eq!(craft_ui::testing::last_pass_access_builds(graph.fixture.ctx()), idle);
            idle
        };
        let live = check(false, None);
        check(true, None);
        assert!(check(false, Some(NodeId::new(1))) < live, "the middle card replays while idle at {zoom}×");
    }
}

/// A cached node still offers its port to assistive technology, and a generation change replaces the
/// accessible name even when the new card has exactly the old geometry.
#[trial]
fn a_retained_port_tracks_the_card_generation_and_accepts_an_access_action() {
    check_retained_port(None);
    check_retained_port(Some(CanvasTransform::new(0.75, Vec2::new(10., 20.))));
}

fn check_retained_port(transform: Option<CanvasTransform>) {
    use std::sync::Arc;
    let changed = Rc::new(Cell::new(false));
    let clicked = Rc::new(Cell::new(false));
    let painted = Rc::new(Cell::new(false));
    let (edit, activation, middle) = (changed.clone(), clicked.clone(), painted.clone());
    let generation = [Arc::new(()), Arc::new(())];
    let mut fixture = Fixture::new(move |ui| {
        let revision = usize::from(edit.get());
        let kinds = [
            Kind::new("First", ["A in", "A out"]),
            Kind { painted: Some(middle.clone()), ..Kind::new("Middle", ["B in", ["Original", "Replaced"][revision]]) },
            Kind::new("Last", ["C in", "C out"]),
        ];
        let shown = kinds.each_ref().map(|kind| kind as &dyn NodeKind);
        let ids = [NodeId::new(0), NodeId::new(1), NodeId::new(2)];
        let rects = ids.map(|id| Rect::from_min_size(Pos2::new(20. + 120. * id.0 as f32, 40.), CARD));
        let source = keyed(&ids, |id: &NodeId| *id);
        let graph = NodeGraph::new(&rects, &shown, &[]).label("Graph");
        let graph = if let Some(transform) = transform { graph.zoom(transform) } else { graph };
        let out = graph.show_items(ui, &source, &mut |id, cx| {
            // Only the middle card changes generation, so the extra accessibility build must be its own.
            cx.retain_idle_leaf(&generation[if id.0 == 1 { revision } else { 0 }]);
            Node::new(*id, shown[id.0 as usize])
        });
        if out.collection.events.iter().any(|event| matches!(event, CollectionEvent::Item(id, NodeEvent::Clicked { port: Some(1), .. }) if id.0 == 1))
        {
            activation.set(true);
        }
    });
    fixture.room(Vec2::new(420., 260.)).settle().idle(3);
    assert!(painted.take(), "the middle card was painted live");
    fixture.idle(1);
    assert!(!painted.take(), "the unchanged middle card replays");
    assert!(fixture.texts().iter().any(|run| run.text == "Middle"), "the visible pass retains the painted card");
    assert!(fixture.by_label("Original").is_some());
    let idle = craft_ui::testing::last_pass_access_builds(fixture.ctx());
    changed.set(true);
    fixture.idle(1);
    assert!(painted.take(), "the new generation repaints the middle card");
    assert!(craft_ui::testing::last_pass_access_builds(fixture.ctx()) > idle);
    assert!(fixture.by_label("Original").is_none());
    fixture.idle(2);
    let target = fixture.by_label("Replaced").unwrap();
    fixture.access(AccessActionKind::Click, &target).settle();
    assert!(clicked.get());
}

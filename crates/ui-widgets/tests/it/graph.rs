//! `NodeGraph` and `Node` as a user drives them: wire drags from outputs and inputs (reverse wires, detaching a fed
//! input, refused drops, loose ends in document units), wire selection beside the node selection, node moves and their
//! cancel, Dots that move from their body and wire from just outside it, and the port names, tooltip and footer
//! description a node's kind gives.

use craft_behavior::{CanvasTransform, EditEvent, IconId, Selection, keyed};
use craft_host::target::Os;
use craft_keymap::{Mods, Platform};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, CollectionEvent, Props as _, ShowCollection as _, SpaceAction, TooltipSpec, lead_position};
use craft_ui::graph::{
    Node, NodeEvent, NodeFooter, NodeGraph, NodeHeader, NodeId, NodeKind, NodeShape, NodeTextBounds, PortDirection, PortLabels, PortRef, Wire,
    WireEvent,
};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandScope};
use craft_ui::runtime::frame::take_output;
use craft_ui::style::{DataColor, StyleCx};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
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

/// A kind with an input on the left and an output on the right.
#[derive(Clone)]
struct Kind {
    title: &'static str,
    ports: [&'static str; 2],
    takes_many: bool,
    /// Whether a drag from its fed input detaches the wire (`NodeKind::port_detaches`).
    detaches: bool,
    shape: NodeShape,
    tooltip: Option<&'static str>,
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
            footer: None,
            any: false,
            overlay: false,
            below: false,
            white_title: false,
            icon: false,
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
        Vec2::new(if port == 0 { 0.0 } else { size.x }, size.y / 2.0)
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
            deletable: false,
        }
    }
}

fn rig(setup: Setup) -> Rig {
    let events: Events = Rc::default();
    let wire_events = Rc::new(RefCell::new(Vec::new()));
    let nodes = Rc::new(RefCell::new(Selection::default()));
    let wired = Rc::new(RefCell::new(Selection::default()));
    let enabled = Rc::new(Cell::new(true));
    let enabled_in = enabled.clone();
    let read_only = Rc::new(Cell::new(false));
    let read_only_in = read_only.clone();
    let (events_in, wires_in, nodes_in, wired_in) = (events.clone(), wire_events.clone(), nodes.clone(), wired.clone());
    let Setup { mut kinds, places, sizes, wires, zoom, pan, labels, bounds, on_pull, kept_wires, deletable } = setup;
    let mut rects: Vec<Rect> = places.iter().zip(&sizes).map(|(place, size)| Rect::from_min_size(*place, *size)).collect();
    let mut fixture = Fixture::new(move |ui| {
        let pulled = {
            let shown: Vec<&dyn NodeKind> = kinds.iter().map(|kind| kind as &dyn NodeKind).collect();
            let ids: Vec<NodeId> = (0..rects.len() as u32).map(NodeId::new).collect();
            let source = keyed(&ids, |id: &NodeId| *id);
            let (mut nodes, mut wired) = (nodes_in.borrow_mut(), wired_in.borrow_mut());
            let graph = NodeGraph::new(&rects, &shown, &wires)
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
            let out = graph.show_items(ui, &source, &mut |id, _| Node::new(*id, shown[id.0 as usize]));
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
    Rig { fixture, events, wire_events, nodes, wired, enabled, read_only }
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
    for (key, mods) in [(Key::Enter, Modifiers::NONE), (Key::Space, Modifiers::NONE), (Key::Space, Modifiers::CTRL)] {
        rig.fixture.key(key, mods).settle();
        assert!(rig.wires_selected().is_empty(), "{key:?} leaves the disabled graph's wire selection alone");
        assert!(rig.nodes.borrow().contains(&NodeId::new(0)), "{key:?} leaves the disabled graph's node selection alone");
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
    for (os, platform) in [(Os::Mac, Platform::Mac), (Os::Windows, Platform::Windows)] {
        rig.fixture.os(os);
        // The modifiers a native key event carries on `platform`.
        let (control, command) = (Mods::CTRL.to_egui(platform), Mods::CMD.to_egui(platform));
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
                            // Control+Space toggles on every platform; on macOS Cmd+Space is left to the system.
                            rig.fixture.key(Key::Space, control);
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
                        rig.fixture.key(Key::Space, control).settle();
                        assert!(rig.wires_selected().is_empty(), "toggle removes an already selected wire: {case}");
                        if os == Os::Mac {
                            rig.fixture.key(Key::Space, command).settle();
                            assert!(rig.wires_selected().is_empty(), "Cmd+Space does not toggle the wire on macOS: {case}");
                        }
                    }
                }
            }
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

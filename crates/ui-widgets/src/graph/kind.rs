//! The data types of a node graph and `NodeKind`, the trait apps implement to add kinds of node.

use super::Node;
use crate::contract::{DropOperation, MeasureCx, PaintUi};
use crate::primitives::{Draw, IconSpec};
use crate::style::{DataColor, StyleCx};
use craft_keymap::Mods;
use craft_theme::ColorToken;
use egui::{Pos2, Rect, Vec2};

/// The key of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::contract::MemoProps, crate::contract::PlainData)]
#[non_exhaustive]
pub struct NodeId(pub u32);

impl NodeId {
    /// The node numbered `id`.
    pub const fn new(id: u32) -> Self {
        NodeId(id)
    }
}

/// A port: the node and the port's index on its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PortRef {
    /// The node.
    pub node: NodeId,
    /// The port's index.
    pub port: usize,
}

impl PortRef {
    /// Port `port` of `node`.
    pub const fn new(node: NodeId, port: usize) -> Self {
        PortRef { node, port }
    }
}

/// A wire between two ports, with the stable id its part is keyed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Wire {
    /// The wire's id: a wire keeps its press and hover when another is deleted.
    pub id: u64,
    /// Where it starts.
    pub from: PortRef,
    /// Where it ends.
    pub to: PortRef,
    /// How this wire looks beside the graph's own states; the default is the graph's look.
    pub look: WireLook,
}

impl Wire {
    /// The wire `id` from `from` to `to`, in the graph's look.
    pub const fn new(id: u64, from: PortRef, to: PortRef) -> Self {
        Wire { id, from, to, look: WireLook::new() }
    }

    /// The wire drawn with `look`.
    #[must_use]
    pub const fn look(self, look: WireLook) -> Self {
        Wire { look, ..self }
    }
}

/// How one wire looks, set by the app: an ink of its own, dashes, or a dimmed tone. The default draws the wire as the
/// graph draws every wire. The graph's states come first: a selected or hovered wire shows that look whatever its own.
/// After them a dimmed wire takes the graph's dimmed tone, then an ink of its own wins over the tone of a wire that
/// touches a selected node. Dashes apply in every state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct WireLook {
    /// The theme colour the wire is drawn in at rest, instead of the graph's wire colour.
    pub ink: Option<ColorToken>,
    /// The wire is drawn as dashes in the theme's dash pattern; it still takes presses along its whole length.
    pub dashed: bool,
    /// The wire is drawn in the graph's muted tone, so the wires the app highlights stand out; it stays interactive.
    pub dimmed: bool,
}

impl WireLook {
    /// The graph's look: no ink of its own, solid, not dimmed.
    pub const fn new() -> Self {
        WireLook { ink: None, dashed: false, dimmed: false }
    }

    /// The wire is drawn in the theme colour `ink` at rest.
    #[must_use]
    pub const fn ink(self, ink: ColorToken) -> Self {
        WireLook { ink: Some(ink), ..self }
    }

    /// The wire is drawn as dashes when `dashed`.
    #[must_use]
    pub const fn dashed(self, dashed: bool) -> Self {
        WireLook { dashed, ..self }
    }

    /// The wire is drawn in the graph's muted tone when `dimmed`.
    #[must_use]
    pub const fn dimmed(self, dimmed: bool) -> Self {
        WireLook { dimmed, ..self }
    }
}

/// The path every wire of a graph takes between its ports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WireRoute {
    /// A cubic curve that leaves and enters each port along its side's normal.
    #[default]
    Curve,
    /// Straight runs at right angles: from a port on the left or right, a horizontal run out of the output, a vertical
    /// run at the middle between the ports, and a horizontal run into the input (from ports on the top or bottom, the
    /// same turned a quarter). A wire whose input lies behind its output detours around both ends.
    Orthogonal,
}

/// Which way a wire may run through a port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PortDirection {
    /// Either way: a wire may start or end here.
    Any,
    /// A wire ends here.
    Input,
    /// A wire starts here.
    Output,
}

/// The side of a node a port sits on; a wire leaves and enters along its side's outward normal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PortSide {
    /// The left edge.
    Left,
    /// The right edge.
    Right,
    /// The top edge.
    Top,
    /// The bottom edge.
    Bottom,
}

/// How a node is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NodeShape {
    /// A card with a title.
    #[default]
    Card,
    /// A circle filling the node's rect, with no title and its ports on its edge.
    Dot,
}

/// When the ports' names show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PortLabels {
    /// Never.
    #[default]
    Hidden,
    /// Beside each port while the pointer is over the node.
    OnHover,
    /// Outward from each port, outside the node, while the pointer is over the node: the graph paints them over every
    /// node, so a name reaches past the card into the space beside it.
    Outside,
}

/// A node's header: a data-tone band with a rule under it, the elided title in it and the icon at its end.
///
/// By default the title starts at the band's start in the theme's ink that reads on the band, and an overlay header's
/// band and title both clear while the pointer is over the node.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct NodeHeader {
    /// The band's tone.
    pub tone: DataColor,
    /// The band's height, in document units.
    pub height: f32,
    /// The icon at the band's end.
    pub icon: Option<IconSpec<'static>>,
    /// The band lies over the top of the body instead of above it, and clears while the pointer is over the node, so
    /// the whole body shows (a node's picture).
    pub overlay: bool,
    /// The title's ink, painted as given, instead of the theme's ink that reads on the band. A fixed ink skips the
    /// theme's text-contrast floor (high-contrast mode included), so its contrast with the band is the app's to keep.
    pub ink: Option<DataColor>,
    /// The title centres in the band instead of starting at its start.
    pub centered: bool,
    /// While the pointer is over the node, an overlay header clears its band alone: its title stays over the body,
    /// with a coarse shadow of the opposite lightness under it so it reads on any picture.
    pub keeps_title: bool,
}

impl NodeHeader {
    /// A header band of `tone`, `height` document units high.
    pub fn new(tone: DataColor, height: f32) -> Self {
        NodeHeader { tone, height, icon: None, overlay: false, ink: None, centered: false, keeps_title: false }
    }

    /// The band lies over the top of the body and clears while the pointer is over the node.
    #[must_use]
    pub fn overlay(self) -> Self {
        NodeHeader { overlay: true, ..self }
    }

    /// The header shows `icon` at its end.
    #[must_use]
    pub fn icon(self, icon: IconSpec<'static>) -> Self {
        NodeHeader { icon: Some(icon), ..self }
    }

    /// The title is painted in `ink`, as given, whatever the band's tone. The theme's text-contrast floor does not apply
    /// to it: the app takes on the contrast of `ink` against the band.
    #[must_use]
    pub fn ink(self, ink: DataColor) -> Self {
        NodeHeader { ink: Some(ink), ..self }
    }

    /// The title centres in the band.
    #[must_use]
    pub fn centered(self) -> Self {
        NodeHeader { centered: true, ..self }
    }

    /// An overlay header keeps its title, shadowed, while its band clears under the pointer.
    #[must_use]
    pub fn keeps_title(self) -> Self {
        NodeHeader { keeps_title: true, ..self }
    }
}

/// A node's footer: one centred caption line at the card's bottom.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct NodeFooter<'a> {
    /// The caption.
    pub text: &'a str,
    /// The footer's height, in document units.
    pub height: f32,
    /// The caption sits outside the card, under its bottom edge, and takes none of the card's height: the graph paints
    /// it over every node.
    pub below: bool,
}

impl<'a> NodeFooter<'a> {
    /// A footer of `text`, `height` document units high.
    pub fn new(text: &'a str, height: f32) -> Self {
        NodeFooter { text, height, below: false }
    }

    /// The caption sits under the card, outside it.
    #[must_use]
    pub fn below(self) -> Self {
        NodeFooter { below: true, ..self }
    }
}

/// The sizes on screen, in points, between which a node's title and its footer's caption stay whatever the graph's
/// zoom: zoomed out, the text stops shrinking at the least; zoomed in, it stops growing at the most. Within them, and
/// by default everywhere, the text zooms with the node.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct NodeTextBounds {
    /// The least and most size of the title.
    pub title: (f32, f32),
    /// The least and most size of the footer's caption.
    pub footer: (f32, f32),
    /// Optional shaping limit in graph units for an overview with a fixed glyph-atlas budget.
    pub max_local_size: Option<f32>,
}

impl Default for NodeTextBounds {
    fn default() -> Self {
        NodeTextBounds { title: (0.0, f32::INFINITY), footer: (0.0, f32::INFINITY), max_local_size: None }
    }
}

impl NodeTextBounds {
    /// The title stays between `least` and `most` points on screen.
    #[must_use]
    pub fn title(self, least: f32, most: f32) -> Self {
        NodeTextBounds { title: (least, most), ..self }
    }

    /// The footer's caption stays between `least` and `most` points on screen.
    #[must_use]
    pub fn footer(self, least: f32, most: f32) -> Self {
        NodeTextBounds { footer: (least, most), ..self }
    }

    /// Limit the local font size, allowing labels to shrink below their screen minimum at distant zoom.
    #[must_use]
    pub fn max_local_size(self, points: f32) -> Self {
        Self { max_local_size: (points.is_finite() && points > 0.0).then_some(points), ..self }
    }

    /// The factor on a text's size of `size` points that keeps it within `(least, most)` on screen at `zoom`.
    pub(super) fn scale(self, (least, most): (f32, f32), size: f32, zoom: f32) -> f32 {
        let shown = size * zoom;
        if !shown.is_finite() || shown <= 0.0 || size <= 0.0 {
            return 1.0;
        }
        let scale = shown.clamp(least, most.max(least)) / shown;
        self.max_local_size.map_or(scale, |limit| scale.min(limit / size))
    }
}

/// What a drag that starts on a port carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WireDrag {
    /// The port the drag started on: the source port of the wire being detached, else the port itself.
    pub from: PortRef,
    /// The id of the wire the drag took off a fed input, if it did.
    pub detached: Option<u64>,
    /// The direction of the port the drag started on.
    pub from_direction: PortDirection,
}

/// What a node reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum NodeEvent<E = ()> {
    /// A wire was dropped on a port of this node.
    #[non_exhaustive]
    Wired {
        /// The output end: the port the wire started on, or the port a wire from an input was dropped on.
        from: PortRef,
        /// The input end: the port the wire was dropped on, or the input a reverse wire started on.
        to: PortRef,
        /// The drop operation: Alt copies.
        op: DropOperation,
        /// The id of the wire the drag took off an input, if it did.
        detached: Option<u64>,
    },
    /// A wire that started on a port of this node was released, in the pass after the drop.
    #[non_exhaustive]
    WireEnded {
        /// What the drop did, as the target answered it; `None` when no port took it.
        op: Option<DropOperation>,
        /// What the drag carried as its start: the source port of a detached wire, else the port pressed.
        from: PortRef,
        /// The id of the wire the drag took off an input, if it did.
        detached: Option<u64>,
        /// Where the wire was released, in document units, when no port took it.
        loose: Option<Pos2>,
        /// The port under a release no port took, when the topmost node there refused the wire on it: a port of the
        /// wire's own node, or one whose direction does not pair with the wire's start.
        refused: Option<PortRef>,
    },
    /// A primary press and release with no drag, on the node's body or a port.
    #[non_exhaustive]
    Clicked {
        /// The port clicked, or `None` for the body.
        port: Option<usize>,
        /// The modifiers held.
        mods: Mods,
    },
    /// An edit the node's kind reported from its inline controls.
    Edit(E),
}

/// What an app knows about one kind of node. Every method has a default, so a kind implements only what it
/// has; kinds are added without new item types. `E` is the app's edit type for the kinds' inline controls.
pub trait NodeKind<E: 'static = ()> {
    /// The node's title.
    fn title(&self) -> &str {
        ""
    }

    /// The number of ports.
    fn port_count(&self) -> usize {
        0
    }

    /// The accessible name of port `port`.
    fn port_name(&self, _port: usize) -> String {
        String::new()
    }

    /// Where port `port` sits, from the node's top left, a pure function of the kind and the node's size. `Node`
    /// and `NodeGraph` (its wires) call this one function, so wires read no item part. The default places the port
    /// on the edge `port_side` gives it, using its position in the port list to space it along that edge.
    fn port_offset(&self, port: usize, node_size: Vec2) -> Vec2 {
        let along = |span| span * (port as f32 + 1.0) / (self.port_count() as f32 + 1.0);
        match self.port_side(port) {
            PortSide::Left => Vec2::new(0.0, along(node_size.y)),
            PortSide::Right => Vec2::new(node_size.x, along(node_size.y)),
            PortSide::Top => Vec2::new(along(node_size.x), 0.0),
            PortSide::Bottom => Vec2::new(along(node_size.x), node_size.y),
        }
    }

    /// The size of the kind's inline controls; `Vec2::ZERO` when it has none.
    fn measure_controls(&self, _cx: &MeasureCx<'_, Node<'_, E>>) -> Vec2 {
        Vec2::ZERO
    }

    /// Shows the kind's inline controls in `rect` with `ui.child` or `ui.labelled` over values the kind borrows
    /// (`Bind::given`), and returns the edit they made this pass.
    fn controls(&self, _ui: &mut PaintUi<'_>, _rect: Rect) -> Option<E> {
        None
    }

    /// Paints the kind's body in `rect`: a Card's rect between its header band and its footer band, a Dot's circle's
    /// rect. Colours come from `cx`, through a token or an app token group.
    fn paint_body(&self, _draw: &Draw<'_>, _rect: Rect, _cx: &StyleCx<'_>) {}

    /// Which way a wire may run through port `port`; any way by default.
    fn port_direction(&self, _port: usize) -> PortDirection {
        PortDirection::Any
    }

    /// The side of the node port `port` sits on: the right for an output, the left otherwise.
    fn port_side(&self, port: usize) -> PortSide {
        if self.port_direction(port) == PortDirection::Output { PortSide::Right } else { PortSide::Left }
    }

    /// Whether input port `port` takes more than one wire; no by default.
    fn port_takes_many(&self, _port: usize) -> bool {
        false
    }

    /// Whether a drag from input port `port`, fed by a wire and taking one, detaches that wire; yes by default. A kind
    /// answering no leaves a press on its connected input alone: the drag starts no wire.
    fn port_detaches(&self, _port: usize) -> bool {
        true
    }

    /// The tone of port `port`'s handle; `None` keeps the handle look.
    fn port_tone(&self, _port: usize, _cx: &StyleCx<'_>) -> Option<DataColor> {
        None
    }

    /// The node's header band; none by default.
    fn header(&self, _cx: &StyleCx<'_>) -> Option<NodeHeader> {
        None
    }

    /// The node's footer caption; none by default.
    fn footer(&self) -> Option<NodeFooter<'_>> {
        None
    }

    /// How the node is drawn: a card by default.
    fn shape(&self) -> NodeShape {
        NodeShape::Card
    }

    /// The node's tooltip; none by default.
    fn tooltip(&self) -> Option<String> {
        None
    }
}

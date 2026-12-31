//! `Node`: the one item type of a `NodeGraph`.

use super::kind::{
    NodeEvent, NodeFooter, NodeHeader, NodeId, NodeKind, NodeShape, NodeTextBounds, PortDirection, PortLabels, PortRef, PortSide, WireDrag,
};
use crate::contract::{
    Access, Common, Component, Cx, DragPreview, DropMark, DropOperation, DropTarget, ItemOutput, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx,
    Pointer as _, Props as _, Role, Styled as _,
};
use crate::primitives::{Draw, HAlign, PaintShape, PaintSlot, StrokeWidth, TextRun};
use crate::style::{
    ComponentStyle, Corners, DataColor, Flags, HandleLook, Ink, RuleKind, State, StateMix, StateSet, Stateful, StyleColor, StyleCx, SurfaceKind,
    SurfaceLook, TextLook, TypeRole,
};
use craft_behavior::{CursorIcon, Flow, HitLevel, HitPriority, HitShape, Insets, Metrics, PartKey, PointerButton, PressPhase, PressState, Sense};
use craft_theme::{Opacity, Rgba};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Shape, Vec2};
use std::any::Any;
use std::sync::Arc;

pub(super) const PORT: PartKey = PartKey::new("port");

/// A Dot's circle: it takes the presses a Card's root takes, so the rect's corners outside the circle take none.
const BODY: PartKey = PartKey::new("body");

/// How many strengths a dimmed node's veil is tried at, from the whole one down.
const VEIL_STEPS: u8 = 16;

/// The type role of a card's title.
const TITLE_ROLE: TypeRole = TypeRole::Label;

/// The style of a node: a raised card that takes the accent edge when selected.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NodeStyle {
    /// The padding, from the node's edge to its title, its controls and its footer's text, and the least size of a node
    /// shown on its own: a graph places its nodes at the app's rects. The ports stand on the node's edge, where its kind
    /// puts them, whatever the padding. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// The title of a card, in a row `title_height` high or the kind's header band. A band's title takes its ink from the
    /// band, and a dimmed node's from `DimmedLook::title`.
    pub title: TextLook,
    /// The caption in a card's footer; a dimmed node's takes its ink from `DimmedLook::footer`.
    pub footer: TextLook,
    /// A port's dot: its diameter, its fill in each state and its edge colour. The edge is always `stroke.thin` wide.
    #[style(closed = "the node is clipped to the port size of the same tokens; a `TokenAdjust` changes both")]
    handle: HandleLook,
    /// How far from a port's centre a press or drop still reaches it.
    pub reach: f32,
    /// The height of the title's row above the controls: the control height. A title that needs more takes it.
    pub title_height: f32,
    /// The thin edge of a Dot's circle. A Card's is the border of its `surface`.
    pub edge: Stateful<StyleColor>,
    /// The ring one weight wider than `edge`, the accent when selected: clear otherwise, so it is painted always.
    pub ring: Stateful<StyleColor>,
    /// How far a port's name stands from the port under [`PortLabels::OnHover`]. The names outside a card take
    /// `NodeGraphStyle::label_gap`.
    pub label_gap: f32,
    /// The plate's margin around such a name.
    pub label_pad: f32,
    /// A Dot's fill: the raised surface's.
    pub dot_fill: StyleColor,
    /// A failed node's edge, unless it is dimmed, and a bypassed node's strike.
    pub failed: StyleColor,
    /// The width of a bypassed node's strike.
    pub strike: StrokeWidth,
    /// The look of a dimmed node; `None` for one that is not.
    pub dimmed: Option<DimmedLook>,
}

impl NodeStyle {
    /// The height of the title's row: `title_height`, or what the title's line needs beyond it.
    fn title_row(&self, sizes: &craft_theme::TypeTokens) -> f32 {
        crate::display::row_for(self.title_height, &self.title, TITLE_ROLE, sizes)
    }
}

/// What a dimmed node paints apart from its own look: a veil over its surface, and the inks that read on the veiled
/// surface, for what is painted over the veil.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DimmedLook {
    /// The canvas under the theme's scrim, half opaque, so every colour under it moves halfway toward a dark neutral
    /// and shows desaturated and darkened.
    pub veil: StyleColor,
    /// The title of a node without a header band: `text.normal`, moved to read on the veiled surface.
    pub title: StyleColor,
    /// The footer's caption: `text.muted`, moved to read on the veiled surface.
    pub footer: StyleColor,
    /// The accent edge of a selected node, which is how the graph shows the node the keys are on. Closed: the node paints
    /// it from `NodeStyle::ring`, which is open.
    ring: StyleColor,
    /// The edge of a failed node: `status.bad.solid`, moved to show on the veiled surface.
    pub failed: StyleColor,
}

impl DimmedLook {
    fn new(cx: &StyleCx<'_>, raised: Color32) -> Self {
        let color = &cx.tokens.color;
        let (text, mark) = (craft_theme::text_contrast_min(cx.contrast()), craft_theme::non_text_contrast_min(cx.contrast()));
        let shade = craft_theme::over(color.surface.scrim, color.surface.canvas);
        // On a mid-grey surface no ink may reach the text minimum under the whole veil: it thins until one does.
        let under = |veil: StyleColor| Rgba::from(raised.blend(veil.egui()));
        let veil = (0..VEIL_STEPS)
            .map(|step| cx.color(shade.faded((1.0 - Opacity::DISABLED) * (1.0 - f32::from(step) / f32::from(VEIL_STEPS)))))
            .find(|veil| {
                let ground = under(*veil);
                craft_theme::contrast_ratio(craft_theme::ensure_contrast(color.text.normal, ground, text), ground) >= text
            })
            .unwrap_or(cx.color(Rgba::TRANSPARENT));
        let ground = under(veil);
        let ink = |ink: Rgba, least: f64| cx.color(craft_theme::ensure_contrast(ink, ground, least));
        DimmedLook {
            veil,
            title: ink(color.text.normal, text),
            footer: ink(color.text.muted, text),
            ring: ink(color.accent.indicator, mark),
            failed: ink(color.status.bad.solid, mark),
        }
    }

    /// The ink of a title on a header band of `tone`, as the veil shows the band: the app's `ink` pushed no further
    /// than it read on the bare band or text needs to, or the theme's ink for the veiled band.
    fn header_ink(&self, cx: &StyleCx<'_>, tone: DataColor, ink: Option<DataColor>) -> Color32 {
        let bare = Rgba::from(tone.0);
        let band = tone.0.blend(self.veil.egui());
        match ink.map(|ink| Rgba::from(ink.0)) {
            Some(ink) => {
                let least = craft_theme::contrast_ratio(craft_theme::over(ink, bare), bare).min(craft_theme::text_contrast_min(cx.contrast()));
                cx.color(craft_theme::ensure_contrast(ink, Rgba::from(band), least)).egui()
            }
            None => cx.ink_on(DataColor::new(band)).egui(),
        }
    }
}

/// The output of a node: its response and what its kind reported.
#[derive(Debug)]
#[non_exhaustive]
pub struct NodeOutput<E = ()> {
    /// The node's response.
    pub response: Response,
    /// The event of this pass.
    pub event: Option<NodeEvent<E>>,
}

impl<E> Outcome for NodeOutput<E> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<E> ItemOutput<NodeEvent<E>> for NodeOutput<E> {
    fn into_event(self) -> Option<NodeEvent<E>> {
        self.event
    }
}

/// A node of a kind: a title, ports, the kind's inline controls and its body paint.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(probe(Node<'static, ()>))]
pub struct Node<'r, E: 'static = ()> {
    /// Collect node painting and accessibility durations in the owning fixture.
    #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
    #[prop]
    frame_timings: Option<&'r std::cell::Cell<super::timings::FrameWork>>,
    #[common]
    common: Common,
    id: NodeId,
    kind: &'r dyn NodeKind<E>,
    event: Option<NodeEvent<E>>,
    /// The card's edge takes the bad status colour, one weight wider than the selected edge, and wins over it.
    #[prop]
    failed: bool,
    /// A strike in the bad status colour, top-left to bottom-right; the node stays interactive.
    #[prop]
    bypassed: bool,
    /// The node is painted in a desaturated, darkened tone under a veil, so the nodes the app highlights stand out; it
    /// stays interactive and in the accessibility tree as it is. Its title, footer, port names and selected edge lie
    /// over the veil in inks that read on it, and the card behind its inline controls is left bare, so they read as on
    /// any node.
    #[prop]
    #[style_key]
    dimmed: bool,
    /// The kind's shape is a Dot: its surface is the circle `paint` draws, not the card's.
    #[style_key]
    dot: bool,
    /// For each input port, the id and source port of the wire that ends there.
    fed: Option<super::geometry::IncomingPorts>,
    /// When the ports' names show.
    port_labels: PortLabels,
    /// The bounds the title and footer keep on screen, and the graph's zoom.
    text: (NodeTextBounds, f32),
    /// The node's top left in document units, from the graph's `positions`: `WireEnded::loose` is the release
    /// mapped through it.
    #[prop(name = "placed", vis = "pub(super)")]
    place: Pos2,
}

impl<'r, E: 'static> Node<'r, E> {
    /// The node `id` of `kind`; its title names it, and the kind's tooltip shows over it.
    pub fn new(id: NodeId, kind: &'r dyn NodeKind<E>) -> Self {
        let node = Node {
            #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
            frame_timings: None,
            common: Common::new(),
            id,
            kind,
            event: None,
            failed: false,
            bypassed: false,
            dimmed: false,
            dot: kind.shape() == NodeShape::Dot,
            fed: None,
            port_labels: PortLabels::default(),
            text: (NodeTextBounds::default(), 1.0),
            place: Pos2::ZERO,
        }
        .label(kind.title().to_owned());
        match kind.tooltip() {
            Some(tooltip) => node.tooltip(tooltip),
            None => node,
        }
    }

    /// The node as a member of a graph: `fed[port]` is the id and source port of the wire that ends at that input
    /// port, `port_labels` says when the ports' names show, and `text` gives the bounds its title and footer keep on
    /// screen at the graph's zoom.
    pub(super) fn in_graph(self, fed: Option<super::geometry::IncomingPorts>, port_labels: PortLabels, text: (NodeTextBounds, f32)) -> Self {
        Node { fed, port_labels, text, ..self }
    }

    /// The node's key.
    pub(super) fn id(&self) -> NodeId {
        self.id
    }

    /// What a drag from `port` carries (the detach rule): a fed input that takes one wire gives that wire up, so the
    /// drag runs from the wire's source with it detached, or starts nothing when its kind keeps the wire
    /// (`NodeKind::port_detaches`); any other input starts a reverse wire; an output or a port of either way starts a
    /// wire from itself.
    fn wire_from(&self, port: usize) -> Option<WireDrag> {
        let here = PortRef::new(self.id, port);
        Some(match self.kind.port_direction(port) {
            PortDirection::Input => match self.fed.as_ref().and_then(|ports| ports.get(&port)).copied() {
                Some((wire, source)) if !self.kind.port_takes_many(port) => {
                    if !self.kind.port_detaches(port) {
                        return None;
                    }
                    WireDrag { from: source, detached: Some(wire), from_direction: PortDirection::Output }
                }
                _ => WireDrag { from: here, detached: None, from_direction: PortDirection::Input },
            },
            direction => WireDrag { from: here, detached: None, from_direction: direction },
        })
    }
}

/// Where port `port` of a node at `rect` sits.
pub(super) fn port_center<E: 'static>(kind: &dyn NodeKind<E>, rect: Rect, port: usize) -> Pos2 {
    rect.min + kind.port_offset(port, rect.size())
}

/// A primary press released within slop: the pass's click, read once from the pass that receives the release.
fn primary_click(press: &PressState) -> bool {
    matches!(press.phase, PressPhase::Release { click: true, start, .. } if start.button == PointerButton::Primary)
}

/// What a wire dropped on a node connects.
struct WireDrop {
    from: PortRef,
    to: PortRef,
    /// The port of this node the wire was dropped on.
    port: usize,
    op: DropOperation,
    detached: Option<u64>,
}

/// A node accepts a wire only where the pointer is over one of its ports, from another node, on a port whose
/// direction pairs with the wire's start.
struct PortsTarget<'a, E: 'static> {
    node: NodeId,
    kind: &'a dyn NodeKind<E>,
    rect: Rect,
    reach: f32,
}

impl<E: 'static> PortsTarget<'_, E> {
    fn port_at(&self, at: Pos2) -> Option<usize> {
        (0..self.kind.port_count()).find(|&port| port_center(self.kind, self.rect, port).distance(at) <= self.reach)
    }
}

impl<E: 'static> DropTarget<WireDrag> for PortsTarget<'_, E> {
    type Drop = WireDrop;

    fn accept(&self, wire: &WireDrag, at: Pos2, op: DropOperation) -> Option<WireDrop> {
        if wire.from.node == self.node {
            return None;
        }
        let port = self.port_at(at)?;
        let direction = self.kind.port_direction(port);
        if direction == wire.from_direction && direction != PortDirection::Any {
            return None;
        }
        let here = PortRef::new(self.node, port);
        // A reverse wire started on an input, or landed on an output, so the port it lands on is the output end.
        let reverse = wire.from_direction == PortDirection::Input || direction == PortDirection::Output;
        let (from, to) = if reverse { (here, wire.from) } else { (wire.from, here) };
        Some(WireDrop { from, to, port, op, detached: wire.detached })
    }

    /// The port under `at`: `accept` refused it for the same-node or direction rule.
    fn refusal(&self, _wire: &WireDrag, at: Pos2) -> Option<Arc<dyn Any + Send + Sync>> {
        let port = self.port_at(at)?;
        Some(Arc::new(PortRef::new(self.node, port)))
    }

    fn mark(&self, drop: &WireDrop) -> DropMark {
        let center = port_center(self.kind, self.rect, drop.port);
        DropMark::Into(Rect::from_center_size(center, Vec2::splat(2.0 * self.reach)))
    }
}

impl<E: 'static> Node<'_, E> {
    /// Lays a dimmed node's `veil` over what it painted so far: the half of each port's handle that stands out past the
    /// node's edge now, and the node's body through the slot returned (`fill_veil`), so no part lies under the veil
    /// twice and what is painted from here on lies over it.
    fn lay_veil(&self, ui: &PaintUi<'_>, rect: Rect, style: &NodeStyle, veil: StyleColor) -> PaintSlot {
        let draw = ui.draw();
        // A handle's edge strokes outside its circle.
        let reach = style.handle.side / 2.0 + draw.width(StrokeWidth::Thin);
        for port in 0..self.kind.port_count() {
            let mut outside = Rect::EVERYTHING;
            match self.kind.port_side(port) {
                PortSide::Left => outside.max.x = rect.left(),
                PortSide::Right => outside.min.x = rect.right(),
                PortSide::Top => outside.max.y = rect.top(),
                PortSide::Bottom => outside.min.y = rect.bottom(),
            }
            let handle = PaintShape::Circle(port_center(self.kind, rect, port), reach);
            draw.clipped(outside, |draw| draw.fill(&handle, veil));
        }
        ui.reserve_slot(draw.clip_rect())
    }

    /// Fills the slot of `lay_veil` with the veil over the node's body: its circle, or its card around `live`, the
    /// bounds of the inline controls it shows, which keep the bare card behind them.
    fn fill_veil(&self, ctx: &egui::Context, slot: PaintSlot, (rect, rtl): (Rect, bool), style: &NodeStyle, veil: StyleColor, live: Option<Rect>) {
        let veil = veil.egui();
        if self.dot {
            slot.extend(ctx, vec![Shape::circle_filled(rect.center(), rect.width() / 2.0, veil)]);
            return;
        }
        let radius = style.surface.radius;
        let (pad, flow) = (style.metrics.padding, |rect| Flow::new(rect, rtl));
        // The bare part keeps inside the padding, clear of the card's rounded corners.
        let corner = f32::from(radius.nw.max(radius.ne).max(radius.sw).max(radius.se));
        let inner = flow(rect).inset(Insets::new(pad.start.max(corner), pad.end.max(corner), pad.top.max(corner), pad.bottom.max(corner)));
        let half = Insets::new(-pad.start / 2.0, -pad.end / 2.0, -pad.top / 2.0, -pad.bottom / 2.0);
        let Some(bare) = live.map(|live| flow(live).inset(half).intersect(inner)).filter(Rect::is_positive) else {
            slot.extend(ctx, vec![Shape::rect_filled(rect, radius, veil)]);
            return;
        };
        let side = |from: f32, to: f32| Rect::from_min_max(Pos2::new(from, bare.top()), Pos2::new(to, bare.bottom()));
        slot.extend(
            ctx,
            vec![
                Shape::rect_filled(rect.with_max_y(bare.top()), CornerRadius { sw: 0, se: 0, ..radius }, veil),
                Shape::rect_filled(side(rect.left(), bare.left()), CornerRadius::ZERO, veil),
                Shape::rect_filled(side(bare.right(), rect.right()), CornerRadius::ZERO, veil),
                Shape::rect_filled(rect.with_min_y(bare.bottom()), CornerRadius { nw: 0, ne: 0, ..radius }, veil),
            ],
        );
    }

    /// Paints the edge of a failed node, one weight wider than a selected one's and winning over it, or the selected
    /// edge, which is clear at rest. A disabled node keeps its selected edge.
    fn paint_mark(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>) {
        let (rect, style) = (cx.rect, cx.style);
        let edge = if self.dot { PaintShape::Circle(rect.center(), rect.width() / 2.0) } else { PaintShape::Rect(rect, style.surface.radius) };
        if self.failed {
            draw.stroke(&edge, StrokeWidth::Thick, style.dimmed.map_or(style.failed, |dimmed| dimmed.failed));
        } else {
            let ring = StateSet::new(State::Rest, cx.state().flags, StateMix::REST).resolve(&style.ring);
            draw.stroke(&edge, StrokeWidth::Medium, ring);
        }
    }

    /// Paints what a card reads: its header's icon, its title and its footer's caption. A Dot has none.
    fn paint_texts(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, header: Option<&NodeHeader>, footer: Option<&NodeFooter<'_>>, hovered: bool) {
        if self.dot {
            return;
        }
        let (rect, style, variant) = (cx.rect, cx.style, cx.resolved.variant);
        let draw = ui.draw();
        let (bounds, zoom) = self.text;
        let sizes = &ui.env.tokens.typography;
        let title_scale = bounds.scale(bounds.title, style.title.size(sizes), zoom);
        let footer_scale = bounds.scale(bounds.footer, style.footer.size(sizes), zoom);
        // A band's text keeps the node's side padding.
        let padded = |band: Rect| Rect::from_x_y_ranges(cx.content_rect.x_range(), band.y_range());
        let dimmed = style.dimmed.as_ref();
        match header {
            Some(header) => {
                let band = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header.height));
                let cleared = header.overlay && hovered;
                let mut title = padded(band);
                let mark = header
                    .icon
                    .as_ref()
                    .map(|icon| (Rect::from_min_max(Pos2::new(title.right() - band.height(), band.top()), title.right_bottom()), icon));
                // The title's room stays the same whether the band shows or clears, so it never moves on hover;
                // a centred title gives up the icon's width on both sides, so it centres on the band.
                if let Some((mark, _)) = &mark {
                    title.max.x = mark.left();
                    // A node too narrow for both widths gives up the left inset, so the room is never negative
                    // and the title never starts over the icon.
                    if header.centered && title.min.x + mark.width() <= title.max.x {
                        title.min.x += mark.width();
                    }
                }
                if let Some((mark, icon)) = mark.filter(|_| !cleared) {
                    draw.icon(mark, icon);
                }
                if !cleared || header.keeps_title {
                    let mut run = TextRun::new(self.kind.title()).look(&style.title).size_scale(title_scale).elide();
                    if header.centered {
                        run = run.align(HAlign::Center);
                    }
                    let ink = ui.with_style(variant, |scx| match (dimmed.filter(|_| !cleared), header.ink) {
                        (Some(dimmed), ink) => dimmed.header_ink(scx, header.tone, ink),
                        (None, Some(ink)) => ink.0,
                        (None, None) => scx.ink_on(header.tone).egui(),
                    });
                    if cleared {
                        // A coarse shadow rings the title, so it reads on any picture: the theme's halo or the
                        // mark that reads on it, whichever has the more contrast with the ink. The ring is one
                        // title-scale unit wide, so it keeps its proportion to the title at any zoom.
                        let shade = ui.with_style(variant, |scx| {
                            let overlay = &scx.tokens.color.overlay;
                            let ink = craft_theme::Rgba::from(ink);
                            let mark = overlay.stroke.with_alpha(overlay.halo.a());
                            let pick = if craft_theme::contrast_ratio(overlay.halo, ink) >= craft_theme::contrast_ratio(mark, ink) {
                                overlay.halo
                            } else {
                                mark
                            };
                            scx.color(pick).egui()
                        });
                        let shadow = run.clone().data_color(DataColor::new(shade));
                        let reach = title_scale * style.title.factor();
                        for (x, y) in [(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0)] {
                            draw.text(title.translate(Vec2::new(x, y) * reach), &shadow);
                        }
                    }
                    draw.text(title, &run.data_color(DataColor::new(ink)));
                }
            }
            None => {
                let inner = cx.content_rect;
                let title = Rect::from_min_size(inner.min, Vec2::new(inner.width(), style.title_row(sizes)));
                let run = TextRun::new(self.kind.title()).look(&style.title).size_scale(title_scale);
                draw.text(title, &run.color(dimmed.map_or_else(|| cx.resolve(&style.title.color), |dimmed| dimmed.title)));
            }
        }
        if let Some(footer) = footer {
            let band = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - footer.height), rect.max);
            let caption = TextRun::new(footer.text)
                .look(&style.footer)
                .size_scale(footer_scale)
                .color(dimmed.map_or_else(|| cx.resolve(&style.footer.color), |dimmed| dimmed.footer))
                .align(HAlign::Center);
            draw.text(padded(band), &caption.elide());
        }
    }

    /// Paints the name of each port beside it, inward, on a popup plate in the caption role.
    fn paint_port_labels(&self, draw: &Draw<'_>, rect: Rect, style: &NodeStyle) {
        paint_port_names(self.kind, draw, rect, (style.label_gap, style.label_pad), false);
    }
}

/// Paints the name of each port of a node of `kind` at `rect` beside the port on a popup plate in the caption role,
/// `gap` from the port's centre with `pad` around the name: inward, within half the card, or `outward`, away from the
/// card, whole.
pub(super) fn paint_port_names<E: 'static>(kind: &dyn NodeKind<E>, draw: &Draw<'_>, rect: Rect, (gap, pad): (f32, f32), outward: bool) {
    for port in 0..kind.port_count() {
        let name = kind.port_name(port);
        let run = TextRun::new(name.as_str()).role(TypeRole::Caption).elide();
        let side = kind.port_side(port);
        let room = match side {
            _ if outward => f32::INFINITY,
            PortSide::Left | PortSide::Right => rect.width() / 2.0 - gap,
            PortSide::Top | PortSide::Bottom => rect.width(),
        };
        let layout = draw.layout(&run, room.max(0.0));
        let size = layout.size();
        let center = port_center(kind, rect, port);
        // Inward the name stands on the card's side of its port; outward on the other.
        let away = if outward { -1.0 } else { 1.0 };
        let min = match side {
            PortSide::Left if outward => Pos2::new(center.x - gap - size.x, center.y - size.y / 2.0),
            PortSide::Right if outward => Pos2::new(center.x + gap, center.y - size.y / 2.0),
            PortSide::Left => Pos2::new(center.x + gap, center.y - size.y / 2.0),
            PortSide::Right => Pos2::new(center.x - gap - size.x, center.y - size.y / 2.0),
            PortSide::Top => Pos2::new(center.x - size.x / 2.0, center.y + away * gap - if outward { size.y } else { 0.0 }),
            PortSide::Bottom => Pos2::new(center.x - size.x / 2.0, center.y - away * gap - if outward { 0.0 } else { size.y }),
        };
        draw.surface(Rect::from_min_size(min, size).expand(pad), SurfaceKind::Popup, Corners::All);
        draw.galley(min, &layout);
    }
}

impl<E: 'static> Component for Node<'_, E> {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    type Style = NodeStyle;
    type Output = NodeOutput<E>;

    /// A port is a circle centred on the node's edge: half its side and half its edge stroke stick out.
    fn paint_outset(tokens: &crate::style::UiTokens) -> f32 {
        (tokens.size.handle.md + tokens.stroke.thin) / 2.0
    }

    fn style(cx: &StyleCx<'_>, key: NodeStyleKey<E>) -> NodeStyle {
        let control = cx.control();
        let color = &cx.tokens.color;
        let raised = cx.surface(SurfaceKind::Raised);
        let edge = Stateful::new(cx.color(color.line.border)).when(Flags::SELECTED, cx.color(color.accent.indicator));
        let surface = if key.dot {
            SurfaceLook::new(Stateful::new(cx.color(Rgba::TRANSPARENT)))
        } else {
            SurfaceLook::new(Stateful::new(StyleColor(raised.fill)))
                .kind(SurfaceKind::Raised)
                .radius(raised.radius)
                .border(cx.kind_edge(SurfaceKind::Raised, edge.clone()), cx.tokens.stroke.thin)
        };
        let handle = cx.handle();
        let dimmed = key.dimmed.then(|| DimmedLook::new(cx, raised.fill));
        let ring_ink = dimmed.map_or(cx.color(color.accent.indicator), |dimmed| dimmed.ring);
        let ring = Stateful::new(cx.color(Rgba::TRANSPARENT)).when(Flags::SELECTED, ring_ink);
        NodeStyle {
            label_gap: handle.side / 2.0 + control.pad_x,
            label_pad: control.pad_x / 2.0,
            ring,
            metrics: Metrics::new().padding(Insets::uniform(control.pad_x)).min_size(Vec2::splat(control.height)).gap(control.gap),
            surface,
            title: TextLook::new(TITLE_ROLE, Stateful::new(cx.ink(Ink::OnPanel))),
            footer: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(color.text.muted))),
            reach: handle.side.max(cx.tokens.size.hit.target) / 2.0,
            handle,
            title_height: control.height,
            edge,
            dot_fill: StyleColor(raised.fill),
            failed: cx.color(color.status.bad.solid),
            strike: StrokeWidth::Medium,
            dimmed,
        }
    }

    /// The title's width or the controls', and the title row's height above the controls.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let title = cx.layout(&TextRun::new(self.kind.title()).look(&cx.style.title)).galley.size();
        let controls = self.kind.measure_controls(cx);
        Vec2::new(title.x.max(controls.x), cx.style.title_row(&cx.tokens.typography) + controls.y)
    }

    /// In a free layout an item's root shape senses `DRAG`: a press selects, and a drag of a selected item moves
    /// the selection. A Dot's root only takes focus: its circle is the `BODY` part.
    fn sense(&self) -> Sense {
        if self.dot { Sense::FOCUS } else { Sense::PRESS | Sense::FOCUS }
    }

    /// The ports: press parts at handle priority, above the node's body. A Dot's body is a circle part that passes
    /// its drag to the graph, so the graph's free move moves it; the hit resolve grows the circle to the pointer's
    /// target size. A Dot's ports reach around its circle and into it only as far as their drawn handle, so a press
    /// on a port's handle, centred on the circle's edge, or just outside it is the port's, and one deeper inside the
    /// circle is the body's.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let body = (rect.center(), rect.width() / 2.0);
        let inner = (body.0, body.1 - cx.style.handle.side / 2.0);
        if self.dot {
            cx.part(BODY, HitShape::circle(body.0, body.1))
                .sense(Sense::CLICK | Sense::PASSES_DRAG)
                .drag_to_root()
                .priority(HitPriority::BODY)
                .pointer_only("the node's own focus stop");
        }
        let reach = cx.style.reach;
        for port in 0..self.kind.port_count() {
            let circle = HitShape::circle(port_center(self.kind, rect, port), reach);
            let shape = if self.dot { HitShape::excluding(circle, vec![inner]) } else { circle };
            cx.part(PORT.at(port as u64), shape)
                .sense(Sense::PRESS)
                .priority(HitPriority::new(HitLevel::Handle, 2))
                .cursor(CursorIcon::Crosshair)
                .pointer_only("the Connect... command");
        }
    }

    /// A press on a port that moves past the slop starts a wire drag; a primary click on a port or the body is
    /// `Clicked`; a wire dropped on a port of this node is reported as `Wired`, and the end of a wire that started
    /// here as `WireEnded`. Press phases are the pass's own: a second pass of the frame reports no `DragStart` or
    /// `Release` the first took, so none of these repeats.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let ports = self.kind.port_count();
        for port in 0..ports {
            let press = cx.part(PORT.at(port as u64)).press;
            if matches!(press.phase, PressPhase::DragStart { .. }) {
                if let Some(wire) = self.wire_from(port) {
                    cx.start_drag(wire, DragPreview::None);
                }
            } else if primary_click(&press) || matches!(cx.part_activated(PORT.at(port as u64)), Some(crate::runtime::commands::FireSource::Access)) {
                // An assistive technology's click is a primary click with no modifiers.
                self.event = Some(NodeEvent::Clicked { port: Some(port), mods: press.mods });
            }
        }
        let body = if self.dot { cx.part(BODY).press } else { *cx.press() };
        if primary_click(&body) {
            self.event = Some(NodeEvent::Clicked { port: None, mods: body.mods });
        }
        let target = PortsTarget { node: self.id, kind: self.kind, rect: cx.rect, reach: cx.style.reach };
        if let Some(WireDrop { from, to, op, detached, .. }) = cx.drop_target::<WireDrag, _>(&target) {
            self.event = Some(NodeEvent::Wired { from, to, op, detached });
        }
        // `WireEnded` comes in the pass `drag_ended` reports; `from` and `detached` are the drag's own payload.
        if let Some(end) = cx.drag_ended::<WireDrag>() {
            // The node's layer is the graph's body layer, where the node's rect is the body origin plus its place.
            let loose = end.op.is_none().then(|| self.place + (end.at - cx.rect.min));
            let refused = end.refused_by::<PortRef>().copied();
            let WireDrag { from, detached, .. } = end.payload;
            self.event = Some(NodeEvent::WireEnded { op: end.op, from, detached, loose, refused });
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        let _paint = super::timings::span(self.frame_timings, |t| &mut t.node_paint);
        let (rect, style) = (cx.rect, cx.style);
        let variant = cx.resolved.variant;
        let inner = cx.content_rect;
        let (header, tones) = ui.with_style(variant, |scx| {
            (self.kind.header(scx), (0..self.kind.port_count()).map(|port| self.kind.port_tone(port, scx)).collect::<Vec<_>>())
        });
        // A footer below the card is the graph's to paint (`NodeGraph::paint_body_over`), outside the card's clip.
        let footer = self.kind.footer().filter(|footer| !footer.below);
        let dimmed = style.dimmed.as_ref();
        let hover_changes_paint = self.port_labels == PortLabels::OnHover || header.as_ref().is_some_and(|band| band.overlay);
        let hovered = hover_changes_paint
            && (cx.hit() || (self.dot && cx.part(BODY).hovered) || (0..self.kind.port_count()).any(|port| cx.part(PORT.at(port as u64)).hovered));
        let mut below = Rect::from_min_max(Pos2::new(inner.left(), inner.top() + style.title_row(&ui.env.tokens.typography)), inner.max);
        {
            let draw = ui.draw();
            if self.dot {
                let circle = PaintShape::Circle(rect.center(), rect.width() / 2.0);
                draw.fill(&circle, style.dot_fill);
                ui.with_style(variant, |scx| self.kind.paint_body(&draw, rect, scx));
                if !self.failed {
                    draw.stroke(&circle, StrokeWidth::Thin, cx.resolve(&style.edge));
                }
            } else {
                // The kind paints between the header band and the footer band, so its body never covers either; an
                // overlay header lies over the body's top instead.
                let top = header.as_ref().filter(|header| !header.overlay).map_or(0.0, |header| header.height);
                let body = Rect::from_min_max(
                    Pos2::new(rect.left(), rect.top() + top),
                    Pos2::new(rect.right(), rect.bottom() - footer.as_ref().map_or(0.0, |footer| footer.height)),
                );
                ui.with_style(variant, |scx| self.kind.paint_body(&draw, body, scx));
                if let Some(header) = &header {
                    let band = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header.height));
                    // An overlay header clears while the pointer is over the node, so the whole body shows.
                    if !(header.overlay && hovered) {
                        let radius = CornerRadius { sw: 0, se: 0, ..style.surface.radius };
                        draw.data_fill(&PaintShape::Rect(band, radius), header.tone);
                        draw.rule(RuleKind::Divider, band.left_bottom(), band.right_bottom());
                    }
                    below.min.y = band.bottom() + style.metrics.padding.top;
                }
                if let Some(footer) = &footer {
                    below.max.y = below.max.y.min(rect.bottom() - footer.height);
                }
            }
            if dimmed.is_none() {
                self.paint_texts(ui, cx, header.as_ref(), footer.as_ref(), hovered);
                self.paint_mark(&draw, cx);
            }
            if self.bypassed {
                draw.stroke(&PaintShape::Path(vec![rect.left_top(), rect.right_bottom()]), style.strike, style.failed);
            }
            for (port, tone) in tones.into_iter().enumerate() {
                let circle = PaintShape::Circle(port_center(self.kind, rect, port), style.handle.side / 2.0);
                match tone {
                    Some(tone) => draw.data_fill(&circle, tone),
                    None => draw.fill(&circle, cx.resolve_part(PORT.at(port as u64), &style.handle.fill)),
                }
                draw.stroke(&circle, StrokeWidth::Thin, style.handle.stroke);
            }
        }
        let veil = dimmed.map(|dimmed| (self.lay_veil(ui, rect, style, dimmed.veil), dimmed.veil));
        if dimmed.is_some() {
            self.paint_texts(ui, cx, header.as_ref(), footer.as_ref(), hovered);
            self.paint_mark(&ui.draw(), cx);
        }
        // `PortLabels::Outside` is the graph's to paint, past the card's clip.
        if self.port_labels == PortLabels::OnHover && hovered {
            self.paint_port_labels(&ui.draw(), rect, style);
        }
        if !self.dot
            && let Some(edit) = self.kind.controls(ui, below)
        {
            self.event = Some(NodeEvent::Edit(edit));
        }
        if let Some((slot, veil)) = veil {
            let ctx = &cx.response.ctx;
            self.fill_veil(ctx, slot, (rect, cx.flow.is_rtl()), style, veil, ui.children_rect());
        }
    }

    /// The ports are buttons named by the kind; the footer's caption is the node's description.
    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
        let _access = super::timings::span(self.frame_timings, |t| &mut t.port_access);
        for port in 0..self.kind.port_count() {
            access.node(PORT.at(port as u64), Role::BUTTON).name = Name::Text(self.kind.port_name(port));
        }
        if let Some(footer) = self.kind.footer() {
            access.description(footer.text);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> NodeOutput<E> {
        NodeOutput { response: cx.response.clone(), event: self.event }
    }
}

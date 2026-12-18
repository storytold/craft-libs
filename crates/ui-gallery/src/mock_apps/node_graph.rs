//! Scene E, the node graph (MaterialCraft): nodes, ports, wires, a minimap, property and preview panels.
//!
//! The graph is the shared `NodeGraph` (nodes, ports, wires and their selection are the widget's); the minimap is the
//! shared `NavigatorPanel` with the nodes painted into its preview box; the properties are `FieldGroup` rows. Only the
//! two preview pictures and the minimap's node dots are mock drawing, painted through token reads.

use craft_behavior::kurbo::Size;
use craft_behavior::{CanvasView, Selection, keyed};
use craft_theme::Srgba;
use craft_ui::canvas::AppPaint;
use craft_ui::canvas::NavigatorPreview;
use craft_ui::choice::Swatch;
use craft_ui::contract::{
    Bind, Gap, LabelScheme, LeastWidth, MemoProps, MemoView, Props as _, Remember as _, Scroll, Show as _, ShowCollection as _, ShowContainer as _,
    Sizing, Tracked, bind_tracked,
};
use craft_ui::display::{Picture, PictureSize, Text};
use craft_ui::form::{Field, FieldGroup, SliderField};
use craft_ui::graph::{Node, NodeFooter, NodeGraph, NodeHeader, NodeId, NodeKind, PortDirection, PortLabels, PortRef, Wire};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::patterns::canvas::NavigatorPanel;
use craft_ui::style::{DataColor, StyleCx};
use craft_ui::text::NumberField;
use egui::{Pos2, Rect, Ui, Vec2, pos2, vec2};

/// The size of every node card, in document units.
const NODE: Vec2 = vec2(130.0, 84.0);
/// The height of a node's header band and of its footer caption.
const HEADER: f32 = 20.0;
const FOOTER: f32 = 16.0;
/// The corner radius of a node's dot in the minimap.
const DOT_RADIUS: f32 = 1.0;
/// The document the minimap shows: the nodes' bounds.
const DOCUMENT: Size = Size::new(700.0, 320.0);
/// The area the minimap's proxy rectangle starts at, in document units.
const VIEW: Vec2 = vec2(520.0, 300.0);
/// The base colour a material starts with: the user's own data, not a theme colour.
const BASE_COLOUR: Srgba = Srgba::rgb(0.69, 0.42, 0.24);

/// Where a node's header takes its tone from.
#[derive(Clone, Copy)]
enum Tone {
    /// The categorical data series with this index.
    Series(usize),
    /// The error status.
    Error,
}

/// A kind of node: its title, the names of its inputs (left edge) then outputs (right edge), and its look.
struct Kind {
    title: &'static str,
    inputs: &'static [&'static str],
    outputs: &'static [&'static str],
    tone: Tone,
    footer: &'static str,
}

const KINDS: [Kind; 7] = [
    Kind { title: "Noise", inputs: &[], outputs: &["Output"], tone: Tone::Series(0), footer: "256 x 256" },
    Kind { title: "Gradient", inputs: &[], outputs: &["Output"], tone: Tone::Series(1), footer: "256 x 256" },
    Kind { title: "Blend", inputs: &["Source", "Destination"], outputs: &["Output"], tone: Tone::Series(2), footer: "Multiply" },
    Kind { title: "Normal", inputs: &["Height"], outputs: &["Output"], tone: Tone::Series(3), footer: "Tangent" },
    Kind { title: "Colour Ramp", inputs: &["Input"], outputs: &["Output"], tone: Tone::Series(4), footer: "3 stops" },
    Kind { title: "Roughness", inputs: &["Input"], outputs: &["Output"], tone: Tone::Error, footer: "Missing input" },
    Kind { title: "Material Output", inputs: &["Base Colour", "Normal", "Roughness"], outputs: &[], tone: Tone::Series(5), footer: "PBR" },
];

/// Where each node sits, from the graph's top left, in `KINDS` order.
const AT: [Pos2; 7] =
    [pos2(16.0, 16.0), pos2(16.0, 130.0), pos2(190.0, 70.0), pos2(364.0, 16.0), pos2(364.0, 130.0), pos2(190.0, 210.0), pos2(540.0, 90.0)];

/// The wires, as (from node, output port, to node, input port); a port's index counts the inputs first.
const WIRES: [(u32, usize, u32, usize); 7] = [(0, 0, 2, 0), (1, 0, 2, 1), (2, 2, 3, 0), (2, 2, 4, 0), (3, 1, 6, 1), (4, 1, 6, 0), (5, 1, 6, 2)];

/// The node `Blend`, selected when the scene opens, and the wire from it to `Normal`, selected with it.
const SELECTED: NodeId = NodeId::new(2);
const SELECTED_WIRE: u64 = 2;

impl NodeKind<()> for Kind {
    fn title(&self) -> &str {
        self.title
    }

    fn port_count(&self) -> usize {
        self.inputs.len() + self.outputs.len()
    }

    fn port_name(&self, port: usize) -> String {
        self.inputs.iter().chain(self.outputs).nth(port).copied().unwrap_or_default().to_owned()
    }

    fn port_offset(&self, port: usize, size: Vec2) -> Vec2 {
        let (count, at, x) =
            if port < self.inputs.len() { (self.inputs.len(), port, 0.0) } else { (self.outputs.len(), port - self.inputs.len(), size.x) };
        let band = size.y - HEADER - FOOTER;
        Vec2::new(x, HEADER + band * (at as f32 + 1.0) / (count as f32 + 1.0))
    }

    fn port_direction(&self, port: usize) -> PortDirection {
        if port < self.inputs.len() { PortDirection::Input } else { PortDirection::Output }
    }

    fn header(&self, cx: &StyleCx<'_>) -> Option<NodeHeader> {
        let color = match self.tone {
            Tone::Series(at) => cx.tokens.color.data.series[at],
            Tone::Error => cx.tokens.color.status.bad.solid,
        };
        Some(NodeHeader::new(DataColor::new(cx.color(color).egui()), HEADER))
    }

    fn footer(&self) -> Option<NodeFooter<'_>> {
        Some(NodeFooter::new(self.footer, FOOTER))
    }
}

/// What the scene keeps between frames: the selections, the minimap's view and the properties of the selected node.
#[derive(Clone)]
struct Scene {
    selection: Tracked<Selection<NodeId>>,
    wires: Tracked<Selection<u64>>,
    view: Tracked<CanvasView>,
    params: Tracked<Params>,
}

/// The properties the panel edits.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::PlainData)]
struct Params {
    scale: f64,
    roughness: f64,
    intensity: f64,
    seed: Option<f64>,
}

impl Default for Scene {
    fn default() -> Self {
        let view =
            CanvasView::new(Rect::from_min_size(Pos2::ZERO, VIEW), craft_behavior::kurbo::Point::new(VIEW.x as f64 / 2.0, VIEW.y as f64 / 2.0), 1.0);
        Scene {
            selection: Tracked::new(Selection::new(vec![SELECTED], Some(SELECTED), Some(SELECTED))),
            wires: Tracked::new(Selection::new(vec![SELECTED_WIRE], Some(SELECTED_WIRE), Some(SELECTED_WIRE))),
            view: Tracked::new(view),
            params: Tracked::new(Params { scale: 8.0, roughness: 55.0, intensity: 100.0, seed: Some(1337.0) }),
        }
    }
}

/// Shows the scene in the room `ui` gives it.
pub fn show(ui: &mut Ui) {
    Row::new().fill().show(ui, |ui, cx| {
        let scene = cx.keep::<Scene>();
        let title = scene.selection.lead.map_or("Graph", |id| KINDS[id.0 as usize].title);
        let props = GraphProps { selection: bind_tracked!(scene.selection), wires: bind_tracked!(scene.wires) };
        let _ = MemoView::new("graph", props, graph).show(ui);
        Stack::new().width(LeastWidth::DockColumn).fill().show(ui, |ui, _| {
            let scene = cx.keep::<Scene>();
            Row::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
                panel(ui, "2D View", |ui| {
                    let _ = MemoView::new("view2d", Still, view_2d).show(ui);
                });
                panel(ui, "3D View", |ui| {
                    let _ = MemoView::new("view3d", Still, view_3d).show(ui);
                });
            });
            let props = MapProps { view: bind_tracked!(scene.view) };
            let _ = MemoView::new("minimap", props, minimap).show(ui);
            let (scale, roughness, intensity, seed) = bind_tracked!(scene.params => scale, roughness, intensity, seed);
            let props = ParamProps { title, scale, roughness, intensity, seed };
            let _ = MemoView::new("params", props, params).show(ui);
        });
    });
}

/// A panel: its name over its body.
fn panel(ui: &mut Ui, name: &'static str, mut body: impl FnMut(&mut Ui)) {
    Stack::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
        Text::new(name).show(ui);
        body(ui);
    });
}

/// A view with no inputs: it runs once.
#[derive(MemoProps)]
struct Still;

#[derive(MemoProps)]
struct GraphProps<'a> {
    selection: Bind<'a, Selection<NodeId>>,
    wires: Bind<'a, Selection<u64>>,
}

/// The node graph: every node of `KINDS` at its place, joined by `WIRES`.
fn graph(props: &mut GraphProps<'_>, ui: &mut Ui) {
    let kinds: Vec<&dyn NodeKind<()>> = KINDS.iter().map(|kind| kind as &dyn NodeKind<()>).collect();
    let positions: Vec<Rect> = AT.iter().map(|at| Rect::from_min_size(*at, NODE)).collect();
    let wires: Vec<Wire> = WIRES
        .iter()
        .enumerate()
        .map(|(id, (from, out, to, input))| Wire::new(id as u64, PortRef::new(NodeId::new(*from), *out), PortRef::new(NodeId::new(*to), *input)))
        .collect();
    let ids: Vec<NodeId> = (0..KINDS.len() as u32).map(NodeId::new).collect();
    let source = keyed(&ids, |id| *id);
    let _ = NodeGraph::new(&positions, &kinds, &wires)
        .label("Material graph")
        .port_labels(PortLabels::OnHover)
        .selection(props.selection.reborrowed())
        .wire_selection(props.wires.reborrowed())
        .show_items(ui, &source, &mut |id, _| Node::new(*id, kinds[id.0 as usize]));
}

/// The 2D preview: a tiled pattern of the series colours.
fn view_2d(_: &mut Still, ui: &mut Ui) {
    let _ = Picture::painter("2D preview", ThumbAspect::SQUARE, |cx, rect| {
        let style = cx.style_cx();
        let series = style.tokens.color.data.series;
        let cells = 8;
        let step = rect.size() / cells as f32;
        for row in 0..cells {
            for column in 0..cells {
                let color = style.color(series[(row * 3 + column) % series.len()]).egui();
                cx.painter.rect_filled(Rect::from_min_size(rect.min + vec2(column as f32 * step.x, row as f32 * step.y), step), 0.0, color);
            }
        }
    })
    .extent(PictureSize::Fill)
    .show(ui);
}

/// The 3D preview: a lit sphere.
fn view_3d(_: &mut Still, ui: &mut Ui) {
    let _ = Picture::painter("3D preview", ThumbAspect::SQUARE, |cx, rect| {
        let style = cx.style_cx();
        let colors = &style.tokens.color;
        cx.painter.rect_filled(rect, 0.0, style.color(colors.surface.canvas).egui());
        let (centre, radius) = (rect.center(), rect.width().min(rect.height()) * 0.38);
        cx.painter.circle_filled(centre, radius, style.color(colors.accent.indicator).egui());
        cx.painter.circle_filled(centre - vec2(radius, radius) * 0.3, radius * 0.45, style.color(colors.accent.on_soft).egui().gamma_multiply(0.45));
    })
    .extent(PictureSize::Fill)
    .show(ui);
}

#[derive(MemoProps)]
struct MapProps<'a> {
    view: Bind<'a, CanvasView>,
}

/// The minimap: the shared Navigator panel over the nodes' bounds, each node a dot.
fn minimap(props: &mut MapProps<'_>, ui: &mut Ui) {
    let paint = AppPaint::new(|cx: &craft_ui::primitives::ContentPainterCx<'_>, fitted: Rect| {
        let style = cx.style_cx();
        let (scale, ink) = (fitted.width() / DOCUMENT.width as f32, style.color(style.tokens.color.text.muted).egui());
        for at in AT {
            let rect = Rect::from_min_size(fitted.min + at.to_vec2() * scale, NODE * scale);
            cx.painter.rect_filled(rect, DOT_RADIUS, ink);
        }
    });
    let _ = NavigatorPanel::new("Minimap", props.view.reborrowed(), DOCUMENT).preview(NavigatorPreview::Paint(paint)).show(ui);
}

#[derive(MemoProps)]
struct ParamProps<'a> {
    title: &'static str,
    scale: Bind<'a, f64>,
    roughness: Bind<'a, f64>,
    intensity: Bind<'a, f64>,
    seed: Bind<'a, Option<f64>>,
}

/// The properties of the selected node.
fn params(props: &mut ParamProps<'_>, ui: &mut Ui) {
    Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
        FieldGroup::new(props.title).labels(LabelScheme::Inspector).show(ui, |ui, _| {
            Field::new("Base colour").show(ui, |ui, _| {
                Swatch::new("Base colour", BASE_COLOUR).show(ui);
            });
            SliderField::new("Scale", props.scale.reborrowed(), 0.0..=32.0).show(ui);
            SliderField::new("Roughness", props.roughness.reborrowed(), 0.0..=100.0).show(ui);
            SliderField::new("Intensity", props.intensity.reborrowed(), 0.0..=200.0).show(ui);
            Field::new("Seed").show(ui, |ui, _| {
                NumberField::new("Seed", props.seed.reborrowed()).show(ui);
            });
        });
    });
}

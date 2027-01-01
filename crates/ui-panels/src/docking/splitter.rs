//! `Splitter`: the look of a split handle, a leaf the handles of a `SplitArea` wear as their face.

use crate::contract::{Common, Component, Cx, PaintUi, Role, Styled as _};
use crate::primitives::{DataWidth, PaintShape};
use crate::style::{ComponentStyle, Stateful, StyleColor, StyleCx, resize_line_look};
use craft_behavior::{Axis, Metrics, Sense};
use egui::{Response, Vec2};

/// The style of a splitter: a thin line that becomes a thick accent line under the pointer.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SplitterStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "a split area or a dock column draws it over the handle it lays out")]
    metrics: Metrics,
    /// The line between two panes: `line.border` at rest (none with [`SplitterRest::Clear`]), the accent under the pointer.
    pub line: Stateful<StyleColor>,
    /// The line of a column's inner edge: none at rest, as the column's frame already draws that edge, and the accent
    /// under the pointer.
    pub edge_line: Stateful<StyleColor>,
    /// The line's width: thin at rest, thick under the pointer.
    #[style(closed = "a column keeps the room beyond its edge for the line from the same token; a `TokenAdjust` changes both")]
    width: Stateful<f32>,
}

/// What a splitter between panes paints at rest. An app sets it once at its root (`RootEnv::values`); the default is
/// `Line`. Under the pointer and while dragged every splitter shows its accent line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum SplitterRest {
    /// A thin line in `line.border`.
    #[default]
    Line,
    /// Nothing: the gap between the panes shows its own fill. FilmCraft's.
    Clear,
}

/// A line between two panes, as thick across as the pointer's grab distance.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Splitter {
    #[common]
    common: Common,
    /// The axis the panes it divides follow: `X` for panes side by side, so the line is vertical.
    #[style_key]
    axis: Axis,
    /// The boundary's coordinate across the line, where the handle's rect does not centre on it: a column's inner
    /// edge, whose handle stays inside the column. The line lies on the boundary, over the column's frame.
    #[prop(into, quantity = "coordinate")]
    boundary: Option<f32>,
}

impl Splitter {
    /// A splitter between panes that follow `axis`.
    pub fn new(axis: Axis) -> Self {
        Splitter { common: Common::new(), axis, boundary: None }
    }
}

impl Component for Splitter {
    const ROLE: Role = Role::SPLITTER;
    const PARTS: bool = false;
    type Style = SplitterStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: SplitterStyleKey) -> SplitterStyle {
        let (across, along) = (cx.tokens.size.hit.target, cx.control().height);
        let least = match key.axis {
            Axis::X => Vec2::new(across, along),
            _ => Vec2::new(along, across),
        };
        let look = resize_line_look(cx.tokens);
        // At rest a clear splitter paints what a column's edge does: nothing, then the accent under the pointer.
        let line = match cx.env::<SplitterRest>() {
            SplitterRest::Clear => look.edge.clone(),
            _ => look.line,
        };
        SplitterStyle { metrics: Metrics::new().min_size(least), line, edge_line: look.edge, width: look.width }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.rect;
        let width = cx.resolve(&cx.style.width);
        let ends = match self.axis {
            Axis::X => {
                let x = self.boundary.unwrap_or(rect.center().x);
                vec![egui::Pos2::new(x, rect.top()), egui::Pos2::new(x, rect.bottom())]
            }
            _ => {
                let y = self.boundary.unwrap_or(rect.center().y);
                vec![egui::Pos2::new(rect.left(), y), egui::Pos2::new(rect.right(), y)]
            }
        };
        let line = if self.boundary.is_some() { &cx.style.edge_line } else { &cx.style.line };
        ui.draw().stroke(&PaintShape::Path(ends), DataWidth::points(width), cx.resolve(line));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

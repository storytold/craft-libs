//! `PlaceMarks`: outlines over places in a picture of the interface (a theme editor's preview), each in a line kind
//! that says why it is marked, with an optional tag naming one place.

use crate::contract::overlay::{LayerKey, OverlayFit};
use crate::contract::{
    Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Pad, PaintUi, Pointer as _, Role, ShowContainer as _, Sizing,
};
use crate::primitives::{Dashes, DataWidth, Draw, PaintShape, TextRun};
use crate::style::{ComponentStyle, StyleColor, StyleCx, TypeRole};
use craft_behavior::{Cursor, CursorPriority, Metrics, Sense};
use egui::{CornerRadius, Pos2, Rect, Response, Ui, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// How a place is outlined: each kind is one reason a place is marked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MarkLine {
    /// A solid line: the place picked.
    #[default]
    Solid,
    /// Dashes: a place where the selection shows.
    Dashed,
    /// Dots: a place that changed.
    Dotted,
}

/// One outlined place: its rect, in the points of the `Ui` the marks are shown in, and its line.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Mark {
    /// The place.
    pub rect: Rect,
    /// How it is outlined.
    pub line: MarkLine,
}

impl Mark {
    /// The place `rect` outlined with `line`.
    pub fn new(rect: Rect, line: MarkLine) -> Self {
        Mark { rect, line }
    }
}

/// A dot's gap, as a share of the line's width: round dots with room between them.
const DOT_GAP: f32 = 2.0;
/// The tag's padding around its text, as a share of the caption's height.
const TAG_PAD: f32 = 0.25;

/// The colours and widths of [`PlaceMarks`].
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PlaceMarksStyle {
    #[style(metrics)]
    metrics: Metrics,
    line: StyleColor,
    tag_text: StyleColor,
    /// The outline's width: `stroke.medium`.
    width: f32,
    /// The dash pattern of `Dashed`: the theme's.
    dash: f32,
    dash_gap: f32,
}

/// Outlines over places, drawn where it is shown with [`show_over`](PlaceMarks::show_over) (the rect of the picture the
/// places are in) and cut to that rect. It takes no input, unless it is `picking`. Shown outside the picture's own theme
/// scope, it draws in the interface's accent, so a mark reads the same over every theme the picture shows.
///
/// A picture shown zoomed passes its zoom: the marks are drawn in the zoomed picture's points, and the lines keep their
/// width on screen.
///
/// A picture whose content also shows on layers of its own (a floating window, a popup) names them in `over`: while
/// picking, the pointer passes through them to the marks (`pointer::pass_through`), so a click on a floating window's
/// control picks it. The marks of places on such a layer are shown with [`above`](PlaceMarks::above), on a layer kept
/// directly above it, in screen points.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct PlaceMarks {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    marks: Vec<Mark>,
    /// The place the tag names, with its text: a component's name over the place under the pointer.
    #[prop]
    tag: Option<(Rect, String)>,
    /// The zoom the picture is shown at; 1 by default.
    #[prop(quantity = "a scale factor")]
    zoom: f32,
    /// The picture takes the pointer (a pick tool is on): a click on it is the output's click, and what is under it
    /// takes no press, on the picture's own layer and on the layers of `over`. The pointer's place is read with
    /// `pointer::hover_point_in`.
    #[prop]
    picking: bool,
    /// The cursor over the picture while it is `picking`: a system cursor or a painted one; the default arrow by default.
    #[prop]
    cursor: Cursor,
    /// The layers the picture's content shows on above the marks' own (its floating windows and popups), which the
    /// pointer passes through while `picking`.
    #[prop]
    over: Vec<LayerKey>,
    open: Bind<'static, bool>,
}

impl PlaceMarks {
    /// Outlines over `marks`.
    pub fn new(marks: Vec<Mark>) -> Self {
        PlaceMarks {
            common: Common::new(),
            props: ContainerProps::new().pad(Pad::None).sizing(Sizing::Fill),
            marks,
            tag: None,
            zoom: 1.0,
            picking: false,
            cursor: Cursor::System(craft_behavior::CursorIcon::Default),
            over: Vec::new(),
            open: Bind::given(true),
        }
    }

    /// Shows the marks on a layer kept directly above `layer` (`Overlay::above`): over a floating window or popup of
    /// the picture, and under whatever stands over it. The layer takes no input; the marks' rects and the tag's are in
    /// screen points, and the picture rect [`show_over`](PlaceMarks::show_over) is given stays in the points of the
    /// `Ui` it is shown from.
    pub fn above(mut self, layer: LayerKey) -> Self {
        self.props = self.props.mount(Mount::Layer(Overlay::tooltip().above(layer).fit(OverlayFit::Content).body_scroll(false)));
        self
    }

    /// Shows the marks over `picture`.
    pub fn show_over(mut self, ui: &mut Ui, picture: Rect) -> Response {
        if let Mount::Layer(overlay) = self.props.mount.clone() {
            self.props = self.props.mount(Mount::Layer(overlay.placed(picture)));
            return self.show(ui, |_, _| ()).output;
        }
        self.show_at(ui, picture, |_, _| ()).output
    }
}

impl Component for PlaceMarks {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = PlaceMarksStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: PlaceMarksStyleKey) -> PlaceMarksStyle {
        let (color, stroke) = (&cx.tokens.color, &cx.tokens.stroke);
        PlaceMarksStyle {
            metrics: Metrics::new(),
            line: cx.color(color.accent.solid),
            tag_text: cx.color(color.text.on_accent),
            width: stroke.medium,
            dash: stroke.dash,
            dash_gap: stroke.dash_gap,
        }
    }

    fn sense(&self) -> Sense {
        if self.picking { Sense::CLICK } else { Sense::empty() }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.picking {
            crate::runtime::pointer::pass_through(&cx.ctx, &self.over);
            if cx.hit() {
                cx.cursor(self.cursor.clone(), CursorPriority::Tool);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw().clipped(cx.content_rect, |draw| self.draw(draw, cx));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for PlaceMarks {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}

impl PlaceMarks {
    fn draw(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let zoom = if self.zoom > 0.0 { self.zoom } else { 1.0 };
        let width = style.width / zoom;
        for mark in &self.marks {
            // The line runs just inside the place, so neighbouring places' outlines never cover each other.
            let rect = mark.rect.shrink(width / 2.0);
            match mark.line {
                MarkLine::Solid => draw.stroke(&PaintShape::Rect(rect, CornerRadius::ZERO), DataWidth::points(width), style.line),
                MarkLine::Dashed => {
                    draw.dashed(&outline(rect), Dashes::new(style.dash / zoom, style.dash_gap / zoom), DataWidth::points(width), style.line)
                }
                MarkLine::Dotted => draw.dashed(&outline(rect), Dashes::new(width, width * DOT_GAP), DataWidth::points(width), style.line),
            }
        }
        if let Some((place, text)) = &self.tag {
            draw.stroke(&PaintShape::Rect(place.shrink(width / 2.0), CornerRadius::ZERO), DataWidth::points(width), style.line);
            let layout = draw.layout(&TextRun::new(text.clone()).role(TypeRole::Caption).color(style.tag_text), f32::INFINITY);
            let pad = layout.size().y * TAG_PAD;
            let size = layout.size() + Vec2::splat(2.0 * pad);
            // Above the place's top start, or inside it where the picture's top edge leaves no room.
            let top = if place.top() - size.y >= cx.content_rect.top() { place.top() - size.y } else { place.top() };
            let start = if cx.env.direction().is_rtl() { place.right() - size.x } else { place.left() };
            let tag = Rect::from_min_size(Pos2::new(start, top), size);
            draw.fill(&PaintShape::Rect(tag, CornerRadius::ZERO), style.line);
            draw.galley(tag.min + Vec2::splat(pad), &layout);
        }
    }
}

/// The closed path round `rect`, for a dashed stroke.
fn outline(rect: Rect) -> [Pos2; 5] {
    [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()]
}

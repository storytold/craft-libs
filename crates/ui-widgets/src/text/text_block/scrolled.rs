//! `ScrolledText`: the text of a `TextBlock`. It scrolls itself, since a component in a scrolling body has a most height.

use super::BoxHeight;
use crate::contract::{Access, Common, Component, Cx, Focus as _, MeasureCx, PaintUi, PartsCx, Pointer as _, Props as _, Role, Sizing, Styled as _};
use crate::primitives::{Span, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::runtime::focus::{ActivateKeys, KeepKeys, KeyUse};
use crate::runtime::memory::Remember as _;
use crate::style::{ComponentStyle, FocusLook, ScrollBarLook, StyleCx, TextLook, TypeRole};
use craft_behavior::scroll::ScrollSpan;
use craft_behavior::{Axis, Insets, Metrics, NavMove, PartKey, Proposal, Sense};
use craft_theme::{Stateful, States};
use egui::{Rect, Response, Vec2, pos2, vec2};

/// The selection part that shows the text.
const TEXT: PartKey = PartKey::new("text");
const SCROLL_X: PartKey = PartKey::new("scroll_x");
const SCROLL_Y: PartKey = PartKey::new("scroll_y");

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub struct ScrolledTextStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(text)]
    text: TextLook,
    #[style(focus)]
    focus: FocusLook,
    bar: ScrollBarLook,
}

/// Where the user scrolled to: the offset from the text's start on each axis, and whether they left its end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Place {
    offset: Vec2,
    left_end: bool,
}

/// The text's geometry in a pass.
#[derive(Clone, Copy, Debug)]
struct Laid {
    /// What shows the text, clear of the scroll bars.
    view: Rect,
    /// The size of the whole text, at least as wide as the view.
    size: Vec2,
    line: f32,
    place: Place,
    rtl: bool,
}

impl Laid {
    fn most(&self) -> Vec2 {
        (self.size - self.view.size()).max(Vec2::ZERO)
    }

    /// The whole text, where `offset` puts it behind the view.
    fn text(&self, offset: Vec2) -> Rect {
        let left = if self.rtl { self.view.right() + offset.x - self.size.x } else { self.view.left() - offset.x };
        Rect::from_min_size(pos2(left, self.view.top() - offset.y), self.size)
    }

    fn span(&self, axis: Axis) -> ScrollSpan {
        let (size, offset, view) = match axis {
            Axis::X => (self.size.x, self.place.offset.x, self.view.width()),
            _ => (self.size.y, self.place.offset.y, self.view.height()),
        };
        ScrollSpan::new(0.0..f64::from(size), f64::from(offset)..f64::from(offset + view))
    }

    /// The bars of the axes on which part of the text is hidden, in `rect`'s edges.
    fn bars(&self, rect: Rect, thickness: f32) -> impl Iterator<Item = (PartKey, Axis, Rect)> {
        let (view, most) = (self.view, self.most());
        let x = Rect::from_min_max(pos2(view.left(), rect.bottom() - thickness), pos2(view.right(), rect.bottom()));
        let left = if self.rtl { rect.left() } else { rect.right() - thickness };
        let y = Rect::from_min_max(pos2(left, view.top()), pos2(left + thickness, view.bottom()));
        [(most.x > 0.0, SCROLL_X, Axis::X, x), (most.y > 0.0, SCROLL_Y, Axis::Y, y)]
            .into_iter()
            .filter_map(|(hidden, key, axis, track)| hidden.then_some((key, axis, track)))
    }

    /// The offset after a move of the keyboard: a line, a page less a line, or to either end.
    fn moved(&self, offset: Vec2, mv: NavMove) -> Vec2 {
        let page = (self.view.height() - self.line).max(self.line);
        match mv {
            NavMove::Up => offset - vec2(0.0, self.line),
            NavMove::Down => offset + vec2(0.0, self.line),
            NavMove::PageUp => offset - vec2(0.0, page),
            NavMove::PageDown => offset + vec2(0.0, page),
            NavMove::Start => vec2(offset.x, 0.0),
            NavMove::End => vec2(offset.x, self.most().y),
            NavMove::Back => offset - vec2(2.0 * self.line, 0.0),
            NavMove::Forward => offset + vec2(2.0 * self.line, 0.0),
            _ => offset,
        }
    }

    /// Whether `mv` is along an axis on which the text scrolls.
    fn scrolls(&self, mv: NavMove) -> bool {
        if matches!(mv, NavMove::Back | NavMove::Forward) { self.most().x > 0.0 } else { self.most().y > 0.0 }
    }
}

/// Read-only monospace text in a view of its own. Tab stops at it, a press selects in it, and the wheel, its bars, the
/// arrows, Page Up, Page Down, Home and End scroll it.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(sample = ScrolledText::sample)]
pub(crate) struct ScrolledText<'a> {
    #[common]
    common: Common,
    text: &'a str,
    wrap: bool,
    height: BoxHeight,
    follows_end: bool,
    laid: Option<Laid>,
}

impl<'a> ScrolledText<'a> {
    pub(crate) fn new(label: Label, text: &'a str, wrap: bool, height: BoxHeight, follows_end: bool) -> Self {
        let text = ScrolledText { common: Common::default(), text, wrap, height, follows_end, laid: None }.label(label);
        text.sizing(if height == BoxHeight::Fills { Sizing::Fill } else { Sizing::FillWidth })
    }

    fn sample() -> Self {
        ScrolledText::new("Log".into(), "one\ntwo\nthree", true, BoxHeight::Lines(2), false)
    }

    fn run<'t>(&self, text: &'t str) -> TextRun<'t> {
        TextRun::spans(vec![Span::new(text).mono()]).wrap(if self.wrap { Wrap::Wrap } else { Wrap::Line })
    }

    /// The size of the whole text in a view `width` wide, and the height of a line.
    fn whole(&self, cx: &MeasureCx<'_, Self>, width: f32) -> (Vec2, f32) {
        (cx.layout_at(&self.run(self.text), width).size(), cx.layout_at(&self.run("M"), f32::INFINITY).size().y)
    }

    /// The text laid out in `rect`, scrolled to where the user left it.
    fn lay(&self, cx: &MeasureCx<'_, Self>, rect: Rect, place: Place, rtl: bool) -> Laid {
        let bar = cx.style.bar.thickness;
        let (text, line) = self.whole(cx, (rect.width() - bar).max(0.0));
        let mut view = rect;
        if rtl {
            view.min.x += bar
        } else {
            view.max.x -= bar
        }
        if text.x > view.width() {
            view.max.y -= bar;
        }
        let view = Rect::from_min_size(view.min, view.size().max(Vec2::ZERO));
        let mut laid = Laid { view, size: vec2(text.x.max(view.width()), text.y), line, place, rtl };
        let most = laid.most();
        laid.place.offset = place.offset.clamp(Vec2::ZERO, most);
        if self.follows_end && !place.left_end {
            laid.place.offset.y = most.y;
        }
        laid
    }

    /// Where this pass's wheel, bars and keys move the text.
    fn scrolled(&self, cx: &mut Cx<'_, Self>, laid: &Laid) -> Vec2 {
        let mut offset = laid.place.offset;
        if let Some(wheel) = cx.take_wheel() {
            offset -= vec2(if laid.rtl { -wheel.scroll.x } else { wheel.scroll.x }, wheel.scroll.y);
        }
        for (key, along) in [(SCROLL_X, &mut offset.x), (SCROLL_Y, &mut offset.y)] {
            if let Some(range) = cx.scroll_moved(key) {
                *along = range.start as f32;
            }
        }
        while let Some((mv, _)) = cx.intents().take_move_where(|mv, _| laid.scrolls(mv)) {
            offset = laid.moved(offset, mv).clamp(Vec2::ZERO, laid.most());
        }
        offset.clamp(Vec2::ZERO, laid.most())
    }
}

impl Component for ScrolledText<'_> {
    const ROLE: Role = Role::LABEL;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(crate::contract::Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    type Style = ScrolledTextStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: ScrolledTextStyleKey) -> ScrolledTextStyle {
        let color = &cx.tokens.color.text;
        let ink = cx.color(color.normal);
        ScrolledTextStyle {
            metrics: Metrics::new().padding(Insets::uniform(cx.tokens.space.gap.tight)),
            text: TextLook::new(TypeRole::Body, Stateful::new(ink).off(States::new(ink, ink, ink, cx.color(color.disabled)))),
            focus: cx.focus_look(),
            bar: cx.scroll_bar(),
        }
    }

    /// The wheel over a text that shows whole scrolls what is around it.
    fn sense(&self) -> Sense {
        let scrolls = self.laid.is_some_and(|laid| laid.most() != Vec2::ZERO);
        if scrolls { Sense::HOVER | Sense::FOCUS | Sense::WHEEL_X | Sense::WHEEL_Y } else { Sense::HOVER | Sense::FOCUS }
    }

    /// As high as its text, up to its most lines; a text that fills takes the room it is given.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let bar = cx.style.bar.thickness;
        let room = cx.room.unwrap_or(f32::INFINITY);
        let (text, line) = self.whole(cx, (room - bar).max(0.0));
        let width = if cx.proposal == Proposal::Min { 0.0 } else { (text.x + bar).min(room) };
        let sideways = if text.x + bar > room { bar } else { 0.0 };
        match (self.height, cx.proposal) {
            (BoxHeight::Fills, Proposal::Size(room)) if room.y.is_finite() => {
                let padding = cx.style.metrics.padding;
                vec2(width, (room.y - padding.top - padding.bottom).max(0.0))
            }
            (BoxHeight::Fills, _) => vec2(width, line),
            (BoxHeight::Lines(most), _) => {
                let lines = cx.layout_at(&self.run(&vec!["M"; most].join("\n")), f32::INFINITY).size().y;
                vec2(width, text.y.max(line).min(lines) + sideways)
            }
        }
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let laid = self.lay(cx, cx.content_rect, cx.recall::<Place>(), cx.flow.is_rtl());
        cx.scroll_view(laid.view, laid.text(laid.place.offset));
        for (key, axis, track) in laid.bars(cx.content_rect, cx.style.bar.thickness) {
            cx.scroll(key, track, axis, laid.span(axis));
        }
        cx.selectable_text(TEXT, &self.run(self.text));
        self.laid = Some(laid);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(laid) = self.laid else { return };
        let offset = self.scrolled(cx, &laid);
        let place = Place { offset, left_end: offset.y < laid.most().y };
        if offset != laid.place.offset {
            crate::runtime::frame::request_repaint(&cx.core.ctx);
        }
        *cx.memory::<Place>() = place;
        self.laid = Some(Laid { place, ..laid });
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.value(self.text);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(laid) = self.laid else { return };
        let run = self.run(self.text).color(cx.resolve(&cx.style.text.color));
        ui.clipped(laid.view, |ui| ui.selectable_text(TEXT, laid.text(laid.place.offset), &run));
        for (key, axis, track) in laid.bars(cx.content_rect, cx.style.bar.thickness) {
            ui.draw().scroll_bar(&cx.style.bar, track, axis, laid.rtl, &laid.span(axis), &cx.scroll_bar_state(key));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

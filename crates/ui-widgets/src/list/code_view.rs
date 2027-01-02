//! The part of a [`PlanRow`](super::PlanRow) that shows a code block wider than its room: it scrolls sideways.

use super::words::ListWords;
use crate::contract::{Access, Common, Component, Cx, Focus as _, MeasureCx, Name, PaintUi, PartsCx, Pointer as _, Role, WordSetCx as _};
use crate::primitives::{MarkKind, PlanText};
use crate::runtime::focus::{KeepKeys, KeyUse};
use crate::runtime::memory::Remember as _;
use crate::style::{ComponentStyle, FocusLook, ScrollBarLook, StyleCx};
use craft_behavior::{AccessAction, Axis, Metrics, NavMove, PartKey, PartRef, ScrollSpan, Sense};
use egui::{Rect, Response, Vec2};

const TEXT: PartKey = PartKey::new("text");
const BAR: PartKey = PartKey::new("bar");

/// The share of the view that an arrow key and a request of assistive technology scroll by.
const STEP: f32 = 0.2;

/// How much of the view is free beside a mark that was scrolled to.
const BESIDE: f32 = 0.1;

/// The style of a code block of a [`PlanRow`](super::PlanRow) that scrolls sideways.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PlanCodeStyle {
    /// Padding and the least size: none.
    #[style(metrics)]
    #[style(closed = "the plan says how high the block is; an inset is that of a card around it")]
    metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The scroll bar. The plan says how high its room is.
    pub bar: ScrollBarLook,
}

/// A mark in the text, for assistive technology.
pub(super) struct CodeMark {
    pub part: PartRef,
    pub kind: MarkKind,
    pub text: String,
}

/// A text whose lines do not wrap, cut to its room, which scrolls sideways: by the wheel, a touchpad, its bar, the arrow keys
/// where it has the focus, and by assistive technology.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(unregistered)]
pub(super) struct CodeView<'t> {
    #[common]
    common: Common,
    text: PlanText<'t>,
    /// The size of the whole text.
    size: Vec2,
    /// The height of the room of the bar.
    bar: f32,
    /// The lines start at the right.
    is_rtl: bool,
    is_selectable: bool,
    marks: Vec<CodeMark>,
    /// The marks that show: by number, with their rects.
    shown: Vec<(usize, Rect)>,
}

/// Where it is scrolled to.
#[derive(Clone, Copy, Debug, Default)]
struct Scrolled {
    /// How much of the text is before the view, from where its lines start.
    from: f32,
    /// The place in the text of the mark it scrolled to, so the person can scroll away from it.
    went_to: Option<Rect>,
}

impl<'t> CodeView<'t> {
    /// The text `text` of `size` over a bar that has `bar` of the height.
    pub fn new(text: PlanText<'t>, size: Vec2, bar: f32) -> Self {
        CodeView { common: Common::new(), text, size, bar, is_rtl: false, is_selectable: false, marks: Vec::new(), shown: Vec::new() }
    }

    /// Its lines start at the right.
    pub fn reads_rtl(mut self, is_rtl: bool) -> Self {
        self.is_rtl = is_rtl;
        self
    }

    /// Its text can be selected.
    pub fn selects(mut self, is_selectable: bool) -> Self {
        self.is_selectable = is_selectable;
        self
    }

    /// What the marks of the text are, in their order.
    pub fn marked(mut self, marks: Vec<CodeMark>) -> Self {
        self.marks = marks;
        self
    }

    /// How far it can scroll in `view`.
    fn most(&self, view: Rect) -> f32 {
        (self.size.x - view.width()).max(0.0)
    }

    /// Where the whole text is when `from` of it is before `view`.
    fn placed(&self, view: Rect, from: f32) -> Rect {
        let from = from.clamp(0.0, self.most(view));
        let left = if self.is_rtl { view.right() + from - self.size.x } else { view.left() - from };
        Rect::from_min_size(egui::pos2(left, view.top()), self.size)
    }

    /// The room of the bar. One without a height of its own lies over the last line.
    fn track(&self, view: Rect, look: &ScrollBarLook) -> Rect {
        let height = if self.bar > 0.0 { self.bar } else { look.thickness.max(0.0) };
        view.with_min_y(view.bottom() - height.min(view.height()))
    }

    /// What the bar stands for. A bar counts from the reading start of the interface, which is not always that of the text.
    fn span(&self, view: Rect, from: f32, is_bar_rtl: bool) -> ScrollSpan {
        let from = from.clamp(0.0, self.most(view));
        let start = if is_bar_rtl == self.is_rtl { from } else { self.most(view) - from };
        ScrollSpan::new(0.0..f64::from(self.size.x), f64::from(start)..f64::from(start + view.width()))
    }
}

impl Component for CodeView<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = true;
    const OVERLAYS: bool = false;
    const SHOWS_LABEL: bool = false;
    type Style = PlanCodeStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: CodeViewStyleKey) -> PlanCodeStyle {
        PlanCodeStyle { metrics: Metrics::new(), focus: cx.focus_look(), bar: cx.scroll_bar() }
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::WHEEL_X
    }

    fn keys(&self) -> KeyUse {
        Self::KEYS.with_keep(KeepKeys::InlineArrows).with_moves()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.content_room().unwrap_or(self.size.x), self.size.y + self.bar)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let view = cx.content_rect;
        let from = cx.recall::<Scrolled>().from;
        if self.is_selectable {
            cx.selectable_plan_text(TEXT, &self.text);
        }
        self.shown = cx.plan_text_marks(&self.text, self.placed(view, from), self.size.x);
        let look = cx.style.bar.clone();
        cx.scroll_with(BAR, self.track(view, &look), Axis::X, self.span(view, from, cx.flow.is_rtl()), look.min_thumb);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let view = cx.content_rect;
        let (most, is_flow_rtl) = (self.most(view), cx.flow.is_rtl());
        let held = *cx.memory::<Scrolled>();
        let mut next = Scrolled { from: held.from.clamp(0.0, most), ..held };
        // The mark the person is at comes into view once.
        let at_mark = self.shown.iter().find(|(mark, _)| self.marks.get(*mark).is_some_and(|mark| mark.kind == MarkKind::CurrentMatch));
        let at_mark = at_mark.map(|(_, rect)| rect.translate(-self.placed(view, held.from).min.to_vec2()));
        if at_mark != held.went_to {
            next.went_to = at_mark;
            if let Some(mark) = at_mark {
                let (start, end) = if self.is_rtl { (self.size.x - mark.right(), self.size.x - mark.left()) } else { (mark.left(), mark.right()) };
                let beside = BESIDE * view.width();
                if start < next.from || end > next.from + view.width() {
                    next.from = if start < next.from { start - beside } else { (end + beside - view.width()).min(start) };
                }
            }
        }
        if let Some(moved) = cx.scroll_moved(BAR) {
            let start = moved.start as f32;
            next.from = if is_flow_rtl == self.is_rtl { start } else { most - start };
        }
        // By how much the text goes to the left.
        let mut left = 0.0;
        if let Some(wheel) = cx.take_wheel().filter(|wheel| wheel.scroll.x.is_finite() && wheel.scroll.x != 0.0) {
            left -= wheel.scroll.x;
            cx.mark_wheel_moved();
        }
        let step = STEP * view.width();
        while let Some((mv, _)) = cx.intents().take_move_where(|mv, mods| matches!(mv, NavMove::Back | NavMove::Forward) && !mods.extend) {
            left += if (mv == NavMove::Forward) != is_flow_rtl { step } else { -step };
        }
        while let Some(request) = cx.intents().take_scroll_access(false) {
            match request.action {
                AccessAction::ScrollRight => left += step,
                AccessAction::ScrollLeft => left -= step,
                _ => {}
            }
        }
        next.from = (next.from + if self.is_rtl { -left } else { left }).clamp(0.0, most);
        if next.from != held.from {
            crate::runtime::frame::request_repaint(&cx.core.ctx);
        }
        *cx.memory::<Scrolled>() = next;
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<ListWords>();
        access.name(Name::Lines(cx.resolved.label.to_owned()));
        access.pans(false, true);
        access.description(words.scrolls_sideways.as_str());
        for (at, rect) in &self.shown {
            if let Some(mark) = self.marks.get(*at) {
                name_mark(access, mark, *rect, &words);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (view, is_rtl) = (cx.content_rect, cx.flow.is_rtl());
        let from = cx.recall::<Scrolled>().from;
        let rect = self.placed(view, from);
        ui.clipped(view, |ui| {
            if self.is_selectable {
                ui.selectable_plan_text(TEXT, rect, self.size.x, &self.text);
            } else {
                ui.draw().plan_text(rect, self.size.x, &self.text);
            }
        });
        let look = &cx.style.bar;
        ui.draw().scroll_bar(look, self.track(view, look), Axis::X, is_rtl, &self.span(view, from, is_rtl), &cx.scroll_bar_state(BAR));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Gives `mark` a node at `rect`, named by its words. What it is more than a hit of a search is said, as its look shows it.
pub(super) fn name_mark(access: &mut Access, mark: &CodeMark, rect: Rect, words: &ListWords) {
    let node = access.node(mark.part, Role::MARK);
    node.bounds(rect);
    node.name = Name::Text(mark.text.clone());
    node.description = match mark.kind {
        MarkKind::CurrentMatch => Some(words.current_match.as_str().to_owned()),
        MarkKind::Located => Some(words.located.as_str().to_owned()),
        _ => None,
    };
}

//! `PlanRow`: the row of a list that a [`RowPlan`] describes, painted at the places its height was measured from.

use crate::contract::{
    Access, Common, Component, Cx, ItemOutput, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Role, Styled as _,
};
use crate::primitives::{FontsMeasure, HAlign, PaintShape, PlanText, SpanPaint};
use crate::style::{ComponentStyle, Corners, FocusLook, StyleColor, StyleCx, SurfaceKind, SurfaceLook, UiTokens};
use craft_behavior::row_plan::MAX_PLAN_DEPTH;
use craft_behavior::{
    BlockExtent, CursorIcon, Metrics, NavShape, PartKey, PartRef, PlanBlock, PlanExtent, PlanMemo, Proposal, Roving, RowPlan, Sense, TextSpec,
};
use craft_keymap::Mods;
use craft_theme::{Rgba, Stateful, States};
use egui::{CornerRadius, Rect, Response, Vec2};
use std::sync::Arc;

/// A text of the row by its number in the plan, as a selection part.
const TEXT: PartKey = PartKey::new("text");
/// A part of a link: by the number of its text and its place among the parts of links in that text.
const LINK: PartKey = PartKey::new("link");

/// How the frame of a [`PlanBlock::Card`] looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CardKind {
    /// No frame: the blocks stand together only.
    #[default]
    Plain,
    /// A raised surface: a message, a file, an answer of a tool.
    Raised,
    /// A sunken surface: code, the output of a command.
    Sunken,
    /// A tint of the accent: the person's own message.
    Accent,
    /// An outline without a fill.
    Outline,
    /// A line along the reading start: a quote.
    Quote,
}

/// What a [`PlanRow`] makes of the `paint` number of a [`PlanBlock::Card`]. None of it changes a height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CardPaint {
    /// The frame.
    pub kind: CardKind,
    /// The side of the room it stands at, where it is narrower: the end for the person's own messages.
    pub align: HAlign,
    /// It is as wide as its room and not only as its content.
    pub is_wide: bool,
}

impl CardPaint {
    /// A frame as wide as its content, at the reading start.
    pub fn new(kind: CardKind) -> Self {
        CardPaint { kind, ..CardPaint::default() }
    }

    /// Stands at the side `align` of the room.
    #[must_use]
    pub fn align(mut self, align: HAlign) -> Self {
        self.align = align;
        self
    }

    /// As wide as the room.
    #[must_use]
    pub fn wide(mut self) -> Self {
        self.is_wide = true;
        self
    }
}

/// The room of a part of the plan that the app fills: a [`PlanBlock::Fixed`], an item of a [`PlanBlock::Flow`], a
/// [`PlanBlock::Media`], or the `more` of a [`PlanBlock::Clamp`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PlanSlot {
    /// The part, as the plan names it.
    pub part: PartRef,
    /// Its room, which is the size the plan gives it. What is painted outside is cut off.
    pub rect: Rect,
}

/// What a row reports.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PlanRowEvent {
    /// A link was clicked, or activated by a key or by assistive technology.
    #[non_exhaustive]
    Link {
        /// The [`paint`](craft_behavior::TextSpan::paint) number of its text.
        paint: u32,
        /// The modifiers held.
        mods: Mods,
    },
}

/// What a row returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct PlanRowOutput {
    /// The row's response.
    pub response: Response,
    /// What happened in it this pass. What the app shows in the slots reports to the app itself.
    pub event: Option<PlanRowEvent>,
}

impl Outcome for PlanRowOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        let facts: crate::testing::StoryOutput = self.response.clone().into();
        crate::testing::StoryOutput { clicked: facts.clicked || self.event.is_some(), ..facts }
    }
}

impl ItemOutput<PlanRowEvent> for PlanRowOutput {
    fn into_event(self) -> Option<PlanRowEvent> {
        self.event
    }
}

/// The style of a plan row. The type roles and all sizes are the plan's.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PlanRowStyle {
    /// Padding and the least size: none.
    #[style(metrics)]
    #[style(closed = "the plan says how high the row is, and the list places it by that; an inset is a card's")]
    metrics: Metrics,
    /// The fill of the row by its state: clear, but for a selected row.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The ink of the texts.
    pub ink: Stateful<StyleColor>,
    /// The ink of the links.
    pub link: Stateful<StyleColor>,
    /// The fill of a [`CardKind::Accent`] card, and the ink of the links in it.
    pub accent: StyleColor,
    /// The ink of the links in a [`CardKind::Accent`] card.
    pub accent_link: Stateful<StyleColor>,
    /// The line of a [`CardKind::Quote`].
    pub quote: StyleColor,
    /// How wide that line is.
    pub quote_width: f32,
    /// The corners of an accent card; the other kinds have those of their surface.
    pub corners: CornerRadius,
}

type SpanLooks<'r> = Box<dyn Fn(u32) -> SpanPaint + 'r>;
type CardLooks<'r> = Box<dyn Fn(u32) -> CardPaint + 'r>;
type Slots<'r> = Box<dyn FnMut(&mut PaintUi<'_>, PlanSlot) + 'r>;

/// A row that shows a [`RowPlan`] at the places of its [`PlanExtent`], so it is exactly as high as it was measured: texts with
/// links, cards, pictures and controls, some of them behind a "Show more".
///
/// The plan's numbers and parts get their looks here. [`spans`](Self::spans) gives the look of a stretch of text, which is a
/// link where [`SpanPaint::link`] is set; [`cards`](Self::cards) that of a frame; and [`slots`](Self::slots) shows the
/// app's own components in the rooms the plan keeps for them. None of the three can change the height of the row.
///
/// Its [`TextWrap::Wrap`](craft_behavior::TextWrap::Wrap) texts can be selected and copied one by one where the row is
/// [`selectable`](Self::selectable). A press on a text is then one for the text, so leave it out where the list selects rows
/// by a click. Assistive technology reads the texts as the row's name, after its label if it has one, and a link
/// as a link in the row.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(exempt(
    case = "rtl",
    reason = "A link lies where its words lie in the text. A Latin text runs left to right in a right-to-left interface too, so its links are no reflection; the cards, chips and slots are, as plan_row trials check."
))]
pub struct PlanRow<'r> {
    #[common]
    common: Common,
    plan: Arc<RowPlan>,
    /// The places of its blocks. Without them the row lays its plan out itself.
    #[prop(into)]
    placed: Option<Arc<PlanExtent>>,
    /// Its texts can be selected and copied, each by itself. A press on a text then selects in it, and not the row.
    #[prop(flag)]
    selectable: bool,
    spans: Option<SpanLooks<'r>>,
    cards: Option<CardLooks<'r>>,
    slots: Option<Slots<'r>>,
    /// The parts of links, in reading order.
    links: Vec<LinkPart>,
}

/// One piece of a link: a link that goes on in a new line has two.
struct LinkPart {
    part: PartRef,
    /// The first piece of the link, which is its stop.
    first: PartRef,
    paint: u32,
    /// The text of the link.
    name: String,
    /// The text it is in, by number, and where it lies: a text that can be selected takes the presses on its links.
    text: u64,
    rect: Rect,
}

impl<'r> PlanRow<'r> {
    /// The row that `plan` describes.
    pub fn new(plan: Arc<RowPlan>) -> Self {
        PlanRow { common: Common::new(), plan, placed: None, selectable: false, spans: None, cards: None, slots: None, links: Vec::new() }
    }

    /// Gives the look of a stretch of text from its [`paint`](craft_behavior::TextSpan::paint) number. Stretches with the
    /// same number side by side are one link.
    #[must_use]
    pub fn spans(mut self, look: impl Fn(u32) -> SpanPaint + 'r) -> Self {
        self.spans = Some(Box::new(look));
        self
    }

    /// Gives the look of a card from its `paint` number ([`PlanBlock::Card`]).
    #[must_use]
    pub fn cards(mut self, look: impl Fn(u32) -> CardPaint + 'r) -> Self {
        self.cards = Some(Box::new(look));
        self
    }

    /// Shows what the app has for a part of the plan, with [`PaintUi::child`] at [`PlanSlot::rect`], or paints there. It is
    /// called in reading order, for the parts near the view only.
    #[must_use]
    pub fn slots(mut self, show: impl FnMut(&mut PaintUi<'_>, PlanSlot) + 'r) -> Self {
        self.slots = Some(Box::new(show));
        self
    }

    fn placed_at(&self, ui: &egui::Ui, width: f32) -> Arc<PlanExtent> {
        self.placed.clone().unwrap_or_else(|| Arc::new(self.plan.extent(width, &mut FontsMeasure::of(ui), &mut PlanMemo::default())))
    }
}

/// The look of a stretch of text; plain without a function for it.
fn span_look(looks: Option<&SpanLooks<'_>>, paint: u32) -> SpanPaint {
    looks.map_or_else(SpanPaint::default, |look| look(paint))
}

/// Whether `b` goes on where `a` ends, on the same line, with no more than a space between them.
fn is_beside(a: &Rect, b: &Rect) -> bool {
    let gap = (b.left() - a.right()).max(a.left() - b.right());
    (a.top() - b.top()).abs() < 1.0 && gap <= a.height() / 2.0
}

/// A thing to paint, in the order it is painted in.
enum Piece<'p> {
    Card { paint: CardPaint, rect: Rect },
    Text { nth: u64, spec: &'p TextSpec, rect: Rect, room: f32, in_accent: bool },
    Slot(PlanSlot),
}

/// Goes through the blocks of a plan with their places on screen.
struct Walk<'w> {
    is_rtl: bool,
    cards: Option<&'w CardLooks<'w>>,
    /// The texts so far.
    texts: u64,
}

/// The room of some blocks: `rect` from which they are placed, what cuts them off, and whether they are in an accent card.
#[derive(Clone, Copy)]
struct Room {
    rect: Rect,
    clip: Rect,
    in_accent: bool,
    depth: usize,
}

impl Walk<'_> {
    /// Where something `width` wide and `height` high is, `start` from the reading start and `top` from the top of `room`.
    fn place(&self, room: Rect, (start, top): (f32, f32), (width, height): (f32, f32)) -> Rect {
        let left = if self.is_rtl { room.right() - start - width } else { room.left() + start };
        Rect::from_min_size(egui::pos2(left, room.top() + top), Vec2::new(width, height))
    }

    fn walk<'p>(&mut self, blocks: &'p [PlanBlock], placed: &[BlockExtent], room: Room, show: &mut dyn FnMut(Piece<'p>, Rect)) {
        for (block, at) in blocks.iter().zip(placed) {
            let whole = self.place(room.rect, (at.start, at.top), (at.width, at.extent));
            match block {
                PlanBlock::Text(spec) => {
                    let nth = self.texts;
                    self.texts += 1;
                    // An alignment is one in the whole room. The room of a card that is as wide as its content is less than
                    // the text was measured in.
                    let width = at.room.min(room.rect.width() - at.start).max(at.width);
                    let rect = self.place(room.rect, (at.start, at.top), (width, at.extent));
                    show(Piece::Text { nth, spec, rect, room: at.room, in_accent: room.in_accent }, room.clip);
                }
                PlanBlock::Fixed(part) => show(Piece::Slot(PlanSlot { part: part.part, rect: whole }), room.clip),
                PlanBlock::Media { part, .. } => show(Piece::Slot(PlanSlot { part: *part, rect: whole }), room.clip),
                PlanBlock::Flow { items, .. } => {
                    for (item, place) in items.iter().zip(&at.children) {
                        let rect = self.place(whole, (place.start, place.top), (place.width, place.extent));
                        show(Piece::Slot(PlanSlot { part: item.part, rect }), room.clip);
                    }
                }
                PlanBlock::Card { .. } | PlanBlock::Clamp { .. } if room.depth >= MAX_PLAN_DEPTH => {}
                PlanBlock::Card { inset, paint, blocks, .. } => {
                    let paint = self.cards.map_or_else(CardPaint::default, |look| look(*paint));
                    let width = if paint.is_wide { at.room.max(at.width) } else { at.width };
                    let free = (room.rect.width() - at.start - width).max(0.0);
                    let shift = match paint.align {
                        HAlign::Start => 0.0,
                        HAlign::Center => free / 2.0,
                        HAlign::End => free,
                    };
                    let rect = self.place(room.rect, (at.start + shift, at.top), (width, at.extent));
                    show(Piece::Card { paint, rect }, room.clip);
                    // The places of the blocks count from the frame, and end before its inset.
                    let mut inner = rect;
                    let end = inset.end.clamp(0.0, rect.width());
                    if self.is_rtl {
                        inner.min.x += end
                    } else {
                        inner.max.x -= end
                    }
                    let in_accent = paint.kind == CardKind::Accent || (room.in_accent && paint.kind == CardKind::Plain);
                    self.walk(blocks, &at.children, Room { rect: inner, clip: room.clip, in_accent, depth: room.depth + 1 }, show);
                }
                PlanBlock::Clamp { more, blocks, .. } => {
                    let mut inner = Room { rect: room.rect.with_min_y(whole.top()), depth: room.depth + 1, ..room };
                    if self.is_rtl {
                        inner.rect.max.x -= at.start
                    } else {
                        inner.rect.min.x += at.start
                    }
                    if let Some(cut) = at.cut {
                        inner.clip = room.clip.intersect(Rect::everything_above(whole.top() + cut));
                    }
                    self.walk(blocks, &at.children, inner, show);
                    if let Some(cut) = at.cut {
                        let rect = self.place(whole, (0.0, cut), (at.width, more.extent));
                        show(Piece::Slot(PlanSlot { part: more.part, rect }), room.clip);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Shows the pieces of `plan` in `rect`, each with what cuts it off, but for those far from `view`.
fn pieces<'p>(
    (plan, placed): (&'p RowPlan, &PlanExtent),
    (rect, view): (Rect, Rect),
    is_rtl: bool,
    cards: Option<&CardLooks<'_>>,
    show: &mut dyn FnMut(Piece<'p>, Rect),
) {
    let near = view.expand2(Vec2::new(0.0, view.height()));
    let mut walk = Walk { is_rtl, cards, texts: 0 };
    let room = Room { rect, clip: Rect::EVERYTHING, in_accent: false, depth: 0 };
    walk.walk(&plan.blocks, &placed.blocks, room, &mut |piece, clip| {
        let at = match &piece {
            Piece::Card { rect, .. } | Piece::Text { rect, .. } => rect,
            Piece::Slot(slot) => &slot.rect,
        };
        if near.y_range().intersects(at.y_range()) && clip.intersects(*at) {
            show(piece, clip);
        }
    });
}

impl Component for PlanRow<'_> {
    const ROLE: Role = Role::LIST_ITEM;
    const PARTS: bool = true;
    const OVERLAYS: bool = false;
    const SHOWS_LABEL: bool = false;
    type Style = PlanRowStyle;
    type Output = PlanRowOutput;

    fn style(cx: &StyleCx<'_>, _: PlanRowStyleKey) -> PlanRowStyle {
        let colors = &cx.tokens.color;
        let states = |ink: Rgba| {
            let (ink, off) = (cx.color(ink), cx.color(colors.text.disabled));
            States::new(ink, ink, ink, off)
        };
        let inks = |rest: Rgba, on: Rgba| Stateful::new(cx.color(rest)).off(states(rest)).on(states(on));
        let (clear, selected) = (cx.color(Rgba::TRANSPARENT), cx.color(colors.state.selected));
        PlanRowStyle {
            metrics: Metrics::new(),
            surface: SurfaceLook::new(Stateful::new(clear).on(States::new(selected, cx.color(colors.state.selected_hover), selected, clear))),
            focus: cx.focus_look(),
            ink: inks(colors.text.normal, colors.text.on_selected),
            link: inks(colors.accent.text, colors.accent.text),
            accent: cx.color(colors.accent.soft),
            accent_link: inks(colors.accent.on_soft, colors.accent.on_soft),
            quote: cx.color(colors.line.mark),
            quote_width: cx.tokens.stroke.heavy,
            corners: UiTokens::corner(cx.tokens.shape.radius.surface),
        }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn wraps_whole(&self) -> bool {
        true
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // At its least the row is as wide as a small card, its lines broken there.
        let least = cx.tokens.size.thumb.card;
        let given = cx.content_room().filter(|_| cx.proposal != Proposal::Min);
        let room = given.unwrap_or_else(|| if cx.proposal == Proposal::Min { least } else { cx.wrap_limit().unwrap_or(least) });
        let placed = self.placed_at(cx.ui, room);
        // In a room it takes all of it: a card can stand at its end.
        let shown = placed.blocks.iter().fold(0.0_f32, |most, block| most.max(block.start + block.width));
        Vec2::new(given.unwrap_or_else(|| shown.min(room)), placed.extent)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.links.clear();
        let (rect, view) = (cx.content_rect, cx.clip);
        let placed = self.placed_at(cx.ui, rect.width());
        self.placed = Some(Arc::clone(&placed));
        let (spans, selects, links) = (self.spans.as_ref(), self.selectable, &mut self.links);
        let mut texts = Vec::new();
        pieces((&self.plan, &placed), (rect, view), cx.flow.is_rtl(), self.cards.as_ref(), &mut |piece, clip| {
            if let Piece::Text { nth, spec, rect, room, .. } = piece {
                texts.push((nth, spec, rect, room, clip));
            }
        });
        for (nth, spec, rect, room, clip) in texts {
            let text = PlanText::new(spec, |paint| span_look(spans, paint));
            if selects {
                cx.selectable_plan_text(TEXT.at(nth), &text);
            }
            if !spec.spans.iter().any(|span| span_look(spans, span.paint).link) {
                continue;
            }
            // The first span of the link that span `at` belongs to: stretches with one number side by side are one link.
            let start_of = |at: usize| {
                let before = spec.spans.get(..at)?;
                let paint = spec.spans.get(at)?.paint;
                Some(at - before.iter().rev().take_while(|span| span.paint == paint).count())
            };
            let mut places: Vec<(usize, Rect)> = Vec::new();
            for (at, piece) in cx.plan_text_spans(&text, rect, room) {
                let is_link = spec.spans.get(at).is_some_and(|span| span_look(spans, span.paint).link);
                let place = piece.intersect(clip);
                let Some(start) = start_of(at).filter(|_| is_link && place.is_positive()) else { continue };
                match places.last_mut() {
                    // The words of a link on one line are one part, with the spaces between them.
                    Some((of, whole)) if *of == start && is_beside(whole, &place) => *whole = whole.union(place),
                    _ => places.push((start, place)),
                }
            }
            let mut last = None;
            for (count, (start, place)) in (0_u64..).zip(places) {
                let part = LINK.at((nth << 24) | count);
                let builder = cx.part(part, place).cursor(CursorIcon::PointingHand);
                let first = links.last().filter(|_| last == Some(start)).map_or(part, |link| link.first);
                if first == part {
                    builder.sense(Sense::CLICK | Sense::FOCUS).focusable();
                } else {
                    builder.sense(Sense::CLICK).keyboard_via(LINK);
                }
                let of = spec.spans.get(start..).unwrap_or_default();
                let paint = of.first().map_or(0, |span| span.paint);
                let name = of.iter().take_while(|span| span.paint == paint).map(|span| span.text.as_str()).collect();
                links.push(LinkPart { part, first, paint, name, text: nth, rect: place });
                last = Some(start);
            }
        }
        if !self.links.is_empty() {
            cx.roving(Roving::new(NavShape::Flat));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let mut said = String::new();
        if !cx.resolved.label.is_empty() {
            said.push_str(cx.resolved.label);
        }
        if let Some(placed) = &self.placed {
            texts_of(&self.plan.blocks, &placed.blocks, f32::INFINITY, 0, &mut said);
        }
        access.name(Name::Text(said));
        for link in self.links.iter().filter(|link| link.part == link.first) {
            access.node(link.part, Role::LINK).name = Name::Text(link.name.clone());
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.content_rect;
        let view = ui.draw().clip_rect();
        // `parts` has laid it out.
        let Some(placed) = self.placed.clone() else { return };
        let plan = Arc::clone(&self.plan);
        let (ink, link, accent_link) = (cx.resolve(&cx.style.ink), cx.resolve(&cx.style.link), cx.resolve(&cx.style.accent_link));
        let mut shown = Vec::new();
        pieces((&plan, &placed), (rect, view), cx.flow.is_rtl(), self.cards.as_ref(), &mut |piece, clip| shown.push((piece, clip)));
        let (spans, slots, selects) = (self.spans.as_ref(), &mut self.slots, self.selectable);
        for (piece, clip) in shown {
            match piece {
                Piece::Card { paint, rect } => ui.draw().clipped(clip, |draw| paint_card(draw, cx.style, paint.kind, rect, cx.flow.is_rtl())),
                Piece::Text { nth, spec, rect, room, in_accent } => {
                    let text = PlanText::new(spec, |paint| span_look(spans, paint));
                    let text = text.color(ink).link_color(if in_accent { accent_link } else { link }.egui());
                    ui.clipped(clip, |ui| {
                        if selects {
                            ui.selectable_plan_text(TEXT.at(nth), rect, room, &text);
                        } else {
                            ui.draw().plan_text(rect, room, &text);
                        }
                    });
                }
                Piece::Slot(slot) => {
                    if let Some(show) = slots.as_mut() {
                        let before = ui.children_rect();
                        ui.clipped(clip.intersect(slot.rect), |ui| show(ui, slot));
                        let within = before.map_or(slot.rect, |before| before.union(slot.rect)).expand(1.0);
                        debug_assert!(
                            ui.children_rect().is_none_or(|after| within.contains_rect(after)),
                            "the slot {:?} shows a component outside of its room, which is cut off",
                            slot.part
                        );
                    }
                }
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PlanRowOutput {
        let mods = cx.activation().map_or(Mods::NONE, |activation| activation.mods);
        let event = self.links.iter().find_map(|link| {
            let in_text = || cx.selection_click(TEXT.at(link.text)).filter(|click| link.rect.contains(click.pos)).map(|click| click.mods);
            let mods = cx.part_activated(link.part).map(|_| mods).or_else(in_text)?;
            Some(PlanRowEvent::Link { paint: link.paint, mods })
        });
        PlanRowOutput { response: cx.response.clone(), event }
    }
}

/// Adds the texts of `blocks` above `cut` to `said`, each on a line.
fn texts_of(blocks: &[PlanBlock], placed: &[BlockExtent], cut: f32, depth: usize, said: &mut String) {
    for (block, at) in blocks.iter().zip(placed).filter(|(_, at)| at.top < cut) {
        match block {
            PlanBlock::Text(spec) => {
                if !said.is_empty() {
                    said.push('\n');
                }
                spec.spans.iter().for_each(|span| said.push_str(&span.text));
            }
            PlanBlock::Card { blocks, .. } if depth < MAX_PLAN_DEPTH => texts_of(blocks, &at.children, cut - at.top, depth + 1, said),
            PlanBlock::Clamp { blocks, .. } if depth < MAX_PLAN_DEPTH => {
                texts_of(blocks, &at.children, (cut - at.top).min(at.cut.unwrap_or(f32::INFINITY)), depth + 1, said);
            }
            _ => {}
        }
    }
}

fn paint_card(draw: &crate::primitives::Draw<'_>, style: &PlanRowStyle, kind: CardKind, rect: Rect, is_rtl: bool) {
    match kind {
        CardKind::Plain => {}
        CardKind::Raised => draw.surface(rect, SurfaceKind::Raised, Corners::All),
        CardKind::Sunken => draw.surface(rect, SurfaceKind::Sunken, Corners::All),
        CardKind::Outline => draw.surface(rect, SurfaceKind::Frame, Corners::All),
        CardKind::Accent => draw.fill(&PaintShape::Rect(rect, style.corners), style.accent),
        CardKind::Quote => {
            let width = style.quote_width.clamp(0.0, rect.width().max(0.0));
            let line = if is_rtl { rect.with_min_x(rect.right() - width) } else { rect.with_max_x(rect.left() + width) };
            draw.fill(&PaintShape::Rect(line, CornerRadius::ZERO), style.quote);
        }
    }
}

//! `PlanRow`: the row of a list that a [`RowPlan`] describes, painted at the places its height was measured from.

use super::code_view::{CodeMark, CodeView, name_mark};
use super::words::ListWords;
use crate::contract::{
    Access, Common, Component, Cx, ItemOutput, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role, Styled as _,
    WordSetCx as _,
};
use crate::primitives::{Draw, FontsMeasure, HAlign, MarkKind, PaintShape, PlanText, SpanPaint, StrokePlace, StrokeWidth};
use crate::runtime::memory::Remember as _;
use crate::runtime::motion::{Animate as _, spec};
use crate::style::{ComponentStyle, Corners, FocusLook, StyleColor, StyleCx, SurfaceEdge, SurfaceKind, SurfaceLook, SurfaceStyle, UiTokens};
use craft_behavior::row_plan::MAX_PLAN_DEPTH;
use craft_behavior::{
    BlockExtent, CursorIcon, Flow, Insets, Metrics, NavShape, PartKey, PartRef, PlanBlock, PlanExtent, PlanMemo, Proposal, Roving, RowPlan, Sense,
    TextSpec,
};
use craft_keymap::Mods;
use craft_theme::variant::Tone;
use craft_theme::{Rgba, Stateful, States, Tokens};
use egui::{CornerRadius, Rect, Response, Vec2};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

/// A text of the row by its number in the plan, as a selection part.
const TEXT: PartKey = PartKey::new("text");
/// A part of a link: by the number of its text and its place among the parts of links in that text.
const LINK: PartKey = PartKey::new("link");
/// A mark, by the number of its text and its place among the marks of that text.
const MARK: PartKey = PartKey::new("mark");
/// A text as a node of its own, by its number.
const PARAGRAPH: PartKey = PartKey::new("paragraph");
/// A code block that scrolls, by the number of its text.
const CODE: PartKey = PartKey::new("code");

/// The characters of its texts that the name of a row has. A screen reader says the whole name each time the row gets the
/// focus, and a message can be a book.
const NAME_LENGTH: usize = 240;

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
    /// The frame, and the fill if it has one, are in this tone: a warning, an error. A quote has its line in it. Colour must
    /// not be the only sign of what it means: say it in the card too.
    pub tone: Option<Tone>,
    /// It has no outline.
    pub is_bare: bool,
    /// How wide its outline is; `None` for that of its surface. The outline lies inside the frame, over the inset of the
    /// card, so that no width changes a size: with more than the inset it runs into what is in the card.
    pub outline: Option<StrokeWidth>,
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

    /// In `tone`.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// Without an outline: of a sunken or raised surface only the fill is left.
    #[must_use]
    pub fn bare(mut self) -> Self {
        self.is_bare = true;
        self
    }

    /// With an outline of `width`, where it has one: a card that asks something stands out by a wider one. A theme whose
    /// surfaces have a bevel keeps that where the card has no tone.
    #[must_use]
    pub fn outline(mut self, width: StrokeWidth) -> Self {
        self.outline = Some(width);
        self
    }

    /// Whether what is in it stands on a fill of its own.
    fn is_filled(&self) -> bool {
        matches!(self.kind, CardKind::Raised | CardKind::Sunken | CardKind::Accent)
    }
}

/// A mark in a text of a [`PlanRow`]: a hit of a search, a place that was jumped to.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlanMark {
    /// The text by its number in [`RowPlan::texts`].
    pub text: usize,
    /// The bytes in the texts of its spans put together.
    pub range: Range<usize>,
    /// Why it is marked.
    pub kind: MarkKind,
}

impl PlanMark {
    /// Marks `range` of the text number `text`.
    pub fn new(text: usize, range: Range<usize>, kind: MarkKind) -> Self {
        PlanMark { text, range, kind }
    }
}

/// The colour of a wash or a bar of a [`RowBackdrop`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RowTint {
    /// Of a tone: its soft fill, and its ink for a bar.
    Tone(Tone),
    /// As what is under the pointer ([`PlanRowStyle::hover`]).
    Hover,
    /// As what a search found or a jump led to ([`PlanRowStyle::located`], and for a bar [`PlanRowStyle::located_bar`]).
    Located,
}

impl From<Tone> for RowTint {
    fn from(tone: Tone) -> Self {
        Self::Tone(tone)
    }
}

/// The bar of a [`RowBackdrop`] along the reading start, as wide as [`PlanRowStyle::quote_width`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RowBar {
    /// Its colour.
    pub tint: RowTint,
    /// How strong it is, from 0 to 1.
    pub strength: f32,
    /// How far it stays from the sides of the row; `None` for the start of the wash, between its round corners.
    pub inset: Option<Insets>,
    /// It has round ends.
    pub is_rounded: bool,
}

impl RowBar {
    /// A bar in `tint` with square ends.
    pub fn new(tint: impl Into<RowTint>) -> Self {
        RowBar { tint: tint.into(), strength: 1.0, inset: None, is_rounded: false }
    }

    /// As strong as `strength`, from 0 to 1, in this frame.
    #[must_use]
    pub fn strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    /// Stays `inset` from the sides of the row, wherever the wash is.
    #[must_use]
    pub fn inset(mut self, inset: Insets) -> Self {
        self.inset = Some(inset);
        self
    }

    /// With round ends.
    #[must_use]
    pub fn rounded(mut self) -> Self {
        self.is_rounded = true;
        self
    }
}

impl<T: Into<RowTint>> From<T> for RowBar {
    fn from(tint: T) -> Self {
        Self::new(tint)
    }
}

/// What is painted behind all of a [`PlanRow`]. None of it changes a height.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RowBackdrop {
    /// The washes over the whole row, one over the other, each with its strength from 0 to 1.
    pub washes: Vec<(RowTint, f32)>,
    /// A bar along the reading start.
    pub edge: Option<RowBar>,
    /// How far it stays from the sides of the row: from the gap that the plan leaves to the next row.
    pub inset: Insets,
    /// How far the washes reach beyond that on each side.
    pub outset: f32,
    /// It has the corners of the style ([`PlanRowStyle::corners`]).
    pub is_rounded: bool,
    /// It fades in where the row gets it while it is on screen, and out where the row loses it.
    pub is_eased: bool,
    /// What it means, for assistive technology.
    pub says: String,
}

impl RowBackdrop {
    /// Something that means `says`, as "Found" or "Ticked". Assistive technology reads it after the name of the row; that
    /// a row is selected it says by itself.
    pub fn new(says: impl Into<String>) -> Self {
        RowBackdrop { says: says.into(), ..RowBackdrop::default() }
    }

    /// Washes the row in `tint`, over the washes it has already.
    #[must_use]
    pub fn wash(self, tint: impl Into<RowTint>) -> Self {
        self.wash_at(tint, 1.0)
    }

    /// The same as strong as `strength`, from 0 to 1, in this frame: for a wash that the app fades itself, as one that goes
    /// away after a while. It asks for the next frame then.
    #[must_use]
    pub fn wash_at(mut self, tint: impl Into<RowTint>, strength: f32) -> Self {
        self.washes.push((tint.into(), strength));
        self
    }

    /// Has a bar along the reading start. With a wash it makes the row stand out to those who do not see the colour.
    #[must_use]
    pub fn edge(mut self, bar: impl Into<RowBar>) -> Self {
        self.edge = Some(bar.into());
        self
    }

    /// Lets the washes reach `outset` points beyond the row on each side, as far as the list shows and up to
    /// `space.gap.row`. The row before is painted already, so the end of its gap is washed too: leave such a gap.
    #[must_use]
    pub fn outset(mut self, outset: f32) -> Self {
        self.outset = outset;
        self
    }

    /// Stays `inset` from the sides of the row.
    #[must_use]
    pub fn inset(mut self, inset: Insets) -> Self {
        self.inset = inset;
        self
    }

    /// Has round corners.
    #[must_use]
    pub fn rounded(mut self) -> Self {
        self.is_rounded = true;
        self
    }

    /// Fades in and out. A row that comes on screen with its backdrop has it at once, and where the person wants less motion
    /// it comes and goes at once too.
    #[must_use]
    pub fn eased(mut self) -> Self {
        self.is_eased = true;
        self
    }
}

/// The room of a part of the plan that the app fills: a [`PlanBlock::Fixed`], an item of a [`PlanBlock::Flow`], a
/// [`PlanBlock::Media`], the lead of a [`PlanBlock::Lead`], or the `more` of a [`PlanBlock::Clamp`].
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
    /// A word with an explanation ([`PlanRow::tips`]) was clicked, or activated by a key or by assistive technology.
    #[non_exhaustive]
    Term {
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
    /// How wide that line is, and the bar at the edge of a [`RowBackdrop`].
    pub quote_width: f32,
    /// The wash of [`RowTint::Hover`].
    pub hover: StyleColor,
    /// The wash of [`RowTint::Located`].
    pub located: StyleColor,
    /// The bar of [`RowTint::Located`].
    pub located_bar: StyleColor,
    /// How high the fade at a cut is ([`PlanRow::fades_cuts`]), up to half of what shows.
    pub fade: f32,
    /// The corners of an accent card and of a round [`RowBackdrop`]; the other kinds of cards have those of their surface.
    pub corners: CornerRadius,
}

type SpanLooks<'r> = Box<dyn Fn(u32) -> SpanPaint + 'r>;
type CardLooks<'r> = Box<dyn Fn(u32) -> CardPaint + 'r>;
type Tips<'r> = Box<dyn Fn(u32) -> Option<String> + 'r>;
type Slots<'r> = Box<dyn FnMut(&mut PaintUi<'_>, PlanSlot) + 'r>;

/// A row that shows a [`RowPlan`] at the places of its [`PlanExtent`], so it is exactly as high as it was measured: texts with
/// links, cards, pictures and controls, some of them behind a "Show more".
///
/// The plan's numbers and parts get their looks here. [`spans`](Self::spans) gives the look of a stretch of text, which is a
/// link where [`SpanPaint::link`] is set; [`cards`](Self::cards) that of a frame; and [`slots`](Self::slots) shows the
/// app's own components in the rooms the plan keeps for them. [`marks`](Self::marks) shows the hits of a search,
/// [`tips`](Self::tips) explains words, and [`backdrop`](Self::backdrop) is behind it all. None of these can change the
/// height of the row, nor are they in the [`content_hash`](RowPlan::content_hash): all can change from one pass to the next.
///
/// Its texts can be selected and copied one by one where the row is [`selectable`](Self::selectable), but for those that cut
/// what does not fit. A press on a text is then one for the text; [`press_selects_row`](Self::press_selects_row) gives it to
/// the row while rows are selected by a click.
///
/// A [`PlanBlock::Code`] wider than its room scrolls sideways: by the wheel, its bar, and the Left and Right keys once it has the
/// focus. In a list, which is one stop of Tab, Right goes from the row to its controls and such code, and Escape goes back;
/// a row by itself has them as stops of Tab.
///
/// Assistive technology reads the start of the texts as the row's name, after its label if it has one. Where the name does
/// not have all of them, each text is a paragraph in the row too; code of more than one line always is, with its line breaks.
/// Links, explained words, marks and code that scrolls are nodes in the row.
#[derive(crate::contract::Component, crate::contract::Props)]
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
    /// While `true` a press on a text goes to the row, whether or not its texts are `selectable`: for a list in which a click
    /// selects rows for now. The row looks the same and is as high.
    #[prop]
    press_selects_row: bool,
    /// What does not fit in a closed [`PlanBlock::Clamp`] fades out at the cut, as a sign that there is more.
    #[prop(flag)]
    fades_cuts: bool,
    /// What is painted behind the whole row, and what that means.
    #[prop(optional)]
    backdrop: Option<RowBackdrop>,
    /// The backdrop that the row had and that fades out.
    leaving: Option<RowBackdrop>,
    /// The row fades in when it shows for the first time: one that was just added. It has its place and its height at once.
    /// A list keeps it up until the row has left the view, or it would fade in again there
    /// ([`RichListState::fade_in`](super::RichListState::fade_in)).
    #[prop]
    appears: bool,
    spans: Option<SpanLooks<'r>>,
    cards: Option<CardLooks<'r>>,
    tips: Option<Tips<'r>>,
    slots: Option<Slots<'r>>,
    marks: Vec<PlanMark>,
    /// The parts of links and of words with an explanation, in reading order.
    links: Vec<LinkPart>,
    /// The marks near the view, each with its rect.
    marked: Vec<(CodeMark, Rect)>,
    /// The texts near the view, by number, where the name of the row does not have all of them, and whether each is code.
    /// Where it has all, only the code of more than one line, as a name has no lines.
    paragraphs: Vec<(u64, Rect, bool)>,
    /// The name of the row without its label.
    said: String,
}

/// One piece of a link, or of a word with an explanation: one that goes on in a new line has two.
struct LinkPart {
    part: PartRef,
    /// The first piece of the link, which is its stop.
    first: PartRef,
    paint: u32,
    /// The explanation; a link has none of its own.
    tip: Option<String>,
    is_link: bool,
    /// The text of the link.
    name: String,
    /// The text it is in, by number, and where it lies: a text that can be selected takes the presses on its links.
    text: u64,
    rect: Rect,
}

impl<'r> PlanRow<'r> {
    /// The row that `plan` describes.
    pub fn new(plan: Arc<RowPlan>) -> Self {
        PlanRow {
            common: Common::new(),
            plan,
            placed: None,
            selectable: false,
            press_selects_row: false,
            fades_cuts: false,
            backdrop: None,
            leaving: None,
            appears: false,
            spans: None,
            cards: None,
            tips: None,
            slots: None,
            marks: Vec::new(),
            links: Vec::new(),
            marked: Vec::new(),
            paragraphs: Vec::new(),
            said: String::new(),
        }
    }

    /// Marks stretches of the texts. They are painted behind the letters, and each is a node named by its words. A code block
    /// that scrolls goes to a [`MarkKind::CurrentMatch`] in it.
    #[must_use]
    pub fn marks(mut self, marks: impl IntoIterator<Item = PlanMark>) -> Self {
        self.marks = marks.into_iter().collect();
        self
    }

    /// Gives the explanation of a stretch of text from its [`paint`](craft_behavior::TextSpan::paint) number, `None` for one
    /// without. Such a stretch shows it as a tooltip under the pointer and the keyboard focus, and as its accessible
    /// description, and reports [`PlanRowEvent::Term`]. Give it a look too ([`SpanPaint::dotted`]).
    #[must_use]
    pub fn tips(mut self, tip: impl Fn(u32) -> Option<String> + 'r) -> Self {
        self.tips = Some(Box::new(tip));
        self
    }

    /// Gives the look of a stretch of text from its [`paint`](craft_behavior::TextSpan::paint) number. Stretches with the
    /// same number side by side are one link.
    ///
    /// A link or an explained word ([`tips`](Self::tips)) in a [`PlanBlock::Code`] that is wider than its room has its look
    /// only, as the block takes the presses to scroll: show such a link in a text beside the code.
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
    ///
    /// Page Up and Page Down on a control in a row turn the page of a [`RichList`](super::RichList) and leave the focus on the
    /// control, also where that is a widget of egui that the app draws over the rows by itself.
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
    Card {
        paint: CardPaint,
        rect: Rect,
    },
    Text {
        nth: u64,
        spec: &'p TextSpec,
        rect: Rect,
        room: f32,
        ground: Ground,
    },
    /// A code block with the size of its text, and the height of its bar if it is wider than its room.
    Code {
        nth: u64,
        spec: &'p TextSpec,
        rect: Rect,
        size: Vec2,
        bar: Option<f32>,
        ground: Ground,
    },
    Slot(PlanSlot),
    /// The end of what shows of a cut block.
    Cut {
        rect: Rect,
        ground: Ground,
    },
}

/// The card with a fill that something stands on, if any.
type Ground = Option<CardPaint>;

/// Goes through the blocks of a plan with their places on screen.
struct Walk<'w> {
    is_rtl: bool,
    cards: Option<&'w CardLooks<'w>>,
    /// The texts so far.
    texts: u64,
}

/// The room of some blocks: `rect` from which they are placed, what cuts them off, and what they stand on.
#[derive(Clone, Copy)]
struct Room {
    rect: Rect,
    clip: Rect,
    ground: Ground,
    depth: usize,
}

/// The texts in `blocks`, `depth` cards deep, as [`RowPlan::texts`] counts them.
fn count_texts(blocks: &[PlanBlock], depth: usize) -> u64 {
    let count = |block: &PlanBlock| match block {
        PlanBlock::Text(_) | PlanBlock::Code { .. } => 1,
        PlanBlock::Card { blocks, .. } | PlanBlock::Lead { blocks, .. } | PlanBlock::Clamp { blocks, .. } if depth < MAX_PLAN_DEPTH => {
            count_texts(blocks, depth + 1)
        }
        _ => 0,
    };
    blocks.iter().map(count).sum()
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
                    show(Piece::Text { nth, spec, rect, room: at.room, ground: room.ground }, room.clip);
                }
                PlanBlock::Code { text: spec, bar, .. } => {
                    let nth = self.texts;
                    self.texts += 1;
                    let Some(text) = at.children.first() else { continue };
                    let width = at.room.min(room.rect.width() - at.start).max(at.width);
                    let rect = self.place(room.rect, (at.start, at.top), (width, at.extent));
                    let size = Vec2::new(text.width, text.extent);
                    let bar = (text.width > at.room).then(|| bar.min(at.extent - text.extent).max(0.0));
                    show(Piece::Code { nth, spec, rect, size, bar, ground: room.ground }, room.clip);
                }
                PlanBlock::Fixed(part) => show(Piece::Slot(PlanSlot { part: part.part, rect: whole }), room.clip),
                PlanBlock::Media { part, .. } => show(Piece::Slot(PlanSlot { part: *part, rect: whole }), room.clip),
                PlanBlock::Flow { items, .. } => {
                    for (item, place) in items.iter().zip(&at.children) {
                        let rect = self.place(whole, (place.start, place.top), (place.width, place.extent));
                        show(Piece::Slot(PlanSlot { part: item.part, rect }), room.clip);
                    }
                }
                PlanBlock::Card { .. } | PlanBlock::Lead { .. } | PlanBlock::Clamp { .. } if room.depth >= MAX_PLAN_DEPTH => {}
                PlanBlock::Lead { part, blocks, .. } => {
                    let Some((lead, body)) = at.children.split_first() else { continue };
                    let inner = Room { rect: self.after(room.rect, at.start).with_min_y(whole.top()), depth: room.depth + 1, ..room };
                    let rect = self.place(inner.rect, (lead.start, lead.top), (lead.width, lead.extent));
                    show(Piece::Slot(PlanSlot { part: *part, rect }), room.clip);
                    self.walk(blocks, body, inner, show);
                }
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
                    let ground = if paint.is_filled() { Some(paint) } else { room.ground };
                    self.walk(blocks, &at.children, Room { rect: inner, clip: room.clip, ground, depth: room.depth + 1 }, show);
                }
                PlanBlock::Clamp { more, blocks, is_open, .. } => {
                    let mut inner = Room { rect: self.after(room.rect, at.start).with_min_y(whole.top()), depth: room.depth + 1, ..room };
                    if let Some(cut) = at.cut {
                        inner.clip = room.clip.intersect(Rect::everything_above(whole.top() + cut));
                    }
                    self.walk(blocks, &at.children, inner, show);
                    if let Some(cut) = at.cut {
                        if !is_open {
                            show(Piece::Cut { rect: inner.rect.with_max_y(whole.top() + cut), ground: room.ground }, room.clip);
                        }
                        let rect = self.place(whole, (0.0, cut), (at.width, more.extent));
                        show(Piece::Slot(PlanSlot { part: more.part, rect }), room.clip);
                    }
                }
                _ => {}
            }
        }
        // What lies past the cut of a clamp has no place, but its number.
        self.texts += count_texts(blocks.get(placed.len()..).unwrap_or_default(), room.depth);
    }

    /// `room` without its first `start` points.
    fn after(&self, mut room: Rect, start: f32) -> Rect {
        if self.is_rtl {
            room.max.x -= start
        } else {
            room.min.x += start
        }
        room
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
    let room = Room { rect, clip: Rect::EVERYTHING, ground: None, depth: 0 };
    walk.walk(&plan.blocks, &placed.blocks, room, &mut |piece, clip| {
        let at = match &piece {
            Piece::Card { rect, .. } | Piece::Text { rect, .. } | Piece::Code { rect, .. } | Piece::Cut { rect, .. } => rect,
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
            hover: cx.color(colors.state.hover),
            located: cx.color(colors.state.r#match),
            located_bar: cx.color(colors.data.yellow),
            corners: UiTokens::corner(cx.tokens.shape.radius.surface),
            fade: cx.scroll_style().fade.length,
        }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    /// The washes of a backdrop can reach beyond the row.
    fn paint_outset(tokens: &UiTokens) -> f32 {
        tokens.space.gap.row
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
        self.marked.clear();
        self.paragraphs.clear();
        let (rect, view) = (cx.content_rect, cx.clip);
        let placed = self.placed_at(cx.ui, rect.width());
        self.placed = Some(Arc::clone(&placed));
        self.said.clear();
        let is_whole = texts_of(&self.plan.blocks, &placed.blocks, f32::INFINITY, 0, &mut self.said);
        let selects = self.selects();
        let (spans, tips, links) = (self.spans.as_ref(), self.tips.as_ref(), &mut self.links);
        let mut texts = Vec::new();
        let paragraphs = &mut self.paragraphs;
        pieces((&self.plan, &placed), (rect, view), cx.flow.is_rtl(), self.cards.as_ref(), &mut |piece, clip| match piece {
            Piece::Text { nth, spec, rect, room, .. } => {
                if !is_whole {
                    paragraphs.push((nth, rect.intersect(clip), false));
                }
                texts.push((nth, Cow::Borrowed(spec), rect, room, clip));
            }
            Piece::Code { nth, spec, rect, size, bar, .. } => {
                let has_lines = || bar.is_none() && spec.spans.iter().any(|span| span.text.contains('\n'));
                if !is_whole || has_lines() {
                    paragraphs.push((nth, rect.intersect(clip), true));
                }
                // One that scrolls is a component of its own.
                if bar.is_none() {
                    texts.push((nth, spec.unwrapped(), rect, size.x, clip));
                }
            }
            _ => {}
        });
        for (nth, spec, rect, room, clip) in &texts {
            let (nth, rect, room, clip) = (*nth, *rect, *room, *clip);
            let marks = marks_of(&self.marks, nth);
            let text = PlanText::new(spec, |paint| span_look(spans, paint)).marks(marks.iter().map(|mark| (mark.range.clone(), mark.kind)));
            if selects {
                cx.selectable_plan_text(TEXT.at(nth), &text);
            }
            if !marks.is_empty() {
                let named = code_marks(&marks, spec, nth);
                let places = cx.plan_text_marks(&text, rect, room).into_iter().map(|(at, place)| (at, place.intersect(clip)));
                let places: Vec<_> = places.filter(|(_, place)| place.is_positive()).collect();
                for (at, mark) in named.into_iter().enumerate() {
                    let whole = places.iter().filter(|(of, _)| *of == at).map(|(_, place)| *place).reduce(Rect::union);
                    self.marked.extend(whole.map(|whole| (mark, whole)));
                }
            }
            let tip_of = |paint: u32| tips.and_then(|tips| tips(paint));
            let is_part = |paint: u32| span_look(spans, paint).link || tip_of(paint).is_some();
            if !spec.spans.iter().any(|span| is_part(span.paint)) {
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
                let is_part = spec.spans.get(at).is_some_and(|span| is_part(span.paint));
                let place = piece.intersect(clip);
                let Some(start) = start_of(at).filter(|_| is_part && place.is_positive()) else { continue };
                match places.last_mut() {
                    // The words of a link on one line are one part, with the spaces between them.
                    Some((of, whole)) if *of == start && is_beside(whole, &place) => *whole = whole.union(place),
                    _ => places.push((start, place)),
                }
            }
            let mut last = None;
            for (count, (start, place)) in (0_u64..).zip(places) {
                let part = LINK.at((nth << 24) | count);
                let of = spec.spans.get(start..).unwrap_or_default();
                let paint = of.first().map_or(0, |span| span.paint);
                let (is_link, tip) = (span_look(spans, paint).link, tip_of(paint));
                let mut builder = cx.part(part, place).cursor(if is_link { CursorIcon::PointingHand } else { CursorIcon::Help });
                if let Some(tip) = &tip {
                    builder = builder.tooltip(tip.clone());
                }
                let first = links.last().filter(|_| last == Some(start)).map_or(part, |link| link.first);
                if first == part {
                    builder.sense(Sense::CLICK | Sense::FOCUS).focusable();
                } else {
                    builder.sense(Sense::CLICK).keyboard_via(LINK);
                }
                let name = of.iter().take_while(|span| span.paint == paint).map(|span| span.text.as_str()).collect();
                links.push(LinkPart { part, first, paint, tip, is_link, name, text: nth, rect: place });
                last = Some(start);
            }
        }
        if !self.links.is_empty() {
            cx.roving(Roving::new(NavShape::Flat));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let parts = [cx.resolved.label, self.said.as_str()];
        access.name(Name::Text(parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n")));
        if let Some(backdrop) = self.backdrop.as_ref().filter(|backdrop| !backdrop.says.is_empty()) {
            access.description(backdrop.says.clone());
        }
        for link in self.links.iter().filter(|link| link.part == link.first) {
            let node = access.node(link.part, if link.is_link { Role::LINK } else { Role::TERM });
            node.name = Name::Text(link.name.clone());
            node.description.clone_from(&link.tip);
        }
        if !self.marked.is_empty() {
            let words = cx.words::<ListWords>();
            for (mark, rect) in &self.marked {
                name_mark(access, mark, *rect, &words);
            }
        }
        if !self.paragraphs.is_empty() {
            let texts = self.plan.texts();
            for (nth, rect, is_code) in &self.paragraphs {
                let text = usize::try_from(*nth).ok().and_then(|nth| texts.get(nth)).map(|spec| written(spec)).unwrap_or_default();
                let node = access.node(PARAGRAPH.at(*nth), Role::PARAGRAPH);
                node.bounds(*rect);
                node.name = if *is_code { Name::Lines(text) } else { Name::Text(text) };
            }
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // An animation starts from where the value was: the row was not there.
        if self.appears && !std::mem::replace(&mut cx.memory::<Appeared>().0, true) {
            cx.jump(APPEARS, 0.0_f32);
        }
        let eased = self.backdrop.as_ref().filter(|backdrop| backdrop.is_eased);
        let had = cx.memory_at::<HadBackdrop>(BACKDROP);
        match (eased, &self.backdrop) {
            (Some(eased), _) if had.0.as_ref() != Some(eased) => had.0 = Some(eased.clone()),
            (None, Some(_)) if had.0.is_some() => had.0 = None,
            (None, None) => self.leaving = had.0.clone(),
            _ => {}
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.content_rect;
        let view = ui.draw().clip_rect();
        // `parts` has laid it out.
        let Some(placed) = self.placed.clone() else { return };
        let plan = Arc::clone(&self.plan);
        let mut shown = Vec::new();
        pieces((&plan, &placed), (rect, view), cx.flow.is_rtl(), self.cards.as_ref(), &mut |piece, clip| shown.push((piece, clip)));
        let ground = self.paint_backdrop(ui, cx);
        let share = if self.appears { cx.anim(APPEARS, 1.0_f32, spec::OPEN_FADE) } else { 1.0 };
        ui.faded(share, |ui| {
            for (piece, clip) in shown {
                self.paint_piece(ui, cx, (piece, clip), ground);
            }
        });
    }

    fn finish(self, cx: Cx<'_, Self>) -> PlanRowOutput {
        let mods = cx.activation().map_or(Mods::NONE, |activation| activation.mods);
        let event = self.links.iter().find_map(|link| {
            let in_text = || cx.selection_click(TEXT.at(link.text)).filter(|click| link.rect.contains(click.pos)).map(|click| click.mods);
            let mods = cx.part_activated(link.part).map(|_| mods).or_else(in_text)?;
            let paint = link.paint;
            Some(if link.is_link { PlanRowEvent::Link { paint, mods } } else { PlanRowEvent::Term { paint, mods } })
        });
        PlanRowOutput { response: cx.response.clone(), event }
    }
}

/// The name of the animation of a row that appears.
const APPEARS: &str = "appears";

/// Whether a row that appears was shown before.
#[derive(Clone, Copy, Debug, Default)]
struct Appeared(bool);

/// The name of the animation of an eased backdrop.
const BACKDROP: &str = "backdrop";

/// The eased backdrop that the row had last.
#[derive(Clone, Debug, Default)]
struct HadBackdrop(Option<RowBackdrop>);

impl PlanRow<'_> {
    /// Whether a press on a text is one for the text.
    fn selects(&self) -> bool {
        self.selectable && !self.press_selects_row
    }

    /// Paints what is behind the row, and gives the fill that its blocks stand on.
    fn paint_backdrop(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>) -> StyleColor {
        let over = |under: StyleColor, fill: StyleColor| StyleColor(under.egui().blend(fill.egui()));
        let mut ground = over(ui.ground(), cx.resolve(&cx.style.surface.fill));
        // One kind of motion that is off where less of it is wanted.
        let eased = cx.anim(BACKDROP, if self.backdrop.is_some() { 1.0_f32 } else { 0.0 }, spec::OPEN_RISE);
        let Some(backdrop) = self.backdrop.as_ref().or(self.leaving.as_ref().filter(|_| eased > 0.0)) else { return ground };
        let share = if backdrop.is_eased { eased } else { 1.0 };
        let row = Flow::new(cx.rect, cx.flow.is_rtl());
        let rect = row.inset(backdrop.inset).expand(at_least_0(backdrop.outset));
        let corners = if backdrop.is_rounded { cx.style.corners } else { CornerRadius::ZERO };
        let tinted = |tint: RowTint, of_tone: fn(Tone, &Tokens) -> Rgba, located: StyleColor, strength: f32| {
            let full = match tint {
                RowTint::Tone(tone) => ui.with_style(cx.resolved.variant, |scope| scope.color(of_tone(tone, scope.tokens))),
                RowTint::Hover => cx.style.hover,
                RowTint::Located => located,
            };
            StyleColor(full.egui().gamma_multiply(share * at_least_0(strength).min(1.0)))
        };
        // That a row is selected has to stay visible.
        for (tint, strength) in backdrop.washes.iter().filter(|_| cx.resolved.selected != Some(true)) {
            let fill = tinted(*tint, Tone::soft_fill, cx.style.located, *strength);
            ui.draw().fill(&PaintShape::Rect(rect, corners), fill);
            ground = over(ground, fill);
        }
        if let Some(bar) = backdrop.edge {
            // Between the round corners.
            let between = || rect.shrink2(Vec2::new(0.0, f32::from(corners.nw.max(corners.sw)).min(rect.height() / 2.0)));
            let side = bar.inset.map_or_else(between, |inset| row.inset(inset));
            let line = start_line(side, cx.style.quote_width, cx.flow.is_rtl());
            let ends = if bar.is_rounded { UiTokens::corner(line.width() / 2.0) } else { CornerRadius::ZERO };
            if line.is_positive() {
                ui.draw().fill(&PaintShape::Rect(line, ends), tinted(bar.tint, Tone::ink, cx.style.located_bar, bar.strength));
            }
        }
        ground
    }

    fn paint_piece(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, (piece, clip): (Piece<'_>, Rect), row: StyleColor) {
        let selects = self.selects();
        let (spans, own) = (self.spans.as_ref(), &self.marks);
        let ink = cx.resolve(&cx.style.ink);
        let look = |spec, nth, ground: Ground, ui: &PaintUi<'_>| {
            let link = match ground {
                Some(CardPaint { tone: Some(tone), .. }) => ui.with_style(cx.resolved.variant, |scope| scope.color(tone.on_soft(scope.tokens))),
                Some(CardPaint { kind: CardKind::Accent, .. }) => cx.resolve(&cx.style.accent_link),
                _ => cx.resolve(&cx.style.link),
            };
            let marks = marks_of(own, nth).into_iter().map(|mark| (mark.range.clone(), mark.kind));
            PlanText::new(spec, |paint| span_look(spans, paint)).color(ink).link_color(link.egui()).marks(marks)
        };
        let show = |ui: &mut PaintUi<'_>, nth: u64, rect: Rect, room: f32, text: &PlanText<'_>| {
            ui.clipped(clip, |ui| {
                if selects {
                    ui.selectable_plan_text(TEXT.at(nth), rect, room, text);
                } else {
                    ui.draw().plan_text(rect, room, text);
                }
            });
        };
        match piece {
            Piece::Card { paint, rect } => {
                let variant = cx.resolved.variant;
                ui.with_style(variant, |scope| ui.draw().clipped(clip, |draw| paint_card(draw, scope, cx.style, &paint, rect, cx.flow.is_rtl())));
            }
            Piece::Text { nth, spec, rect, room, ground } => {
                let text = look(spec, nth, ground, ui);
                show(ui, nth, rect, room, &text);
            }
            Piece::Code { nth, spec, rect, size, bar, ground } => {
                let spec = spec.unwrapped();
                let text = look(&spec, nth, ground, ui);
                let Some(bar) = bar else { return show(ui, nth, rect, size.x, &text) };
                let (mut name, marks) = (String::new(), code_marks(&marks_of(own, nth), &spec, nth));
                say(&spec, &mut name);
                let view = CodeView::new(text, size, bar).reads_rtl(cx.flow.is_rtl() && !spec.ltr).selects(selects).marked(marks);
                ui.clipped(clip, |ui| ui.child(CODE.at(nth), rect, view.label(name)));
            }
            Piece::Cut { rect, ground } => {
                if self.fades_cuts {
                    let fill = ground.map_or(row, |card| ui.with_style(cx.resolved.variant, |scope| card_fill(scope, cx.style, &card)));
                    ui.draw().clipped(clip, |draw| draw.fade_out_below(rect, cx.style.fade.min(rect.height() / 2.0), fill));
                }
            }
            Piece::Slot(slot) => {
                if let Some(show) = self.slots.as_mut() {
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

/// The marks of the text number `nth`.
fn marks_of(marks: &[PlanMark], nth: u64) -> Vec<&PlanMark> {
    marks.iter().filter(|mark| u64::try_from(mark.text) == Ok(nth)).collect()
}

/// What `marks` of the text `spec`, number `nth`, are to assistive technology.
fn code_marks(marks: &[&PlanMark], spec: &TextSpec, nth: u64) -> Vec<CodeMark> {
    if marks.is_empty() {
        return Vec::new();
    }
    let written = written(spec);
    let text = |mark: &PlanMark| written.get(mark.range.start..mark.range.end.min(written.len())).unwrap_or_default().to_owned();
    (0_u64..).zip(marks).map(|(at, mark)| CodeMark { part: MARK.at((nth << 24) | at), kind: mark.kind, text: text(mark) }).collect()
}

/// The whole of `spec` as it is written.
fn written(spec: &TextSpec) -> String {
    spec.spans.iter().map(|span| span.text.as_str()).collect()
}

/// Adds the texts of `blocks` above `cut` to `said`, each on a line, until it is as long as the name of a row can be. Returns
/// whether all of them are in it.
fn texts_of(blocks: &[PlanBlock], placed: &[BlockExtent], cut: f32, depth: usize, said: &mut String) -> bool {
    let inside = |blocks: &[PlanBlock], placed: &[BlockExtent], cut, said: &mut String| {
        depth >= MAX_PLAN_DEPTH || texts_of(blocks, placed, cut, depth + 1, said)
    };
    blocks.iter().zip(placed).filter(|(_, at)| at.top < cut).all(|(block, at)| match block {
        PlanBlock::Text(spec) | PlanBlock::Code { text: spec, .. } => say(spec, said),
        PlanBlock::Card { blocks, .. } => inside(blocks, &at.children, cut - at.top, said),
        PlanBlock::Lead { blocks, .. } => inside(blocks, at.children.get(1..).unwrap_or_default(), cut - at.top, said),
        PlanBlock::Clamp { blocks, .. } => inside(blocks, &at.children, (cut - at.top).min(at.cut.unwrap_or(f32::INFINITY)), said),
        _ => true,
    })
}

/// Adds `spec` to `said` on a line of its own, cut after a word where `said` would be longer than a name can be. Returns
/// whether all of it is there.
fn say(spec: &TextSpec, said: &mut String) -> bool {
    if !said.is_empty() {
        said.push('\n');
    }
    let mut free = NAME_LENGTH.saturating_sub(said.chars().count());
    let start = said.len();
    for span in &spec.spans {
        if let Some((end, _)) = span.text.char_indices().nth(free) {
            said.push_str(&span.text[..end]);
            let words = said[start..].trim_end_matches(|c: char| !c.is_whitespace()).trim_end().len();
            // A script without spaces is cut between two characters.
            if words > 0 {
                said.truncate(start + words);
            }
            said.push('\u{2026}');
            return false;
        }
        free -= span.text.chars().count();
        said.push_str(&span.text);
    }
    true
}

/// `value`, or 0 if it is less or no number.
fn at_least_0(value: f32) -> f32 {
    if value.is_finite() { value.max(0.0) } else { 0.0 }
}

/// A line `width` wide along the reading start of `rect`.
fn start_line(rect: Rect, width: f32, is_rtl: bool) -> Rect {
    let width = width.clamp(0.0, rect.width().max(0.0));
    if is_rtl { rect.with_min_x(rect.right() - width) } else { rect.with_max_x(rect.left() + width) }
}

/// The fill of a card that has one.
fn card_fill(scope: &StyleCx<'_>, style: &PlanRowStyle, card: &CardPaint) -> StyleColor {
    match (card.tone, card.kind) {
        (Some(tone), _) => scope.color(tone.soft_fill(scope.tokens)),
        (None, CardKind::Accent) => style.accent,
        (None, CardKind::Sunken) => StyleColor(scope.surface(SurfaceKind::Sunken).fill),
        (None, _) => StyleColor(scope.surface(SurfaceKind::Raised).fill),
    }
}

fn paint_card(draw: &Draw<'_>, scope: &StyleCx<'_>, style: &PlanRowStyle, card: &CardPaint, rect: Rect, is_rtl: bool) {
    let shape = PaintShape::Rect(rect, style.corners);
    let outline = |tone: Tone| {
        let color = scope.color(tone.border(scope.tokens));
        draw.stroke_placed(&shape, StrokePlace::Inside, card.outline.unwrap_or(StrokeWidth::Thin), color);
    };
    let surface = |kind: SurfaceKind| {
        let look = scope.surface(kind);
        match (look.edge, card.outline) {
            (SurfaceEdge::Border(stroke), Some(width)) => {
                draw.surface_styled(rect, &SurfaceStyle { edge: SurfaceEdge::None, ..look });
                let shape = PaintShape::Rect(rect, look.radius);
                draw.stroke_placed(&shape, StrokePlace::Inside, width, StyleColor(stroke.color));
            }
            _ => draw.surface(rect, kind, Corners::All),
        }
    };
    match (card.kind, card.tone) {
        (CardKind::Plain, _) => {}
        (CardKind::Raised, None) if !card.is_bare => surface(SurfaceKind::Raised),
        (CardKind::Sunken, None) if !card.is_bare => surface(SurfaceKind::Sunken),
        (CardKind::Outline, None) => surface(SurfaceKind::Frame),
        (CardKind::Outline, Some(tone)) => outline(tone),
        (CardKind::Raised | CardKind::Sunken | CardKind::Accent, tone) => {
            draw.fill(&shape, card_fill(scope, style, card));
            if let Some(tone) = tone.filter(|_| !card.is_bare) {
                outline(tone);
            }
        }
        (CardKind::Quote, tone) => {
            let color = tone.map_or(style.quote, |tone| scope.color(tone.ink(scope.tokens)));
            draw.fill(&PaintShape::Rect(start_line(rect, style.quote_width, is_rtl), CornerRadius::ZERO), color);
        }
    }
}

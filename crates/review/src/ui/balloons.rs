//! `CommentBalloons`: comment and revision cards in the margin of the page view, with leaders to
//! their anchors.

use craft_behavior::{Input, Metrics, Proposal};
use craft_pages::ui::PlacedPage;
use craft_theme::Opacity;
use craft_ui::contract::{
    Common, Component, Cx, ItemOutput, Outcome, PaintUi, Pattern, Props as _, Role, SetPosition, Show as _, clicked, measure_item, show_item,
};
use craft_ui::primitives::{PaintShape, StrokeColor, StrokeWidth};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{ComponentStyle, DataColor, StyleColor, StyleCx};
use egui::{Color32, Pos2, Rect, Response, Ui, vec2};
use kurbo::Point;

use super::comments::{CardActions, CardEvent, CommentEdit, CommentRow, CommentsPanelState, CommentsWords, apply};
use crate::comments::{CommentThread, ThreadId};
use crate::revisions::Revision;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The most detail lines of a revision a card shows.
const DETAIL_LINES: usize = 8;

/// The most rows of a message a comment card shows, so a long body never pushes the next card out of view.
const BODY_ROWS: usize = 10;

craft_ui::words! {
    /// The words of the comment balloons.
    pub struct BalloonWords {
        add: "balloons.addComment" = "Add a comment";
    }
}

/// One card of the balloons: a comment thread or a revision, on a page at an anchor.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum BalloonItem<'a> {
    /// A comment thread.
    #[non_exhaustive]
    Thread {
        /// The thread.
        thread: &'a CommentThread,
        /// The page it is on.
        page: usize,
        /// The point it is anchored at, in the page's own points (the page's origin top left, y down).
        anchor: Pos2,
    },
    /// A tracked change.
    #[non_exhaustive]
    Revision {
        /// The change.
        revision: &'a Revision,
        /// The page it is on.
        page: usize,
        /// The point it is anchored at, in the page's own points (the page's origin top left, y down).
        anchor: Pos2,
        /// Optional author colour for the card's stripe, border and leader.
        color: Option<[u8; 3]>,
    },
}

impl<'a> BalloonItem<'a> {
    /// A comment `thread` on `page`, anchored at `anchor`.
    pub const fn thread(thread: &'a CommentThread, page: usize, anchor: Pos2) -> Self {
        BalloonItem::Thread { thread, page, anchor }
    }

    /// A tracked change `revision` on `page`, anchored at `anchor`.
    pub const fn revision(revision: &'a Revision, page: usize, anchor: Pos2) -> Self {
        BalloonItem::Revision { revision, page, anchor, color: None }
    }

    /// A tracked change `revision` on `page`, anchored at `anchor`, in `color`.
    pub const fn revision_colored(revision: &'a Revision, page: usize, anchor: Pos2, color: [u8; 3]) -> Self {
        BalloonItem::Revision { revision, page, anchor, color: Some(color) }
    }
}

impl BalloonItem<'_> {
    fn page(&self) -> usize {
        match *self {
            BalloonItem::Thread { page, .. } | BalloonItem::Revision { page, .. } => page,
        }
    }

    fn anchor(&self) -> Pos2 {
        match *self {
            BalloonItem::Thread { anchor, .. } | BalloonItem::Revision { anchor, .. } => anchor,
        }
    }
}

/// Where the balloons sit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum BalloonPlace {
    /// In a column beside the pages.
    #[default]
    Column,
    /// Floating over the pages.
    Floating,
}

/// Layout and leaders of comment and revision cards. Each card is the panel's own comment row, fed
/// as the panel feeds it; the events the cards report go through the panel's `apply`, so the panel
/// and the balloons share one draft model and one event mapping.
///
/// - Cards are sorted by page, then by anchor height, then by anchor x, and stacked down each page: a
///   card's top is its anchor's, or the bottom of the card before it plus a gap when that is lower.
///   A card that would lie over a card of an earlier page in the same column goes below it, so cards that run past
///   a page's foot push the next page's cards down instead of lying over them; a card with free room at its anchor
///   keeps its place, even beside pages set side by side.
/// - A comment card's message is cut to ten rows, so a long body never pushes the next card out of view.
/// - The selected card shows Reply, Resolve or Reopen, and Delete; a click on a card selects it. With
///   [`reply_to_resolved(false)`](Self::reply_to_resolved), a resolved card shows no Reply, reply field or Post,
///   only Reopen and Delete. A card selected
///   again keeps its own edit draft (one the app could not write back), and an edit takes the keyboard in the pass
///   it opens, so one click on a balloon whose edit the app opens is enough to type.
/// - A dashed leader runs on the page to the page's edge, a solid one on to the card.
#[must_use = "show the balloons with `show`"]
#[derive(Pattern)]
pub struct CommentBalloons<'a> {
    label: Label,
    pages: &'a [PlacedPage],
    items: &'a [BalloonItem<'a>],
    state: &'a mut CommentsPanelState,
    place: BalloonPlace,
    width: Option<f32>,
    now: Option<i64>,
    highlighted: Option<ThreadId>,
    read_only: bool,
    reply_to_resolved: bool,
}

impl<'a> CommentBalloons<'a> {
    /// Balloons named `label` for `items` on `pages`, with the card state in `state`.
    pub fn new(label: impl Into<Label>, pages: &'a [PlacedPage], items: &'a [BalloonItem<'a>], state: &'a mut CommentsPanelState) -> Self {
        CommentBalloons {
            label: label.into(),
            pages,
            items,
            state,
            place: BalloonPlace::Column,
            width: None,
            now: None,
            highlighted: None,
            read_only: false,
            reply_to_resolved: true,
        }
    }

    /// Highlights `thread`'s card and leader visually (for example when the document caret sits on its paragraph)
    /// without making it the active editing lead.
    pub fn highlighted(mut self, thread: Option<ThreadId>) -> Self {
        self.highlighted = thread;
        self
    }

    /// Whether the comments are read only (off by default): every card shows as a locked thread's does, its text
    /// taking no typing, as the comments panel's rows do while comments cannot change.
    pub fn read_only(mut self, on: bool) -> Self {
        self.read_only = on;
        self
    }

    /// Whether resolved threads still offer reply controls (on by default). Reopen, editing and deletion stay available.
    pub fn reply_to_resolved(mut self, on: bool) -> Self {
        self.reply_to_resolved = on;
        self
    }

    /// Where the balloons sit.
    pub fn place(mut self, place: BalloonPlace) -> Self {
        self.place = place;
        self
    }

    /// The width of a card, in points; the dock column's width by default.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The time the cards' ages count from.
    pub fn now(mut self, now: Option<i64>) -> Self {
        self.now = now;
        self
    }

    /// Shows the balloons in the remaining room of `ui`.
    ///
    /// Every card is measured and placed first, so the leaders can be shown beneath the cards; the cards' events
    /// are applied once all are shown.
    pub fn show(self, ui: &mut Ui) -> CommentBalloonsOutput {
        let room = ui.available_rect_before_wrap();
        self.show_at(ui, room)
    }

    /// Shows the balloons within `room` (for callers that already consumed `ui`'s flow, such as after `PageView`).
    pub fn show_at(self, ui: &mut Ui, room: Rect) -> CommentBalloonsOutput {
        let CommentBalloons { label, pages, items, state, place, width, now, highlighted, read_only, reply_to_resolved } = self;
        let env = Env::of(ui);
        let words = env.words::<CommentsWords>();
        let rtl = env.direction.is_rtl();
        let gap = env.tokens.space.gap.row;
        let inset = env.tokens.space.pad.regular;
        let width = width.unwrap_or(env.tokens.size.dock.column);
        let now = now.unwrap_or(0);

        // The stacking is right only over items in this order, whatever order the caller listed them in.
        let mut order: Vec<(usize, &PlacedPage)> = items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| pages.iter().find(|page| page.page == item.page()).map(|page| (index, page)))
            .collect();
        order.sort_by(|&(a, _), &(b, _)| {
            let (a, b) = (items[a], items[b]);
            a.page().cmp(&b.page()).then(a.anchor().y.total_cmp(&b.anchor().y)).then(a.anchor().x.total_cmp(&b.anchor().x))
        });

        let column = if rtl {
            pages.iter().map(|page| page.rect.left()).fold(f32::INFINITY, f32::min) - inset - width
        } else {
            pages.iter().map(|page| page.rect.right()).fold(f32::NEG_INFINITY, f32::max) + inset
        };
        // A card always lies whole inside the room: without room beside the pages it floats over their edge, so
        // its text is never cut off by the room's clip.
        let x_of = |page: &PlacedPage| {
            let preferred = match place {
                BalloonPlace::Column => column,
                BalloonPlace::Floating if rtl => page.rect.left() - inset - width,
                BalloonPlace::Floating => page.rect.right() + inset,
            };
            preferred.min(room.right() - width).max(room.left())
        };

        let count = order.len();
        // design: allow[contract/memory](the balloons are a function, not a component: the label salts the ids of its cards so two balloon columns never meet, and no contract call scopes ids by hand)
        let shown = ui.push_id(label.as_str(), |ui| {
            // The cards placed so far, and the page and bottom of the last one.
            let mut placed: Vec<Rect> = Vec::new();
            let mut stacked: Option<(usize, f32)> = None;
            let mut rows = Vec::with_capacity(count);
            let mut leaders = Vec::with_capacity(count);
            for (at, &(index, page)) in order.iter().enumerate() {
                let item = items[index];
                let anchor = page.to_screen(Point::new(f64::from(item.anchor().x), f64::from(item.anchor().y)));
                let x = x_of(page);
                // A card goes below the card before it on its page, and then down to the first place at or below
                // that where no card placed before, from its page or an earlier one, lies in its way: cards that
                // run past a page's foot push the next page's cards down rather than lie over them, while a card
                // beside a page whose cards are elsewhere keeps its anchor.
                let mut top = match stacked {
                    Some((placed_page, bottom)) if placed_page == page.page => anchor.y.max(bottom + gap),
                    _ => anchor.y,
                };
                let (row, thread) = card(item, &words, &*state, now, highlighted, read_only, reply_to_resolved);
                let mut row = row.with_changes(ui);
                let height = measure_item(ui, &mut row, SetPosition::new(at).of(count), Proposal::Width(width)).y;
                while let Some(bottom) = placed
                    .iter()
                    .filter(|other| other.left() < x + width && x < other.right() && other.top() < top + height + gap && top < other.bottom() + gap)
                    .map(|other| other.bottom() + gap)
                    .reduce(f32::max)
                {
                    top = bottom;
                }
                let rect = Rect::from_min_size(Pos2::new(x, top), vec2(width, height));
                stacked = Some((page.page, rect.bottom()));
                placed.push(rect);
                // A card over the page's edge has no solid stretch: the dashed one runs to the card.
                let (edge, attach) =
                    if rtl { (page.rect.left().max(rect.right()), rect.right()) } else { (page.rect.right().min(rect.left()), rect.left()) };
                let (color, selected) = match item {
                    BalloonItem::Thread { thread, .. } => (thread.color, state.selected.lead == Some(thread.id) || highlighted == Some(thread.id)),
                    BalloonItem::Revision { color, .. } => (color, false),
                };
                let attach_y = if anchor.y < rect.top() { (rect.top() + gap).min(rect.bottom()) } else { anchor.y.min(rect.bottom()) };
                leaders.push(Leader { anchor, edge: Pos2::new(edge, anchor.y), card: Pos2::new(attach, attach_y), color, selected });
                rows.push((row, thread, rect));
            }
            // The leaders go first so the cards, shown after, sit above them for hits.
            let response = Leaders::new(leaders).show_at(ui, room);
            let mut events = Vec::new();
            let mut pressed = Vec::new();
            let mut cards = Vec::new();
            let mut replies = Vec::new();
            for (at, (row, thread, rect)) in rows.into_iter().enumerate() {
                let mut out = show_item(ui, rect, row, SetPosition::new(at).of(count));
                let answers = std::mem::take(&mut out.replies);
                let (placed, hit) = (Outcome::response(&out).rect, clicked(Outcome::response(&out)));
                events.extend(ItemOutput::<Vec<CardEvent>>::into_event(out).unwrap_or_default());
                if let Some(thread) = thread {
                    if hit {
                        pressed.push(thread);
                    }
                    cards.push((thread.id, placed));
                    replies.extend(answers.into_iter().map(|(index, rect)| (thread.id, index, rect)));
                }
            }
            (response, events, pressed, cards, replies)
        });
        let (response, card_events, pressed, cards, replies) = shown.inner;
        let mut edits = Vec::new();
        for event in card_events {
            apply(event, state, &mut edits);
        }
        for thread in pressed {
            if state.selected.lead != Some(thread.id) {
                state.reveal(thread.id);
                edits.push(CommentEdit::Select(vec![thread.id]));
            }
        }
        CommentBalloonsOutput { response, edits, cards, replies }
    }
}

/// The card of `item` and, for a comment, its thread. A comment's card is the panel's row with the balloon buttons,
/// editable unless the balloons are `read_only` or its thread is locked; a revision's is the row's note form.
///
/// The thread keeps its own lifetime, apart from the borrow of `state` the row holds, so the caller can change `state`
/// once the row is shown.
fn card<'r, 't: 'r>(
    item: BalloonItem<'t>,
    words: &CommentsWords,
    state: &'r CommentsPanelState,
    now: i64,
    highlighted: Option<ThreadId>,
    read_only: bool,
    reply_to_resolved: bool,
) -> (CommentRow<'r>, Option<&'t CommentThread>) {
    match item {
        BalloonItem::Thread { thread, .. } => {
            let name =
                thread.messages.first().map_or_else(String::new, |first| words.card_name.fill(&[("author", &first.author), ("text", &first.text)]));
            let lead = state.selected.lead == Some(thread.id);
            let selected = lead || highlighted == Some(thread.id);
            let editing = state.editing.as_ref().filter(|(id, ..)| *id == thread.id).map(|(_, index, text)| (*index, text.as_str()));
            let row = CommentRow::card(thread, name)
                .actions(CardActions::Buttons)
                .checkmark(false)
                .body_rows(BODY_ROWS)
                .state(selected, !read_only && !thread.locked, now)
                .can_reply(reply_to_resolved || !thread.resolved)
                .lead(lead)
                .drafts(editing, if lead { state.reply.as_str() } else { "" });
            (row, Some(thread))
        }
        BalloonItem::Revision { revision, color, .. } => {
            let details = revision.details.iter().take(DETAIL_LINES).cloned().collect();
            let mut row = CommentRow::revision(revision.heading.clone(), details).actions(CardActions::Buttons);
            if let Some(color) = color {
                row = row.note_color(color);
            }
            (row, None)
        }
    }
}

/// What the balloons report for a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct CommentBalloonsOutput {
    /// The balloons' response.
    pub response: Response,
    /// What the user asked of the comments, as the panel reports it.
    pub edits: Vec<CommentEdit>,
    /// Each thread's card and the rect it took this pass.
    pub cards: Vec<(ThreadId, Rect)>,
    /// Each reply shown: its thread, its message index and the rect it took this pass, from its author line to the
    /// bottom of its text. A point of a card in none of them belongs to the thread's first message or the buttons.
    pub replies: Vec<(ThreadId, usize, Rect)>,
}

impl Outcome for CommentBalloonsOutput {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// One leader: from the anchor on the page to the page's edge (dashed), then on to the card (solid).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Leader {
    anchor: Pos2,
    edge: Pos2,
    card: Pos2,
    color: Option<[u8; 3]>,
    selected: bool,
}

/// The style of the leaders: fallback accent colour when an item carries no author colour.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LeadersStyle {
    #[style(metrics)]
    #[style(closed = "the leaders run from each anchor to its card, whatever the style says")]
    metrics: Metrics,
    /// The leader of an item without an author's colour: `accent.indicator`.
    pub accent: StyleColor,
}

/// The leaders of the balloons, painted over the room the balloons fill.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(sample = Leaders::sample)]
struct Leaders {
    #[common]
    common: Common,
    lines: Vec<Leader>,
}

impl Leaders {
    fn new(lines: Vec<Leader>) -> Self {
        Leaders { common: Common::new(), lines }
    }

    /// Two leaders, for the suite.
    fn sample() -> Self {
        let line = |y: f32, selected: bool| Leader {
            anchor: Pos2::new(10.0, y),
            edge: Pos2::new(60.0, y),
            card: Pos2::new(80.0, y + 10.0),
            color: None,
            selected,
        };
        Leaders::new(vec![line(20.0, true), line(60.0, false)])
    }
}

impl Component for Leaders {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    const SHOWS_LABEL: bool = false;
    type Style = LeadersStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: LeadersStyleKey) -> LeadersStyle {
        LeadersStyle { metrics: Metrics::new(), accent: cx.color(cx.tokens.color.accent.indicator) }
    }

    /// The leaders are paint only: the cards and the anchors take the pointer and the keys.
    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let draw = ui.draw();
        for leader in &self.lines {
            let width = if leader.selected { StrokeWidth::Medium } else { StrokeWidth::Thin };
            let color: StrokeColor = match leader.color {
                Some([r, g, b]) => DataColor::new(Color32::from_rgb(r, g, b)).into(),
                None => cx.style.accent.into(),
            };
            let share = if leader.selected { 1.0 } else { Opacity::SECONDARY };
            draw.faded(share, |draw| {
                draw.dashed(&[leader.anchor, leader.edge], draw.dashes(), width, color);
                if leader.edge != leader.card {
                    draw.stroke(&PaintShape::Path(vec![leader.edge, leader.card]), width, color);
                }
            });
        }
    }

    fn access(&self, access: &mut craft_ui::contract::Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

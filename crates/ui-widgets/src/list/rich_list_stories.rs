//! Stories of `RichList` and `PlanRow`.

use super::{CardKind, CardPaint, PlanRow, PlanSlot, RichList, RichListState, RichRows};
use crate::buttons::Button;
use crate::contract::{PaintUi, Props as _, SelectMode};
use crate::display::Badge;
use crate::primitives::{HAlign, SpanPaint};
use crate::testing::{Drive, StoryData, StoryOutput, show_as_only_item, story};
use craft_behavior::{ContentHash, DisplayOrder, FixedPart, FlowItem, Insets, PartKey, PlanBlock, RowPlan, Selection, TextSpan, TextSpec, TextWrap};
use craft_theme::{TypeRole, Variant};
use egui::{Ui, Vec2};
use std::sync::Arc;

const LINK: u32 = 1;
const FOUND: u32 = 2;
const MUTED: u32 = 3;

const OWN: u32 = 0;
const CODE: u32 = 1;
const QUOTE: u32 = 2;
const PICTURE: u32 = 3;

const MORE: PartKey = PartKey::new("more");
const TAG: PartKey = PartKey::new("tag");
const SHOT: PartKey = PartKey::new("shot");

/// The size of the picture in a message.
const SHOT_SIZE: Vec2 = Vec2::new(240.0, 120.0);
/// The most room the picture may take.
const SHOT_MOST: Vec2 = Vec2::new(240.0, 160.0);
/// The chips under a message.
const TAGS: [Vec2; 3] = [Vec2::new(64.0, 22.0), Vec2::new(88.0, 22.0), Vec2::new(72.0, 22.0)];

fn span(text: &str, paint: u32) -> TextSpan {
    let mut span = TextSpan::new(text);
    span.paint = paint;
    span
}

fn text(text: &str) -> PlanBlock {
    PlanBlock::Text(TextSpec::new(text))
}

fn card(paint: u32, max_width: Option<f32>, blocks: Vec<PlanBlock>) -> PlanBlock {
    PlanBlock::Card { inset: Insets::uniform(10.0), max_width, paint, blocks: blocks.into() }
}

/// What a message of a conversation can hold.
fn message(at: usize) -> RowPlan {
    let prose = "The list measures its rows away from the window, so a long conversation opens at its end and scrolls without a stop. ";
    let mut blocks = match at % 5 {
        0 => vec![card(OWN, Some(360.0), vec![text("Can the list hold a hundred thousand messages?")])],
        1 => vec![
            PlanBlock::Text(TextSpec::spans(vec![span("It can, and each ", 0), span("message", FOUND), span(" has its exact height.", 0)])),
            PlanBlock::Gap(4.0),
            // By itself: within a line a link lies where the words of its language put it, in either direction of the interface.
            PlanBlock::Text(TextSpec::spans(vec![span("How rows are measured", LINK)])),
            PlanBlock::Gap(8.0),
            text(&prose.repeat(2)),
        ],
        2 => vec![
            PlanBlock::Text(TextSpec::spans(vec![span("Ran 3 commands", MUTED)]).role(TypeRole::Caption)),
            PlanBlock::Gap(4.0),
            card(CODE, None, vec![PlanBlock::Text(TextSpec::spans(vec![mono("fn main() {\n    println!(\"measured\");\n}")]))]),
        ],
        3 => {
            let items = TAGS.into_iter().enumerate().map(|(at, size)| FlowItem { size, part: TAG.at(at as u64) }).collect();
            vec![
                card(QUOTE, None, vec![text("Until a row is measured, a bubble stands in its place.")]),
                PlanBlock::Gap(6.0),
                PlanBlock::Flow { items, gap: 6.0, line_gap: 6.0 },
                PlanBlock::Gap(6.0),
                card(PICTURE, None, vec![PlanBlock::Media { size: SHOT_SIZE, max: SHOT_MOST, part: SHOT.into() }]),
            ]
        }
        _ => vec![PlanBlock::Clamp {
            max_extent: 96.0,
            more: FixedPart { extent: 24.0, part: MORE.into() },
            blocks: vec![text(&prose.repeat(8))].into(),
        }],
    };
    blocks.push(PlanBlock::Gap(16.0));
    RowPlan::new(blocks)
}

fn mono(text: &str) -> TextSpan {
    let mut span = TextSpan::new(text);
    span.mono = true;
    span
}

/// The looks and slots of [`message`].
fn dress(row: PlanRow<'_>) -> PlanRow<'_> {
    row.spans(|paint| match paint {
        LINK => SpanPaint::new().link().underline(),
        FOUND => SpanPaint::new().highlight(),
        MUTED => SpanPaint::new().muted(),
        _ => SpanPaint::new(),
    })
    .cards(|paint| match paint {
        OWN => CardPaint::new(CardKind::Accent).align(HAlign::End),
        CODE => CardPaint::new(CardKind::Sunken).wide(),
        QUOTE => CardPaint::new(CardKind::Quote),
        _ => CardPaint::new(CardKind::Outline),
    })
    .slots(slot)
}

fn slot(ui: &mut PaintUi<'_>, slot: PlanSlot) {
    if slot.part == MORE.into() {
        ui.child("more", slot.rect, Button::new("Show more").variant(Variant::GHOST));
    } else if slot.part.key == TAG {
        ui.child(("tag", slot.part.index), slot.rect, Badge::new("Tag"));
    }
}

/// The rows of the stories.
struct Messages(Vec<(Arc<RowPlan>, ContentHash)>);

impl Messages {
    fn new(count: usize) -> Self {
        let kinds: Vec<_> = (0..5).map(message).map(|plan| (plan.content_hash(), Arc::new(plan))).map(|(hash, plan)| (plan, hash)).collect();
        Messages(kinds.iter().cycle().take(count).cloned().collect())
    }
}

impl DisplayOrder<usize> for Messages {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }
}

impl RichRows<usize> for Messages {
    fn plan(&self, at: usize) -> Arc<RowPlan> {
        self.0.get(at).map_or_else(Arc::default, |(plan, _)| Arc::clone(plan))
    }

    fn content(&self, at: usize) -> ContentHash {
        self.0.get(at).map_or_else(|| RowPlan::default().content_hash(), |(_, content)| *content)
    }
}

fn list(ui: &mut Ui, data: &mut StoryData, count: usize, start: fn() -> RichListState<usize>) -> StoryOutput {
    // Out of the data for the pass, beside the binding of the selection.
    let mut state = std::mem::take(data.note("state", start()));
    let out = RichList::new("Conversation", &mut state)
        .empty("No messages")
        .select(SelectMode::Multi)
        .selection(data.bind("selection", Selection::<usize>::default()))
        .show_rows(ui, &Messages::new(count), |_, row| dress(row));
    *data.note("state", RichListState::new()) = state;
    out.into()
}

#[story(RichList<'static, usize>, covers = [Default, Many], drive = Drive::Never)]
fn rich_list(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    list(ui, data, 500, RichListState::new)
}

/// A conversation opens at its last message.
#[story(RichList<'static, usize>, covers = [], drive = Drive::Never)]
fn rich_list_at_end(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    list(ui, data, 500, RichListState::at_end)
}

#[story(RichList<'static, usize>, covers = [Empty], drive = Drive::Never)]
fn rich_list_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    list(ui, data, 0, RichListState::at_end)
}

#[story(RichList<'static, usize>, covers = [One])]
fn rich_list_one(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    list(ui, data, 1, RichListState::at_end)
}

/// A row of its own, with a link, a search match and a text that wraps.
#[story(PlanRow<'static>, covers = [Default])]
fn plan_row(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    show_as_only_item(ui, dress(PlanRow::new(Arc::new(message(1))))).into()
}

/// Every kind of block, with texts that can be selected: cards of each kind, chips that wrap, a picture's room and a text
/// cut behind "Show more".
#[story(PlanRow<'static>, covers = [], drive = Drive::Never)]
fn plan_row_blocks(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut blocks: Vec<PlanBlock> = (0..5).flat_map(|at| message(at).blocks).collect();
    let mut elided = TextSpec::new("One line that is cut where the row ends, however long the path in it is: /home/user/projects/a/long/way/down");
    elided.wrap = TextWrap::Elide;
    blocks.push(PlanBlock::Text(elided));
    show_as_only_item(ui, dress(PlanRow::new(Arc::new(RowPlan::new(blocks)))).selectable()).into()
}

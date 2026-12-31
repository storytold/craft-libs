//! `PlanRow`: each block of a plan shows where the measure of the plan says, in both directions, what an app shows in it
//! cannot make it higher, and its links and texts can be used.

use craft_behavior::{FixedPart, FlowItem, Insets, PartKey, PlanBlock, PlanExtent, PlanMemo, RowPlan, TextSpan, TextSpec};
use craft_ui::buttons::Button;
use craft_ui::contract::{PaintUi, Props as _, Role};
use craft_ui::list::{CardKind, CardPaint, PlanRow, PlanRowEvent, PlanSlot};
use craft_ui::primitives::{FontsMeasure, HAlign, PaintShape, SpanPaint};
use craft_ui::runtime::env::{Direction, RootEnv};
use craft_ui::style::DataColor;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, input, pointer, show_as_only_item, trial};
use egui::{Color32, CornerRadius, Event, Key, Modifiers, Rect, Shape, Ui, Vec2, pos2, vec2};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

const REGION: Rect = Rect { min: pos2(20.0, 10.0), max: pos2(320.0, 700.0) };
const BAR: PartKey = PartKey::new("bar");
const CHIP: PartKey = PartKey::new("chip");
const SHOT: PartKey = PartKey::new("shot");
const MORE: PartKey = PartKey::new("more");

const OWN: u32 = 1;
const QUOTE: u32 = 2;
const LINK: u32 = 7;

const LONG: &str = "Rows are measured away from the window, so a long conversation opens at its end and scrolls without a stop. ";

fn text(text: &str) -> PlanBlock {
    PlanBlock::Text(TextSpec::new(text))
}

fn span(text: &str, paint: u32) -> TextSpan {
    let mut span = TextSpan::new(text);
    span.paint = paint;
    span
}

fn card(paint: u32, max_width: Option<f32>, blocks: Vec<PlanBlock>) -> PlanBlock {
    PlanBlock::Card { inset: Insets::new(14.0, 4.0, 6.0, 10.0), max_width, paint, blocks: blocks.into() }
}

/// Every kind of block.
fn every_block() -> RowPlan {
    let chips = [90.0, 120.0, 70.0, 140.0].into_iter().enumerate();
    let items = chips.map(|(at, width)| FlowItem { size: vec2(width, 20.0), part: CHIP.at(at as u64) }).collect();
    let cut = PlanBlock::Clamp { max_extent: 90.0, more: FixedPart { extent: 24.0, part: MORE.into() }, blocks: vec![text(&LONG.repeat(6))].into() };
    RowPlan::new(vec![
        text("First"),
        PlanBlock::Gap(9.0),
        PlanBlock::Fixed(FixedPart { extent: 30.0, part: BAR.into() }),
        card(OWN, Some(200.0), vec![text("Mine"), PlanBlock::Fixed(FixedPart { extent: 12.0, part: BAR.at(1) })]),
        card(QUOTE, None, vec![card(0, None, vec![PlanBlock::Media { size: vec2(120.0, 60.0), max: Vec2::INFINITY, part: SHOT.into() }])]),
        PlanBlock::Flow { items, gap: 5.0, line_gap: 7.0 },
        cut,
        text("Last"),
    ])
}

/// What a frame shows of a row.
#[derive(Debug, Default)]
struct Seen {
    slots: Vec<PlanSlot>,
    row: Option<Rect>,
    event: Option<PlanRowEvent>,
    is_clicked: bool,
    placed: PlanExtent,
}

struct Rig {
    frames: Frames,
    plan: Arc<RowPlan>,
    is_selectable: bool,
    label: &'static str,
    /// What the app shows in the slots.
    fill: fn(&mut PaintUi<'_>, PlanSlot),
}

impl Rig {
    fn new(plan: RowPlan, direction: Direction) -> Self {
        let mut frames = Frames::new();
        frames.root(RootEnv::new().direction(direction));
        frames.record_paint();
        Rig { frames, plan: Arc::new(plan), is_selectable: false, label: "", fill: |_, _| {} }
    }

    fn frame(&mut self, events: Vec<Event>) -> Seen {
        let seen = RefCell::new(Seen::default());
        let Rig { frames, plan, is_selectable, label, fill } = self;
        frames.frame(events, |ui: &mut Ui| {
            // A rerun pass shows it all again.
            seen.replace(Seen::default());
            in_region(ui, REGION, |ui| {
                let placed = plan.extent(REGION.width(), &mut FontsMeasure::of(ui), &mut PlanMemo::default());
                let row = PlanRow::new(Arc::clone(plan))
                    .label(*label)
                    .spans(|paint| if paint == LINK { SpanPaint::new().link() } else { SpanPaint::new() })
                    .cards(|paint| match paint {
                        OWN => CardPaint::new(CardKind::Accent).align(HAlign::End),
                        QUOTE => CardPaint::new(CardKind::Quote).wide(),
                        _ => CardPaint::new(CardKind::Outline),
                    })
                    .slots(|ui, slot| {
                        seen.borrow_mut().slots.push(slot);
                        fill(ui, slot);
                    });
                let out = show_as_only_item(ui, if *is_selectable { row.selectable() } else { row });
                let mut seen = seen.borrow_mut();
                seen.placed = placed;
                seen.row = Some(out.response.rect);
                seen.is_clicked = out.response.clicked();
                seen.event = out.event;
            });
        });
        seen.into_inner()
    }

    /// A click at `at`: what the frame in which the button goes up shows.
    fn click(&mut self, at: egui::Pos2) -> Seen {
        self.frame(vec![pointer::moved(at)]);
        self.frame(vec![pointer::press(at)]);
        self.frame(vec![pointer::release(at)])
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) -> Seen {
        self.frame(vec![input::key_press(key, modifiers)])
    }

    /// Where the text that starts with `text` was painted.
    fn text(&self, text: &str) -> Rect {
        self.frames.texts().iter().find(|painted| painted.text.starts_with(text)).unwrap_or_else(|| panic!("{text:?} is painted")).rect
    }
}

fn link_of(seen: &Seen) -> Option<u32> {
    match seen.event {
        Some(PlanRowEvent::Link { paint, .. }) => Some(paint),
        _ => None,
    }
}

/// `rect` as it lies in a mirrored region.
fn mirrored(rect: Rect) -> Rect {
    let turn = |x: f32| REGION.left() + REGION.right() - x;
    Rect::from_min_max(pos2(turn(rect.right()), rect.top()), pos2(turn(rect.left()), rect.bottom()))
}

fn near(a: Rect, b: Rect) -> bool {
    a.min.distance(b.min) < 0.1 && a.max.distance(b.max) < 0.1
}

/// Every block is where the measure says, the row is as high as measured, and the interface that reads right to left shows
/// the reflection of it.
#[trial]
fn every_block_shows_where_it_was_measured() {
    let mut rig = Rig::new(every_block(), Direction::Ltr);
    rig.frame(Vec::new());
    let seen = rig.frame(Vec::new());
    let blocks = &seen.placed.blocks;
    assert_eq!(seen.row.map(|row| row.height()), Some(seen.placed.extent));
    let top = |at: usize| REGION.top() + blocks[at].top;
    assert!((rig.text("First").top() - top(0)).abs() < 1.0 && (rig.text("Last").top() - top(7)).abs() < 1.0);

    let slot = |part: craft_behavior::PartRef| seen.slots.iter().find(|slot| slot.part == part).unwrap_or_else(|| panic!("{part:?} shows")).rect;
    let bar = slot(BAR.into());
    assert_eq!((bar.width(), bar.height(), bar.top()), (REGION.width(), 30.0, top(2)));
    // The person's own card stands at the end, with its insets around what is in it.
    let own = slot(BAR.at(1));
    assert_eq!((own.right(), own.bottom()), (REGION.right() - 4.0, top(3) + blocks[3].extent - 10.0));
    assert!(rig.text("Mine").left() >= own.left() - 1.0 && rig.text("Mine").bottom() <= own.top() + 1.0);
    let shot = slot(SHOT.into());
    assert_eq!((shot.size(), shot.min), (vec2(120.0, 60.0), pos2(REGION.left() + 28.0, top(4) + 12.0)));
    let chips: Vec<Rect> = (0..4).map(|at| slot(CHIP.at(at))).collect();
    assert_eq!((chips[0].top(), chips[1].left()), (top(5), chips[0].right() + 5.0));
    assert!(chips[3].top() > chips[0].bottom() && REGION.contains_rect(chips[3]), "the chips go on in a new line");
    let more = slot(MORE.into());
    assert_eq!(more.top(), top(6) + blocks[6].cut.expect("the text is cut"));
    let cut = rig.frames.texts().iter().find(|painted| painted.text.starts_with(LONG)).expect("the long text is painted");
    assert!(cut.rect.bottom() > more.bottom() && cut.clip.bottom() <= more.top() + 0.5, "no line shows below the cut");

    let mut other = Rig::new(every_block(), Direction::Rtl);
    other.frame(Vec::new());
    let turned = other.frame(Vec::new());
    assert_eq!(turned.slots.len(), seen.slots.len());
    for (one, turned) in seen.slots.iter().zip(&turned.slots) {
        assert!(one.part == turned.part && near(mirrored(one.rect), turned.rect), "{one:?} and {turned:?}");
    }
    let frames = |rig: &mut Rig| {
        let mut rects = Vec::new();
        let mut paint = rig.frames.take_paint().unwrap_or_default();
        paint.textures_delta.clear();
        for clipped in &paint.shapes {
            fills(&clipped.shape, &mut rects);
        }
        rects
    };
    let (cards, turned) = (frames(&mut rig), frames(&mut other));
    assert!(cards.len() >= 3, "the frames of the cards: {cards:?}");
    for card in &cards {
        assert!(turned.iter().any(|turned| near(mirrored(*card), *turned)), "{card:?} has no reflection in {turned:?}");
    }
}

fn fills(shape: &Shape, rects: &mut Vec<Rect>) {
    match shape {
        Shape::Rect(rect) => rects.push(rect.rect),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| fills(shape, rects)),
        _ => {}
    }
}

/// What an app paints past the room of its part is cut off and moves nothing, and a component that is larger than its room
/// is reported where debug assertions are on.
#[trial]
fn what_shows_in_a_slot_cannot_change_the_row() {
    let mut rig = Rig::new(every_block(), Direction::Ltr);
    let small = rig.frame(Vec::new());
    rig.fill = |ui, slot| ui.draw().data_fill(&PaintShape::Rect(slot.rect.expand(300.0), CornerRadius::ZERO), DataColor::new(Color32::RED));
    rig.frame(Vec::new());
    let large = rig.frame(Vec::new());
    assert_eq!((small.row, &small.slots), (large.row, &large.slots));
    let mut paint = rig.frames.take_paint().unwrap_or_default();
    paint.textures_delta.clear();
    let mut painted = 0;
    for clipped in &paint.shapes {
        let mut rects = Vec::new();
        fills(&clipped.shape, &mut rects);
        for rect in rects {
            if let Some(slot) = large.slots.iter().find(|slot| near(slot.rect.expand(300.0), rect)) {
                assert!(slot.rect.expand(0.5).contains_rect(clipped.clip_rect), "{slot:?} shows in {:?}", clipped.clip_rect);
                painted += 1;
            }
        }
    }
    assert_eq!(painted, large.slots.len());

    rig.fill = |ui, slot| {
        ui.child(slot.part, slot.rect, Button::new("Go"));
    };
    assert_eq!(rig.frame(Vec::new()).row, small.row);
    if cfg!(debug_assertions) {
        rig.fill = |ui, slot| {
            ui.child(slot.part, slot.rect.expand(40.0), Button::new("Go"));
        };
        catch_unwind(AssertUnwindSafe(|| rig.frame(Vec::new()))).expect_err("a component outside of its room is reported");
    }
}

/// A sentence whose link wraps.
fn linked() -> RowPlan {
    let spans = vec![span("Before the link ", 0), span("words of a link that goes on over the end of a line", LINK), span(" and after it", 0)];
    RowPlan::new(vec![PlanBlock::Text(TextSpec::spans(spans)), text("Another text")])
}

/// The points of a grid over the first text whose click reports the link.
fn hits(rig: &mut Rig) -> Vec<egui::Pos2> {
    rig.frame(Vec::new());
    let area = rig.text("Before");
    let columns = 0..(area.width() / 25.0) as u16;
    let rows = (0..).map(|row| area.top() + 4.0 + 8.0 * f32::from(row as u16)).take_while(|y| *y < area.bottom());
    let points: Vec<_> = rows.flat_map(|y| columns.clone().map(move |x| pos2(area.left() + 3.0 + 25.0 * f32::from(x), y))).collect();
    points.into_iter().filter(|at| link_of(&rig.click(*at)) == Some(LINK)).collect()
}

/// A link reports a click on its words on each line, whether or not the text can be selected; the words beside it report
/// none, and click the row where the text is not one to select.
#[trial]
fn a_link_reports_the_clicks_on_its_words() {
    for is_selectable in [false, true] {
        let mut rig = Rig::new(linked(), Direction::Ltr);
        rig.is_selectable = is_selectable;
        let hits = hits(&mut rig);
        let area = rig.text("Before");
        let (first, last) = (hits.first().expect("the link takes clicks"), hits.last().expect("the link takes clicks"));
        assert!(last.y - first.y > 10.0, "on both lines: {hits:?}");
        assert!(first.x > area.left() + 40.0, "the words before it are no link");
        let beside = rig.click(area.min + vec2(3.0, 4.0));
        assert_eq!((link_of(&beside), beside.is_clicked), (None, !is_selectable));
        rig.frames.hold(Modifiers::COMMAND);
        let Some(PlanRowEvent::Link { mods, .. }) = rig.click(*first).event else { panic!("a click with a key held is one too") };
        assert!(mods != craft_keymap::Mods::NONE);
    }
}

/// A link that wraps is one node, named by its words, one stop of the keyboard, and Enter opens it.
#[trial]
fn a_wrapped_link_is_one_link_to_the_keyboard_and_to_assistive_technology() {
    let mut rig = Rig::new(linked(), Direction::Ltr);
    rig.label = "Reply";
    rig.frame(Vec::new());
    let tree = rig.frames.tree();
    let links = tree.with_role(Role::LINK);
    let [link] = links[..] else { panic!("one link and not {}", links.len()) };
    assert_eq!(tree.name_of(link), Some("words of a link that goes on over the end of a line"));
    let row = tree.with_role(Role::LIST_ITEM);
    let name = row.first().and_then(|row| tree.name_of(*row)).expect("the row has a name");
    assert!(name.starts_with("Reply Before the link words") && name.ends_with("Another text"), "{name:?}");

    let mut opened = 0;
    for _ in 0..3 {
        rig.key(Key::Tab, Modifiers::NONE);
        if rig.frames.tree().focused_key() == link {
            opened += usize::from(link_of(&rig.key(Key::Enter, Modifiers::NONE)) == Some(LINK));
        }
    }
    assert!(opened > 0, "the keyboard reaches the link and opens it");
}

/// The name of a row has the texts on screen: not those behind "Show more".
#[trial]
fn text_behind_a_cut_is_not_in_the_name() {
    // The text behind the cut starts below the limit, or above it and does not fit.
    for gap in [50.0, 35.0] {
        let hidden = PlanBlock::Clamp {
            max_extent: 60.0,
            more: FixedPart { extent: 20.0, part: MORE.into() },
            blocks: vec![text("Shown"), PlanBlock::Gap(gap), text("Hidden")].into(),
        };
        let mut rig = Rig::new(RowPlan::new(vec![hidden]), Direction::Ltr);
        rig.frame(Vec::new());
        let tree = rig.frames.tree();
        let name = tree.with_role(Role::LIST_ITEM).first().and_then(|row| tree.name_of(*row)).map(str::to_owned);
        assert_eq!(name.as_deref(), Some("Shown"), "after a gap of {gap}");
    }
}

/// Each text of a selectable row can be copied, and is as large as one that is only painted.
#[trial]
fn a_selectable_text_can_be_copied() {
    let mut rig = Rig::new(linked(), Direction::Ltr);
    rig.frame(Vec::new());
    let plain = rig.text("Another");
    rig.is_selectable = true;
    rig.frame(Vec::new());
    assert!(near(rig.text("Another"), plain));
    rig.click(plain.center());
    rig.key(Key::A, Modifiers::COMMAND);
    rig.frame(vec![Event::Copy]);
    assert_eq!(rig.frames.copied(), ["Another text"]);
}

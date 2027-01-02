//! `PlanRow`: each block of a plan shows where the measure of the plan says, in both directions, what an app shows in it
//! cannot make it higher, and its links and texts can be used.

use craft_behavior::{FixedPart, FlowItem, Insets, MotionMode, PartKey, PlanBlock, PlanExtent, PlanMemo, RowPlan, TextSpan, TextSpec};
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::{PaintUi, Props as _, Role};
use craft_ui::list::{CardKind, CardPaint, PlanMark, PlanRow, PlanRowEvent, PlanSlot, RowBackdrop, RowBar, RowTint};
use craft_ui::primitives::{FontsMeasure, HAlign, MarkKind, PaintShape, SpanPaint, StrokeWidth};
use craft_ui::runtime::env::{Direction, RootEnv};
use craft_ui::style::DataColor;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, input, pointer, show_as_only_item, trial};
use egui::epaint::{ClippedShape, RectShape};
use egui::{Color32, CornerRadius, Event, Key, Modifiers, Rect, Shape, StrokeKind, Ui, Vec2, pos2, vec2};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

const REGION: Rect = Rect { min: pos2(20.0, 10.0), max: pos2(320.0, 700.0) };
const BAR: PartKey = PartKey::new("bar");
const CHIP: PartKey = PartKey::new("chip");
const SHOT: PartKey = PartKey::new("shot");
const MORE: PartKey = PartKey::new("more");
const ICON: PartKey = PartKey::new("icon");
const CODE: PartKey = PartKey::new("code");
/// A line of code that is wider than any row of these trials, and a short one.
const WIDE: &str = "let extent = plan.extent(width, &mut measure, &mut memo); // and far more of it than fits\nend();";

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

fn code(text: &str) -> TextSpec {
    let mut span = TextSpan::new(text);
    span.mono = true;
    TextSpec::spans(vec![span])
}

fn card(paint: u32, max_width: Option<f32>, blocks: Vec<PlanBlock>) -> PlanBlock {
    PlanBlock::Card { inset: Insets::new(14.0, 4.0, 6.0, 10.0), max_width, paint, blocks: blocks.into() }
}

/// Every kind of block.
fn every_block() -> RowPlan {
    let chips = [90.0, 120.0, 70.0, 140.0].into_iter().enumerate();
    let items = chips.map(|(at, width)| FlowItem::new(vec2(width, 20.0), CHIP.at(at as u64))).collect();
    let more = FixedPart { extent: 24.0, part: MORE.into() };
    let cut = PlanBlock::Clamp { max_extent: 90.0, more, is_open: false, blocks: vec![text(&LONG.repeat(6))].into() };
    // An icon beside a text that wraps, and under it code that is wider than the room that is left.
    let beside = vec![text(&format!("Beside {LONG}")), PlanBlock::Code { text: code(WIDE), bar: 8.0, part: CODE.into() }];
    RowPlan::new(vec![
        text("First"),
        PlanBlock::Gap(9.0),
        PlanBlock::Fixed(FixedPart { extent: 30.0, part: BAR.into() }),
        card(OWN, Some(200.0), vec![text("Mine"), PlanBlock::Fixed(FixedPart { extent: 12.0, part: BAR.at(1) })]),
        card(QUOTE, None, vec![card(0, None, vec![PlanBlock::Media { size: vec2(120.0, 60.0), max: Vec2::INFINITY, part: SHOT.into() }])]),
        PlanBlock::Flow { items, gap: 5.0, line_gap: 7.0 },
        cut,
        text("Last"),
        PlanBlock::Lead { size: vec2(14.0, 30.0), part: ICON.into(), gap: 6.0, blocks: beside.into() },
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
    dress: Dress,
}

impl Rig {
    fn new(plan: RowPlan, direction: Direction) -> Self {
        let mut frames = Frames::new();
        frames.root(RootEnv::new().direction(direction));
        frames.record_paint();
        Rig { frames, plan: Arc::new(plan), is_selectable: false, label: "", fill: |_, _| {}, dress: |row| row }
    }

    fn frame(&mut self, events: Vec<Event>) -> Seen {
        let seen = RefCell::new(Seen::default());
        let Rig { frames, plan, is_selectable, label, fill, dress } = self;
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
                let row = dress(row);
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
            is_open: false,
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

/// A trial's own touch to the row, after those of [`Rig`].
type Dress = for<'r> fn(PlanRow<'r>) -> PlanRow<'r>;

fn node_of(rig: &mut Rig, role: Role) -> Vec<(String, Option<String>, Rect)> {
    // A tree can be read once.
    rig.frame(Vec::new());
    let tree = rig.frames.tree();
    let node = |key| {
        let name = tree.name_of(key).unwrap_or_default().to_owned();
        (name, tree.description_of(key).map(str::to_owned), tree.bounds_of(key).expect("a node has bounds"))
    };
    let mut nodes: Vec<_> = tree.with_role(role).into_iter().map(node).collect();
    nodes.sort_by(|a, b| a.2.top().total_cmp(&b.2.top()));
    nodes
}

/// Marks of a search, a wash and a bar behind the row are seen and told, also across stretches and on a link, and change
/// neither the row nor where its texts are.
#[trial]
fn marks_and_a_backdrop_change_only_the_paint() {
    let mut rig = Rig::new(linked(), Direction::Ltr);
    rig.frame(Vec::new());
    let plain = (rig.frame(Vec::new()).row, rig.text("Before"), rig.text("Another"));
    rig.dress = |row| {
        let marks = [PlanMark::new(0, 7..21, MarkKind::CurrentMatch), PlanMark::new(1, 0..7, MarkKind::Match)];
        row.marks(marks).backdrop(Some(RowBackdrop::new("Found").wash(Tone::Accent).edge(Tone::Accent)))
    };
    rig.frame(Vec::new());
    assert_eq!((rig.frame(Vec::new()).row, rig.text("Before"), rig.text("Another")), plain);
    let marks = node_of(&mut rig, Role::MARK);
    let [(across, current, at), (other, other_says, _)] = &marks[..] else { panic!("two marks: {marks:?}") };
    assert_eq!((across.as_str(), other.as_str()), ("the link words", "Another"));
    assert!(current.is_some() && other_says.is_none(), "the current one is told from the others: {marks:?}");
    assert!(plain.1.contains_rect(at.shrink(1.0)) && at.left() > plain.1.left() + 20.0, "{at:?} in {:?}", plain.1);
    assert_eq!(node_of(&mut rig, Role::LIST_ITEM)[0].1.as_deref(), Some("Found"));
}

/// The rects that the last frame painted, each with what cuts it off.
fn rects_of(frames: &mut Frames) -> Vec<(Rect, RectShape)> {
    fn find(shape: &Shape, rects: &mut Vec<RectShape>) {
        match shape {
            Shape::Rect(rect) => rects.push(rect.clone()),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| find(shape, rects)),
            _ => {}
        }
    }
    let mut paint = frames.take_paint().unwrap_or_default();
    paint.textures_delta.clear();
    let of = |clipped: &ClippedShape| {
        let mut rects = Vec::new();
        find(&clipped.shape, &mut rects);
        rects.into_iter().map(|rect| (clipped.clip_rect, rect)).collect::<Vec<_>>()
    };
    paint.shapes.iter().flat_map(of).collect()
}

/// A backdrop that stays off the gap under the row, has round corners, and fades in and out where motion is wanted.
#[trial]
fn a_backdrop_covers_the_content_and_fades() {
    for motion in [MotionMode::Full, MotionMode::Reduced] {
        let mut rig = Rig::new(RowPlan::new(vec![text("Found"), PlanBlock::Gap(20.0)]), Direction::Ltr);
        rig.frames.root(RootEnv::new().motion(motion));
        let wash = |rig: &mut Rig| {
            let row = rig.frame(Vec::new()).row.expect("it is shown");
            let rects = rects_of(&mut rig.frames);
            let wash = rects.iter().map(|(_, rect)| rect).find(|rect| rect.fill.a() > 0 && rect.rect.width() > 200.0);
            wash.map(|wash| (wash.fill.a(), wash.rect, wash.corner_radius, row))
        };
        rig.frame(Vec::new());
        assert_eq!(wash(&mut rig), None);
        let row = rig.frame(Vec::new()).row;
        rig.dress = |row| row.backdrop(Some(RowBackdrop::new("Found").wash(Tone::Accent).inset(Insets::new(3.0, 5.0, 0.0, 20.0)).rounded().eased()));
        let first = wash(&mut rig).map_or(0, |wash| wash.0);
        for _ in 0..60 {
            wash(&mut rig);
        }
        let (full, at, corners, washed) = wash(&mut rig).expect("the wash is there");
        assert_eq!(Some(washed), row, "it changes no size");
        assert_eq!((at.left() - washed.left(), washed.right() - at.right(), washed.bottom() - at.bottom()), (3.0, 5.0, 20.0));
        assert_ne!(corners, CornerRadius::ZERO);
        rig.dress = |row| row;
        let after = wash(&mut rig).map_or(0, |wash| wash.0);
        if motion == MotionMode::Full {
            assert!(first < full && after > 0 && after <= full, "{first}, then {full}, then {after}");
        } else {
            assert_eq!((first, after), (full, 0));
        }
        for _ in 0..60 {
            wash(&mut rig);
        }
        assert_eq!(wash(&mut rig), None);
    }
}

/// The washes of a backdrop lie one over the other, each as strong as the app says in that frame, and can reach beyond the row. Its
/// bar can have round ends and its own place. None of it changes a size.
#[trial]
fn a_backdrop_has_washes_as_strong_as_asked_and_a_bar_of_its_own() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut rig = Rig::new(RowPlan::new(vec![text("Found"), PlanBlock::Gap(20.0)]), direction);
        rig.frame(Vec::new());
        let row = rig.frame(Vec::new()).row.expect("it is shown");
        let mut look = |dress: Dress| {
            rig.dress = dress;
            assert_eq!(rig.frame(Vec::new()).row, Some(row));
            let (bars, washes): (Vec<_>, Vec<_>) = rects_of(&mut rig.frames)
                .into_iter()
                .filter(|(_, rect)| rect.fill.a() > 0 && rect.rect.height() > 5.0)
                .partition(|(_, rect)| rect.rect.width() < 20.0);
            (bars, washes)
        };
        let (_, plain) = look(|row| row.backdrop(Some(RowBackdrop::new("").wash(RowTint::Located))));
        let (bars, washes) = look(|row| {
            let bar = RowBar::new(RowTint::Located).inset(Insets::vertical(3.0)).rounded().strength(0.5);
            row.backdrop(Some(RowBackdrop::new("").wash(RowTint::Hover).wash_at(RowTint::Located, 0.5).outset(4.0).edge(bar)))
        });
        assert_eq!((plain.len(), washes.len(), bars.len()), (1, 2, 1), "{direction:?}");
        assert_ne!(washes[0].1.fill, washes[1].1.fill);
        assert!(washes[1].1.fill.a() < plain[0].1.fill.a(), "{direction:?}: it is fainter");
        for (clip, wash) in &washes {
            assert_eq!(wash.rect, row.expand(4.0));
            assert!(clip.top() <= wash.rect.top() && wash.rect.bottom() <= clip.bottom(), "{direction:?}: {:?} in {clip:?}", wash.rect);
        }
        let bar = &bars[0].1;
        assert_eq!((bar.rect.top() - row.top(), row.bottom() - bar.rect.bottom()), (3.0, 3.0));
        assert_eq!(if direction == Direction::Ltr { bar.rect.left() - row.left() } else { row.right() - bar.rect.right() }, 0.0);
        assert_ne!(bar.corner_radius, CornerRadius::ZERO);
        let (bars, washes) =
            look(|row| row.backdrop(Some(RowBackdrop::new("").wash_at(Tone::Warn, 0.0).edge(RowBar::new(Tone::Warn).strength(0.0)))));
        assert!(bars.is_empty() && washes.is_empty());
    }
}

/// A sign in a text has the accent itself, which is not the ink that words have in the accent tone.
#[trial]
fn a_bullet_has_the_accent_and_not_its_ink() {
    const BULLET: u32 = 3;
    const WORD: u32 = 4;
    let plan = RowPlan::new(vec![
        PlanBlock::Text(TextSpec::spans(vec![span("\u{2022} ", BULLET)])),
        PlanBlock::Text(TextSpec::spans(vec![span("word", WORD)])),
    ]);
    let mut rig = Rig::new(plan, Direction::Ltr);
    rig.dress = |row| {
        row.spans(|paint| match paint {
            BULLET => SpanPaint::new().accent(),
            _ => SpanPaint::new().tone(Tone::Accent),
        })
    };
    let mut ink = |text: &str| {
        rig.frame(Vec::new());
        ink_of(&mut rig, text)
    };
    assert_ne!(ink("\u{2022}"), ink("word"));
}

/// The outline of a card is whole on each side, also where the row starts between two pixels and where it is a wide one, which
/// changes no size.
#[trial]
fn the_outline_of_a_card_lies_in_its_row() {
    let plan = Arc::new(RowPlan::new(vec![card(1, None, vec![text("inside")])]));
    for (scale, kind, tone) in [1.0_f32, 1.25].into_iter().flat_map(|scale| {
        let kinds = [CardKind::Raised, CardKind::Sunken, CardKind::Outline, CardKind::Accent];
        kinds.into_iter().flat_map(move |kind| [None, Some(Tone::Warn)].map(|tone| (scale, kind, tone)))
    }) {
        for y in [40.0, 40.25, 40.5, 40.75] {
            let mut seen = Vec::new();
            for width in [None, Some(StrokeWidth::Medium)] {
                let mut frames = Frames::new();
                frames.pixels_per_point(scale);
                frames.record_paint();
                let row = RefCell::new(Rect::NOTHING);
                for _ in 0..2 {
                    frames.frame(Vec::new(), |ui: &mut Ui| {
                        in_region(ui, Rect::from_min_size(pos2(20.0, y), vec2(300.0, 200.0)), |ui| {
                            let mut look = CardPaint::new(kind);
                            (look.tone, look.outline) = (tone, width);
                            let shown = show_as_only_item(ui, PlanRow::new(Arc::clone(&plan)).cards(move |_| look));
                            row.replace(shown.response.rect);
                        });
                    });
                }
                let rects = rects_of(&mut frames);
                let outline = rects.iter().find(|(_, rect)| rect.stroke.width > 0.0);
                let context = format!("{kind:?} in {tone:?} at {y}, scale {scale}, {width:?}");
                assert_eq!(outline.is_some(), tone.is_some() || kind != CardKind::Accent, "{context}");
                let pixel = |y: f32| (y * scale).round();
                if let Some((clip, shape)) = outline {
                    assert_eq!(shape.stroke_kind, StrokeKind::Inside, "{context}");
                    let (top, bottom) = (pixel(shape.rect.top()), pixel(shape.rect.bottom()));
                    assert!(pixel(clip.top()) <= top && bottom <= pixel(clip.bottom()), "{context}: {:?} in {clip:?}", shape.rect);
                }
                seen.push((row.into_inner(), outline.map(|(_, shape)| shape.stroke.width)));
            }
            assert_eq!(seen[0].0, seen[1].0, "a width changes no size");
            assert!(seen[0].1.is_none() || seen[1].1 > seen[0].1, "{kind:?}, {tone:?}: {seen:?}");
        }
    }
}

/// A word with an explanation is a stop of the keyboard that assistive technology reads with the explanation, and says when it
/// is activated; it is no link.
#[trial]
fn a_word_with_an_explanation_can_be_reached_and_read() {
    let mut rig = Rig::new(linked(), Direction::Ltr);
    rig.dress = |row| row.spans(|_| SpanPaint::new()).tips(|paint| (paint == LINK).then(|| "What it means".to_owned()));
    rig.frame(Vec::new());
    let terms = node_of(&mut rig, Role::TERM);
    let [(name, says, _)] = &terms[..] else { panic!("one word is explained: {terms:?}") };
    assert!(name.starts_with("words of a link") && says.as_deref() == Some("What it means"), "{terms:?}");
    assert!(node_of(&mut rig, Role::LINK).is_empty());
    let mut told = 0;
    for _ in 0..3 {
        rig.key(Key::Tab, Modifiers::NONE);
        told += usize::from(matches!(rig.key(Key::Enter, Modifiers::NONE).event, Some(PlanRowEvent::Term { paint: LINK, .. })));
    }
    assert!(told > 0, "the keyboard reaches the word");
}

/// While a click is to select rows, the press on a text that could be selected goes to the row, which looks the same.
#[trial]
fn a_press_on_a_text_goes_to_the_row_while_rows_are_selected() {
    let mut rig = Rig::new(linked(), Direction::Ltr);
    rig.is_selectable = true;
    rig.frame(Vec::new());
    let (row, at) = (rig.frame(Vec::new()).row, rig.text("Another"));
    assert!(!rig.click(at.center()).is_clicked);
    rig.dress = |row| row.press_selects_row(true);
    rig.frame(Vec::new());
    assert!(rig.click(at.center()).is_clicked);
    assert_eq!((rig.frame(Vec::new()).row, rig.text("Another")), (row, at));
}

/// Code that is wider than the row scrolls sideways by key, wheel and bar, and to the hit of a search that the person is at.
/// It starts at the left where it is written from there, whatever way the interface reads.
#[trial]
fn code_scrolls_sideways() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut text = code(WIDE);
        text.ltr = true;
        let plan = RowPlan::new(vec![PlanBlock::Code { text, bar: 8.0, part: CODE.into() }, self::text("After")]);
        let mut rig = Rig::new(plan, direction);
        rig.frame(Vec::new());
        let row = rig.frame(Vec::new()).row;
        let start = rig.text("let extent");
        assert!((start.left() - REGION.left()).abs() < 1.0 && start.right() > REGION.right(), "{direction:?}: {start:?}");
        assert!(start.bottom() + 7.0 < rig.text("After").top(), "the bar is under the code");

        let most = start.width() - REGION.width();
        let moved = |rig: &Rig| start.left() - rig.text("let extent").left();
        rig.frame(vec![pointer::moved(start.left_center() + vec2(30.0, 0.0))]);
        let sideways = |dx: f32| Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(dx, 0.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Trackpad,
        };
        rig.frame(vec![sideways(-40.0)]);
        rig.frame(Vec::new());
        assert!((moved(&rig) - 40.0).abs() < 1.0, "{direction:?}: the wheel moved it by {}", moved(&rig));

        let mut stops = Vec::new();
        for _ in 0..4 {
            rig.key(Key::Tab, Modifiers::NONE);
            let tree = rig.frames.tree();
            stops.push(tree.name_of(tree.focused_key()).unwrap_or_default().to_owned());
            // Its lines are lines to assistive technology too.
            if stops.last().is_some_and(|name| name == WIDE) {
                break;
            }
        }
        assert!(stops.len() < 4, "the keyboard reaches the code: {stops:?}");
        for _ in 0..12 {
            rig.key(Key::ArrowRight, Modifiers::NONE);
        }
        rig.frame(Vec::new());
        assert!((moved(&rig) - most).abs() < 1.0, "{direction:?}: the keys moved it by {} of {most}", moved(&rig));
        for _ in 0..12 {
            rig.key(Key::ArrowLeft, Modifiers::NONE);
        }
        rig.frame(Vec::new());
        assert!(moved(&rig).abs() < 1.0);

        // The track pages, at either end of it.
        rig.click(pos2(REGION.right() - 3.0, start.bottom() + 4.0));
        rig.frame(Vec::new());
        assert!(moved(&rig) > 100.0, "{direction:?}: the bar moved it by {}", moved(&rig));
        rig.click(pos2(REGION.left() + 3.0, start.bottom() + 4.0));
        rig.frame(Vec::new());

        rig.dress = |row| {
            let at = WIDE.find("far more").expect("words at the end of the long line");
            row.marks([PlanMark::new(0, at..at + 8, MarkKind::CurrentMatch)])
        };
        (0..3).for_each(|_| drop(rig.frame(Vec::new())));
        let marks = node_of(&mut rig, Role::MARK);
        let shows = |mark: Rect| REGION.left() <= mark.left() && mark.right() <= REGION.right();
        assert!(marks.len() == 1 && shows(marks[0].2), "{direction:?}: {marks:?}");
        // The person can go on from there.
        rig.key(Key::ArrowLeft, Modifiers::NONE);
        let after = (rig.frame(Vec::new()).row, moved(&rig));
        assert_eq!((rig.frame(Vec::new()).row, moved(&rig)), after);
        assert_eq!(after.0, row);
    }
}

/// The name of a row is short however long its texts are, and then each text is a paragraph of its own; a mark, a link and the
/// texts are found by number also past those that a cut hides.
#[trial]
fn a_long_row_has_a_short_name_and_all_its_texts() {
    let more = FixedPart { extent: 20.0, part: MORE.into() };
    let cut = PlanBlock::Clamp { max_extent: 60.0, more, is_open: false, blocks: vec![text(&LONG.repeat(4)), text("Hidden"), text("Too")].into() };
    let mut rig = Rig::new(RowPlan::new(vec![cut, text("Another text")]), Direction::Ltr);
    rig.dress = |row| row.marks([PlanMark::new(3, 0..7, MarkKind::Match)]);
    rig.frame(Vec::new());
    let name = node_of(&mut rig, Role::LIST_ITEM).remove(0).0;
    assert!(name.len() < 400 && name.ends_with('\u{2026}') && LONG.repeat(3).starts_with(name.trim_end_matches('\u{2026}')), "{name:?}");
    let paragraphs: Vec<String> = node_of(&mut rig, Role::PARAGRAPH).into_iter().map(|(name, ..)| name).collect();
    assert_eq!(paragraphs, [LONG.repeat(4), "Another text".to_owned()]);
    assert_eq!(node_of(&mut rig, Role::MARK)[0].0, "Another");

    let mut short = Rig::new(linked(), Direction::Ltr);
    short.frame(Vec::new());
    assert!(node_of(&mut short, Role::PARAGRAPH).is_empty(), "the name of a short row has all of it");

    // A name has no lines, but code has.
    let lines = "if ready {\n    go();\n}";
    let block = |text: &str| PlanBlock::Code { text: code(text), bar: 8.0, part: CODE.into() };
    let mut short = Rig::new(RowPlan::new(vec![text("Do this:"), block(lines), block("go();")]), Direction::Ltr);
    short.frame(Vec::new());
    let paragraphs: Vec<String> = node_of(&mut short, Role::PARAGRAPH).into_iter().map(|(name, ..)| name).collect();
    assert_eq!(paragraphs, [lines]);
}

/// The colour of the text that starts with `text`.
fn ink_of(rig: &mut Rig, text: &str) -> Color32 {
    fn find(shape: &Shape, text: &str) -> Option<Color32> {
        match shape {
            Shape::Text(shape) if shape.galley.text().starts_with(text) => shape.galley.job.sections.first().map(|section| section.format.color),
            Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text)),
            _ => None,
        }
    }
    let mut paint = rig.frames.take_paint().unwrap_or_default();
    paint.textures_delta.clear();
    paint.shapes.iter().find_map(|clipped| find(&clipped.shape, text)).unwrap_or_else(|| panic!("{text:?} is painted"))
}

/// A link has the ink that reads on what is behind it: that of an accent card also where a card without a fill is between the
/// two, and not that in a card with a fill of its own.
#[trial]
fn a_link_has_the_ink_of_the_fill_it_stands_on() {
    const FILLED: u32 = 9;
    let link = |text: &str| PlanBlock::Text(TextSpec::spans(vec![span(text, LINK)]));
    let own = card(OWN, None, vec![link("on accent"), card(0, None, vec![link("in an outline")]), card(FILLED, None, vec![link("on raised")])]);
    let mut rig = Rig::new(RowPlan::new(vec![link("on the row"), own]), Direction::Ltr);
    rig.dress = |row| {
        row.cards(|paint| {
            CardPaint::new(match paint {
                OWN => CardKind::Accent,
                FILLED => CardKind::Raised,
                _ => CardKind::Outline,
            })
        })
    };
    let mut ink = |text: &str| {
        rig.frame(Vec::new());
        ink_of(&mut rig, text)
    };
    let (row, accent) = (ink("on the row"), ink("on accent"));
    assert_ne!(row, accent, "the theme has two inks for them");
    assert_eq!((ink("in an outline"), ink("on raised")), (accent, row));
}

/// A cut text fades out above "Show more", and an opened one does not.
#[trial]
fn a_closed_cut_fades_out() {
    for is_open in [false, true] {
        let more = FixedPart { extent: 20.0, part: MORE.into() };
        let blocks = vec![text(&LONG.repeat(6))].into();
        let mut rig = Rig::new(RowPlan::new(vec![PlanBlock::Clamp { max_extent: 90.0, more, is_open, blocks }]), Direction::Ltr);
        rig.dress = |row| row.fades_cuts();
        let seen = rig.frame(Vec::new());
        assert_eq!(seen.slots.len(), 1, "what opens and closes it shows either way");
        let mut paint = rig.frames.take_paint().unwrap_or_default();
        paint.textures_delta.clear();
        let fades = paint.shapes.iter().filter_map(|clipped| if let Shape::Mesh(mesh) = &clipped.shape { Some(mesh.calc_bounds()) } else { None });
        let fades: Vec<Rect> = fades.collect();
        assert_eq!(fades.len(), usize::from(!is_open), "{fades:?}");
        assert!(fades.iter().all(|fade| (fade.bottom() - seen.slots[0].rect.top()).abs() < 1.0), "{fades:?}");
    }
}

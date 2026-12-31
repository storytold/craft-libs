//! A leaf's `Sizing::FillWidth`: the leaf takes the room its row leaves after the other members. In a `Stack` body
//! that scrolls along y the children that fill its height share what the view leaves, at least their content. A child
//! that fills a bounded room never takes less than its least; in an unbounded one it keeps its ideal.

use crate::collection::kit::{Count, List, Row as ListRow};
use craft_behavior::{Proposal, Sense};
use craft_ui::contract::{
    Common, Component, ContainerProps, Cx, Lazy, MeasureCx, MemoProps, MemoView, Props as _, Role, Scroll, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Sizing,
};
use craft_ui::layout::BodyLayout;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Fixture, Frames, MemoRun, is_measuring, last_frame_memo_runs, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Panel, PlainStyle, Probe, Seen};
use egui::{Pos2, Rect, Response, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The region, the first probe's rect and the second's, in a full-width row whose first member has `sizing`.
fn row(sizing: Sizing) -> (Rect, Rect, Rect) {
    let (first, second) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let region = Cell::new(Rect::NOTHING);
    let mut frames = Frames::new();
    frames.idle(5, |ui| {
        region.set(ui.available_rect_before_wrap());
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
            Probe::new(&first).sizing(sizing).id_salt("first").show(ui);
            Probe::new(&second).id_salt("second").show(ui);
        });
    });
    (region.get(), first.into_inner().rect, second.into_inner().rect)
}

#[trial]
fn a_fill_width_leaf_takes_the_room_its_row_leaves_and_a_content_leaf_does_not() {
    let (region, content, after_content) = row(Sizing::Content);
    let (_, fill, after_fill) = row(Sizing::FillWidth);
    assert!(after_content.max.x < region.center().x, "a content-sized leaf leaves the row's room empty: {after_content:?} in {region:?}");
    assert!(fill.width() > content.width() * 2.0, "the fill-width leaf takes the room: {fill:?} against {content:?}");
    assert!((after_fill.width() - after_content.width()).abs() < 1.0, "the member after it keeps its size");
    assert!(after_fill.min.x >= fill.max.x && after_fill.min.x > region.center().x, "the next member follows it at the row's end: {after_fill:?}");
}

/// What the container that fills holds in the `scrolled` rig: a probe at its least height, or a block this tall.
#[derive(Clone, Copy)]
pub(super) enum Held {
    Probe,
    Block(f32),
}

/// A `Stack` body that fills a 200 by 200 room, scrolling along y when `scrolls`, holding a block `fixed` tall, a leaf
/// that fills and a container that fills, holding `held`. Each frame sets `seen` to the view, the block, the leaf, the
/// container (each as shown, clipped to the view) and what it holds; `runs` counts the measuring runs of the
/// container's body.
pub(super) fn scrolled_fixture(fixed: f32, held: Held, scrolls: bool, seen: Rc<Cell<[Rect; 5]>>, runs: Rc<Cell<usize>>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let (leaf, inner) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let props = ContainerProps::new().sizing(Sizing::Fill);
        let props = if scrolls { props.scroll(Scroll::vertical()) } else { props };
        let body = Slab::new(props).id_salt("view").show(ui, |ui, _| {
            let block = Block::new(Vec2::new(40.0, fixed)).show(ui).rect;
            Probe::new(&leaf).sizing(Sizing::Fill).id_salt("leaf").show(ui);
            let held = Panel::new().sizing(Sizing::Fill).id_salt("held").show(ui, |ui, _| {
                if is_measuring(ui.ctx()) {
                    runs.set(runs.get() + 1);
                }
                match held {
                    Held::Probe => {
                        Probe::new(&inner).id_salt("inner").show(ui);
                        inner.borrow().rect
                    }
                    // The rect the body laid the block out in, not clipped to the view.
                    Held::Block(height) => {
                        Block::new(Vec2::new(40.0, height)).show(ui);
                        ui.min_rect()
                    }
                }
            });
            (block, held.output.rect, held.inner)
        });
        if let Some((block, held, content)) = body.inner {
            seen.set([body.output.rect, block, leaf.borrow().rect, held, content.unwrap_or(Rect::NOTHING)]);
        }
    });
    fixture.room(Vec2::splat(200.0)).settle();
    fixture
}

/// The view, the fixed block, the leaf, the container and what it holds, in the scrolling `scrolled_fixture` scrolled
/// to its end.
fn scrolled(fixed: f32, held: Held) -> [Rect; 5] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 5]));
    let mut fixture = scrolled_fixture(fixed, held, true, Rc::clone(&seen), Rc::new(Cell::new(0)));
    fixture.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))]);
    fixture.frame(vec![pointer::wheel(-10_000.0)]).settle();
    seen.get()
}

#[trial]
fn a_scrolled_stack_gives_its_fill_children_what_the_view_leaves_and_scrolls_past_their_least() {
    let [view, block, leaf, held, _] = scrolled(40.0, Held::Probe);
    let dump = format!("view {view:?}, block {block:?}, leaf {leaf:?}, held {held:?}");
    assert!(leaf.height() > 40.0 && (leaf.height() - held.height()).abs() < 1.0, "shorter content: the fill children share the rest: {dump}");
    assert!((held.bottom() - view.bottom()).abs() < 1.0, "shorter content: it reaches the view's end: {dump}");
    let [view, _, leaf, held, _] = scrolled(400.0, Held::Probe);
    let dump = format!("view {view:?}, leaf {leaf:?}, held {held:?}");
    assert!((leaf.height() - 20.0).abs() < 1.0 && (held.height() - 20.0).abs() < 1.0, "longer content: the fill children at their least: {dump}");
    assert!((held.bottom() - view.bottom()).abs() < 1.0, "longer content: the view scrolls to the end of the last one: {dump}");
    // A container whose own content is taller than the view lays it out whole, and the view scrolls to its end.
    const TALL: f32 = 300.0;
    let [view, _, _, held, content] = scrolled(40.0, Held::Block(TALL));
    let dump = format!("view {view:?}, held {held:?}, content {content:?}");
    assert!((content.height() - TALL).abs() < 0.5, "a taller container keeps its content height: {dump}");
    assert!((content.bottom() - view.bottom()).abs() < 1.0, "nothing in it is cut: the view scrolls to the content's end: {dump}");
    assert!((held.bottom() - view.bottom()).abs() < 1.0, "the container reaches the view's end: {dump}");
}

/// In a `Stack` body 200 by 200 that scrolls along y, a block `fixed` tall over a row that fills the height holding a
/// padded container that fills it, with a 16-high footer under its body and in its body a leaf that fills: the view, the container and the leaf, as shown
/// after scrolling to the end.
fn footed(fixed: f32) -> [Rect; 3] {
    use craft_ui::contract::{FooterRegion, Pad};
    let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let leaf = RefCell::new(Seen::default());
        let body = Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical())).id_salt("view").show(ui, |ui, _| {
            Block::new(Vec2::new(40.0, fixed)).show(ui);
            // As a mixer's strip: the container stands in a row that fills the height, so its own height is the row's.
            Panel::new()
                .layout(BodyLayout::row())
                .sizing(Sizing::FillHeight)
                .id_salt("row")
                .show(ui, |ui, _| {
                    let props = ContainerProps::new().sizing(Sizing::FillHeight).footer(FooterRegion::new()).pad(Pad::Regular);
                    Slab::new(props).id_salt("footed").show(ui, |ui, _| {
                        Probe::new(&leaf).sizing(Sizing::Fill).id_salt("leaf").show(ui);
                    })
                })
                .inner
        });
        if let Some(Some(footed)) = body.inner {
            shown.set([body.output.rect, footed.output.rect, leaf.borrow().rect]);
        }
    });
    fixture.room(Vec2::splat(200.0)).settle();
    fixture.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))]);
    fixture.frame(vec![pointer::wheel(-10_000.0)]).settle();
    seen.get()
}

#[trial]
fn a_container_that_fills_a_scrolled_stack_keeps_its_footer_inside_it_and_in_the_scroll_range() {
    const FOOTER: f32 = 16.0;
    for fixed in [40.0, 400.0] {
        let [view, footed, leaf] = footed(fixed);
        let dump = format!("block {fixed}: view {view:?}, container {footed:?}, leaf {leaf:?}");
        assert!(leaf.bottom() + FOOTER <= footed.bottom() + 0.5, "the footer lies under the leaf, inside the container: {dump}");
        assert!((footed.bottom() - view.bottom()).abs() < 1.0, "the view scrolls to the container's end, footer and all: {dump}");
    }
}

/// A `Stretch`'s ideal width, least width and height.
pub(super) const IDEAL: f32 = 300.0;
const LEAST: f32 = 40.0;
pub(super) const LINE: f32 = 20.0;

/// How many measures of each proposal a `Stretch` answered in measuring runs.
#[derive(Default)]
pub(super) struct Asked {
    ideal: Cell<usize>,
    min: Cell<usize>,
}

/// A leaf `IDEAL` wide that narrows to `LEAST`, whatever its room; it counts the measures it answers in measuring runs.
#[derive(Component)]
pub(super) struct Stretch<'a> {
    #[common]
    common: Common,
    seen: &'a RefCell<Seen>,
    asked: &'a Asked,
    track_input: bool,
}

impl<'a> Stretch<'a> {
    pub(super) fn new(seen: &'a RefCell<Seen>, asked: &'a Asked) -> Self {
        Stretch { common: Common::new(), seen, asked, track_input: false }
    }
}

impl Component for Stretch<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: StretchStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.track_input {
            let _ = cx.column_room();
        }
        let (count, width) = if cx.proposal == Proposal::Min { (&self.asked.min, LEAST) } else { (&self.asked.ideal, IDEAL) };
        if is_measuring(cx.ui.ctx()) {
            count.set(count.get() + 1);
        }
        Vec2::new(width, LINE)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.seen.borrow_mut().rect = cx.rect;
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_nested_body_reuses_a_settled_transcript_and_remeasures_after_its_room_changes() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let asked = Rc::new(Asked::default());
    let sweeps = Rc::new(Cell::new(0));
    let (shown, counts, swept) = (Rc::clone(&seen), Rc::clone(&asked), Rc::clone(&sweeps));
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("outer").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("inner").show(ui, |ui, _| {
                if is_measuring(ui.ctx()) {
                    swept.set(swept.get() + 1);
                }
                let mut child = Stretch::new(&shown, &counts);
                child.track_input = true;
                child.sizing(Sizing::FillWidth).id_salt("child").show(ui);
            });
        });
    });
    // The measures the child answered in measuring runs.
    let measured = |asked: &Asked| asked.ideal.get() + asked.min.get();
    fixture.room(Vec2::new(240.0, 100.0)).settle();
    assert!(sweeps.get() > 0 && measured(&asked) > 0, "the first layout measures the nested body");
    let before = seen.borrow().rect;
    sweeps.set(0);
    asked.ideal.set(0);
    asked.min.set(0);
    fixture.idle(3);
    assert_eq!(sweeps.get(), 0, "a kept transcript skips nested measuring sweeps");
    assert_eq!(measured(&asked), 0, "recorded inputs need no new measure on idle");
    assert_eq!(seen.borrow().rect, before, "replay keeps the same geometry");
    fixture.room(Vec2::new(140.0, 100.0)).settle();
    assert!(sweeps.get() > 0 && measured(&asked) > 0, "a changed room takes the measuring fallback");
    let after = seen.borrow().rect;
    assert!((before.width() - after.width()).abs() > 0.5, "the changed input updates geometry: {before:?} -> {after:?}");
}

/// The rect of a row that fills a room `width` wide, scrolling along x when `scrolls`, and of the `Stretch` that fills
/// its width alone in it.
fn stretched(width: f32, scrolls: bool) -> (Rect, Rect) {
    let (seen, row) = (Rc::new(RefCell::new(Seen::default())), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown, shown_row) = (Rc::clone(&seen), Rc::clone(&row));
    let mut fixture = Fixture::new(move |ui| {
        let asked = Asked::default();
        let props = ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth);
        let props = if scrolls { props.scroll(Scroll::horizontal()) } else { props };
        let body = Slab::new(props).id_salt("row").show(ui, |ui, _| {
            Stretch::new(&shown, &asked).sizing(Sizing::FillWidth).id_salt("stretch").show(ui);
        });
        shown_row.set(body.output.rect);
    });
    fixture.room(Vec2::new(width, 100.0)).settle();
    let leaf = seen.borrow().rect;
    (row.get(), leaf)
}

/// In a content-sized row beside a probe three lines high: the probe's rect, that of a container that fills and that
/// of a `Stretch` that fills.
fn in_line() -> [Rect; 3] {
    let (tall, leaf) = (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())));
    let held = Rc::new(Cell::new(Rect::NOTHING));
    let (shown_tall, shown_leaf, shown_held) = (Rc::clone(&tall), Rc::clone(&leaf), Rc::clone(&held));
    let mut fixture = Fixture::new(move |ui| {
        let asked = Asked::default();
        Panel::new().layout(BodyLayout::row()).id_salt("line").show(ui, |ui, _| {
            Probe::new(&shown_tall).size(Vec2::new(40.0, 3.0 * LINE)).id_salt("tall").show(ui);
            let container = Panel::new().sizing(Sizing::Fill).id_salt("held").show(ui, |ui, _| {
                Block::new(Vec2::new(40.0, LINE)).show(ui);
            });
            shown_held.set(container.output.rect);
            Stretch::new(&shown_leaf, &asked).sizing(Sizing::Fill).id_salt("leaf").show(ui);
        });
    });
    fixture.room(Vec2::splat(800.0)).settle();
    [tall.borrow().rect, held.get(), leaf.borrow().rect]
}

#[trial]
fn a_fill_child_fills_a_bounded_room_down_to_its_least_and_keeps_its_ideal_in_an_unbounded_one() {
    let (row, leaf) = stretched(200.0, false);
    assert!((leaf.width() - row.width()).abs() < 0.5 && leaf.width() < IDEAL, "below its ideal it fills the row: {leaf:?} in {row:?}");
    let (row, leaf) = stretched(30.0, false);
    assert!((leaf.width() - LEAST).abs() < 0.5, "below its least it keeps its least: {leaf:?} in {row:?}");
    let (row, leaf) = stretched(200.0, true);
    assert!((leaf.width() - IDEAL).abs() < 0.5, "in a row that scrolls it keeps its ideal: {leaf:?} in {row:?}");
    let [tall, held, leaf] = in_line();
    let dump = format!("tall {tall:?}, container {held:?}, leaf {leaf:?}");
    assert!((leaf.height() - tall.height()).abs() < 0.5, "the leaf that fills spans the row's line: {dump}");
    assert!((held.height() - tall.height()).abs() < 0.5, "the container that fills spans the row's line as the leaf does: {dump}");
}

/// The leaves of the `measured` rig.
const LEAVES: [&str; 2] = ["first", "second"];

#[trial]
fn fill_children_measure_once_per_sweep() {
    for (layout, sizing, name) in [(BodyLayout::stack(), Sizing::Fill, "stack"), (BodyLayout::row(), Sizing::FillWidth, "row")] {
        let leaves = Rc::new([Asked::default(), Asked::default()]);
        let sweeps = Rc::new(Cell::new(0_usize));
        let (shown, swept) = (Rc::clone(&leaves), Rc::clone(&sweeps));
        let mut fixture = Fixture::new(move |ui| {
            let sink = RefCell::new(Seen::default());
            Panel::new().layout(layout.clone()).sizing(Sizing::Fill).id_salt("body").show(ui, |ui, _| {
                // The body's content runs once per sweep of its measuring runs.
                if is_measuring(ui.ctx()) {
                    swept.set(swept.get() + 1);
                }
                for (asked, salt) in shown.iter().zip(LEAVES) {
                    Stretch::new(&sink, asked).sizing(sizing).id_salt(salt).show(ui);
                }
                Panel::new().sizing(Sizing::Fill).id_salt("held").show(ui, |ui, _| {
                    Block::new(Vec2::new(40.0, LINE)).show(ui);
                });
            });
        });
        fixture.room(Vec2::splat(400.0)).settle();
        let swept = sweeps.get();
        for asked in leaves.iter() {
            let (ideal, min) = (asked.ideal.get(), asked.min.get());
            assert!(ideal == swept, "{name}: {ideal} ideal measures of a fill leaf over {swept} sweeps");
            assert!(min >= 1 && 2 * min <= swept, "{name}: a fill leaf's least asked {min} times over {swept} sweeps, not once per first sweep");
            asked.ideal.set(0);
            asked.min.set(0);
        }
        sweeps.set(0);
        fixture.idle(3);
        for asked in leaves.iter() {
            let (ideal, min) = (asked.ideal.get(), asked.min.get());
            assert!(ideal == 0 && min == 0, "{name}: unchanged inputs measured a fill leaf again: {ideal} ideal, {min} least");
        }
        assert_eq!(sweeps.get(), 0, "{name}: unchanged inputs ran the body's measuring run");
    }
}

/// The rects of the two `Stretch`es that fill a 400-wide row after a probe 40 wide, with `weights` (`None` sets no
/// weight), and the settled fixture; `asked` counts their measures.
fn weighted(weights: [Option<f32>; 2], asked: Rc<[Asked; 2]>) -> ([Rect; 2], Fixture) {
    let seen = Rc::new([RefCell::new(Seen::default()), RefCell::new(Seen::default())]);
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let fixed = RefCell::new(Seen::default());
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
            Probe::new(&fixed).size(Vec2::new(40.0, LINE)).id_salt("fixed").show(ui);
            for ((seen, asked), (weight, salt)) in shown.iter().zip(asked.iter()).zip(weights.into_iter().zip(LEAVES)) {
                let leaf = Stretch::new(seen, asked).sizing(Sizing::FillWidth).id_salt(salt);
                let leaf = if let Some(weight) = weight { leaf.fill_weight(weight) } else { leaf };
                leaf.show(ui);
            }
        });
    });
    fixture.room(Vec2::new(400.0, 100.0)).settle();
    let rects = [seen[0].borrow().rect, seen[1].borrow().rect];
    (rects, fixture)
}

#[trial]
fn children_that_fill_share_the_room_by_their_weights() {
    let fresh = || Rc::new([Asked::default(), Asked::default()]);
    let ([even_a, even_b], _) = weighted([None, None], fresh());
    let even = even_a.width() + even_b.width();
    assert!((even_a.width() - even_b.width()).abs() < 1.0, "unweighted children share equally: {even_a:?}, {even_b:?}");

    let asked = fresh();
    let ([a, b], mut fixture) = weighted([Some(55.0), Some(45.0)], Rc::clone(&asked));
    let dump = format!("{a:?}, {b:?}");
    assert!((a.width() - b.width() * 55.0 / 45.0).abs() < 1.0, "weights 55 and 45 split the room 55 : 45: {dump}");
    assert!((a.width() + b.width() - even).abs() < 1.0, "weighted children share the same room the unweighted ones do: {dump}");
    assert!(a.max.x <= b.min.x + 0.5, "the second follows the first: {dump}");
    for asked in asked.iter() {
        asked.ideal.set(0);
        asked.min.set(0);
    }
    fixture.idle(3);
    assert!(asked.iter().all(|asked| asked.ideal.get() == 0 && asked.min.get() == 0), "a settled weighted row measures nothing again");

    for weights in [[Some(0.0), Some(f32::NAN)], [Some(-3.0), Some(f32::INFINITY)], [Some(2.0), Some(2.0)]] {
        let ([a, b], _) = weighted(weights, fresh());
        let dump = format!("{weights:?}: {a:?}, {b:?} against {even_a:?}, {even_b:?}");
        assert!((a.width() - even_a.width()).abs() < 1.0 && (b.width() - even_b.width()).abs() < 1.0, "the equal split: {dump}");
    }
}

thread_local! {
    /// The rects the two `Stretch`es of `light_and_heavy` took in their last run.
    static LIGHT_AND_HEAVY: [RefCell<Seen>; 2] = Default::default();
}

/// A view whose content is the two `Stretch`es of `light_and_heavy`.
#[derive(MemoProps)]
struct LightAndHeavy {
    heavy: f32,
}

fn light_and_heavy_view(props: &mut LightAndHeavy, ui: &mut egui::Ui) {
    light_and_heavy(ui, props.heavy);
}

/// Two `Stretch`es that fill the width, weighted 1 and `heavy`.
fn light_and_heavy(ui: &mut egui::Ui, heavy: f32) {
    LIGHT_AND_HEAVY.with(|seen| {
        for ((seen, weight), salt) in seen.iter().zip([1.0, heavy]).zip(LEAVES) {
            let asked = Asked::default();
            Stretch::new(seen, &asked).sizing(Sizing::FillWidth).fill_weight(weight).id_salt(salt).show(ui);
        }
    });
}

/// A leaf that fills the width and wraps: it is `IDEAL` wide at most and `LEAST` at least, and its height grows as its
/// room narrows, `IDEAL * LINE / width` at the width it is offered.
#[derive(Component)]
struct Wrapping<'a> {
    #[common]
    common: Common,
    seen: &'a RefCell<Seen>,
}

impl Component for Wrapping<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: WrappingStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if cx.proposal == Proposal::Min {
            return Vec2::new(LEAST, IDEAL * LINE / LEAST);
        }
        let width = cx.room.unwrap_or(IDEAL).clamp(LEAST, IDEAL);
        Vec2::new(width, IDEAL * LINE / width)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if !is_measuring(&cx.response.ctx) {
            self.seen.borrow_mut().rect = cx.rect;
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

thread_local! {
    /// The rects the two `Wrapping` leaves of `two_wrapping` took in their last run.
    static TWO_WRAPPING: [RefCell<Seen>; 2] = Default::default();
    /// The fill weights of the two `Wrapping` leaves of `two_wrapping`.
    static TWO_WRAPPING_WEIGHTS: Cell<[f32; 2]> = const { Cell::new([1.0, 1.0]) };
}

/// A view whose content is the two leaves of `two_wrapping`.
#[derive(MemoProps)]
struct TwoWrapping {
    version: u32,
}

fn two_wrapping_view(_: &mut TwoWrapping, ui: &mut egui::Ui) {
    two_wrapping(ui);
}

/// Two `Wrapping` leaves that fill the width, with the weights in `TWO_WRAPPING_WEIGHTS`.
fn two_wrapping(ui: &mut egui::Ui) {
    let weights = TWO_WRAPPING_WEIGHTS.with(Cell::get);
    TWO_WRAPPING.with(|seen| {
        for ((seen, salt), weight) in seen.iter().zip(LEAVES).zip(weights) {
            Wrapping { common: Common::new(), seen }.sizing(Sizing::FillWidth).fill_weight(weight).id_salt(salt).show(ui);
        }
    });
}

/// The rects of the two `Stretch`es of `light_and_heavy` and of the probe after them in a 400-wide row, shown directly
/// or through a memoized view (`memo`), after the frames settle.
fn light_and_heavy_row(memo: bool) -> [Rect; 3] {
    let after = Rc::new(RefCell::new(Seen::default()));
    let shown_after = Rc::clone(&after);
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
            if memo {
                let _ = MemoView::new("view", LightAndHeavy { heavy: 20.0 }, light_and_heavy_view).show(ui);
            } else {
                light_and_heavy(ui, 20.0);
            }
            Probe::new(&shown_after).size(Vec2::new(30.0, LINE)).id_salt("after").show(ui);
        });
    });
    fixture.room(Vec2::new(400.0, 100.0)).settle();
    let [light, heavy] = LIGHT_AND_HEAVY.with(|seen| [seen[0].borrow().rect, seen[1].borrow().rect]);
    [light, heavy, after.borrow().rect]
}

/// A leaf that fills inside a memoized view keeps its least where its weighted share is less, as it does shown
/// directly: the light `Stretch`'s share of a 400-wide row beside one 20 times heavier is under its least. The heavy
/// one and the probe after them take the rects they take without the view.
#[trial]
fn a_leaf_that_fills_inside_a_memoized_view_keeps_its_least() {
    let direct = light_and_heavy_row(false);
    let memo = light_and_heavy_row(true);
    assert!((direct[0].width() - LEAST).abs() < 0.5, "shown directly the light leaf keeps its least: {direct:?}");
    assert!((memo[0].width() - LEAST).abs() < 0.5, "in the view the light leaf keeps its least: {memo:?}, {direct:?} without the view");
    for (index, (memo, direct)) in memo.iter().zip(&direct).enumerate().skip(1) {
        let close = memo.min.distance(direct.min) < 0.5 && memo.max.distance(direct.max) < 0.5;
        assert!(close, "rect {index} (the heavy leaf, then the probe after) is {memo:?} in the view, {direct:?} without it");
    }
}

/// A view whose content is `unsized_leaf`.
#[derive(MemoProps)]
struct UnsizedLeaf;

fn unsized_leaf_view(_: &mut UnsizedLeaf, ui: &mut egui::Ui) {
    unsized_leaf(ui);
}

/// The light `Stretch` of `light_and_heavy` with no sizing of its own.
fn unsized_leaf(ui: &mut egui::Ui) {
    LIGHT_AND_HEAVY.with(|seen| {
        Stretch::new(&seen[0], &Asked::default()).id_salt(LEAVES[0]).show(ui);
    });
}

/// The rects of `unsized_leaf` and of a `Stretch` 20 times heavier after it in the 400-wide row of an inspector field,
/// the first shown directly or through a memoized view (`memo`), after the frames settle.
fn inspector_field_row(memo: bool) -> [Rect; 2] {
    use craft_ui::contract::{LabelScheme, SideLabel};

    let mut fixture = Fixture::new(move |ui| {
        Slab::new(ContainerProps::new().labels(LabelScheme::Inspector)).id_salt("inspector").show(ui, |ui, _| {
            let field = Slab::new(ContainerProps::new().layout(BodyLayout::row()).label(SideLabel::new()));
            field.label("Name").id_salt("field").show(ui, |ui, _| {
                if memo {
                    let _ = MemoView::new("view", UnsizedLeaf, unsized_leaf_view).show(ui);
                } else {
                    unsized_leaf(ui);
                }
                LIGHT_AND_HEAVY.with(|seen| {
                    let asked = Asked::default();
                    let heavy = Stretch::new(&seen[1], &asked).sizing(Sizing::FillWidth).fill_weight(20.0);
                    heavy.id_salt(LEAVES[1]).show(ui);
                });
            });
        });
    });
    fixture.room(Vec2::new(480.0, 100.0)).settle();
    LIGHT_AND_HEAVY.with(|seen| [seen[0].borrow().rect, seen[1].borrow().rect])
}

/// A leaf with no sizing of its own in the row of an inspector field takes the rect it takes shown directly when a
/// memoized view shows it, and so does the leaf that fills the rest of the row.
#[trial]
fn a_leaf_without_sizing_in_an_inspector_field_takes_the_same_room_in_a_memoized_view() {
    let (direct, memo) = (inspector_field_row(false), inspector_field_row(true));
    assert!(direct[0].width() > LEAST && direct[1].width() > LEAST, "the row has room for both leaves: {direct:?}");
    for (index, (memo, direct)) in memo.iter().zip(&direct).enumerate() {
        let close = memo.min.distance(direct.min) < 0.5 && memo.max.distance(direct.max) < 0.5;
        assert!(close, "rect {index} (the leaf without sizing, then the heavy one) is {memo:?} in the view, {direct:?} without it");
    }
}

/// The row and the two `Wrapping` leaves in a 400-wide row that fills its width, the leaves shown directly or through a
/// memoized view (`memo`), after the frames settle.
fn wrapping_row(memo: bool) -> [Rect; 3] {
    weighted_wrapping_row(memo, [1.0, 1.0])
}

/// `wrapping_row` with the leaves' fill weights set to `weights`.
fn weighted_wrapping_row(memo: bool, weights: [f32; 2]) -> [Rect; 3] {
    TWO_WRAPPING_WEIGHTS.with(|cell| cell.set(weights));
    let row = Rc::new(Cell::new(Rect::NOTHING));
    let shown_row = Rc::clone(&row);
    let mut fixture = Fixture::new(move |ui| {
        let body = Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
            if memo {
                let _ = MemoView::new("view", TwoWrapping { version: 0 }, two_wrapping_view).show(ui);
            } else {
                two_wrapping(ui);
            }
        });
        shown_row.set(body.output.rect);
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    let [first, second] = TWO_WRAPPING.with(|seen| [seen[0].borrow().rect, seen[1].borrow().rect]);
    [row.get(), first, second]
}

/// A row whose filling leaves wrap, so their height follows the width their share gives them, is as tall shown
/// through a memoized view as shown directly, and the leaves take the same rects.
#[trial]
fn wrapping_leaves_inside_a_memoized_view_keep_the_rows_height() {
    let direct = wrapping_row(false);
    let memo = wrapping_row(true);
    for (index, (memo, direct)) in memo.iter().zip(&direct).enumerate() {
        let close = memo.min.distance(direct.min) < 0.5 && memo.max.distance(direct.max) < 0.5;
        assert!(close, "rect {index} (the row, then the two leaves) is {memo:?} in the view, {direct:?} without it");
    }
}

/// A filling leaf in a memoized view whose weighted share is less than its least keeps its least, as it does shown
/// directly.
#[trial]
fn a_memoized_filling_leaf_keeps_its_least_when_its_share_is_smaller() {
    let weights = [1.0, 19.0];
    let direct = weighted_wrapping_row(false, weights);
    let memo = weighted_wrapping_row(true, weights);
    assert!(direct[1].width() >= LEAST - 0.5, "shown directly the leaf keeps its least: {direct:?}");
    for (index, (memo, direct)) in memo.iter().zip(&direct).enumerate() {
        let close = memo.min.distance(direct.min) < 0.5 && memo.max.distance(direct.max) < 0.5;
        assert!(close, "rect {index} (the row, then the two leaves) is {memo:?} in the view, {direct:?} without it");
    }
}

/// A leaf that fills its body's main axis: `least` long at least along each axis, and as long as its room up to
/// `IDEAL`.
#[derive(Component)]
struct Floored<'a> {
    #[common]
    common: Common,
    least: f32,
    seen: &'a RefCell<Seen>,
}

impl Component for Floored<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FlooredStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if cx.proposal == Proposal::Min {
            return Vec2::splat(self.least);
        }
        Vec2::splat(cx.room.unwrap_or(IDEAL).min(IDEAL))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if !is_measuring(&cx.response.ctx) {
            self.seen.borrow_mut().rect = cx.rect;
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

thread_local! {
    /// The rect the `Floored` leaf of `one_floored_view` took in its last run.
    static ONE_FLOORED: RefCell<Seen> = RefCell::default();
    /// Whether the leaves of `one_floored_view` and `floored_body` fill a stack's height rather than a row's width.
    static FLOORED_STACK: Cell<bool> = const { Cell::new(false) };
}

/// A view whose content is one `Floored` leaf, `least` long at least, that fills its body's main axis.
#[derive(MemoProps)]
struct OneFloored {
    least: u32,
}

/// How a `Floored` leaf fills a stack (`stack`) or a row.
fn floored_sizing(stack: bool) -> Sizing {
    if stack { Sizing::Fill } else { Sizing::FillWidth }
}

fn one_floored_view(props: &mut OneFloored, ui: &mut egui::Ui) {
    let least = props.least as f32;
    let sizing = floored_sizing(FLOORED_STACK.with(Cell::get));
    ONE_FLOORED.with(|seen| {
        Floored { common: Common::new(), least, seen }.sizing(sizing).id_salt("floored").show(ui);
    });
}

/// A 400 by 400 body, a stack (`stack`) or a row, that fills its room: a `OneFloored` view whose leaf is `least` long
/// at least, then a `Floored` leaf with no least whose fill weight is `weight`. Both read their cells each frame.
fn floored_body(stack: bool, least: &Rc<Cell<u32>>, weight: &Rc<Cell<f32>>) -> Fixture {
    FLOORED_STACK.with(|cell| cell.set(stack));
    let (least, weight) = (Rc::clone(least), Rc::clone(weight));
    let after = RefCell::new(Seen::default());
    let (layout, sizing) = (if stack { BodyLayout::stack() } else { BodyLayout::row() }, floored_sizing(stack));
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().layout(layout.clone()).sizing(Sizing::Fill).id_salt("body").show(ui, |ui, _| {
            let _ = MemoView::new("view", OneFloored { least: least.get() }, one_floored_view).show(ui);
            Floored { common: Common::new(), least: 0.0, seen: &after }.sizing(sizing).fill_weight(weight.get()).id_salt("after").show(ui);
        });
    });
    fixture.room(Vec2::splat(400.0)).settle();
    fixture
}

/// The length of the `OneFloored` view's leaf along the main axis of a stack (`stack`) or a row.
fn floored_length(stack: bool) -> f32 {
    let rect = ONE_FLOORED.with(|seen| seen.borrow().rect);
    if stack { rect.height() } else { rect.width() }
}

/// A later sibling's fill weight that grows leaves the memoized view's leaf a share below its least: the body's first
/// sweep can take the view's kept measure, and the leaf still keeps its least.
#[trial]
fn a_memoized_filling_leaf_keeps_its_least_when_a_sibling_weight_grows() {
    for stack in [true, false] {
        let (least, weight) = (Rc::new(Cell::new(LEAST as u32)), Rc::new(Cell::new(1.0)));
        let mut fixture = floored_body(stack, &least, &weight);
        let before = floored_length(stack);
        assert!(before > LEAST + 1.0, "stack {stack}: an even share is longer than the least: {before}");
        weight.set(39.0);
        fixture.settle();
        let leaf = floored_length(stack);
        assert!(leaf >= LEAST - 0.5, "stack {stack}: the leaf keeps its least after the sibling's weight grows: {leaf}");
    }
}

/// New props of a memoized view that raise its filling leaf's least, while its share and its ideal answer stay the
/// same, make the leaf take the new least.
#[trial]
fn a_memoized_filling_leaf_takes_a_raised_least_from_new_props() {
    for stack in [true, false] {
        let (least, weight) = (Rc::new(Cell::new(1)), Rc::new(Cell::new(39.0)));
        let mut fixture = floored_body(stack, &least, &weight);
        let before = floored_length(stack);
        assert!(before < LEAST - 1.0, "stack {stack}: the share is shorter than the raised least will be: {before}");
        least.set(LEAST as u32);
        fixture.settle();
        let leaf = floored_length(stack);
        assert!(leaf >= LEAST - 0.5, "stack {stack}: the leaf takes its raised least: {leaf}");
    }
}

/// A view whose content is one content-sized block: it fills nothing its body shares.
#[derive(MemoProps)]
struct RigidContent {
    version: u32,
}

/// A memoized view whose content fills nothing replays when a sibling's new weight gives the body a new share: its
/// layout does not read the share.
#[trial]
fn a_memoized_view_that_fills_nothing_replays_when_the_share_changes() {
    for stack in [true, false] {
        let weight = Rc::new(Cell::new(1.0_f32));
        let shown = Rc::clone(&weight);
        let (after, other) = (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())));
        let (seen, seen_other) = (Rc::clone(&after), Rc::clone(&other));
        let (layout, sizing) = (if stack { BodyLayout::stack() } else { BodyLayout::row() }, floored_sizing(stack));
        let mut fixture = Fixture::new(move |ui| {
            Panel::new().layout(layout.clone()).sizing(Sizing::Fill).id_salt("body").show(ui, |ui, _| {
                let _ = MemoView::new("rigid", RigidContent { version: 1 }, |_: &mut RigidContent, ui: &mut egui::Ui| {
                    Block::new(Vec2::new(40.0, 20.0)).show(ui);
                })
                .show(ui);
                Floored { common: Common::new(), least: 0.0, seen: &seen }.sizing(sizing).fill_weight(shown.get()).id_salt("after").show(ui);
                Floored { common: Common::new(), least: 0.0, seen: &seen_other }.sizing(sizing).id_salt("other").show(ui);
            });
        });
        let length = |rect: Rect| if stack { rect.height() } else { rect.width() };
        fixture.room(Vec2::splat(400.0)).settle();
        let before = length(other.borrow().rect);
        weight.set(3.0);
        fixture.frame(Vec::new());
        let now = length(other.borrow().rect);
        assert!(now < before - 1.0, "stack {stack}: the body's share changes: {before} then {now}");
        let runs = last_frame_memo_runs(fixture.ctx());
        let rigid: Vec<_> = runs.iter().filter(|(name, _, _)| name.contains("igid")).collect();
        assert!(
            !rigid.is_empty() && rigid.iter().all(|(_, _, run)| *run == MemoRun::Replayed),
            "stack {stack}: a new share replays the view: {runs:?}"
        );
    }
}

/// A view whose content is one `Stretch` leaf that fills the width.
#[derive(MemoProps)]
struct SharedStretch {
    version: u32,
}

/// Shows the leaf of `SharedStretch`, and returns its rect.
fn shared_stretch(_: &mut SharedStretch, ui: &mut egui::Ui) -> Rect {
    let (seen, asked) = (RefCell::new(Seen::default()), Asked::default());
    Stretch::new(&seen, &asked).sizing(Sizing::FillWidth).id_salt("stretch").show(ui).rect
}

/// The row and the `SharedStretch` leaf in a 400-wide row behind a side label, beside a body unit, the leaf shown
/// directly or through a memoized view (`memo`).
fn shared_stretch_row(memo: bool) -> [Rect; 2] {
    use craft_ui::contract::SideLabel;

    let seen = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Slab::new(ContainerProps::new().label(SideLabel::new()).sizing(Sizing::FillWidth)).label("Width").id_salt("labeled").show(ui, |ui, _| {
            let body = Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
                Panel::new().id_salt("body unit").show(ui, |ui, _| {
                    Block::new(Vec2::new(40.0, LINE)).show(ui);
                });
                let mut props = SharedStretch { version: 0 };
                if memo { MemoView::new("view", props, shared_stretch).show(ui).unwrap_or(Rect::NOTHING) } else { shared_stretch(&mut props, ui) }
            });
            shown.set([body.output.rect, body.inner.unwrap_or(Rect::NOTHING)]);
        });
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    seen.get()
}

/// The least-width probe of a labeled row does not count a filling leaf in a memoized view a second time, so the leaf
/// takes the share it takes shown directly.
#[trial]
fn a_least_width_probe_does_not_count_a_memoized_filling_leaf_again() {
    let [direct_row, direct] = shared_stretch_row(false);
    let [memo_row, memo] = shared_stretch_row(true);
    assert!(direct.width() > LEAST * 2.0, "the row leaves more than the leaf's minimum: {direct:?} in {direct_row:?}");
    assert!((memo_row.width() - direct_row.width()).abs() < 0.5, "both rows have the same room: {memo_row:?}, {direct_row:?}");
    assert!((memo.width() - direct.width()).abs() < 0.5, "the probe keeps the same fill share: {memo:?}, {direct:?}");
}

/// What fills the start of the `content_row` rig.
#[derive(Clone, Copy, Debug)]
enum First {
    /// A leaf that fills the width.
    Leaf,
    /// A fill-width container whose body holds that leaf.
    Held,
    /// A list that fills.
    List,
}

/// The row, what fills its start and the member after it, in a content-sized `Row` inside a content-sized `Stack`.
fn content_row(first: First) -> [Rect; 3] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (sink, after) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let asked = Asked::default();
        let rects = Panel::new().id_salt("column").show(ui, |ui, _| {
            let row = Panel::new().layout(BodyLayout::row()).id_salt("row").show(ui, |ui, _| {
                let leaf = |ui: &mut egui::Ui| Stretch::new(&sink, &asked).sizing(Sizing::FillWidth).id_salt("fill").show(ui).rect;
                let filled = match first {
                    First::Leaf => leaf(ui),
                    First::Held => Panel::new().sizing(Sizing::FillWidth).id_salt("held").show(ui, |ui, _| leaf(ui)).inner.unwrap_or(Rect::NOTHING),
                    First::List => List::new(SelectMode::None).id_salt("list").show_items(ui, &Count(8), &mut |_, _| ListRow::new()).response.rect,
                };
                let next = Probe::new(&after).size(Vec2::new(100.0, LINE)).id_salt("after").show(ui).rect;
                [filled, next]
            });
            let [filled, next] = row.inner.unwrap_or([Rect::NOTHING; 2]);
            [row.output.rect, filled, next]
        });
        out.set(rects.inner.unwrap_or([Rect::NOTHING; 3]));
    });
    fixture.room(Vec2::new(900.0, 400.0)).settle();
    seen.get()
}

// A row sized from its content gives a child that fills its width the width it measured, not the row's room: the
// member after it follows it, and both stay inside the row.
#[trial]
fn a_fill_child_of_a_content_sized_row_takes_its_measured_width_and_the_next_member_follows_it() {
    for first in [First::Leaf, First::Held, First::List] {
        let [row, fill, after] = content_row(first);
        assert!(fill.width() > 0.0, "{first:?}: the fill child shows: {fill:?}");
        assert!(fill.max.x <= after.min.x + 0.5, "{first:?}: the member after the fill child follows it: {fill:?}, {after:?}");
        assert!(row.contains_rect(fill) && row.contains_rect(after), "{first:?}: both stay inside the row {row:?}: {fill:?}, {after:?}");
    }
    let [_, leaf, _] = content_row(First::Held);
    assert!(leaf.width() >= IDEAL - 0.5, "the held leaf shows at least its ideal: {leaf:?}");
}

/// The row, what fills its start and the member after it, in a fill-width `Row` inside a content-sized column that a
/// block `wide` across widens; inside a fill-width `Stack` there when `held`.
fn fill_row_in_content_column(wide: f32, held: bool) -> [Rect; 3] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (sink, after) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
        let asked = Asked::default();
        let rects = Panel::new().id_salt("column").show(ui, |ui, _| {
            Block::new(Vec2::new(wide, LINE)).show(ui);
            let row = |ui: &mut egui::Ui| {
                let row = Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
                    let filled = Stretch::new(&sink, &asked).sizing(Sizing::FillWidth).id_salt("fill").show(ui).rect;
                    let next = Probe::new(&after).size(Vec2::new(100.0, LINE)).id_salt("after").show(ui).rect;
                    [filled, next]
                });
                let [filled, next] = row.inner.unwrap_or([Rect::NOTHING; 2]);
                [row.output.rect, filled, next]
            };
            if held {
                Panel::new().sizing(Sizing::FillWidth).id_salt("held").show(ui, |ui, _| row(ui)).inner.unwrap_or([Rect::NOTHING; 3])
            } else {
                row(ui)
            }
        });
        out.set(rects.inner.unwrap_or([Rect::NOTHING; 3]));
    });
    fixture.room(Vec2::new(1200.0, 400.0)).settle();
    seen.get()
}

// A fill-width row in a column sized from its content (a popup's) shares the width the column settles on: its child
// that fills leaves the room of the members after it, which stay inside the row, whether the column settles on the
// row's own content width or wider, and whether the row sits in the column or in a fill-width stack there.
#[trial]
fn a_fill_width_row_in_a_content_sized_column_keeps_the_member_after_its_fill_child_inside_it() {
    for wide in [0.0, IDEAL * 2.0] {
        for held in [false, true] {
            let [row, fill, after] = fill_row_in_content_column(wide, held);
            assert!(fill.width() > 0.0, "{wide} {held}: the fill child shows: {fill:?}");
            assert!(fill.max.x <= after.min.x + 0.5, "{wide} {held}: the member after the fill child follows it: {fill:?}, {after:?}");
            assert!(row.contains_rect(fill) && row.contains_rect(after), "{wide} {held}: both stay inside the row {row:?}: {fill:?}, {after:?}");
        }
    }
}

/// A reveal of a rect a scroll body's view already shows moves nothing, so it asks for no second pass: a part that
/// asks every frame must not make every frame run twice (egui's "request_discard has been called N frames in a row").
#[trial]
fn a_reveal_of_a_rect_in_a_scroll_bodys_view_runs_no_second_pass() {
    let owner = egui::Id::unique("revealed body");
    let mut frames = Frames::new();
    let mut show = |ui: &mut egui::Ui| {
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical());
        Slab::new(props).id(owner).show(ui, |ui, _| {
            Block::new(Vec2::new(40.0, 600.0)).show(ui);
        });
    };
    frames.idle(4, &mut show);
    let idle = frames.frame(vec![], &mut show);
    for _ in 0..3 {
        craft_ui::testing::contract::queue_reveal(&frames.ctx, owner, Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(20.0, 20.0)));
        assert_eq!(frames.frame(vec![], &mut show), idle, "a reveal of a rect in view runs no extra pass");
    }
}

#[trial]
fn a_native_widget_can_reveal_itself_in_a_scroll_body() {
    let owner = egui::Id::unique("native widget scroll owner");
    let reveal = Cell::new(false);
    let mut frames = Frames::new();
    let mut show = |ui: &mut egui::Ui| {
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical());
        Slab::new(props).id(owner).show(ui, |ui, body| {
            Block::new(Vec2::new(40.0, 900.0)).show(ui);
            let response = ui.button("Native button");
            if reveal.get() {
                body.reveal_widget(&response);
            }
        });
    };
    frames.idle(4, &mut show);
    let before = craft_ui::contract::scroll_position(&frames.ctx, owner).y;
    reveal.set(true);
    frames.idle(4, &mut show);
    assert!(craft_ui::contract::scroll_position(&frames.ctx, owner).y > before);
}

thread_local! {
    /// The rects of the two lists of `two_lists`, of its last block and of row 5 of each list, as their last run showed
    /// them.
    static TWO_LISTS: &'static [Cell<Rect>; 5] = Box::leak(Box::new(std::array::from_fn(|_| Cell::new(Rect::NOTHING))));
}

/// A view whose content is the filling `Stack` of `two_lists`.
#[derive(MemoProps)]
struct TwoLists {
    version: u32,
}

fn two_lists_view(_: &mut TwoLists, ui: &mut egui::Ui) {
    two_lists(ui);
}

/// A filling `Stack` holding a block, a list of 40 rows that fills, a block, a second such list and a block.
fn two_lists(ui: &mut egui::Ui) {
    let seen = TWO_LISTS.with(|seen| *seen);
    Panel::new().sizing(Sizing::Fill).id_salt("stack").show(ui, |ui, _| {
        Block::new(Vec2::new(40.0, 20.0)).show(ui);
        let first = List::new(SelectMode::None).id_salt("first").show_items(ui, &Count(40), &mut |key, _| {
            if *key == 5 { ListRow::new().record_rect(&seen[2]) } else { ListRow::new() }
        });
        seen[0].set(first.response.rect);
        Block::new(Vec2::new(40.0, 20.0)).show(ui);
        let second = List::new(SelectMode::None).id_salt("second").show_items(ui, &Count(40), &mut |key, _| {
            if *key == 5 { ListRow::new().record_rect(&seen[3]) } else { ListRow::new() }
        });
        seen[1].set(second.response.rect);
        seen[4].set(Block::new(Vec2::new(40.0, 20.0)).show(ui).rect);
    });
}

/// The view, the two lists, the last block and row 5 of each list (in view before and after a 60 px scroll), in a 200-wide `Stack` body `height` tall that
/// scrolls along y and holds `two_lists`, through a memoized view when `memo`; after the frames settle and after a wheel
/// over the first list.
fn two_lists_in_scrolled_body(memo: bool, height: f32) -> ([Rect; 6], [Rect; 6]) {
    let view = Rc::new(Cell::new(Rect::NOTHING));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let body = Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical())).id_salt("view").show(ui, |ui, _| {
            if memo {
                let _ = MemoView::new("lists", TwoLists { version: 0 }, two_lists_view).show(ui);
            } else {
                two_lists(ui);
            }
        });
        shown.set(body.output.rect);
    });
    fixture.room(Vec2::new(200.0, height)).settle();
    let read = || TWO_LISTS.with(|seen| [view.get(), seen[0].get(), seen[1].get(), seen[4].get(), seen[2].get(), seen[3].get()]);
    let settled = read();
    fixture.frame(vec![pointer::moved(settled[1].center())]);
    fixture.frame(vec![pointer::wheel(-60.0)]).settle();
    (settled, read())
}

/// Two lists that fill a `Stack` share the room the blocks beside them leave, inside a memoized view in a body that
/// scrolls as directly, and each scrolls its own rows. In a room shorter than the blocks and the lists' least, every
/// part still follows the one before it.
#[trial]
fn two_filling_lists_in_a_stack_share_its_room_and_scroll_their_own_rows() {
    for memo in [false, true] {
        let ([view, first, second, last, first_row, second_row], [_, _, _, _, first_row_after, second_row_after]) =
            two_lists_in_scrolled_body(memo, 400.0);
        let dump = format!("memo {memo}: view {view:?}, lists {first:?} {second:?}, last block {last:?}");
        assert!(first.height() > 60.0 && (first.height() - second.height()).abs() < 1.0, "the lists share the room: {dump}");
        assert!(view.contains_rect(first) && view.contains_rect(second), "both lists show in the view: {dump}");
        assert!(second.top() >= first.bottom() && last.top() >= second.bottom(), "each part follows the one before it: {dump}");
        assert!(view.contains_rect(last), "the last block shows in the view: {dump}");
        assert!(first_row_after.top() < first_row.top(), "the wheel scrolls the first list's rows: {first_row:?} then {first_row_after:?} ({dump})");
        assert_eq!(second_row_after, second_row, "the second list's rows stay where they were: {dump}");
        let ([view, first, second, last, ..], _) = two_lists_in_scrolled_body(memo, 50.0);
        let dump = format!("memo {memo}, short room: view {view:?}, lists {first:?} {second:?}, last block {last:?}");
        assert!(second.top() >= first.bottom() - 0.5 && last.top() >= second.bottom() - 0.5, "nothing overlaps: {dump}");
    }
}

/// Content that only a real run shows (what waits for a canvas's space, which a measuring run does not have) measures
/// the same without it each time: a leaf and a list that fills, alone in a `Stack`, ask for no second pass once
/// settled.
#[trial]
fn content_only_a_real_run_shows_settles_to_one_pass_a_frame() {
    for list in [false, true] {
        let shown = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&shown);
        let mut fixture = Fixture::new(move |ui| {
            Panel::new().sizing(Sizing::Fill).id_salt("stack").show(ui, |ui, _| {
                if is_measuring(ui.ctx()) {
                    return;
                }
                seen.set(if list {
                    List::new(SelectMode::None).id_salt("list").show_items(ui, &Count(3), &mut |_, _| ListRow::new()).response.rect
                } else {
                    Block::new(Vec2::new(40.0, 20.0)).show(ui).rect
                });
            });
        });
        fixture.room(Vec2::new(200.0, 200.0)).settle();
        let passes: Vec<usize> = (0..6).map(|_| fixture.idle(1).passes()).collect();
        assert!(shown.get().height() > 0.0, "list {list}: the content shows: {:?}", shown.get());
        assert_eq!(passes, [1; 6], "list {list}: each settled frame runs one pass");
    }
}

/// A list only the real runs showed, above a block that follows it, counts in the `Stack` in the first frame a
/// measuring run shows it too, with nothing else changed: it leaves the block its room there.
#[trial]
fn content_only_a_real_run_showed_counts_once_a_measuring_run_shows_it() {
    let (waits, block) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(Rect::NOTHING)));
    let (gate, seen) = (Rc::clone(&waits), Rc::clone(&block));
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().sizing(Sizing::Fill).id_salt("stack").show(ui, |ui, _| {
            if !(gate.get() && is_measuring(ui.ctx())) {
                List::new(SelectMode::None).id_salt("list").show_items(ui, &Count(40), &mut |_, _| ListRow::new());
            }
            seen.set(Block::new(Vec2::new(40.0, 20.0)).show(ui).rect);
        });
    });
    fixture.room(Vec2::new(200.0, 200.0)).settle();
    fixture.idle(4);
    waits.set(false);
    fixture.idle(1);
    let rect = block.get();
    assert!(rect.min.y > 100.0 && rect.max.y <= 200.5, "the list takes the room the block leaves: {rect:?}");
}

/// A list that fills, switched on above a block in a settled `Stack`, is measured in the frame it first shows in: it
/// leaves the block its room there. The frames after it run one pass.
#[trial]
fn a_list_switched_on_in_a_stack_is_measured_in_its_first_frame() {
    let (on, block) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(Rect::NOTHING)));
    let (shows, seen) = (Rc::clone(&on), Rc::clone(&block));
    let mut fixture = Fixture::new(move |ui| {
        Panel::new().sizing(Sizing::Fill).id_salt("stack").show(ui, |ui, _| {
            if shows.get() {
                List::new(SelectMode::None).id_salt("list").show_items(ui, &Count(40), &mut |_, _| ListRow::new());
            }
            seen.set(Block::new(Vec2::new(40.0, 20.0)).show(ui).rect);
        });
    });
    fixture.room(Vec2::new(200.0, 200.0)).settle();
    fixture.idle(2);
    assert!(block.get().min.y < 20.0, "the block starts the stack: {:?}", block.get());
    on.set(true);
    fixture.idle(1);
    let first = block.get();
    assert!(first.min.y > 100.0 && first.max.y <= 200.5, "the list takes the room the block leaves: {first:?}");
    fixture.settle();
    let passes: Vec<usize> = (0..4).map(|_| fixture.idle(1).passes()).collect();
    assert_eq!((block.get(), passes), (first, vec![1; 4]), "nothing moves after it, in one pass a frame");
}

#[trial]
fn an_out_of_view_lazy_unit_keeps_its_extent_when_the_row_shrinks() {
    let first = Rc::new(RefCell::new(Seen::default()));
    let last = Rc::new(RefCell::new(Seen::default()));
    let end = Rc::new(Cell::new(Rect::NOTHING));
    let viewport = Rc::new(Cell::new(Rect::NOTHING));
    let skipped = Rc::new(Cell::new(false));
    let (shown_first, shown_last, shown_end) = (Rc::clone(&first), Rc::clone(&last), Rc::clone(&end));
    let shown_skipped = Rc::clone(&skipped);
    let shown_viewport = Rc::clone(&viewport);
    let mut fixture = Fixture::new(move |ui| {
        let view = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::horizontal());
        let view = Slab::new(view).id_salt("view").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("row").show(ui, |ui, _| {
                let asked = Asked::default();
                Lazy::new("first", IDEAL).show(ui, |ui| {
                    Stretch::new(&shown_first, &asked).id_salt("first").show(ui);
                });
                Block::new(Vec2::new(250.0, LINE)).show(ui);
                let last = Lazy::new("last", IDEAL).show(ui, |ui| {
                    Stretch::new(&shown_last, &asked).id_salt("last").show(ui);
                });
                if !is_measuring(ui.ctx()) && last.is_none() {
                    shown_skipped.set(true);
                }
                shown_end.set(Block::new(Vec2::new(LEAST, LINE)).show(ui).rect);
            });
        });
        shown_viewport.set(view.output.rect);
    });
    fixture.room(Vec2::new(1000.0, 100.0)).settle();
    let kept = last.borrow().rect.width();
    let wide = first.borrow().rect;
    let distance = end.get().left() - wide.right();
    assert!(kept > LEAST, "the second unit has a shown extent to keep");
    skipped.set(false);
    fixture.room(Vec2::new(200.0, 100.0)).settle();
    assert!(skipped.get(), "the remembered unit must be out of view when the row narrows");
    let narrowed = first.borrow().rect;
    assert!(
        narrowed.width() < wide.width() && narrowed.width() >= LEAST - 1.0,
        "the visible unit narrows from {wide:?} while its neighbour keeps its extent: {narrowed:?}"
    );
    let after = end.get().left() - narrowed.right();
    assert!((after - distance).abs() < 1.0, "the off-screen unit keeps its shown extent: {distance} -> {after}");
    fixture
        .frame(vec![
            pointer::moved(Pos2::new(100.0, 50.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(-10000.0, 0.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            },
        ])
        .settle();
    let reached = last.borrow().rect;
    let view = viewport.get();
    assert!(reached.width() > 0.0 && reached.intersects(view), "scrolling brings the kept neighbour into the view: {reached:?} in {view:?}");
    let trailing = end.get();
    assert!(
        trailing.left() >= reached.right() - 1.0,
        "the following child stays after the neighbour when it comes back into view: {reached:?}, {trailing:?}"
    );
}

/// A skipped child is fixed at its kept extent, so it needs no least-width probe as a live body would.
#[trial]
fn an_offscreen_lazy_extent_is_a_fixed_unit_in_the_rows_shrink() {
    let first = Rc::new(RefCell::new(Seen::default()));
    let last = Rc::new(RefCell::new(Seen::default()));
    let skipped = Rc::new(Cell::new(false));
    let (shown_first, shown_last, shown_skipped) = (first.clone(), last.clone(), skipped.clone());
    let mut fixture = Fixture::new(move |ui| {
        Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::horizontal())).id_salt("fixed view").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("fixed row").show(ui, |ui, _| {
                let asked = Asked::default();
                Stretch::new(&shown_first, &asked).id_salt("flexible").show(ui);
                Block::new(Vec2::new(250.0, LINE)).show(ui);
                let result = Lazy::new("kept", IDEAL).show(ui, |ui| {
                    Stretch::new(&shown_last, &asked).id_salt("kept child").show(ui);
                });
                if !is_measuring(ui.ctx()) && result.is_none() {
                    shown_skipped.set(true);
                }
            });
        });
    });
    fixture.room(Vec2::new(1000.0, 100.0)).settle();
    let kept = last.borrow().rect.width();
    assert!(kept > LEAST, "the last child was shown at its content width");
    fixture.room(Vec2::new(200.0, 100.0)).settle();
    assert!(skipped.get(), "the kept child is now off screen");
    assert!(first.borrow().rect.width() < IDEAL, "the visible child narrows around the fixed extent");
    assert!(craft_ui::testing::shrink_least_runs(fixture.ctx()).is_empty(), "an offscreen fixed extent needs no body least probe");
}

/// The automatic ids of the probes between the lazy units of a scrolling row in a room `width` wide, in the real run
/// of its settled frame, and the units it showed there. Narrowing the units in view brings later ones in, so the row
/// counts again further a number of times that depends on the width; each sweep it counts again for that gives the
/// probes' ids back.
fn reached_row(width: f32) -> (Vec<egui::Id>, Vec<bool>) {
    const UNITS: usize = 8;
    let ids = Rc::new(RefCell::new(Vec::new()));
    let shown = Rc::new(RefCell::new(vec![false; UNITS]));
    let (seen_ids, seen_shown) = (Rc::clone(&ids), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        let real = !is_measuring(ui.ctx());
        Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::horizontal())).id_salt("reach view").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("reach row").show(ui, |ui, _| {
                let asked = Asked::default();
                for unit in 0..UNITS {
                    let probe = RefCell::new(Seen::default());
                    Probe::new(&probe).size(Vec2::new(10.0, LINE)).show(ui);
                    let stretch = RefCell::new(Seen::default());
                    let ran = Lazy::new(("reach unit", unit), IDEAL).show(ui, |ui| {
                        Stretch::new(&stretch, &asked).id_salt(("reach stretch", unit)).show(ui);
                    });
                    if real {
                        seen_ids.borrow_mut().extend(probe.into_inner().id);
                        seen_shown.borrow_mut()[unit] = ran.is_some();
                    }
                }
            });
        });
    });
    fixture.room(Vec2::new(width, 100.0)).settle();
    ids.borrow_mut().clear();
    fixture.frame(vec![]);
    let ids = ids.borrow().clone();
    let shown = shown.borrow().clone();
    (ids, shown)
}

/// The probes of a scrolling row keep the ids they are derived from whether the row counts again further for the
/// units its narrowing brings into view, and how many times: at every width they are those of a room the row fits.
#[trial]
fn automatic_ids_in_a_row_that_counts_again_further_do_not_depend_on_its_width() {
    let (fits, all) = reached_row(4000.0);
    assert_eq!(fits.len(), 8, "every probe ran: {fits:?}");
    assert!(all.iter().all(|shown| *shown), "a room the row fits shows every unit: {all:?}");
    let distinct: std::collections::HashSet<_> = fits.iter().collect();
    assert_eq!(distinct.len(), fits.len(), "each probe has an id of its own: {fits:?}");
    for width in [500.0, 700.0, 900.0, 1300.0] {
        let (ids, shown) = reached_row(width);
        // At their ideal no more units than this start in the view; more show only when the row counted further.
        let at_ideal = (width / IDEAL).ceil() as usize;
        let count = shown.iter().filter(|shown| **shown).count();
        assert!(count > at_ideal, "at {width} narrowing brings more than {at_ideal} units into view: {shown:?}");
        assert_eq!(ids, fits, "at {width} the probes keep their automatic ids");
    }
}

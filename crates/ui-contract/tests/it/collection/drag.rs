//! Drags in a collection: the marquee from empty space, the scroll at an edge while a drag is held, and which button
//! drags rows.

use super::kit::{Count, Dismissed, ROW_H, Row, Words};
use super::review::PolicyList;
use super::table::Table;
use craft_behavior::{ItemSource, Selection, SelectionModel};
use craft_ui::contract::{
    Bind, CollectionEvent, CollectionProps, ContainerProps, DragScope, Lazy, PendingDrop, Props as _, ReorderRule, Scroll, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, scroll_position,
};
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, input, is_measuring, pointer, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(400.0, 240.0);
const COL: f32 = 100.0;
const PANEL: Vec2 = Vec2::new(300.0, 200.0);
/// What a drag held past an edge scrolls in one frame: four rows a second, the framework's full rate, at the 1/60 s a
/// trial frame takes.
const EDGE_STEP: f32 = 4.0 * ROW_H / 60.0;
/// Frames a drag is held at an edge while its scrolling is counted.
const HELD: usize = 6;

/// What a collection reported and where its rows were.
#[derive(Default)]
struct Scene {
    events: RefCell<Vec<CollectionEvent<usize, Dismissed>>>,
    rows: RefCell<Vec<(usize, Rect)>>,
    /// The first row the collection showed in its last frame.
    visible: Cell<usize>,
}

impl Scene {
    fn row(&self, key: usize) -> Rect {
        self.rows.borrow().iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect).expect("the row was shown")
    }

    /// The selection the reported changes make, applied in order.
    fn selected(&self) -> Vec<usize> {
        let mut selection = Selection::<usize>::default();
        for event in self.events.borrow().iter() {
            if let CollectionEvent::Selection { change, .. } = event {
                selection.apply(change.clone());
            }
        }
        selection.items
    }

    /// How far the rows have scrolled, up to a constant: a row wholly in view against where its index puts it.
    fn scrolled(&self) -> f32 {
        let key = self.visible.get() + 2;
        key as f32 * ROW_H - self.row(key).min.y
    }

    fn reorders(&self) -> usize {
        self.events.borrow().iter().filter(|event| matches!(event, CollectionEvent::Reorder(_))).count()
    }
}

/// A table of `source` where `ui` is, its rows and events noted in `scene`.
fn table_in(ui: &mut Ui, id: &'static str, props: CollectionProps, source: &dyn ItemSource<usize>, scene: &Scene) {
    let out = Table::new(props).id_salt(id).show_items(ui, source, &mut |key, cx| {
        let mut rows = scene.rows.borrow_mut();
        rows.retain(|(held, _)| held != key);
        rows.push((*key, cx.rect));
        Row::new()
    });
    scene.visible.set(out.visible.start);
    scene.events.borrow_mut().extend(out.events);
}

fn show_table(ui: &mut Ui, props: CollectionProps, source: &dyn ItemSource<usize>, scene: &Scene) {
    in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| table_in(ui, "table", props, source, scene));
}

/// A table whose rows reorder by drag.
fn reorderable() -> CollectionProps {
    CollectionProps::new().select(SelectMode::Multi).reorder(ReorderRule::new())
}

/// A drag from empty space under the rows up to the middle of row 2 of five.
fn sweep_up(frames: &mut Frames, scene: &Scene, show: &mut impl FnMut(&mut Ui)) {
    let x = ORIGIN.x + COL / 2.0;
    let from = Pos2::new(x, scene.row(4).max.y + 40.0);
    let to = Pos2::new(x, scene.row(2).center().y);
    pointer::drag(frames, from, to - from, show);
}

/// Presses at `from`, moves to `to` over three frames and holds there for two more.
fn pull(frames: &mut Frames, from: Pos2, to: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![pointer::moved(from)], &mut *show);
    frames.frame(vec![pointer::press(from)], &mut *show);
    for step in 1..=3 {
        frames.frame(vec![pointer::moved(from + (to - from) * (step as f32 / 3.0))], &mut *show);
    }
    frames.idle(2, &mut *show);
}

/// How far `body` has scrolled sideways, now and after each of `n` frames in which the pointer rests.
fn resting(frames: &mut Frames, body: Id, n: usize, show: &mut impl FnMut(&mut Ui)) -> Vec<f64> {
    let mut offsets = vec![scroll_position(&frames.ctx, body).x];
    for _ in 0..n {
        frames.idle(1, &mut *show);
        offsets.push(scroll_position(&frames.ctx, body).x);
    }
    offsets
}

/// Releases at `at`, then a frame with no input.
fn let_go(frames: &mut Frames, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![pointer::release(at)], &mut *show);
    frames.frame(Vec::new(), &mut *show);
}

/// A drag from empty space selects the rows its rectangle touches; with Shift they join the selection the drag found.
#[trial]
fn a_marquee_from_empty_space_selects_the_rows_it_touches() {
    let (scene, source) = (Scene::default(), Count(5));
    let props = || CollectionProps::new().select(SelectMode::Multi).marquee(true);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_table(ui, props(), &source, &scene);
    frames.idle(3, &mut show);
    sweep_up(&mut frames, &scene, &mut show);
    assert_eq!(scene.selected(), vec![2, 3, 4]);

    pointer::click(&mut frames, scene.row(0).center(), &mut show);
    assert_eq!(scene.selected(), vec![0]);
    frames.hold(Modifiers::SHIFT);
    sweep_up(&mut frames, &scene, &mut show);
    assert_eq!(scene.selected(), vec![0, 2, 3, 4]);
}

/// Escape cancels a marquee and restores the selection held at its start.
#[trial]
fn escape_during_a_marquee_restores_the_selection() {
    let (scene, source) = (Scene::default(), Count(5));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_table(ui, CollectionProps::new().select(SelectMode::Multi).marquee(true), &source, &scene);
    frames.idle(3, &mut show);
    pointer::click(&mut frames, scene.row(0).center(), &mut show);
    let from = Pos2::new(ORIGIN.x + COL / 2.0, scene.row(4).max.y + 40.0);
    let to = scene.row(2).center();
    pull(&mut frames, from, to, &mut show);
    frames.frame(vec![input::key_press(Key::Escape, Modifiers::NONE)], &mut show);
    let_go(&mut frames, to, &mut show);
    assert_eq!(scene.selected(), vec![0]);
}

/// A marquee reports its end once, with whether it was cancelled, also when it leaves the selection as it was; a click
/// on the empty space is no marquee.
#[trial]
fn a_marquee_reports_its_end_and_whether_it_was_cancelled() {
    let (scene, source) = (Scene::default(), Count(5));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_table(ui, CollectionProps::new().select(SelectMode::Multi).marquee(true), &source, &scene);
    frames.idle(3, &mut show);
    let ends = |scene: &Scene| -> Vec<bool> {
        let events = scene.events.take();
        events.iter().filter_map(|event| if let CollectionEvent::MarqueeEnded { cancelled, .. } = event { Some(*cancelled) } else { None }).collect()
    };
    let from = Pos2::new(ORIGIN.x + COL / 2.0, scene.row(4).max.y + 40.0);
    pointer::click(&mut frames, from, &mut show);
    assert_eq!(ends(&scene), [false; 0], "a click");
    sweep_up(&mut frames, &scene, &mut show);
    assert_eq!(ends(&scene), [false], "a sweep");
    sweep_up(&mut frames, &scene, &mut show);
    assert_eq!(ends(&scene), [false], "a sweep of the rows already selected");
    let to = scene.row(2).center();
    pull(&mut frames, from, to, &mut show);
    frames.frame(vec![input::key_press(Key::Escape, Modifiers::NONE)], &mut show);
    let_go(&mut frames, to, &mut show);
    assert_eq!(ends(&scene), [true], "a sweep cancelled");
}

/// Non-primary drags from empty space do not draw a selection marquee.
#[trial]
fn only_the_primary_button_draws_a_marquee() {
    let (scene, source) = (Scene::default(), Count(5));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_table(ui, CollectionProps::new().select(SelectMode::Multi).marquee(true), &source, &scene);
    frames.idle(3, &mut show);
    pointer::click(&mut frames, scene.row(0).center(), &mut show);
    let from = Pos2::new(ORIGIN.x + COL / 2.0, scene.row(4).max.y + 40.0);
    let to = scene.row(2).center();
    for button in [pointer::secondary as fn(Pos2, bool) -> Event, pointer::middle] {
        frames.frame(vec![pointer::moved(from)], &mut show);
        frames.frame(vec![button(from, true)], &mut show);
        frames.frame(vec![pointer::moved(to)], &mut show);
        frames.frame(vec![button(to, false)], &mut show);
        assert_eq!(scene.selected(), vec![0]);
    }
    sweep_up(&mut frames, &scene, &mut show);
    assert_eq!(scene.selected(), vec![2, 3, 4]);
}

/// A spatial collection for exercising free moves and their conversion to row drags.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
pub struct FreeTable {
    #[common]
    common: craft_ui::contract::Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
}

impl craft_ui::contract::Component for FreeTable {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::LIST;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = craft_ui::contract::CollectionResponse<usize, Dismissed>;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: FreeTableStyleKey) -> Self::Style {
        Self::Style::default()
    }

    fn finish(self, mut cx: craft_ui::contract::Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl craft_ui::contract::Collection for FreeTable {
    type Key = usize;
    type ItemLayout = craft_behavior::FreeLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Row;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn item_layout(&self, _: &dyn ItemSource<usize>, _: f32, _: &craft_ui::style::StyleCx<'_>) -> Self::ItemLayout {
        craft_behavior::FreeLayout::new(vec![Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(80.0, 40.0))])
    }
}

/// Leaving a spatial collection cancels the free move and starts a drag carrying the selected keys.
#[trial]
fn a_free_move_leaving_the_collection_becomes_a_payload_drag() {
    use craft_behavior::{CancelReason, EditEvent, Mixed};
    use craft_ui::contract::ListDrag;
    use craft_ui::runtime::drag;
    for carry in [Some(true), Some(false), None] {
        let scene = Scene::default();
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let mut items = CollectionProps::new().select(SelectMode::Multi);
            if let Some(accept) = carry {
                items = items.drag_payload(move |drag: &ListDrag<usize>| accept.then(|| drag.keys.clone()));
            }
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let table = FreeTable {
                    common: craft_ui::contract::Common::new(),
                    props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill),
                    items,
                };
                let out = table.id_salt("free").show_items(ui, &Count(1), &mut |key, cx| {
                    scene.rows.borrow_mut().push((*key, cx.rect));
                    Row::new()
                });
                scene.events.borrow_mut().extend(out.events);
            });
        };
        frames.idle(3, &mut show);
        let from = scene.row(0).center();
        let inside = from + Vec2::new(20.0, 0.0);
        frames.frame(vec![pointer::moved(from)], &mut show);
        frames.frame(vec![pointer::press(from)], &mut show);
        frames.frame(vec![pointer::moved(inside)], &mut show);
        assert!(scene.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Move(EditEvent::Update { .. }))));
        let outside = Pos2::new(ORIGIN.x + VIEW.x + 20.0, inside.y);
        frames.frame(vec![pointer::moved(outside)], &mut show);
        let cancelled = scene.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Move(EditEvent::Cancel { reason: CancelReason::Blur, before: Some(Mixed::Same(value)), .. }) if *value == Vec2::ZERO));
        assert_eq!(cancelled, carry == Some(true));
        assert_eq!(drag::active::<Vec<usize>>(&frames.ctx).as_deref(), (carry == Some(true)).then_some(&vec![0]));
        frames.frame(vec![pointer::release(outside)], &mut show);
    }
}

/// A drag held past the end of a scroll body scrolls it by the frame's time, however many passes the frame runs; a
/// table inside the body that scrolls its own rows under its own drag takes the step, so the body does not step too.
#[trial]
fn a_drag_held_at_a_scroll_bodys_edge_scrolls_it_once_per_frame() {
    let (inner, outer) = (Scene::default(), Scene::default());
    let (lines, source) = ([Cell::new(0.0f32), Cell::new(0.0f32)], Count(40));
    let (one, two, side) = (ORIGIN, ORIGIN + Vec2::new(0.0, 220.0), ORIGIN + Vec2::new(320.0, 0.0));
    let blocks = |ui: &mut Ui, n: usize| {
        for _ in 0..n {
            Block::new(Vec2::new(PANEL.x, ROW_H)).show(ui);
        }
    };
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(one, PANEL), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("one").show(ui, |ui, _| {
                lines[0].set(ui.next_widget_position().y);
                blocks(ui, 40);
            });
        });
        // The table's rows end just inside the panel's view, with more blocks below, so the pointer at the panel's
        // end is past the table's rows and in the band of a panel that can still scroll.
        in_region(ui, Rect::from_min_size(two, PANEL), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("two").show(ui, |ui, _| {
                lines[1].set(ui.next_widget_position().y);
                blocks(ui, 4);
                table_in(ui, "inner", reorderable().max_rows(5), &source, &inner);
                blocks(ui, 30);
            });
        });
        in_region(ui, Rect::from_min_size(side, Vec2::new(150.0, PANEL.y)), |ui| table_in(ui, "outer", reorderable(), &Count(200), &outer));
    };
    frames.idle(3, &mut show);
    let rest = (lines[1].get(), inner.scrolled(), outer.scrolled());
    let held = |moved: f32| moved > EDGE_STEP * HELD as f32 * 0.8 && moved < EDGE_STEP * HELD as f32 * 1.2;

    // A row of the side table dragged to the first panel's end: the panel scrolls, by one step a frame.
    let end_of_one = Pos2::new(one.x + PANEL.x / 2.0, one.y + PANEL.y - 5.0);
    pull(&mut frames, outer.row(2).center(), end_of_one, &mut show);
    let before = lines[0].get();
    frames.idle(HELD, &mut show);
    let moved = before - lines[0].get();
    assert!(held(moved), "a drag held at the panel's end scrolls it {EDGE_STEP} a frame, not {} in {HELD} frames", moved);
    assert!((lines[1].get() - rest.0).abs() < 0.5 && (inner.scrolled() - rest.1).abs() < 0.5, "the other panel and its table stay");
    assert!((outer.scrolled() - rest.2).abs() < 0.5, "the pointer is beside the side table's columns: it stays");
    let_go(&mut frames, end_of_one, &mut show);

    // A row of the table inside the second panel dragged to the panel's end: the table scrolls, the panel does not.
    let end_of_two = Pos2::new(two.x + PANEL.x / 2.0, two.y + PANEL.y - 5.0);
    pull(&mut frames, inner.row(2).center(), end_of_two, &mut show);
    let before = inner.scrolled();
    frames.idle(HELD, &mut show);
    let moved = inner.scrolled() - before;
    assert!(held(moved), "the table scrolls its own rows {EDGE_STEP} a frame, not {moved} in {HELD} frames");
    assert!((lines[1].get() - rest.0).abs() < 0.5, "the panel around the table does not step too: {} -> {}", rest.0, lines[1].get());
}

/// An edge drag moves a lazy child's place in the view. Holding the old place would undo every step
/// and ask for another layout on every frame.
#[trial]
fn a_drag_at_a_lazy_bodys_edge_keeps_scrolling_its_children() {
    let source = Scene::default();
    let side = ORIGIN + Vec2::new(320.0, 0.0);
    let child = Cell::new(None);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, PANEL), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("target").show(ui, |ui, _| {
                for i in 0..40 {
                    Lazy::new(i, ROW_H).show(ui, |ui| {
                        // Match the target to the panel. The drag enters at the centre of its bottom edge.
                        let row = Block::new(Vec2::new(PANEL.x, ROW_H)).show(ui);
                        if i == 2 && !is_measuring(ui.ctx()) {
                            child.set(Some(row.rect));
                        }
                    });
                }
            });
        });
        in_region(ui, Rect::from_min_size(side, Vec2::new(150.0, PANEL.y)), |ui| table_in(ui, "source", reorderable(), &Count(40), &source));
    };
    frames.idle(3, &mut show);
    let idle = frames.frame(vec![], &mut show);
    let edge = Pos2::new(ORIGIN.x + PANEL.x / 2.0, ORIGIN.y + PANEL.y - 5.0);
    pull(&mut frames, source.row(2).center(), edge, &mut show);
    let row = child.take().expect("a lazy row in the view");
    assert!(row.x_range().contains(edge.x), "the drag is over the scrolling rows");
    let before = row.top();
    let passes: usize = (0..HELD).map(|_| frames.frame(vec![], &mut show)).sum();
    let after = child.take().expect("the row remains in view during the drag").top();
    assert!(after < before, "the drag keeps moving the row up: {before} to {after}");
    assert!(passes < HELD * (idle + 1), "edge scrolling asked for another pass every frame");
    let_go(&mut frames, edge, &mut show);
    assert!(child.get().expect("the row stays in view on release").top() <= after, "releasing the drag keeps the scroll");
}

/// A drag held at the side edge of a body that scrolls sideways brings in the content hidden past that edge: past the
/// right one when the body flows left to right, by the interface or by an axis that keeps that order (`ltr_axis`), and
/// past the left one when it flows right to left.
#[trial]
fn a_drag_held_at_the_side_edge_of_a_horizontal_body_scrolls_on_past_that_edge() {
    for (direction, kept, edge_on_right) in [(Direction::Ltr, false, true), (Direction::Rtl, true, true), (Direction::Rtl, false, false)] {
        let (scene, source) = (Scene::default(), Count(5));
        let body = Id::unique("sideways body");
        // Beside the table: the table scrolls its own rows for a drag held below them.
        let panel = Rect::from_min_size(ORIGIN + Vec2::new(VIEW.x + 20.0, 0.0), PANEL);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            show_table(ui, reorderable(), &source, &scene);
            in_region(ui, panel, |ui| {
                with_env(
                    ui,
                    |o| o.direction = Some(direction),
                    |ui| {
                        let slab = Slab::new(ContainerProps::new().scroll(Scroll::horizontal())).id(body);
                        let slab = if kept { slab.ltr_axis() } else { slab };
                        slab.show(ui, |ui, _| {
                            // Taller than half the panel, so the drag is held over the body's view.
                            Block::new(Vec2::new(1000.0, 160.0)).show(ui);
                        });
                    },
                );
            });
        };
        frames.idle(3, &mut show);
        let at = |x: f32| Pos2::new(x, panel.center().y);
        let (on, back) =
            if edge_on_right { (at(panel.right() - 5.0), at(panel.left() + 5.0)) } else { (at(panel.left() + 5.0), at(panel.right() - 5.0)) };
        pull(&mut frames, scene.row(2).center(), on, &mut show);
        let on_offsets = resting(&mut frames, body, HELD, &mut show);
        assert!(on_offsets.is_sorted_by(|a, b| a < b), "{direction:?}, kept {kept}: a drag held at the edge scrolls on: {on_offsets:?}");
        frames.frame(vec![pointer::moved(back)], &mut show);
        let back_offsets = resting(&mut frames, body, HELD / 2, &mut show);
        assert!(back_offsets.is_sorted_by(|a, b| a > b), "{direction:?}, kept {kept}: one held at the other edge scrolls back: {back_offsets:?}");
        assert!(back_offsets.last() < on_offsets.last(), "{direction:?}, kept {kept}: the turn scrolls back: {on_offsets:?}, {back_offsets:?}");
        let_go(&mut frames, back, &mut show);
    }
}

/// A press-drag with the secondary or the middle button on a row moves nothing; the primary one reorders.
#[trial]
fn only_the_primary_button_drags_rows() {
    let (scene, source) = (Scene::default(), Count(5));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_table(ui, reorderable(), &source, &scene);
    frames.idle(3, &mut show);
    let from = scene.row(1).center();
    let to = Pos2::new(from.x, scene.row(3).max.y - 2.0);
    for (name, button) in [("secondary", pointer::secondary as fn(Pos2, bool) -> Event), ("middle", pointer::middle)] {
        frames.frame(vec![pointer::moved(from)], &mut show);
        frames.frame(vec![button(from, true)], &mut show);
        for step in 1..=3 {
            frames.frame(vec![pointer::moved(from + (to - from) * (step as f32 / 3.0))], &mut show);
        }
        frames.frame(vec![button(to, false)], &mut show);
        frames.idle(2, &mut show);
        assert_eq!(scene.reorders(), 0, "a {name} drag on a row reorders nothing");
    }
    pointer::drag(&mut frames, from, to - from, &mut show);
    assert_eq!(scene.reorders(), 1, "the primary drag moves the row");
}

/// How far a table of many rows scrolls while a row dragged from it is held `x` across, below its last visible row.
fn held_below_at(x: f32) -> f32 {
    let (scene, source) = (Scene::default(), Count(200));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_table(ui, reorderable(), &source, &scene);
    frames.idle(3, &mut show);
    let rest = scene.scrolled();
    pull(&mut frames, scene.row(2).center(), Pos2::new(x, ORIGIN.y + VIEW.y + 10.0), &mut show);
    frames.idle(HELD, &mut show);
    scene.scrolled() - rest
}

/// A drag held past the rows' end scrolls them while the pointer is over their columns and not while it is beside them.
#[trial]
fn a_row_held_beside_the_list_scrolls_nothing() {
    let over = held_below_at(ORIGIN.x + COL / 2.0);
    assert!(over > EDGE_STEP * HELD as f32 * 0.8, "held over the columns the rows scroll: {over}");
    let beside = held_below_at(ORIGIN.x + VIEW.x + 30.0);
    assert!(beside.abs() < 0.5, "held beside the columns the rows stay: {beside}");
}

/// Sibling clamping uses actual parents and whole subtrees for the mark, preview and release, including a pointer
/// far above or below the sibling run. A plain click with no drag never reorders anything.
#[trial]
fn sibling_only_drops_clamp_to_complete_subtrees_and_preview_the_committed_gap() {
    let mut words = Words::flat(&["front", "G", "g-child", "nested", "n-child", "n-last", "H", "h-child", "h-last", "back"]);
    words.tree = vec![(0, false), (0, true), (1, false), (1, true), (2, false), (2, false), (0, true), (1, false), (1, false), (0, false)];
    *words.open.borrow_mut() = vec![true; words.words.len()];
    for (grabbed, target, below, parent) in [(8, 0, false, Some(6)), (2, 9, true, Some(1)), (9, 3, false, None), (0, 9, true, None)] {
        let scene = Scene::default();
        let pending = RefCell::new(None);
        let selection = RefCell::new(Selection::default());
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let props =
                    CollectionProps::new().select(SelectMode::Multi).reorder(ReorderRule::new().siblings_only()).drag_scope(DragScope::Grabbed);
                let mut selected = selection.borrow_mut();
                let out = PolicyList::new(props, Bind::bound(&mut selected)).id_salt("siblings").show_items(ui, &words, &mut |key, cx| {
                    let mut rows = scene.rows.borrow_mut();
                    rows.retain(|(held, _)| held != key);
                    rows.push((*key, cx.rect));
                    Row::new()
                });
                *pending.borrow_mut() = out.pending_drop;
                scene.events.borrow_mut().extend(out.events);
            });
        };
        frames.idle(3, &mut show);
        pointer::click(&mut frames, scene.row(grabbed).center(), &mut show);
        assert_eq!(scene.reorders(), 0, "a click with no drag changes no order");
        // Let the first click leave the multi-click interval before pressing the same row again.
        frames.idle(40, &mut show);
        let mut to = scene.row(target).center();
        if parent.is_some() {
            to.y = if below { scene.row(target).bottom() + ROW_H } else { scene.row(target).top() + 1.0 };
        }
        pull(&mut frames, scene.row(grabbed).center(), to, &mut show);
        let preview = match pending.borrow().as_ref() {
            Some(PendingDrop::Reorder(moved)) => moved.clone(),
            _ => panic!("the clamped sibling gap previews a move"),
        };
        assert_eq!(preview.parent, parent);
        let mark = craft_ui::runtime::drag::mark(&frames.ctx).unwrap();
        let y = match mark {
            craft_ui::runtime::drag::DropMark::Line { from, .. } => from.y,
            _ => panic!("siblings use an insertion line"),
        };
        if grabbed == 8 {
            assert!(y > scene.row(6).top() && y <= scene.row(7).top(), "a child cannot enter another parent's run");
        } else if grabbed == 2 {
            assert!(y >= scene.row(5).bottom() && y <= scene.row(6).top(), "a child group is one complete sibling block");
        } else {
            assert!(y <= scene.row(1).top() || y >= scene.row(5).bottom(), "a root never lands inside G's subtree");
        }
        let_go(&mut frames, to, &mut show);
        let events = scene.events.borrow();
        let committed = events
            .iter()
            .find_map(|event| match event {
                CollectionEvent::Reorder(edit) => edit.value(),
                _ => None,
            })
            .unwrap();
        assert_eq!(committed, &preview, "the mark and pending target resolve the release's move");
        assert_eq!(committed.keys, vec![grabbed]);
        assert!(committed.to != grabbed, "the drop changes the grabbed row's position");
    }
}

/// A drag scoped to siblings carries the selected rows that share the grabbed row's parent: never the grabbed row's
/// own children, a row of another group between them, or the selection when the grabbed row is outside it.
#[trial]
fn a_sibling_drag_carries_the_selected_rows_of_the_grabbed_rows_group() {
    let mut words = Words::flat(&["front", "G", "g1", "g2", "nested", "n1", "g3", "H", "h1", "h2"]);
    words.tree = vec![(0, false), (0, true), (1, false), (1, false), (1, true), (2, false), (1, false), (0, true), (1, false), (1, false)];
    *words.open.borrow_mut() = vec![true; words.words.len()];
    let cases: [(&[usize], usize, &[usize]); 7] = [
        (&[2], 3, &[3]),
        (&[1, 2, 7], 1, &[1, 7]),
        (&[1, 2, 7], 2, &[2]),
        (&[2, 5, 6], 6, &[2, 6]),
        (&[2, 5, 6], 5, &[5]),
        (&[3, 8, 9], 3, &[3]),
        (&[3, 8, 9], 9, &[8, 9]),
    ];
    for (selected, grabbed, carried) in cases {
        let scene = Scene::default();
        let pending = RefCell::new(None);
        let selection = RefCell::new(Selection::new(selected.to_vec(), selected.last().copied(), selected.last().copied()));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let props =
                    CollectionProps::new().select(SelectMode::Multi).reorder(ReorderRule::new().into_groups()).drag_scope(DragScope::Siblings);
                let mut selected = selection.borrow_mut();
                let out = PolicyList::new(props, Bind::bound(&mut selected)).id_salt("sibling-scope").show_items(ui, &words, &mut |key, cx| {
                    let mut rows = scene.rows.borrow_mut();
                    rows.retain(|(held, _)| held != key);
                    rows.push((*key, cx.rect));
                    Row::new()
                });
                *pending.borrow_mut() = out.pending_drop;
                scene.events.borrow_mut().extend(out.events);
            });
        };
        frames.idle(3, &mut show);
        let to = Pos2::new(scene.row(0).center().x, scene.row(0).top() + 1.0);
        pull(&mut frames, scene.row(grabbed).center(), to, &mut show);
        match pending.borrow().as_ref() {
            Some(PendingDrop::Reorder(moved)) => assert_eq!(moved.keys, carried, "{selected:?} grabbed at {grabbed}"),
            _ => panic!("the held drag previews its move"),
        }
    }
}

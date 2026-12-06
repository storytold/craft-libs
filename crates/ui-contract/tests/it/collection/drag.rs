//! Drags in a collection: the marquee from empty space, the scroll at an edge while a drag is held, and which button
//! drags rows.

use super::kit::{Count, Dismissed, List, ROW_H, Row, Words};
use super::review::PolicyList;
use super::table::Table;
use craft_behavior::{ItemSource, Selection, SelectionModel};
use craft_ui::contract::{
    Bind, CollectionEvent, CollectionProps, ContainerProps, DragScope, PendingDrop, Props as _, ReorderRule, RowPreview, Scroll, SelectMode,
    Show as _, ShowCollection as _, ShowContainer as _,
};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, pointer, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Event, Modifiers, Pos2, Rect, Ui, Vec2};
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

/// A list whose drag shows its rows paints a copy of the dragged row only while the drag runs, moved with the pointer
/// by as far as the pointer went from where it grabbed the row, so the row stays under the pointer where it was held.
#[trial]
fn a_drag_that_shows_its_rows_carries_a_copy_of_the_row_under_the_pointer() {
    let words = Words::flat(&["alpha", "bravo", "charlie"]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, PANEL), |ui| {
            List::new(SelectMode::None)
                .reorder()
                .drag_preview(RowPreview::Rows)
                .show_items(ui, &words, &mut |key, _| Row::new().text(words.words[*key]));
        });
    };
    let runs = |frames: &Frames| -> Vec<Rect> { frames.texts().iter().filter(|run| run.text == "bravo").map(|run| run.rect).collect() };
    frames.idle(3, &mut show);
    let shown = runs(&frames);
    assert_eq!(shown.len(), 1, "before a drag the row paints once");
    let home = shown[0];
    let copy_of = |frames: &Frames| -> Vec<Rect> { runs(frames).into_iter().filter(|rect| rect.min.distance(home.min) > 1.0).collect() };
    let near = |a: Vec2, b: Vec2| (a - b).length() < 1.0;

    let from = home.center() + Vec2::new(5.0, 0.0);
    let first = Vec2::new(40.0, 30.0);
    pull(&mut frames, from, from + first, &mut show);
    let copy = copy_of(&frames);
    assert_eq!(copy.len(), 1, "while the drag runs a copy of the row shows besides the row");
    assert!(near(copy[0].min - home.min, first), "the copy keeps the grab offset: moved {:?} for a pointer moved {first:?}", copy[0].min - home.min);

    let second = Vec2::new(90.0, 60.0);
    frames.frame(vec![pointer::moved(from + second)], &mut show);
    frames.idle(1, &mut show);
    let copy = copy_of(&frames);
    assert_eq!(copy.len(), 1);
    assert!(near(copy[0].min - home.min, second), "the copy follows the pointer: moved {:?} for {second:?}", copy[0].min - home.min);

    let_go(&mut frames, from + second, &mut show);
    assert!(copy_of(&frames).is_empty(), "the copy goes with the drag");
}

/// Rows that scroll under a held drag that shows them leave the copy where the pointer holds it: it keeps the offset
/// from the pointer it was grabbed at, not the rows' new place.
#[trial]
fn a_copy_of_the_dragged_rows_keeps_its_grab_offset_when_the_rows_scroll() {
    const WORDS: [&str; 30] = [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliett", "kilo", "lima", "mike", "november", "oscar",
        "papa", "quebec", "romeo", "sierra", "tango", "uniform", "victor", "whiskey", "xray", "yankee", "zulu", "one", "two", "three", "four",
    ];
    let words = Words::flat(&WORDS);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, PANEL), |ui| {
            List::new(SelectMode::None)
                .reorder()
                .drag_preview(RowPreview::Rows)
                .show_items(ui, &words, &mut |key, _| Row::new().text(words.words[*key]));
        });
    };
    let runs = |frames: &Frames, word: &str| -> Vec<Rect> { frames.texts().iter().filter(|run| run.text == word).map(|run| run.rect).collect() };
    frames.idle(3, &mut show);
    let home = runs(&frames, "charlie")[0];
    let marker = runs(&frames, "golf")[0];

    let from = home.center() + Vec2::new(5.0, 0.0);
    let held = from + Vec2::new(40.0, 30.0);
    pull(&mut frames, from, held, &mut show);
    frames.frame(vec![pointer::wheel(-2.0 * ROW_H)], &mut show);
    frames.idle(3, &mut show);
    let scrolled = runs(&frames, "golf")[0].min.y - marker.min.y;
    assert!(scrolled.abs() > ROW_H / 2.0, "the wheel scrolls the rows under the held drag: moved {scrolled}");
    let want = home.min + (held - from);
    let copies = runs(&frames, "charlie");
    assert!(
        copies.iter().any(|rect| rect.min.distance(want) < 1.0),
        "the copy stays at its grab offset from the pointer, at {want:?}, not drifted with the rows: {copies:?}"
    );
    let_go(&mut frames, held, &mut show);
}

/// A dragged row that scrolls out of the rows' view under a held drag still shows its copy whole by the pointer: the
/// copy is not cut where the row it was taken from is.
#[trial]
fn a_copy_of_a_dragged_row_scrolled_out_of_view_still_shows() {
    const WORDS: [&str; 30] = [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliett", "kilo", "lima", "mike", "november", "oscar",
        "papa", "quebec", "romeo", "sierra", "tango", "uniform", "victor", "whiskey", "xray", "yankee", "zulu", "one", "two", "three", "four",
    ];
    let words = Words::flat(&WORDS);
    for rows in [2.5, 4.0] {
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, PANEL), |ui| {
                List::new(SelectMode::None)
                    .reorder()
                    .drag_preview(RowPreview::Rows)
                    .show_items(ui, &words, &mut |key, _| Row::new().text(words.words[*key]));
            });
        };
        frames.idle(3, &mut show);
        let home = frames.texts().iter().find(|run| run.text == "charlie").map(|run| run.rect).unwrap();
        let from = home.center() + Vec2::new(5.0, 0.0);
        let held = from + Vec2::new(40.0, 60.0);
        pull(&mut frames, from, held, &mut show);
        frames.frame(vec![pointer::wheel(-rows * ROW_H)], &mut show);
        frames.idle(3, &mut show);
        let want = home.min + (held - from);
        let copy = frames.texts().iter().find(|run| run.text == "charlie" && run.rect.min.distance(want) < 1.0).cloned();
        let copy = copy.unwrap_or_else(|| panic!("scrolled {rows} rows, the copy still paints at its grab offset {want:?}"));
        assert!(copy.clip.contains_rect(copy.rect), "scrolled {rows} rows, the copy shows whole: {:?} cut by {:?}", copy.rect, copy.clip);
        let_go(&mut frames, held, &mut show);
    }
}

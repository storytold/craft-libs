//! Reordering into the groups of a tree: where a drop lands below an open group, that a group does not drop inside
//! itself, the drop a release would make, reported while the drag is held, and the cost of a gap among siblings.

use super::kit::{Dismissed, List, ROW_H, Row, Words};
use craft_behavior::{NavOutline, Selection};
use craft_ui::contract::{Bind, CollectionEvent, CollectionResponse, PendingDrop, Props as _, Role, SelectMode, ShowCollection as _, reorder};
use craft_ui::runtime::drag;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(300.0, 200.0);
/// Far enough from the leading edge to read as the child indent, and near enough to read as the group's own.
const DEEP: f32 = 60.0;
const SHALLOW: f32 = 2.0;

/// `a`, an open group `G` holding `c` and `d`, `e`, and an open group `H` with no rows.
fn grove() -> Words {
    let mut words = Words::flat(&["a", "G", "c", "d", "e", "H"]);
    words.tree = vec![(0, false), (0, true), (1, false), (1, false), (0, false), (0, true)];
    words.open = RefCell::new(vec![false, true, false, false, false, true]);
    words
}

#[derive(Default)]
struct Run {
    events: RefCell<Vec<CollectionEvent<usize, Dismissed>>>,
    rows: RefCell<Vec<(usize, Rect)>>,
    pending: RefCell<Option<PendingDrop<usize>>>,
}

impl Run {
    fn row(&self, key: usize) -> Rect {
        self.rows.borrow().iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect).expect("the row was shown")
    }

    fn take(&self, out: CollectionResponse<usize, Dismissed>) {
        self.events.borrow_mut().extend(out.events);
        *self.pending.borrow_mut() = out.pending_drop;
    }

    /// Every reorder reported: the moved keys, the position and the group.
    fn moves(&self) -> Vec<(Vec<usize>, usize, Option<usize>)> {
        self.events
            .borrow()
            .iter()
            .filter_map(
                |event| if let CollectionEvent::Reorder(edit) = event { edit.value().map(|m| (m.keys.clone(), m.to, m.parent)) } else { None },
            )
            .collect()
    }
}

fn show_grove(ui: &mut Ui, list: List<'_>, words: &Words, run: &Run) {
    in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
        let out = list.id_salt("list").show_items(ui, words, &mut |key, cx| {
            let mut rows = run.rows.borrow_mut();
            rows.retain(|(held, _)| held != key);
            rows.push((*key, cx.rect));
            Row::new()
        });
        run.take(out);
    });
}

/// A tree's rows and its section rows state their depth, 0 at the top as AccessKit counts, and the tree has the number
/// of its rows, which each row is counted in.
#[trial]
fn a_trees_rows_and_section_rows_state_their_depth_and_the_tree_their_number() {
    let (mut words, run) = (grove(), Run::default());
    words.sections = vec![1, 3];
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_grove(ui, List::new(SelectMode::Single).tree(), &words, &run);
    frames.idle(3, &mut show);
    let tree = frames.platform_tree();
    let mut rows: Vec<_> = tree.with_role(Role::LIST_ITEM).into_iter().map(|row| (tree.position_of(row), tree.level_of(row))).collect();
    rows.sort_unstable();
    let row = |at: usize, depth: usize| (Some((at, 4)), Some(depth));
    assert_eq!(rows, [row(0, 0), row(1, 1), row(2, 0), row(3, 0)], "a, c, e and H");
    let mut headings: Vec<_> = tree.with_role(Role::HEADING).into_iter().map(|key| (tree.name_of(key), tree.level_of(key))).collect();
    headings.sort_unstable();
    assert_eq!(headings, [(Some("G"), Some(0)), (Some("d"), Some(1))]);
    let sizes: Vec<_> = tree.with_role(Role::LIST_ITEM).into_iter().filter_map(|row| tree.set_size_of(row)).collect();
    assert_eq!(sizes, [] as [usize; 0], "no row states the size");
    assert_eq!(tree.with_role(Role::LIST).into_iter().map(|list| tree.set_size_of(list)).collect::<Vec<_>>(), [Some(4)]);
}

/// Presses on row `from`, drags to `to` and holds there; the caller reads the mark and releases.
fn drag_to(frames: &mut Frames, run: &Run, from: usize, to: Pos2, show: &mut impl FnMut(&mut Ui)) -> Pos2 {
    let start = run.row(from).center();
    frames.frame(vec![moved(start)], &mut *show);
    frames.frame(vec![press(start)], &mut *show);
    for step in 1..=4 {
        frames.frame(vec![moved(start + (to - start) * (step as f32 / 4.0))], &mut *show);
    }
    frames.idle(1, &mut *show);
    to
}

fn release_at(frames: &mut Frames, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![release(at)], &mut *show);
    frames.idle(2, &mut *show);
}

/// The drop point `dy` below the top of row `key`, `dx` right of its leading edge.
fn point(run: &Run, key: usize, dx: f32, dy: f32) -> Pos2 {
    let row = run.row(key);
    Pos2::new(row.min.x + dx, row.min.y + dy)
}

/// Below the last row of an open group, the pointer's indent picks the group or the level above it.
#[trial]
fn a_drop_below_the_last_child_lands_at_the_depth_the_pointer_is_at() {
    let (words, run) = (grove(), Run::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_grove(ui, List::new(SelectMode::Single).tree().reorder_into_groups(), &words, &run);
    frames.idle(3, &mut show);
    for (dx, group) in [(DEEP, Some(1)), (SHALLOW, None)] {
        let at = point(&run, 3, dx, ROW_H - 2.0);
        drag_to(&mut frames, &run, 0, at, &mut show);
        release_at(&mut frames, at, &mut show);
        assert_eq!(run.moves().last(), Some(&(vec![0], 3, group)), "dropped at indent {dx}");
    }
}

/// A group cannot be dropped inside itself.
#[trial]
fn a_group_does_not_drop_inside_itself() {
    let (words, run) = (grove(), Run::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_grove(ui, List::new(SelectMode::Single).tree().reorder_into_groups(), &words, &run);
    frames.idle(3, &mut show);
    let at = point(&run, 2, DEEP, ROW_H / 2.0);
    drag_to(&mut frames, &run, 1, at, &mut show);
    assert!(drag::mark(&frames.ctx).is_none(), "no drop spot inside the dragged group's rows");
    release_at(&mut frames, at, &mut show);
    assert!(run.moves().is_empty());
}

/// A copy of the only group released on its own row lands beside it, unless its rows may not lie at the top level; a move
/// there does nothing.
#[trial]
fn a_copy_of_the_only_group_lands_beside_it_where_the_top_level_takes_it() {
    for (copies, nested_only) in [(true, false), (true, true), (false, false)] {
        let mut words = Words::flat(&["G"]);
        words.tree = vec![(0, true)];
        let run = Run::default();
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| show_grove(ui, List::new(SelectMode::Single).tree().copy_into_groups().nested_only(nested_only), &words, &run);
        frames.idle(3, &mut show);
        if copies {
            frames.hold(egui::Modifiers::ALT);
        }
        let at = point(&run, 0, DEEP, ROW_H * 0.6);
        drag_to(&mut frames, &run, 0, at, &mut show);
        let lands = copies && !nested_only;
        assert_eq!(drag::mark(&frames.ctx).is_some(), lands, "a mark with Alt {copies}, nested only {nested_only}");
        release_at(&mut frames, at, &mut show);
        assert_eq!(run.moves().len(), usize::from(lands), "a drop with Alt {copies}, nested only {nested_only}");
    }
}

/// A `siblings_only` rule keeps a copy between the siblings of the grabbed row: where that row's parent is dragged too and
/// the drag carries every top-level row, the copy does not go beside the parent.
#[trial]
fn a_sibling_copy_does_not_leave_the_grabbed_rows_parent() {
    let mut words = Words::flat(&["G", "c"]);
    words.tree = vec![(0, true), (1, false)];
    words.open = RefCell::new(vec![true, false]);
    let selection = RefCell::new(Selection::new(vec![0, 1], Some(1), Some(1)));
    let run = Run::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut selected = selection.borrow_mut();
        show_grove(ui, List::new(SelectMode::Multi).tree().copy_among_siblings().selection(Bind::bound(&mut selected)), &words, &run);
    };
    frames.idle(3, &mut show);
    frames.hold(egui::Modifiers::ALT);
    let at = point(&run, 1, DEEP, ROW_H * 0.6);
    drag_to(&mut frames, &run, 1, at, &mut show);
    assert!(drag::mark(&frames.ctx).is_none(), "no drop spot beside the dragged parent");
    release_at(&mut frames, at, &mut show);
    assert!(run.moves().is_empty(), "no copy outside the grabbed row's parent");
}

/// While rows are held over the list, the response carries the move a release would make; the release reports that
/// move, and over no row there is none.
#[trial]
fn a_held_drag_reports_the_move_its_release_makes() {
    let (words, run) = (grove(), Run::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_grove(ui, List::new(SelectMode::Single).tree().reorder_into_groups(), &words, &run);
    frames.idle(3, &mut show);
    let outside = ORIGIN + VIEW + Vec2::splat(20.0);
    drag_to(&mut frames, &run, 0, outside, &mut show);
    assert_eq!(*run.pending.borrow(), None, "outside the list a release drops nothing here");
    let at = point(&run, 4, SHALLOW, ROW_H * 0.75);
    frames.frame(vec![moved(at)], &mut show);
    frames.idle(1, &mut show);
    let Some(PendingDrop::Reorder(pending)) = run.pending.borrow().clone() else { panic!("a held reorder: {:?}", run.pending.borrow()) };
    assert!(run.moves().is_empty(), "nothing moves before the release");
    release_at(&mut frames, at, &mut show);
    assert_eq!(run.moves(), vec![(pending.keys, pending.to, pending.parent)]);
    assert_eq!(*run.pending.borrow(), None, "after the drop nothing is pending");
}

/// One open group over `leaves` rows, which counts how often a row's depth is asked for.
struct Counted {
    leaves: usize,
    asked: Cell<usize>,
}

impl NavOutline for Counted {
    fn len(&self) -> usize {
        self.leaves + 1
    }

    fn depth(&self, at: usize) -> usize {
        self.asked.set(self.asked.get() + 1);
        usize::from(at > 0)
    }

    fn has_children(&self, at: usize) -> bool {
        at == 0
    }

    fn open(&self, _: usize) -> bool {
        true
    }

    fn is_section(&self, _: usize) -> bool {
        false
    }

    fn enabled(&self, _: usize) -> bool {
        true
    }
}

/// A drag among siblings asks for its gap in every frame, so the search reads each row of a large group a few times, not
/// once for each sibling.
#[trial]
fn the_gap_among_siblings_reads_each_row_a_few_times() {
    let outline = Counted { leaves: 2_000, asked: Cell::new(0) };
    let row = |at: usize| Rect::from_min_size(Pos2::new(0.0, at as f32 * 20.0), Vec2::new(200.0, 20.0));
    let gap = reorder::sibling_gap_at(&outline, 1, row, false, 16.0, Pos2::new(50.0, 1_501.0 * 20.0)).expect("the group has gaps");
    assert_eq!((gap.insert, gap.parent), (1_501, Some(0)));
    assert!(outline.asked.get() < 20 * outline.leaves, "{} reads of {} rows", outline.asked.get(), outline.leaves);
}

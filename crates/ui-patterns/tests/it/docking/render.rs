//! Docking render maths: divider travel with the shrink chain.

use craft_behavior::Axis;
use craft_behavior::dock::{Action, Column, DockEdge, Group, Layout, Node, Permissions, SplitSize};
use craft_ui::contract::SizeLimits;
use craft_ui::docking::DockSizes;
use craft_ui::docking::tree::{self, FrameRules};
use craft_ui::testing::trial;
use egui::{Pos2, Rect, Vec2};

const WIDTH: f32 = 400.0;
const HEIGHT: f32 = 300.0;
const LEAST_WIDTH: f32 = 60.0;
const HEADER: f32 = 20.0;
const EPS: f32 = 0.01;

const A: usize = 0;
const B: usize = 1;
const C: usize = 2;
const D: usize = 3;

fn sizes() -> DockSizes {
    super::sizes(0.0, 0.0, HEADER)
}

fn area(width: f32) -> Rect {
    Rect::from_min_size(Pos2::ZERO, Vec2::new(width, HEIGHT))
}

fn limits(_: &usize) -> SizeLimits {
    SizeLimits::at_least(Vec2::new(LEAST_WIDTH, 0.0))
}

fn widths(root: &Node<usize>, rect: Rect, rules: &FrameRules<'_, usize>) -> Vec<f32> {
    tree::frames(root, rect, &sizes(), rules, false).groups.iter().map(|group| group.rect.width()).collect()
}

/// `A | (B | C)`: three groups side by side, the first divider ahead of a nested split.
fn three_columns() -> Node<usize> {
    let rest = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![B], 0), Node::tabs(vec![C], 0));
    Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![A], 0), rest)
}

#[trial]
fn a_divider_shrinks_the_groups_beyond_it_in_turn_down_to_their_minimum() {
    let rect = area(WIDTH);
    let rules = FrameRules::new(&limits);
    let mut root = three_columns();
    let first_divider = tree::frames(&root, rect, &sizes(), &rules, false)
        .handles
        .into_iter()
        .find(|handle| handle.path.is_empty())
        .expect("the root split has a handle");
    let sizes = tree::drag_sizes(&root, rect, &sizes(), &rules, &first_divider.path, WIDTH);
    tree::apply_sizes(&mut root, &sizes);

    let after = widths(&root, rect, &rules);
    assert!(
        (after[1] - LEAST_WIDTH).abs() < EPS && (after[2] - LEAST_WIDTH).abs() < EPS,
        "both groups beyond the divider are at their minimum: {after:?}"
    );
    assert!((after.iter().sum::<f32>() - WIDTH).abs() < EPS, "the room they gave went to the group before the divider: {after:?}");
}

#[trial]
fn docks_over_leave_the_node_beside_them_its_whole_rect() {
    let rect = area(WIDTH);
    let dock = Node::dock(DockEdge::End, vec![Column::new(vec![Group::new(vec![B], 0)]).with_width(LEAST_WIDTH * 2.0)]);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![A], 0), dock);
    let frames = |rules: &FrameRules<'_, usize>| {
        let frames = tree::frames(&root, rect, &sizes(), rules, false);
        frames.groups.iter().map(|group| group.rect).collect::<Vec<_>>()
    };
    let beside = frames(&FrameRules::new(&limits));
    let over = frames(&FrameRules::new(&limits).docks_over());
    assert!(beside[0].width() < rect.width(), "a dock takes its room from the node beside it");
    assert_eq!(over[0], rect, "a dock over the node leaves it the whole rect");
    assert_eq!(over[1], beside[1], "and keeps its own frame at the edge");
}

/// Two rows under the canvas `A`, whichever way the splits nest: minimizing the upper one leaves its strip and gives
/// the rest to the canvas, a drag of either divider beside the strip moves the lower row's top both ways, and the open
/// row gets its old height back (storytold/photocraft#28302).
#[trial]
fn a_minimized_row_gives_its_height_to_the_canvas_and_takes_it_back() {
    let rect = area(WIDTH);
    let sizes = super::sizes(4.0, 0.0, HEADER);
    let canvas = |panel: &usize| *panel == A;
    let rules = FrameRules::new(&limits).stripless(&canvas);
    let heights =
        |root: &Node<usize>| tree::frames(root, rect, &sizes, &rules, false).groups.iter().map(|group| group.rect.height()).collect::<Vec<_>>();
    let minimize = |root: Node<usize>, on: bool| {
        let rights = |panel: &usize| if canvas(panel) { Permissions::PROTECTED } else { Permissions::ALL };
        let mut layout = Layout::new(Some(root), Vec::new());
        layout.apply_with_permissions(Action::set_minimized(B, on), rights).expect("the upper row minimizes");
        layout.root.expect("the tree")
    };
    let leaf = |panel| Node::tabs(vec![panel], 0);
    let split = |size, first, second| Node::split(Axis::Y, size, first, second);
    let nestings = [
        split(SplitSize::FixedSecond(70.0), split(SplitSize::Ratio(0.6), leaf(A), leaf(B)), leaf(C)),
        split(SplitSize::Ratio(0.4), leaf(A), split(SplitSize::Ratio(0.5), leaf(B), leaf(C))),
    ];
    let near = |a: f32, b: f32| (a - b).abs() < 0.1;
    for root in nestings {
        let open = heights(&root);
        let mut root = minimize(root, true);
        let shown = heights(&root);
        assert!(near(shown[1], HEADER) && near(shown[2], open[2]), "only the strip shows and the lower row stays: {open:?} to {shown:?}");
        assert!(near(shown[0], open[0] + open[1] - HEADER), "the canvas takes the height: {open:?} to {shown:?}");
        for handle in tree::frames(&root, rect, &sizes, &rules, false).handles {
            for delta in [-15.0, 30.0, -15.0] {
                let edits = tree::drag_sizes(&root, rect, &sizes, &rules, &handle.path, delta);
                let before = heights(&root);
                tree::apply_sizes(&mut root, &edits);
                let after = heights(&root);
                let moved = near(after[0], before[0] + delta) && near(after[1], HEADER) && near(after[2], before[2] - delta);
                assert!(moved, "either divider of the strip moves both rows beside it: {before:?} to {after:?}");
            }
        }
        let back = heights(&minimize(root, false));
        assert!(near(back[1], open[1]) && near(back[2], open[2]), "the row opens at its old height: {open:?} to {back:?}");
    }
}

/// Minimizes or opens the groups of `panels` in `root`, under the canvas panels `canvas` names.
fn set_minimized(root: Node<usize>, panels: &[usize], canvas: &[usize], on: bool) -> Node<usize> {
    let rights = |panel: &usize| if canvas.contains(panel) { Permissions::PROTECTED } else { Permissions::ALL };
    let mut layout = Layout::new(Some(root), Vec::new());
    for panel in panels {
        layout.apply_with_permissions(Action::set_minimized(*panel, on), rights).expect("the row minimizes");
    }
    layout.root.expect("the tree")
}

/// A divider above a minimized row, in rows that nest to the right (`Y(A, Y(B, Y(C, D)))`), moves the row beyond the
/// strip, and the rows below it keep their sizes: the sizes of the far rows are written at the far rows' own splits.
#[trial]
fn a_divider_above_a_minimized_row_leaves_the_rows_below_the_row_beyond_it_alone() {
    let rect = area(WIDTH);
    let sizes = super::sizes(4.0, 0.0, HEADER);
    let canvas = |panel: &usize| *panel == A;
    let rules = FrameRules::new(&limits).stripless(&canvas);
    let heights =
        |root: &Node<usize>| tree::frames(root, rect, &sizes, &rules, false).groups.iter().map(|group| group.rect.height()).collect::<Vec<_>>();
    let leaf = |panel| Node::tabs(vec![panel], 0);
    let lower = Node::split(Axis::Y, SplitSize::FixedFirst(70.0), leaf(C), leaf(D));
    let rows = Node::split(Axis::Y, SplitSize::FixedFirst(60.0), leaf(B), lower);
    let mut root = set_minimized(Node::split(Axis::Y, SplitSize::Ratio(0.3), leaf(A), rows), &[B], &[A], true);
    let near = |a: f32, b: f32| (a - b).abs() < 0.1;
    let before = heights(&root);
    let edits = tree::drag_sizes(&root, rect, &sizes, &rules, &[], -30.0);
    tree::apply_sizes(&mut root, &edits);
    let after = heights(&root);
    assert!(
        near(after[0], before[0] - 30.0) && near(after[1], HEADER) && near(after[2], before[2] + 30.0) && near(after[3], before[3]),
        "the divider takes 30 from the canvas for the row beyond the strip: {before:?} to {after:?}"
    );
}

/// Two canvases side by side each have a minimized row under them. A row opens at the height it had when its own canvas
/// has the room, however little the other one has.
#[trial]
fn minimized_rows_under_separate_canvases_reopen_by_their_own_rooms() {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH, 508.0));
    let sizes = super::sizes(4.0, 0.0, HEADER);
    let canvases = [A, 10];
    let canvas = |panel: &usize| canvases.contains(panel);
    let limits = |panel: &usize| SizeLimits::at_least(Vec2::new(LEAST_WIDTH, if canvases.contains(panel) { 100.0 } else { 0.0 }));
    let rules = FrameRules::new(&limits).stripless(&canvas);
    let heights =
        |root: &Node<usize>| tree::frames(root, rect, &sizes, &rules, false).groups.iter().map(|group| group.rect.height()).collect::<Vec<_>>();
    let leaf = |panel| Node::tabs(vec![panel], 0);
    let branch = |canvas, row, bottom| {
        let rows = Node::split(Axis::Y, SplitSize::FixedFirst(200.0), leaf(row), leaf(bottom));
        Node::split(Axis::Y, SplitSize::FixedFirst(200.0), leaf(canvas), rows)
    };
    let (left, right) = (branch(A, B, C), branch(10, 11, 12));
    let open = Node::split(Axis::X, SplitSize::Ratio(0.5), left, right);
    let near = |a: f32, b: f32| (a - b).abs() < 0.1;
    let mut root = set_minimized(open.clone(), &[B, 11], &canvases, true);
    let divider = tree::frames(&root, rect, &sizes, &rules, false).handles.into_iter().find(|handle| handle.path == [false]);
    let divider = divider.expect("the left canvas has a divider above its strip");
    let edits = tree::drag_sizes(&root, rect, &sizes, &rules, &divider.path, 10.0);
    tree::apply_sizes(&mut root, &edits);
    let back = heights(&set_minimized(root, &[B, 11], &canvases, false));
    assert!(near(back[1], 200.0) && near(back[4], 200.0), "both rows open at the height they had: {back:?}");
}

/// A canvas `A` with a minimized row `B` under it stands beside the canvas 10, over a minimized row `C` across both. A
/// drag that leaves `A` too little for both rows shares what it has between them, and `C` opens by the canvas that can
/// give it the least, so neither canvas falls under its least height.
#[trial]
fn minimized_rows_that_one_canvas_supplies_share_its_room() {
    const LEAST: f32 = 100.0;
    const OPEN: f32 = 150.0;
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH, 612.0));
    let sizes = super::sizes(4.0, 0.0, HEADER);
    let canvases = [A, 10];
    let canvas = |panel: &usize| canvases.contains(panel);
    let leaf = |panel| Node::tabs(vec![panel], 0);
    let near = |a: f32, b: f32| (a - b).abs() < 0.1;
    // The least height of the canvas 10: with room to spare, and with less room than `A` can give `C`.
    for beside in [LEAST, 244.0] {
        let limits = |panel: &usize| {
            let least = match *panel {
                A => LEAST,
                10 => beside,
                _ => 0.0,
            };
            SizeLimits::at_least(Vec2::new(LEAST_WIDTH, least))
        };
        let rules = FrameRules::new(&limits).stripless(&canvas);
        let heights =
            |root: &Node<usize>| tree::frames(root, rect, &sizes, &rules, false).groups.iter().map(|group| group.rect.height()).collect::<Vec<_>>();
        let left = Node::split(Axis::Y, SplitSize::FixedSecond(OPEN), leaf(A), leaf(B));
        let upper = Node::split(Axis::X, SplitSize::Ratio(0.5), left, leaf(10));
        let rows = Node::split(Axis::Y, SplitSize::FixedFirst(OPEN), leaf(C), leaf(D));
        let root = Node::split(Axis::Y, SplitSize::FixedFirst(354.0), upper, rows);
        let mut root = set_minimized(root, &[B, C], &canvases, true);
        let edits = tree::drag_sizes(&root, rect, &sizes, &rules, &[true], -200.0);
        tree::apply_sizes(&mut root, &edits);
        let shown = heights(&root);
        let back = heights(&set_minimized(root, &[B, C], &canvases, false));
        let [a, b, other, c, d] = back[..] else { panic!("five groups: {back:?}") };
        assert!(near(d, shown[4]), "the dragged row keeps its height: {shown:?} to {back:?}");
        assert!(a > LEAST - 0.1 && other > beside - 0.1, "both canvases keep their least height: {back:?}");
        // `A` has the same for both rows, so `B` opens by its share whatever the canvas beside it can give.
        let share = (shown[0] - LEAST) / (2.0 * (OPEN - HEADER));
        assert!(near(b, HEADER + share * (OPEN - HEADER)), "the row under one canvas opens by that canvas's share: {back:?}");
        if beside > LEAST {
            assert!(c < b && near(other, beside), "the row across both opens by the canvas with the least room: {back:?}");
        } else {
            assert!(near(c, b) && near(a, LEAST), "the rows share the canvas's room: {back:?}");
        }
    }
}

/// A drag writes no size for a split it does not move, so one held at a limit on screen keeps its stored size. Here `A`
/// is at its least width and so is `D`, and the divider between `C` and `D` takes its room from `E`, past `A | B`.
#[trial]
fn a_divider_drag_keeps_the_sizes_of_the_splits_it_does_not_move() {
    const E_: usize = 4;
    let rect = area(WIDTH);
    let rules = FrameRules::new(&limits);
    let leaf = |panel| Node::tabs(vec![panel], 0);
    let split = |ratio, first, second| Node::split(Axis::X, SplitSize::Ratio(ratio), first, second);
    let inner = split(0.5, split(0.1, leaf(A), leaf(B)), split(0.9, leaf(C), leaf(D)));
    let mut root = split(0.7, inner, leaf(E_));
    let before = widths(&root, rect, &rules);
    let edits = tree::drag_sizes(&root, rect, &sizes(), &rules, &[false, true], 20.0);
    assert!(edits.iter().all(|(path, _)| path != &[false, false]), "A and B do not move: {edits:?}");
    tree::apply_sizes(&mut root, &edits);
    let after = widths(&root, rect, &rules);
    assert!(after[4] < before[4] && after[2] > before[2], "the divider moves: {before:?} to {after:?}");
}

/// The same beside a minimized row: a drag over the row under one canvas writes no size for the rows under another, one
/// of which is held at its least height.
#[trial]
fn a_divider_drag_beside_a_minimized_row_keeps_the_sizes_under_another_canvas() {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH, 508.0));
    let sizes = super::sizes(4.0, 0.0, HEADER);
    let canvases = [A, 10];
    let canvas = |panel: &usize| canvases.contains(panel);
    let limits = |panel: &usize| SizeLimits::at_least(Vec2::new(LEAST_WIDTH, if *panel == 11 { 100.0 } else { 0.0 }));
    let rules = FrameRules::new(&limits).stripless(&canvas);
    let leaf = |panel| Node::tabs(vec![panel], 0);
    let branch = |canvas, row, bottom, height| {
        let rows = Node::split(Axis::Y, SplitSize::FixedFirst(height), leaf(row), leaf(bottom));
        Node::split(Axis::Y, SplitSize::FixedFirst(200.0), leaf(canvas), rows)
    };
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), branch(A, B, C, 200.0), branch(10, 11, 12, 50.0));
    let root = set_minimized(root, &[B], &canvases, true);
    let edits = tree::drag_sizes(&root, rect, &sizes, &rules, &[false], 10.0);
    assert!(edits.iter().any(|(path, _)| path == &[false]), "the divider above the strip moves: {edits:?}");
    assert!(edits.iter().all(|(path, _)| path.first() != Some(&true)), "the other canvas's rows do not: {edits:?}");
}

/// A fixed size that is held at a limit on screen is larger than the one drawn. With the row `B` minimized, a drag of the
/// divider under the canvas makes the split of `B` and the rows below it higher; the room goes to `C` beyond the strip,
/// and `B` opens as high as it was, not higher.
#[trial]
fn a_divider_drag_grows_the_row_beyond_the_strip_not_a_held_fixed_size() {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH, 512.0));
    let sizes = super::sizes(4.0, 0.0, HEADER);
    let limits = |panel: &usize| SizeLimits::at_least(Vec2::new(LEAST_WIDTH, if [C, D].contains(panel) { 100.0 } else { 0.0 }));
    let canvas = |panel: &usize| *panel == A;
    let rules = FrameRules::new(&limits).stripless(&canvas);
    let heights =
        |root: &Node<usize>| tree::frames(root, rect, &sizes, &rules, false).groups.iter().map(|group| group.rect.height()).collect::<Vec<_>>();
    let leaf = |panel| Node::tabs(vec![panel], 0);
    let lower = Node::split(Axis::Y, SplitSize::Ratio(0.5), leaf(C), leaf(D));
    let rows = Node::split(Axis::Y, SplitSize::FixedFirst(200.0), leaf(B), lower);
    let open = Node::split(Axis::Y, SplitSize::Ratio(0.25), leaf(A), rows);
    let near = |a: f32, b: f32| (a - b).abs() < 0.1;
    let before = heights(&open);
    assert!(before[1] < 199.0, "the stored size of the row is held at a limit: {before:?}");
    let mut root = set_minimized(open, &[B], &[A], true);
    let edits = tree::drag_sizes(&root, rect, &sizes, &rules, &[], -30.0);
    tree::apply_sizes(&mut root, &edits);
    let shown = heights(&root);
    assert!(near(shown[1], HEADER), "the row stays at its strip: {shown:?}");
    let after = heights(&set_minimized(root, &[B], &[A], false));
    assert!(near(after[1], before[1]), "the row opens as high as it was: {before:?} to {after:?}");
    assert!(after[2] > before[2] + 29.0 || after[3] > before[3] + 29.0, "the rows beyond the strip grow by the drag: {before:?} to {after:?}");
}

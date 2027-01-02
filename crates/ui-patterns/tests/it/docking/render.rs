//! Docking render maths: divider travel with the shrink chain.

use craft_behavior::Axis;
use craft_behavior::dock::{Action, Column, DockEdge, Group, Layout, Node, Permissions, SplitSize, StackEntry};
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

const LEAST_HEIGHT: f32 = 30.0;
const ROOM: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(WIDTH, 700.0) };

fn tabs(panel: usize) -> Node<usize> {
    Node::tabs(vec![panel], 0)
}

fn rows(size: SplitSize, first: Node<usize>, second: Node<usize>) -> Node<usize> {
    Node::split(Axis::Y, size, first, second)
}

fn row_limits(_: &usize) -> SizeLimits {
    SizeLimits::at_least(Vec2::new(LEAST_WIDTH, LEAST_HEIGHT))
}

/// The heights of the canvas `A` and the rows `B` and `C`.
fn heights(root: &Node<usize>, rules: &FrameRules<'_, usize>) -> [f32; 3] {
    let frames = tree::frames(root, ROOM, &sizes(), rules, false);
    [A, B, C].map(|panel| frames.groups.iter().find(|group| group.anchor() == Some(&panel)).expect("each group shows").rect.height())
}

fn drag(root: &mut Node<usize>, rules: &FrameRules<'_, usize>, path: &[bool], delta: f32) {
    let edits = tree::drag_sizes(root, ROOM, &sizes(), rules, path, delta);
    tree::apply_sizes(root, &edits);
}

/// The canvas `A` over the rows `B` and `C`, in both nestings of the splits, each with the path of the canvas's bottom
/// edge and of the divider between the rows.
fn canvas_over_two_rows() -> [(Node<usize>, Vec<bool>, Vec<bool>); 2] {
    let around = rows(SplitSize::FixedSecond(100.0), rows(SplitSize::Ratio(0.8), tabs(A), tabs(B)), tabs(C));
    let beside = rows(SplitSize::FixedFirst(480.0), tabs(A), rows(SplitSize::Ratio(0.5), tabs(B), tabs(C)));
    [(around, vec![false], Vec::new()), (beside, Vec::new(), vec![true])]
}

#[trial]
fn the_canvas_bottom_edge_resizes_every_row_under_it() {
    let canvas = |panel: &usize| *panel == A;
    let rules = FrameRules::new(&row_limits).canvas(&canvas);
    for (mut root, edge, _) in canvas_over_two_rows() {
        let [_, b, c] = heights(&root, &rules);
        drag(&mut root, &rules, &edge, -200.0);
        let [_, tall_b, tall_c] = heights(&root, &rules);
        assert!(tall_b > b + 50.0 && tall_c > c + 50.0, "both rows grow: {b} to {tall_b}, {c} to {tall_c}");
        assert!((tall_b + tall_c - b - c - 200.0).abs() < EPS, "the edge is where it was dragged");
        let change = |from: f32, to: f32| (to - from) / from;
        assert!((change(b, tall_b) - change(c, tall_c)).abs() < EPS, "each grows in proportion to its height: {tall_b}, {tall_c}");

        drag(&mut root, &rules, &edge, 100.0);
        let [_, low_b, low_c] = heights(&root, &rules);
        assert!(low_b < tall_b - 20.0 && low_c < tall_c - 20.0, "both rows shrink again: {low_b}, {low_c}");
        assert!((change(tall_b, low_b) - change(tall_c, low_c)).abs() < EPS, "in proportion too: {low_b}, {low_c}");

        drag(&mut root, &rules, &edge, 2000.0);
        let [_, least_b, least_c] = heights(&root, &rules);
        let least = LEAST_HEIGHT + HEADER;
        assert!((least_b - least).abs() < EPS && (least_c - least).abs() < EPS, "each row stops at its least height: {least_b}, {least_c}");
        drag(&mut root, &rules, &edge, -2000.0);
        assert!((heights(&root, &rules)[0] - least).abs() < EPS, "the canvas stops at its own");
    }

    // Many small drags add up: rows of equal height stay equal, however small each one's share of a drag is.
    let below = rows(SplitSize::FixedFirst(100.0), rows(SplitSize::FixedFirst(50.0), tabs(B), tabs(C)), tabs(3));
    let mut root = rows(SplitSize::FixedFirst(200.0), tabs(A), below);
    let [_, b, _] = heights(&root, &rules);
    for _ in 0..200 {
        drag(&mut root, &rules, &[], -0.05);
    }
    let [_, tall_b, tall_c] = heights(&root, &rules);
    assert!(tall_b > b + 0.5 && (tall_b - tall_c).abs() < EPS, "both take their share: {tall_b}, {tall_c}");
}

/// A row at its greatest height leaves the rest of the room to the others.
#[trial]
fn a_full_row_under_the_canvas_leaves_the_room_to_the_others() {
    let canvas = |panel: &usize| *panel == A;
    let most = 130.0;
    let limits = |panel: &usize| {
        let least = Vec2::new(LEAST_WIDTH, LEAST_HEIGHT);
        if *panel == B { SizeLimits::new(least, Vec2::new(SizeLimits::BOUND, most)) } else { SizeLimits::at_least(least) }
    };
    let rules = FrameRules::new(&limits).canvas(&canvas);
    for (mut root, edge, _) in canvas_over_two_rows() {
        let [_, b, c] = heights(&root, &rules);
        drag(&mut root, &rules, &edge, -200.0);
        let [_, tall_b, tall_c] = heights(&root, &rules);
        assert!((tall_b - most - HEADER).abs() < EPS, "the capped row is full: {tall_b}");
        assert!((tall_b + tall_c - b - c - 200.0).abs() < EPS, "the other row takes the rest: {tall_c}");
    }
}

#[trial]
fn a_divider_between_two_rows_leaves_the_canvas_alone() {
    let canvas = |panel: &usize| *panel == A;
    let rules = FrameRules::new(&row_limits).canvas(&canvas);
    for (mut root, _, between) in canvas_over_two_rows() {
        let before = heights(&root, &rules);
        drag(&mut root, &rules, &between, 20.0);
        let after = heights(&root, &rules);
        assert!((after[0] - before[0]).abs() < EPS, "the canvas keeps its height: {before:?} to {after:?}");
        assert!((after[1] - before[1] - 20.0).abs() < EPS && (before[2] - after[2] - 20.0).abs() < EPS, "{before:?} to {after:?}");
    }
}

/// A row above the canvas gives way once the canvas is at its least height, and the rows below still share the room.
#[trial]
fn a_row_above_the_canvas_gives_way_after_it() {
    let canvas = |panel: &usize| *panel == A;
    let rules = FrameRules::new(&row_limits).canvas(&canvas);
    let below = rows(SplitSize::Ratio(0.6), rows(SplitSize::Ratio(0.7), tabs(A), tabs(B)), tabs(C));
    let mut root = rows(SplitSize::FixedFirst(200.0), tabs(3), below);
    let [_, b, c] = heights(&root, &rules);
    drag(&mut root, &rules, &[true, false], -2000.0);
    let [least, tall_b, tall_c] = heights(&root, &rules);
    assert!((least - LEAST_HEIGHT - HEADER).abs() < EPS, "the canvas is at its least height: {least}");
    assert!(tall_b > b && tall_c > c, "both rows grow");
    assert!((tall_b + tall_c - ROOM.height() + 2.0 * least).abs() < EPS, "the row above is at its least height too");

    // The row above gives what the canvas cannot, however little that is.
    let below = rows(SplitSize::FixedFirst(LEAST_HEIGHT + HEADER + 0.0495), tabs(A), rows(SplitSize::Ratio(0.5), tabs(B), tabs(C)));
    let root = rows(SplitSize::FixedFirst(200.0), tabs(3), below);
    let edits = tree::drag_sizes(&root, ROOM, &sizes(), &rules, &[true], -0.05);
    let above = edits.iter().find(|(path, _)| path.is_empty()).map(|(_, size)| *size);
    assert!(matches!(above, Some(SplitSize::FixedFirst(points)) if points < 199.9999 && points > 199.999), "it gives 0.0005: {edits:?}");
}

/// Columns side by side under the canvas get taller by the same height, each shared among the column's own rows, and
/// the first full column stops them.
#[trial]
fn each_column_under_the_canvas_shares_the_room_among_its_rows() {
    let canvas = |panel: &usize| *panel == A;
    let columns = || {
        let column = rows(SplitSize::Ratio(0.5), tabs(B), tabs(C));
        rows(SplitSize::FixedFirst(480.0), tabs(A), Node::split(Axis::X, SplitSize::Ratio(0.5), column, tabs(3)))
    };
    let rules = FrameRules::new(&row_limits).canvas(&canvas);
    let mut root = columns();
    let before = heights(&root, &rules);
    for delta in [-200.0, 200.0] {
        let [a, b, c] = heights(&root, &rules);
        drag(&mut root, &rules, &[], delta);
        let [new_a, new_b, new_c] = heights(&root, &rules);
        assert!((new_a - a - delta).abs() < EPS, "the edge is where it was dragged: {a} to {new_a}");
        assert!((new_b - b + delta / 2.0).abs() < 1.0 && (new_c - c + delta / 2.0).abs() < 1.0, "both rows take part: {new_b}, {new_c}");
    }
    let after = heights(&root, &rules);
    assert!(before.iter().zip(after).all(|(before, after)| (before - after).abs() < EPS), "dragged back: {before:?}, {after:?}");

    let most = 130.0;
    let limits = |panel: &usize| {
        let least = Vec2::new(LEAST_WIDTH, LEAST_HEIGHT);
        if *panel == A { SizeLimits::at_least(least) } else { SizeLimits::new(least, Vec2::new(SizeLimits::BOUND, most)) }
    };
    let rules = FrameRules::new(&limits).canvas(&canvas);
    let mut root = rows(
        SplitSize::FixedFirst(600.0),
        tabs(A),
        Node::split(Axis::X, SplitSize::Ratio(0.5), rows(SplitSize::Ratio(0.5), tabs(B), tabs(C)), tabs(3)),
    );
    drag(&mut root, &rules, &[], -2000.0);
    let [_, b, c] = heights(&root, &rules);
    assert!((b + c - most - HEADER).abs() < EPS && (b - c).abs() < 1.0, "the full column stops the other: {b}, {c}");
}

/// An accordion touches the divider under it with its last section only.
#[trial]
fn a_canvas_at_the_bottom_of_an_accordion_shares_the_room() {
    let canvas = |panel: &usize| *panel == A;
    let rules = FrameRules::new(&row_limits).canvas(&canvas);
    for (panels, together) in [(vec![A], true), (vec![3, A], true), (vec![A, 3], false)] {
        let entries = panels.iter().map(|&panel| StackEntry::new(panel)).collect();
        let below = rows(SplitSize::Ratio(0.5), tabs(B), tabs(C));
        let mut root = rows(SplitSize::FixedFirst(480.0), Node::stack(entries), below);
        let height = |root: &Node<usize>| {
            let frames = tree::frames(root, ROOM, &sizes(), &rules, false);
            frames.groups.iter().find(|group| group.anchor() == Some(&C)).expect("the last row shows").rect.height()
        };
        let before = height(&root);
        drag(&mut root, &rules, &[], -100.0);
        assert_eq!(height(&root) > before + 20.0, together, "sections {panels:?}");
    }
}

/// A split above the canvas's edge that a drag does not move keeps its stored size, also while its limits hold it back.
#[trial]
fn a_row_above_the_canvas_that_stays_keeps_its_stored_size() {
    let canvas = |panel: &usize| *panel == A;
    let rules = FrameRules::new(&row_limits).canvas(&canvas);
    let below = rows(SplitSize::Ratio(0.5), tabs(A), rows(SplitSize::Ratio(0.5), tabs(B), tabs(C)));
    let root = rows(SplitSize::Ratio(0.02), tabs(3), below);
    for delta in [40.0, -40.0] {
        let edits = tree::drag_sizes(&root, ROOM, &sizes(), &rules, &[true], delta);
        assert!(edits.iter().any(|(path, _)| path.as_slice() == [true]), "the dragged split changes");
        assert!(edits.iter().all(|(path, _)| !path.is_empty()), "the split above it does not: {edits:?}");
    }

    // The canvas and the row on it are both at their least height, first with a row above them that gives way inside
    // the part over the dragged edge, then with one beyond it.
    let stuck = || rows(SplitSize::Ratio(0.02), tabs(4), tabs(A));
    let below = || rows(SplitSize::Ratio(0.5), tabs(B), tabs(C));
    let inside = rows(SplitSize::FixedFirst(400.0), rows(SplitSize::FixedSecond(100.0), tabs(3), stuck()), below());
    let beyond = rows(SplitSize::FixedFirst(200.0), tabs(3), rows(SplitSize::FixedFirst(100.0), stuck(), below()));
    for (root, edge, still) in [(inside, vec![], vec![false, true]), (beyond, vec![true], vec![true, false])] {
        // A dock that starts between pixels measures its groups with rounding, which is no room to give.
        for top in [0.0, 0.6685] {
            let edits = tree::drag_sizes(&root, ROOM.translate(Vec2::new(0.0, top)), &sizes(), &rules, &edge, -40.0);
            assert!(edits.iter().any(|(path, _)| *path == edge), "the dragged split changes");
            assert!(edits.iter().all(|(path, _)| *path != still), "the one that stays does not, {top} down: {edits:?}");
        }
    }

    // The canvas and the two rows next to it have no room to move, so the seven rows below take the height the row on
    // top gives. Their shares add up with rounding, which moves no split around the canvas.
    let least = Vec2::new(LEAST_WIDTH, LEAST_HEIGHT);
    let limits = |panel: &usize| {
        if [B, C].contains(panel) { SizeLimits::new(least, Vec2::new(SizeLimits::BOUND, LEAST_HEIGHT)) } else { SizeLimits::at_least(least) }
    };
    let rules = FrameRules::new(&limits).canvas(&canvas);
    let seven = (5..11).fold(tabs(4), |below, panel| rows(SplitSize::Ratio(0.2), tabs(panel), below));
    let full = rows(SplitSize::Ratio(0.02), rows(SplitSize::Ratio(0.02), tabs(A), tabs(B)), tabs(C));
    let root = rows(SplitSize::FixedFirst(600.0), tabs(3), rows(SplitSize::FixedFirst(3.0 * (LEAST_HEIGHT + HEADER)), full, seven));
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH, 2000.0));
    for step in 1..=40 {
        let edits = tree::drag_sizes(&root, room, &sizes(), &rules, &[true, false, false], -(step as f32));
        assert!(edits.iter().any(|(path, _)| path.as_slice() == [true]), "the rows below take the height: {edits:?}");
        assert!(edits.iter().all(|(path, _)| !path.starts_with(&[true, false])), "no split around the canvas changes: {edits:?}");
    }
}

/// Only the divider under the lowest canvas shares the room; the one between two canvases moves those two.
#[trial]
fn a_divider_between_two_canvases_leaves_the_rows_below_alone() {
    let canvas = |panel: &usize| *panel == A || *panel == B;
    let rules = FrameRules::new(&row_limits).canvas(&canvas);
    let mut root = rows(SplitSize::FixedFirst(300.0), tabs(A), rows(SplitSize::FixedFirst(250.0), tabs(B), tabs(C)));
    let [a, b, c] = heights(&root, &rules);
    drag(&mut root, &rules, &[], -80.0);
    let [new_a, new_b, new_c] = heights(&root, &rules);
    assert!((new_a - a + 80.0).abs() < EPS && (new_b - b - 80.0).abs() < EPS && (new_c - c).abs() < EPS, "{new_a}, {new_b}, {new_c}");
}

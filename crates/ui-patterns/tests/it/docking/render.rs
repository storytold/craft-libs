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

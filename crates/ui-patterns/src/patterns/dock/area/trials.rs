//! Trials of the dock area's own arithmetic.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

use super::leaf_height_limits;
use crate::contract::SizeLimits;
use crate::docking::tree::{FrameRules, frames};
use crate::docking::{DockSizes, PanelSpec};
use crate::testing::style::{tokens, with_cx};
use crate::testing::trial;
use craft_behavior::Axis;
use craft_behavior::dock::{Action, Layout, Node, SplitSize};
use craft_theme::{Contrast, ControlSize, Mode, Variant};
use egui::{Pos2, Rect, Vec2};

/// The least size of each panel.
const LEAST: Vec2 = Vec2::new(80.0, 120.0);
/// A room taller than the two groups.
const ROOM: Vec2 = Vec2::new(400.0, 900.0);
/// What two heights that agree may differ by.
const SLACK: f32 = 0.01;

/// The least height the area notes for a group, which settles the rows when one closes, is the height the tree draws it
/// at when it is squeezed, whether the group shows its tab strip or hides it.
#[trial]
fn the_noted_least_height_of_a_group_is_the_height_it_is_squeezed_to() {
    let sizes = with_cx(&egui::Context::default(), &tokens(Mode::Light, Contrast::Standard), Variant::SECONDARY, ControlSize::Md, DockSizes::style);
    let spec = PanelSpec::new("Panel").limits(SizeLimits::at_least(LEAST));
    let room = Rect::from_min_size(Pos2::ZERO, ROOM);
    let least = [false, true].map(|hidden| {
        let root = Node::split(Axis::Y, SplitSize::Ratio(1.0), Node::tabs(vec![1_usize], 0), Node::tabs(vec![2, 3], 0));
        let mut layout = Layout::new(Some(root), Vec::new());
        layout.apply(Action::set_tabs_hidden(2, hidden)).expect("the group hides its tabs");
        let root = layout.root.expect("the tree");
        let limits = |_: &usize| spec.limits;
        let frames = frames(&root, room, &sizes, &FrameRules::new(&limits), false);
        let group = frames.groups.iter().find(|group| group.anchor() == Some(&2)).expect("the lower group shows");
        let [noted, _] = leaf_height_limits(group.node, &sizes, None, &|_| &spec);
        assert!((noted - group.rect.height()).abs() < SLACK, "hidden {hidden}: {noted} noted for {} drawn", group.rect.height());
        noted
    });
    assert!(least[1] < least[0], "a hidden strip takes no room: {least:?}");
}

//! Scene E, the node graph: its parts are present and an idle frame runs no memoized view.

use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use craft_ui_gallery::mock_apps::node_graph;
use egui::vec2;

/// The graph shows its nodes, the minimap and the properties of the selected node are there, and two idle frames run
/// nothing.
#[trial]
fn the_node_graph_scene_shows_its_parts_and_idles() {
    let mut fixture = Fixture::new(node_graph::show);
    fixture.room(vec2(1100.0, 640.0)).settle();
    assert!(fixture.by_label("Material graph").is_some(), "the node graph");
    assert!(fixture.by_label("Minimap").is_some(), "the minimap");
    for label in ["Scale", "Roughness", "Seed"] {
        assert!(fixture.by_label(label).is_some(), "the {label} property");
    }
    assert!(!fixture.by_role(Role::GRAPHICS_OBJECT).is_empty(), "the nodes");
    for _ in 0..2 {
        fixture.idle(1);
        let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, ..)| name).collect();
        assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
    }
}

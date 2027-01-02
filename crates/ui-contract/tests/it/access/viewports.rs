//! A second window open while the main window's tree is checked.

use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::trial;
use craft_ui_test_kit::contract::{Panel, Probe, Seen};
use craft_ui_test_kit::windows::Windows;
use egui::{ViewportBuilder, ViewportId};
use std::cell::RefCell;

const CHILD: &str = "second window";

/// The nodes below `top` in tree order: a container's regions are generic containers that parent's children lists
/// pass through, so the order of a container's children is the order of this walk.
fn below(tree: &craft_ui::testing::access::AccessTree, top: NodeKey) -> Vec<NodeKey> {
    let mut walk = Vec::new();
    for child in tree.children_of(top) {
        walk.push(child);
        walk.extend(below(tree, child));
    }
    walk
}

fn child() -> ViewportId {
    ViewportId::from_hash_of(CHILD)
}

#[trial]
fn a_reader_can_keep_a_settled_tree_while_the_next_frame_changes_the_same_node() {
    let seen = std::rc::Rc::new(RefCell::new(Seen::default()));
    let label = std::rc::Rc::new(std::cell::Cell::new("First"));
    let (shown, name) = (seen.clone(), label.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        Probe::new(&shown).id_salt("stable").label(name.get()).show(ui);
    });
    let host = craft_ui::runtime::windows::WindowHost::of(fixture.ctx());
    host.keep_access_tree();
    fixture.settle();
    let first = host.access_tree(ViewportId::ROOT).expect("the first frame has a tree");
    let id = seen.borrow().id.expect("shown");
    assert_eq!(first.name(id), Some("First"));
    label.set("Second");
    fixture.frame(Vec::new());
    let second = host.access_tree_view(ViewportId::ROOT).expect("the next frame has a tree");
    assert_eq!(second.name(id), Some("Second"));
    assert_eq!(first.name(id), Some("First"));
}

/// The nodes of three probes in show order below a container whose pass opens a second window between the second
/// and the third probe: the second window's pass runs nested inside the main window's.
#[trial]
fn a_second_window_adds_no_nodes_to_the_main_windows_tree_and_leaves_its_order() {
    let windows = Windows::new();
    let (first, second, third, kid) =
        (RefCell::new(Seen::default()), RefCell::new(Seen::default()), RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let mut panel = None;
    let mut out = None;
    for _ in 0..3 {
        out = Some(windows.frame(vec![], vec![], |ui| {
            let shown = Panel::new().label("Main").id_salt("main").show(ui, |ui, _| {
                Probe::new(&first).label("First").show(ui);
                Probe::new(&second).label("Second").show(ui);
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                    Probe::new(&kid).label("Kid").show(cui);
                });
                Probe::new(&third).label("Third").show(ui);
            });
            panel = Some(shown.output.id);
        }));
    }
    let out = out.expect("a frame ran");
    let (panel, ids) = (panel.expect("shown"), [&first, &second, &third].map(|seen| seen.borrow().id.expect("updated")));
    let kid = kid.borrow().id.expect("the second window ran");
    let (_, main) = out.trees.iter().find(|(id, _)| *id == ViewportId::ROOT).expect("the main window made a tree");
    let (_, other) = out.trees.iter().find(|(id, _)| *id == child()).expect("the second window made a tree");
    assert!(!main.has(kid), "the second window's node is not in the main window's tree");
    assert!(other.has(kid), "the second window's tree holds its own node");
    assert!(ids.iter().all(|id| !other.has(*id)), "the main window's nodes are not in the second window's tree");
    let keys = ids.map(NodeKey::of);
    let order: Vec<NodeKey> = below(main, NodeKey::of(panel)).into_iter().filter(|key| keys.contains(key)).collect();
    assert_eq!(order, keys, "the probes keep their show order below the container");
}

/// A view settled before a reader attached builds its nodes in show order on
/// attachment and keeps them in that order on subsequent replays.
#[trial]
fn a_reader_attaching_to_a_settled_view_gets_its_controls_in_order() {
    use craft_ui::contract::MemoView;
    use craft_ui::runtime::windows::WindowHost;
    use craft_ui::testing::{Frames, MemoRun, last_frame_memo_runs};

    let mut frames = Frames::new();
    let host = WindowHost::of(&frames.ctx);
    let mut show = |ui: &mut egui::Ui| {
        MemoView::new("reader", (), |_, ui| {
            for name in ["First", "Second"] {
                let seen = RefCell::new(Seen::default());
                Probe::new(&seen).label(name).automation_key(name).show(ui);
            }
        })
        .show(ui);
    };
    let replayed = |frames: &Frames| last_frame_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed);
    for _ in 0..2 {
        frames.ctx.disable_accesskit();
        frames.idle(30, &mut show);
        assert!(replayed(&frames) && host.access_tree(ViewportId::ROOT).is_none());
        host.keep_access_tree();
        for passes in [1, 30] {
            frames.idle(passes, &mut show);
            let tree = host.access_tree(ViewportId::ROOT).expect("the attached reader gets the view");
            let root = tree.root_key().expect("a tree root");
            let keys: Vec<_> =
                below(&tree, root).into_iter().filter_map(|node| tree.key_of(node)).filter(|key| matches!(*key, "First" | "Second")).collect();
            assert_eq!(keys, ["First", "Second"]);
        }
        assert!(replayed(&frames));
    }
}

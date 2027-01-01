//! The update of a pass is one tree: every node is listed by one other node, and every listed child has a node.

use craft_ui::testing::access::join_tree;
use craft_ui::testing::{Frames, trial};
use egui::accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
use egui::{Context, FullOutput, Plugin};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// An update under the root 0 whose nodes list the given children.
fn update(nodes: &[(u64, &[u64])]) -> TreeUpdate {
    let node = |children: &[u64]| {
        let mut node = Node::new(Role::Group);
        node.set_children(children.iter().map(|id| NodeId(*id)).collect::<Vec<_>>());
        node
    };
    TreeUpdate {
        nodes: nodes.iter().map(|(id, children)| (NodeId(*id), node(children))).collect(),
        tree: Some(TreeInfo::new(NodeId(0))),
        tree_id: TreeId::ROOT,
        focus: NodeId(0),
    }
}

fn joined(nodes: &[(u64, &[u64])]) -> TreeUpdate {
    let mut tree = update(nodes);
    assert!(join_tree(&mut tree).is_some(), "the fault is reported: {nodes:?}");
    assert_eq!(join_tree(&mut tree), None, "the result is one tree: {tree:?}");
    tree
}

#[trial]
fn an_update_that_is_one_tree_is_not_written() {
    let nodes: &[(u64, &[u64])] = &[(3, &[]), (0, &[1, 2]), (2, &[]), (1, &[3])];
    let mut tree = update(nodes);
    assert_eq!(join_tree(&mut tree), None);
    assert_eq!(tree, update(nodes));
}

#[trial]
fn a_node_that_nothing_lists_goes_under_the_root_with_what_it_holds() {
    assert_eq!(joined(&[(0, &[1]), (1, &[]), (3, &[]), (2, &[3])]), update(&[(0, &[1, 2]), (1, &[]), (3, &[]), (2, &[3])]));
}

#[trial]
fn nodes_that_only_list_one_another_go_under_the_root() {
    assert_eq!(joined(&[(0, &[]), (1, &[2]), (2, &[1])]), update(&[(0, &[1]), (1, &[2]), (2, &[])]));
    // What hangs below the ring stays there, also when its node comes first.
    assert_eq!(joined(&[(3, &[]), (0, &[]), (1, &[2]), (2, &[1, 3])]), update(&[(3, &[]), (0, &[2]), (1, &[]), (2, &[1, 3])]));
}

#[trial]
fn a_child_without_a_node_and_a_child_listed_twice_are_taken_out() {
    assert_eq!(joined(&[(0, &[9, 1, 8, 1, 2]), (1, &[]), (2, &[])]), update(&[(0, &[1, 2]), (1, &[]), (2, &[])]));
    assert_eq!(joined(&[(0, &[1, 2]), (1, &[]), (2, &[1, 0])]), update(&[(0, &[1, 2]), (1, &[]), (2, &[])]));
}

#[trial]
fn the_last_of_the_nodes_with_one_id_stays() {
    assert_eq!(joined(&[(1, &[2]), (0, &[1]), (1, &[3]), (3, &[])]), update(&[(0, &[1]), (1, &[3]), (3, &[])]));
}

#[trial]
fn the_report_describes_the_first_faults_and_counts_the_others() {
    let reported = |last: u64| {
        let nodes: Vec<(u64, &[u64])> = (0..=last).map(|id| (id, &[][..])).collect();
        join_tree(&mut update(&nodes)).unwrap_or_default()
    };
    let ring = join_tree(&mut update(&[(0, &[]), (1, &[2]), (2, &[1])])).unwrap_or_default();
    assert!(ring.contains("only nodes below") && !ring.contains("no node lists"), "a ring is described as one: {ring}");
    let back_edge = join_tree(&mut update(&[(0, &[1]), (1, &[0])]));
    assert_eq!(back_edge.as_deref(), Some("Group (#1) lists Group (#0), which has a place already"));
    let (five, seven) = (reported(5), reported(7));
    assert!(five.contains("(#5)") && !five.contains("more"), "each of five faults is described: {five}");
    assert!(seven.contains("(#5)") && !seven.contains("(#6)") && seven.ends_with("; and 2 more"), "two of seven are counted: {seven}");
}

#[trial]
fn an_update_without_its_root_is_left_as_it_is() {
    let mut no_info = update(&[(1, &[]), (2, &[9])]);
    no_info.tree = None;
    let mut no_root = update(&[(1, &[]), (2, &[9])]);
    for tree in [&mut no_info, &mut no_root] {
        let before = tree.clone();
        assert_eq!(join_tree(tree), None);
        assert_eq!(*tree, before);
    }
}

/// A test build reports the fault where it is made, so the tests of a component find it. An ask for another pass that
/// egui turns down leaves the pass the last one, which is reported too.
#[trial]
fn a_pass_whose_nodes_are_not_one_tree_fails_a_test_build() {
    for asks in [false, true] {
        let mut frames = Frames::new();
        frames.ctx.enable_accesskit();
        frames.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        let run = catch_unwind(AssertUnwindSafe(|| {
            frames.frame(vec![], |ui| {
                drop(ui.button("Named"));
                ui.ctx().accesskit_node_builder(ui.unique_id(), Node::clear_children);
                if asks {
                    ui.ctx().request_discard("the frame has no other pass");
                }
            })
        }));
        let message = run.err().and_then(|panic| panic.downcast_ref::<String>().cloned()).unwrap_or_default();
        assert!(message.contains("not one tree") && message.contains("Named"), "the message names the node: {message:?}");
    }
}

/// A plugin after the runtime can ask for another pass in its output hook, when the runtime has read the tree already.
/// The pass is discarded with its fault, and a frame that keeps the fault reports it.
#[trial]
fn a_pass_that_a_later_output_hook_discards_is_not_reported() {
    struct DiscardsOnce(bool);

    impl Plugin for DiscardsOnce {
        fn debug_name(&self) -> &'static str {
            "discard one output"
        }

        fn output_hook(&mut self, _: &Context, output: &mut FullOutput) {
            if std::mem::take(&mut self.0) {
                output.platform_output.request_discard_reasons.push(egui::RepaintCause::new_reason(self.debug_name()));
            }
        }
    }

    for discards in [true, false] {
        let mut frames = Frames::new();
        frames.ctx.enable_accesskit();
        frames.ctx.add_plugin(DiscardsOnce(discards));
        let mut broken = true;
        let run = catch_unwind(AssertUnwindSafe(|| {
            frames.frame(vec![], |ui| {
                drop(ui.button("Named"));
                if std::mem::take(&mut broken) {
                    ui.ctx().accesskit_node_builder(ui.unique_id(), Node::clear_children);
                }
            })
        }));
        let message = run.map_err(|panic| panic.downcast_ref::<String>().cloned().unwrap_or_default());
        match message {
            Ok(passes) => assert_eq!((discards, passes), (true, 2)),
            Err(message) => assert!(!discards && message.contains("not one tree"), "discards: {discards}, {message:?}"),
        }
    }
}

/// The next pass of the frame can bring the parent of a node, so the one egui discards is repaired and does not fail.
#[trial]
fn a_discarded_pass_whose_nodes_are_not_one_tree_is_not_reported() {
    #[derive(Default)]
    struct PassUpdates(Vec<Option<TreeUpdate>>);

    impl Plugin for PassUpdates {
        fn debug_name(&self) -> &'static str {
            "record accessibility updates"
        }

        fn output_hook(&mut self, _: &Context, output: &mut FullOutput) {
            self.0.push(output.platform_output.accesskit_update.clone());
        }
    }

    let mut frames = Frames::new();
    frames.ctx.enable_accesskit();
    frames.ctx.add_plugin(PassUpdates::default());
    let mut broken = true;
    let passes = frames.frame(vec![], |ui| {
        drop(ui.button("Named"));
        if std::mem::take(&mut broken) {
            ui.ctx().accesskit_node_builder(ui.unique_id(), Node::clear_children);
            ui.ctx().request_discard("the next pass has the whole tree");
        }
    });
    assert_eq!(passes, 2, "egui runs the pass again");
    let recorded = frames.ctx.plugin::<PassUpdates>();
    let mut recorded = recorded.lock();
    assert_eq!(recorded.0.len(), passes);
    let first = recorded.0[0].as_mut().expect("the discarded pass has an update");
    let (named, _) =
        first.nodes.iter().find(|(_, node)| node.role() == Role::Button && node.label() == Some("Named")).expect("the Named button has a node");
    assert!(first.nodes.iter().any(|(_, node)| node.children().contains(named)), "the discarded pass gives the Named button a parent");
    assert_eq!(join_tree(first), None, "the discarded pass is already one tree");
}

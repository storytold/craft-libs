//! The grouping and z-order contract: projection, convergence and the
//! conflict rules the resolver promises.

use craft_structure::{ChangeSet, Conflict, GroupId, Node, Place, Refused, StructureOp, Tree, ZOrder};

fn object(id: &str) -> Node {
    Node::Object(id.into())
}

fn group_node(id: &str) -> Node {
    Node::Group(id.into())
}

fn group(id: &str) -> GroupId {
    id.into()
}

fn set(ops: Vec<StructureOp>) -> ChangeSet {
    ChangeSet { base: 12, ops }
}

fn apply(tree: &mut Tree, ops: Vec<StructureOp>) {
    tree.apply(&set(ops)).expect("the change set is accepted");
}

fn names(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(Node::key).collect()
}

fn base() -> Tree {
    Tree::new(vec![object("A"), object("B"), group_node("G")]).expect("tree")
}

fn grouped() -> Tree {
    let mut tree = base();
    tree.fill_group(&group("G"), vec![object("C")]).expect("fill G");
    tree
}

#[test]
fn grouping_takes_the_topmost_member_slot_and_keeps_paint_order() {
    let mut tree = Tree::new(vec![object("A"), object("B"), object("C"), object("D")]).expect("tree");
    apply(&mut tree, vec![StructureOp::Group { group: group("G"), members: vec![object("B"), object("D")] }]);

    // D was the topmost member, so the group takes its slot; B and D collapse
    // into the group in their original paint order.
    assert_eq!(names(tree.root()), ["A", "C", "G"]);
    assert_eq!(names(tree.children(&group("G")).expect("filled")), ["B", "D"]);
}

#[test]
fn a_group_can_nest_and_travels_as_one_node() {
    let mut tree = Tree::new(vec![object("A"), object("B"), object("C")]).expect("tree");
    apply(
        &mut tree,
        vec![
            StructureOp::Group { group: group("G1"), members: vec![object("A"), object("B")] },
            StructureOp::Group { group: group("G2"), members: vec![group_node("G1"), object("C")] },
        ],
    );

    assert_eq!(names(tree.root()), ["G2"]);
    assert_eq!(names(tree.children(&group("G2")).expect("G2")), ["G1", "C"]);
    assert_eq!(names(tree.children(&group("G1")).expect("G1")), ["A", "B"]);

    apply(&mut tree, vec![StructureOp::Move { node: group_node("G2"), to: Place { parent: None, order: ZOrder::Back } }]);
    assert_eq!(names(tree.root()), ["G2"]);
    assert_eq!(names(tree.children(&group("G2")).expect("G2")), ["G1", "C"]);
}

#[test]
fn ungroup_splices_children_in_place_and_retires_the_id() {
    let mut tree = Tree::new(vec![object("A"), group_node("G"), object("B")]).expect("tree");
    tree.fill_group(&group("G"), vec![object("C"), object("D")]).expect("fill G");
    apply(&mut tree, vec![StructureOp::Ungroup { group: group("G") }]);

    assert_eq!(names(tree.root()), ["A", "C", "D", "B"]);
    assert_eq!(tree.children(&group("G")), None);

    let refused = tree
        .apply(&set(vec![StructureOp::Group { group: group("G"), members: vec![object("A"), object("C")] }]))
        .expect_err("a retired id is single-use");
    assert_eq!(refused, Refused { index: 0, conflict: Conflict::GroupIdRetired(group("G")) });
}

#[test]
fn every_replica_that_saw_the_same_prefix_converges_on_the_same_order() {
    let ops = vec![
        StructureOp::Move { node: object("C"), to: Place { parent: None, order: ZOrder::Back } },
        StructureOp::Group { group: group("N"), members: vec![object("A"), object("B")] },
        StructureOp::Move { node: group_node("N"), to: Place { parent: None, order: ZOrder::Front } },
    ];
    let mut first = Tree::new(vec![object("A"), object("B"), object("C")]).expect("first");
    let mut second = Tree::new(vec![object("A"), object("B"), object("C")]).expect("second");
    apply(&mut first, ops.clone());
    apply(&mut second, ops);

    assert_eq!(first, second);
    assert_eq!(names(first.root()), ["C", "N"]);
    assert_eq!(names(first.children(&group("N")).expect("N")), ["A", "B"]);
}

#[test]
fn a_placement_is_atomic_so_parent_and_z_cannot_mix() {
    let mut tree = grouped();
    // First command reparents A into G at the front.
    apply(&mut tree, vec![StructureOp::Move { node: object("A"), to: Place { parent: Some(group("G")), order: ZOrder::Front } }]);
    assert_eq!(names(tree.children(&group("G")).expect("G")), ["C", "A"]);

    // A later command places A wholesale again: its parent comes from this
    // command, not from the first one, and so does its z.
    apply(&mut tree, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::After(object("B")) } }]);
    assert_eq!(names(tree.root()), ["B", "A", "G"]);
    assert_eq!(names(tree.children(&group("G")).expect("G")), ["C"]);

    // The reverse relay order gives the other whole placement, never a mixture.
    let mut reversed = grouped();
    apply(&mut reversed, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::After(object("B")) } }]);
    apply(&mut reversed, vec![StructureOp::Move { node: object("A"), to: Place { parent: Some(group("G")), order: ZOrder::Front } }]);
    assert_eq!(names(reversed.root()), ["B", "G"]);
    assert_eq!(names(reversed.children(&group("G")).expect("G")), ["C", "A"]);
}

#[test]
fn an_anchor_that_moved_elsewhere_is_refused_not_guessed() {
    let mut tree = grouped();
    // B leaves the root before the anchored command is applied.
    apply(&mut tree, vec![StructureOp::Move { node: object("B"), to: Place { parent: Some(group("G")), order: ZOrder::Front } }]);

    let refused = tree
        .apply(&set(vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Before(object("B")) } }]))
        .expect_err("the anchor moved");
    assert_eq!(refused, Refused { index: 0, conflict: Conflict::AnchorMoved { anchor: object("B"), expected: None, found: Some(group("G")) } });
    // A stays where it was; the resolver never appends it silently.
    assert_eq!(names(tree.root()), ["A", "G"]);
}

#[test]
fn a_change_set_applies_all_operations_or_none() {
    let mut tree = Tree::new(vec![object("A"), object("B")]).expect("tree");
    let before = tree.clone();
    let refused = tree
        .apply(&set(vec![
            StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Front } },
            StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Before(object("Z")) } },
        ]))
        .expect_err("the second operation names no anchor");

    assert_eq!(refused, Refused { index: 1, conflict: Conflict::UnknownAnchor(object("Z")) });
    assert_eq!(tree, before, "the first move is rolled back with the set");
}

#[test]
fn a_group_cannot_be_placed_inside_itself() {
    let mut tree = Tree::new(vec![group_node("G")]).expect("tree");
    tree.fill_group(&group("G"), vec![group_node("H")]).expect("fill G");
    tree.fill_group(&group("H"), vec![object("A")]).expect("fill H");

    let refused = tree
        .apply(&set(vec![StructureOp::Move { node: group_node("G"), to: Place { parent: Some(group("H")), order: ZOrder::Front } }]))
        .expect_err("a group cannot move into its own subtree");
    assert_eq!(refused.conflict, Conflict::Cycle);

    let refused = tree
        .apply(&set(vec![StructureOp::Move { node: group_node("G"), to: Place { parent: Some(group("G")), order: ZOrder::Front } }]))
        .expect_err("a group cannot be its own parent");
    assert_eq!(refused.conflict, Conflict::Cycle);
}

#[test]
fn grouping_members_of_two_containers_is_refused() {
    let mut tree = Tree::new(vec![object("A"), group_node("G")]).expect("tree");
    tree.fill_group(&group("G"), vec![object("B")]).expect("fill G");

    let refused = tree
        .apply(&set(vec![StructureOp::Group { group: group("N"), members: vec![object("A"), object("B")] }]))
        .expect_err("the members are not siblings");
    assert_eq!(refused.conflict, Conflict::NotSiblings { member: object("B"), parent: Some(group("G")) });
    assert_eq!(names(tree.root()), ["A", "G"]);
}

#[test]
fn empty_and_duplicate_groups_are_refused() {
    let mut tree = Tree::new(vec![object("A"), object("B")]).expect("tree");

    let empty = tree.apply(&set(vec![StructureOp::Group { group: group("N"), members: Vec::new() }])).expect_err("an empty group is not a group");
    assert_eq!(empty.conflict, Conflict::EmptyGroup);

    let duplicate = tree
        .apply(&set(vec![StructureOp::Group { group: group("N"), members: vec![object("A"), object("A")] }]))
        .expect_err("a member appears twice");
    assert_eq!(duplicate.conflict, Conflict::DuplicateMember(object("A")));

    apply(&mut tree, vec![StructureOp::Group { group: group("N"), members: vec![object("A")] }]);
    let reused = tree.apply(&set(vec![StructureOp::Group { group: group("N"), members: vec![object("B")] }])).expect_err("a live group id is taken");
    assert_eq!(reused.conflict, Conflict::GroupIdInUse(group("N")));
}

#[test]
fn front_and_back_name_the_edges_and_before_and_after_name_a_sibling() {
    let mut tree = Tree::new(vec![object("A"), object("B"), object("C")]).expect("tree");
    apply(&mut tree, vec![StructureOp::Move { node: object("C"), to: Place { parent: None, order: ZOrder::Back } }]);
    assert_eq!(names(tree.root()), ["C", "A", "B"]);

    apply(&mut tree, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Front } }]);
    assert_eq!(names(tree.root()), ["C", "B", "A"]);

    apply(&mut tree, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Before(object("C")) } }]);
    assert_eq!(names(tree.root()), ["A", "C", "B"]);

    apply(&mut tree, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::After(object("B")) } }]);
    assert_eq!(names(tree.root()), ["C", "B", "A"]);
}

#[test]
fn a_node_cannot_be_its_own_anchor() {
    let mut tree = Tree::new(vec![object("A"), object("B")]).expect("tree");
    let refused = tree
        .apply(&set(vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::After(object("A")) } }]))
        .expect_err("the anchor is the node");
    assert_eq!(refused.conflict, Conflict::AnchorIsNode(object("A")));
}

#[test]
fn projection_fills_groups_outermost_first() {
    let mut tree = Tree::new(vec![object("A"), group_node("G")]).expect("tree");
    assert_eq!(tree.children(&group("G")), None);

    tree.fill_group(&group("G"), vec![object("B"), group_node("H")]).expect("fill G");
    tree.fill_group(&group("H"), vec![object("C")]).expect("fill H");

    assert_eq!(names(tree.root()), ["A", "G"]);
    assert_eq!(names(tree.children(&group("G")).expect("G")), ["B", "H"]);
    assert_eq!(names(tree.children(&group("H")).expect("H")), ["C"]);
    assert_eq!(tree.find(&object("C")), Some((Some(group("H")), 0)));

    let twice = tree.fill_group(&group("G"), vec![object("D")]).expect_err("already filled");
    assert_eq!(twice, Conflict::GroupIdInUse(group("G")));
}

#[test]
fn a_deleted_node_is_unknown_and_never_resurrected() {
    let mut tree = Tree::new(vec![object("B")]).expect("tree");
    // The app's own delete removed A from the projection before this set.
    let refused =
        tree.apply(&set(vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Front } }])).expect_err("A is gone");
    assert_eq!(refused.conflict, Conflict::UnknownNode(object("A")));
    assert_eq!(names(tree.root()), ["B"]);
}

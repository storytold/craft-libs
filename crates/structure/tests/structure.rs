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
fn moving_the_last_child_out_dissolves_the_group_and_retires_it() {
    let mut tree = grouped();
    apply(&mut tree, vec![StructureOp::Move { node: object("C"), to: Place { parent: None, order: ZOrder::Front } }]);

    // C was G's only child: the move dissolves G the way Ungroup would, so no
    // empty live group is left behind.
    assert_eq!(names(tree.root()), ["A", "B", "C"]);
    assert_eq!(tree.children(&group("G")), None);
    assert!(tree.is_retired(&group("G")));

    // A joining replica projects the same root with the tombstone and refuses
    // the retired id; the projection can never fill an empty group.
    let joined = Tree::with_retired(tree.root().to_vec(), tree.retired().iter().cloned()).expect("join");
    assert_eq!(joined, tree);
    assert_eq!(joined.children(&group("G")), None);
    let mut fill = joined.clone();
    assert_eq!(fill.fill_group(&group("G"), vec![object("A")]), Err(Conflict::GroupIdRetired(group("G"))));

    let mut joined = joined;
    let refused = joined.apply(&set(vec![StructureOp::Group { group: group("G"), members: vec![object("A")] }])).expect_err("retired");
    assert_eq!(refused, Refused { index: 0, conflict: Conflict::GroupIdRetired(group("G")) });
}

#[test]
fn dissolving_an_empty_group_cascades_up_the_parent_chain() {
    let mut tree = Tree::new(vec![object("A"), group_node("Outer")]).expect("tree");
    tree.fill_group(&group("Outer"), vec![group_node("Inner")]).expect("fill Outer");
    tree.fill_group(&group("Inner"), vec![object("B")]).expect("fill Inner");

    apply(&mut tree, vec![StructureOp::Move { node: object("B"), to: Place { parent: None, order: ZOrder::Front } }]);

    // Emptying Inner dissolves it; that removed Outer's only child, so Outer
    // dissolves too.
    assert_eq!(names(tree.root()), ["A", "B"]);
    assert!(tree.is_retired(&group("Inner")));
    assert!(tree.is_retired(&group("Outer")));
    assert_eq!(Tree::with_retired(tree.root().to_vec(), tree.retired().iter().cloned()).expect("join"), tree);
}

#[test]
fn a_join_projection_carries_retired_ids_and_still_mints_fresh_ones() {
    let mut tree = Tree::new(vec![object("A"), group_node("G")]).expect("tree");
    tree.fill_group(&group("G"), vec![object("B")]).expect("fill G");
    apply(&mut tree, vec![StructureOp::Ungroup { group: group("G") }]);

    // The document keeps only the root and its tombstones; the join path must
    // hand both back to the resolver.
    let mut joined = Tree::with_retired(tree.root().to_vec(), [group("G")]).expect("join");
    assert_eq!(joined, tree);
    assert_eq!(
        joined.apply(&set(vec![StructureOp::Group { group: group("G"), members: vec![object("A")] }])),
        Err(Refused { index: 0, conflict: Conflict::GroupIdRetired(group("G")) })
    );

    // A fresh id is unaffected by the history.
    apply(&mut joined, vec![StructureOp::Group { group: group("H"), members: vec![object("A"), object("B")] }]);
    assert_eq!(names(joined.root()), ["H"]);
    assert_eq!(names(joined.children(&group("H")).expect("H")), ["A", "B"]);
}

#[test]
fn a_projection_cannot_resurrect_a_retired_id() {
    let err = Tree::with_retired(vec![group_node("G")], [group("G")]).expect_err("a declared id cannot be retired");
    assert_eq!(err, Conflict::GroupIdRetired(group("G")));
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
    apply(&mut tree, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::After { shape: object("B") } } }]);
    assert_eq!(names(tree.root()), ["B", "A", "G"]);
    assert_eq!(names(tree.children(&group("G")).expect("G")), ["C"]);

    // The reverse relay order gives the other whole placement, never a mixture.
    let mut reversed = grouped();
    apply(&mut reversed, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::After { shape: object("B") } } }]);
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
        .apply(&set(vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Before { shape: object("B") } } }]))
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
            StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Before { shape: object("Z") } } },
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

    apply(&mut tree, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::Before { shape: object("C") } } }]);
    assert_eq!(names(tree.root()), ["A", "C", "B"]);

    apply(&mut tree, vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::After { shape: object("B") } } }]);
    assert_eq!(names(tree.root()), ["C", "B", "A"]);
}

#[test]
fn a_node_cannot_be_its_own_anchor() {
    let mut tree = Tree::new(vec![object("A"), object("B")]).expect("tree");
    let refused = tree
        .apply(&set(vec![StructureOp::Move { node: object("A"), to: Place { parent: None, order: ZOrder::After { shape: object("A") } } }]))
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

/// The author mints a group id and the replica applies it: the resolver never
/// invents one, so two sessions minting at the same counter step do not collide
/// and a dissolved id stays retired.
#[test]
fn the_author_mints_a_group_id_and_the_replica_applies_it() {
    let ada = GroupId::mint("ada", 1);
    let bo = GroupId::mint("bo", 1);
    assert_ne!(ada, bo, "two sessions at the same counter step do not collide");

    let mut tree = Tree::new(vec![object("A"), object("B"), object("C")]).expect("tree");
    apply(&mut tree, vec![StructureOp::Group { group: ada.clone(), members: vec![object("A"), object("B")] }]);
    assert_eq!(names(tree.root()), [ada.as_str(), "C"], "the minted id is the group's key, in the topmost member's slot");

    apply(&mut tree, vec![StructureOp::Ungroup { group: ada.clone() }]);
    let reused =
        tree.apply(&set(vec![StructureOp::Group { group: ada.clone(), members: vec![object("C")] }])).expect_err("a dissolved id is single-use");
    assert_eq!(reused.conflict, Conflict::GroupIdRetired(ada));
}

/// A consumer with a key of its own (a slide beside the object) instantiates
/// the wire vocabulary and keeps one JSON shape; the resolver still runs on
/// `Node`.
#[cfg(feature = "serde")]
#[test]
fn an_app_key_instantiates_the_wire_vocabulary() {
    use serde::{Deserialize, Serialize};
    use serde_json::json;

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SlideKey {
        slide: u32,
        shape: u32,
    }

    let key = SlideKey { slide: 7, shape: 11 };
    let order: ZOrder<SlideKey> = ZOrder::After { shape: key.clone() };
    assert_eq!(serde_json::to_value(&order).expect("order"), json!({"anchor": "after", "shape": {"slide": 7, "shape": 11}}));
    let back: ZOrder<SlideKey> = serde_json::from_value(json!({"anchor": "after", "shape": {"slide": 7, "shape": 11}})).expect("order");
    assert_eq!(back, order);

    let place: Place<SlideKey, SlideKey> = Place { parent: Some(key.clone()), order: ZOrder::Front };
    assert_eq!(serde_json::to_value(&place).expect("place"), json!({"parent": {"slide": 7, "shape": 11}, "order": {"anchor": "front"}}));
    let root: Place<SlideKey, SlideKey> = serde_json::from_value(json!({"order": {"anchor": "back"}})).expect("root place");
    assert_eq!(root, Place { parent: None, order: ZOrder::Back }, "an absent parent is the root");
}

/// The contract's own wire: keys are strings, `Node` names its kind, ops are
/// tagged by `op` and the change set carries its base.
#[cfg(feature = "serde")]
#[test]
fn the_contract_wire_round_trips() {
    use serde_json::json;

    let set = ChangeSet {
        base: 12,
        ops: vec![
            StructureOp::Move { node: object("A"), to: Place { parent: Some(group("G")), order: ZOrder::Before { shape: object("B") } } },
            StructureOp::Group { group: group("N"), members: vec![object("C"), object("D")] },
            StructureOp::Ungroup { group: group("N") },
        ],
    };
    let value = serde_json::to_value(&set).expect("change set");
    assert_eq!(
        value,
        json!({
            "base": 12,
            "ops": [
                {"op": "move", "node": {"kind": "object", "id": "A"}, "to": {"parent": "G", "order": {"anchor": "before", "shape": {"kind": "object", "id": "B"}}}},
                {"op": "group", "group": "N", "members": [{"kind": "object", "id": "C"}, {"kind": "object", "id": "D"}]},
                {"op": "ungroup", "group": "N"}
            ]
        })
    );
    let back: ChangeSet = serde_json::from_value(value).expect("change set");
    assert_eq!(back, set);
}

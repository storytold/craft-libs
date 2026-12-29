//! Counts of one role, checks that a name is on no node or on some node, and counts of other things.

#[trial]
fn duplicate_served_names_keep_one_row_and_its_favorite() {
    let rows = fx.by_role(Role::TREE_ITEM);
    let names: Vec<_> = rows.iter().filter_map(|row| fx.tree().name_of(row.node)).collect();
    assert_eq!(names, expected, "one row for each shown family, in alphabetical order");
    assert_eq!(rows.iter().filter(|row| fx.tree().name_of(row.node) == Some("Inter")).count(), 1);
    assert_eq!(tree.with_role(Role::BUTTON).into_iter().filter(|key| tree.name_of(*key) == Some("Save")).count(), 1);
}

fn named(fixture: &Fixture, label: &str) -> usize {
    let tree = fixture.tree();
    tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some(label)).count()
}

/// No node of any role has the name of a closed field, and an open one can have several.
#[trial]
fn enter_closes_the_fields() {
    assert_eq!(named(&fixture, "Gamma"), 0, "closed, there is no field");
    assert!(named(&fixture, "Gamma") > 0, "the double click opens the fields");
    assert!(named(&fixture, "Gamma") != 0);
    let before = named(&fixture, "Gamma");
    fixture.settle();
    assert_eq!(named(&fixture, "Gamma"), before, "settling adds no field");
    let none = 0;
    assert_eq!(named(&fixture, "Black"), none);
}

#[trial]
fn a_local_takes_the_count_of_one_role() {
    let mut count = named(&fixture, "Gamma");
    println!("{count} nodes of every role");
    count = tree.with_role(Role::BUTTON).into_iter().filter(|key| tree.name_of(*key) == Some("Gamma")).count();
    assert_eq!(count, 1);
    let count = tree.with_role(Role::BUTTON).into_iter().filter(|key| tree.name_of(*key) == Some("Black")).count();
    let buttons = count;
    let count = named(&fixture, "Black");
    assert_eq!(buttons, 1, "of {count} nodes");
}

fn expect_named(fixture: &Fixture, label: &str, expected: usize) {
    assert_eq!(named(fixture, label), expected);
}

/// A condition besides the name can pick the one node that the test means.
#[trial]
fn one_label_node_is_named() {
    let labels = tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Set") && tree.role_of(*key) == Some(Role::LABEL)).count();
    assert_eq!(labels, 1);
    let shown = tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Set")).filter(|key| tree.bounds_of(*key).is_some()).count();
    assert_eq!(shown, 1);
    assert_eq!(tree.keys().into_iter().filter(|key| tree.selected_of(*key) == Some(true)).count(), 1);
}

/// The condition on the role can stand in the block of the condition on the name.
#[trial]
fn a_block_asks_for_the_role_too() {
    let update = fixture.tree().update();
    let labels = update.nodes.iter().filter(|(_, node)| node.label().is_some_and(|name| { name == "Set" && node.role() == Role::LABEL })).count();
    assert_eq!(labels, 1);
    let labels = update.nodes.iter().filter(|(_, node)| node.label().is_some_and(|name| {
        let label = name == "Set" && node.role() == Role::LABEL;
        label
    })).count();
    assert_eq!(labels, 1);
    let labels = update.nodes.iter().filter(|(_, node)| node.label().is_some_and(|name| {
        if node.role() != Role::LABEL {
            return false;
        }
        name == "Set"
    })).count();
    assert_eq!(labels, 1);
}

/// The count in the pattern is another one.
#[trial]
fn a_pattern_hides_a_count_in_its_branch() {
    let count = named(&fixture, "Gamma");
    if let Some(count) = rows.first() {
        assert_eq!(*count, 1);
    }
    while let Some(count) = queue.pop() {
        assert_eq!(count, 1);
    }
    assert!(count > 0);
}

/// The names travel with their roles, and another file's `rows_named` counts rows.
#[trial]
fn one_button_is_named() {
    let named = tree.keys().into_iter().filter_map(|key| tree.name_of(key).map(|name| (tree.role_of(key), name)));
    assert_eq!(named.filter(|(role, name)| *role == Some(Role::BUTTON) && *name == "OK").count(), 1);
}

mod rows {
    use crate::fixture::rows_named;

    #[trial]
    fn the_row_is_listed_once() {
        assert_eq!(rows_named(&fixture, "Inter"), 1);
    }
}

fn rows_named(fixture: &Fixture, label: &str) -> usize {
    let tree = fixture.tree();
    tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some(label)).count()
}

/// Another graph's nodes and another map's keys.
#[test]
fn a_graph_keeps_its_nodes() {
    assert_eq!(graph.nodes.iter().filter(|node| node.label() == Some("Blur")).count(), 2);
    assert_eq!(presets.keys().filter(|preset| preset.label() == "Blur").count(), 1);
    assert_eq!(files.keys().filter(|name| name.starts_with("word/media/")).count(), 1);
    let named = graph.nodes.len();
    assert_eq!(named, 2);
}

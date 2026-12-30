//! craft-font-manager's `picker.rs`, which took three nodes of one row for three rows, and other ways to count names.

#[trial]
fn duplicate_served_names_keep_one_row_and_its_favorite() {
    let tree = fx.tree();
    for name in ["Gotham", "Inter", "Zulu"] {
        let count = tree.keys().into_iter().filter(|&key| tree.name_of(key) == Some(name)).count();
        assert_eq!(count, usize::from(expected.contains(&name)), "one row for each shown family: {name}");
    }
}

fn joins_shown(fixture: &Fixture) -> usize {
    let tree = fixture.tree();
    tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Join")).count()
}

#[trial]
fn every_rule_after_the_first_shows_a_join() {
    assert_eq!(joins_shown(&fixture), rules - 1);
    assert!(fixture.is_settled() && joins_shown(&fixture) == 2);
}

#[trial]
fn a_command_with_two_shortcuts_is_listed_once() {
    let saves = rig.fixture.tree().update().nodes.iter().filter(|(_, node)| node.label() == Some("Save")).count();
    assert_eq!(1, saves, "Save is listed once");
    let update = rig.fixture.tree().update();
    assert_eq!(update.nodes.iter().filter(|(_, node)| node.label().is_some_and(|name| name.starts_with("Save"))).count(), 2);
}

#[trial]
fn lists_and_closures_count_too() {
    let named = |label: &str| {
        let tree = fixture.tree();
        tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some(label)).count()
    };
    assert_eq!(named("OK"), 1);
    let oks: Vec<_> = tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("OK")).collect();
    assert_eq!(oks.len(), 2, "both owners show the part");
    assert_eq!(tree.keys().into_iter().filter_map(|key| tree.name_of(key)).filter(|name| *name == "OK").count(), 2);
    let keys = tree.keys();
    assert_eq!(keys.into_iter().filter(|key| tree.name_of(*key) == Some("OK")).count(), 2);
}

/// The outer count is back in the `else` branch and after the pattern's own branch.
#[trial]
fn a_pattern_hides_a_count_in_its_branch_only() {
    let count = joins_shown(&fixture);
    if let Some(count) = rows.first() {
        assert_eq!(*count, 1);
    } else {
        assert_eq!(count, 2);
    }
    assert_eq!(count, 2);
    while let Some(count) = queue.pop() {
        assert_eq!(count, 1);
    }
    assert_eq!(count, 2);
}

/// A block body whose one condition is on the name.
#[trial]
fn a_block_can_ask_for_the_name_alone() {
    let update = rig.fixture.tree().update();
    let saves = update.nodes.iter().filter(|(_, node)| node.label().is_some_and(|name| { let start = "Save"; name.starts_with(start) })).count();
    assert_eq!(saves, 2);
    let saves = update.nodes.iter().filter(|(_, node)| node.label().is_some_and(|name| { return name == "Save"; })).count();
    assert_eq!(saves, 1);
    let saves = update.nodes.iter().filter(|(_, node)| node.label().is_some_and(|name| match name.strip_prefix("Save") {
        Some(rest) => rest.is_empty(),
        None => false,
    })).count();
    assert_eq!(saves, 1);
    let saves = update.nodes.iter().filter(|(_, node)| node.label().is_some_and(|node| node == "Save")).count();
    assert_eq!(saves, 1);
}

//! The attributes that the web build's accessibility elements get only with some roles. The rest of that module needs a
//! browser (`tests/web_access.rs`).

use accesskit::{Node, Orientation, Role, SortDirection};
use craft_ui::testing::trial;

#[path = "../../../src/runtime/egui/web_access/aria.rs"]
mod aria;

/// The attributes of `node` that have a value, as an element with the role `role` gets them.
fn said(node: &Node, role: &str) -> Vec<(&'static str, String)> {
    aria::placed(node, Some(role)).into_iter().filter_map(|(name, value)| Some((name, value?))).collect()
}

/// A meter and a group state an axis too, and ARIA gives those roles no orientation.
#[trial]
fn only_a_role_with_an_orientation_says_it() {
    let mut node = Node::new(Role::Slider);
    node.set_orientation(Orientation::Vertical);
    assert_eq!(said(&node, "slider"), [("aria-orientation", "vertical".to_owned())]);
    node.set_orientation(Orientation::Horizontal);
    assert_eq!(said(&node, "toolbar"), [("aria-orientation", "horizontal".to_owned())]);
    for role in ["meter", "group"] {
        assert_eq!(said(&node, role), [], "{role}");
    }
}

/// Only the header of the sorted column says an order: one that can sort and does not now says nothing.
#[trial]
fn a_header_says_how_its_column_is_sorted() {
    let mut node = Node::new(Role::ColumnHeader);
    for (direction, value) in [(SortDirection::Ascending, "ascending"), (SortDirection::Descending, "descending")] {
        node.set_sort_direction(direction);
        assert_eq!(said(&node, "columnheader"), [("aria-sort", value.to_owned())]);
        assert_eq!(said(&node, "button"), [], "a button is no header");
    }
    node.set_sort_direction(SortDirection::Other);
    assert_eq!(said(&node, "columnheader"), [], "a header that can sort and does not now");
}

/// The first item of a set is number one.
#[trial]
fn an_item_says_its_place_in_its_set_counted_from_one() {
    let mut node = Node::new(Role::ListBoxOption);
    node.set_position_in_set(0);
    assert_eq!(said(&node, "option"), [("aria-posinset", "1".to_owned())]);
    assert_eq!(said(&node, "row"), [], "a row of a grid is in no set");
}

/// AccessKit has the size of a set on the node that holds it, ARIA on each item: an item says its holder's, past the
/// generic containers between them and no farther, and a set whose size is not known says that.
#[trial]
fn an_item_says_the_size_its_holder_has() {
    let mut item = Node::new(Role::ListBoxOption);
    let size = |item: &Node, role: &str, ancestors: &[&Node]| aria::set_size(item, Some(role), None, ancestors.iter().copied());
    let (generic, mut list, mut outer) = (Node::new(Role::GenericContainer), Node::new(Role::ListBox), Node::new(Role::List));
    outer.set_size_of_set(9);
    assert_eq!(size(&item, "option", &[&outer]), None, "a node with no place in a set");
    item.set_position_in_set(0);
    assert_eq!(size(&item, "option", &[&list, &outer]).as_deref(), Some("-1"), "the outer list's size is not this set's");
    list.set_size_of_set(3);
    assert_eq!(size(&item, "option", &[&generic, &list, &outer]).as_deref(), Some("3"));
    assert_eq!(size(&item, "row", &[&list]), None, "a row of a grid is in no set");
    item.set_size_of_set(5);
    assert_eq!(size(&item, "option", &[&list]).as_deref(), Some("3"), "an item that holds a set of five is one of three");
    assert_eq!(size(&item, "option", &[&generic]).as_deref(), Some("5"), "no node holds the item");
    let own = aria::set_size(&item, Some("option"), Some(2), [&generic, &list].into_iter());
    assert_eq!(own.as_deref(), Some("2"), "an item of a set of two, in a list that a host gave a size of three");
}

/// AccessKit counts levels from zero and ARIA from one, on the roles that have a level.
#[trial]
fn a_level_is_counted_from_one() {
    let mut node = Node::new(Role::Heading);
    assert_eq!(said(&node, "heading"), [], "a heading that states no level");
    for (level, value) in [(0, "1"), (2, "3")] {
        node.set_level(level);
        for role in ["heading", "listitem", "treeitem"] {
            assert_eq!(said(&node, role), [("aria-level", value.to_owned())], "{role}");
        }
        assert_eq!(said(&node, "option"), [], "an option has no level");
    }
}

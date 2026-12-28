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

/// The first of three items is number one, and a set whose size is not known says that.
#[trial]
fn an_item_says_its_place_in_its_set_counted_from_one() {
    let mut node = Node::new(Role::ListBoxOption);
    node.set_position_in_set(0);
    assert_eq!(said(&node, "option"), [("aria-posinset", "1".to_owned()), ("aria-setsize", "-1".to_owned())]);
    node.set_size_of_set(3);
    assert_eq!(said(&node, "option"), [("aria-posinset", "1".to_owned()), ("aria-setsize", "3".to_owned())]);
    assert_eq!(said(&node, "row"), [], "a row of a grid is in no set");
}

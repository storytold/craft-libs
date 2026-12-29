//! The ARIA attributes that only some roles take, or that count in another way than AccessKit does. The browser is not
//! needed to tell them, so `tests/it/access/web_aria.rs` reads this file on every system.

use accesskit::{Node, Orientation, Role, SortDirection};

/// The roles ARIA gives an orientation: <https://www.w3.org/TR/wai-aria-1.2/#aria-orientation>.
const ORIENTED: [&str; 9] = ["listbox", "menu", "menubar", "radiogroup", "separator", "slider", "tablist", "toolbar", "tree"];

/// The roles of the items of a set: <https://www.w3.org/TR/wai-aria-1.2/#aria-posinset>. A `row` takes a place in a set
/// only in a tree grid, which the page has none of.
const SET_ITEMS: [&str; 8] = ["listitem", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "radio", "tab", "treeitem"];

/// The roles ARIA gives a level: <https://www.w3.org/TR/wai-aria-1.2/#aria-level>. A `row` takes one only in a tree
/// grid.
const LEVELED: [&str; 3] = ["heading", "listitem", "treeitem"];

fn is_one_of(role: Option<&str>, roles: &[&str]) -> bool {
    role.is_some_and(|role| roles.contains(&role))
}

/// The orientation, the sort order, the place in its set and the level of `node`, whose element has the role `role`. An
/// attribute that the role does not take, or that `node` says nothing of, has no value. The size of the set is
/// [`set_size`]'s.
pub(super) fn placed(node: &Node, role: Option<&str>) -> [(&'static str, Option<String>); 4] {
    let is = |roles: &[&str]| is_one_of(role, roles);
    let orientation = node.orientation().filter(|_| is(&ORIENTED)).map(|orientation| match orientation {
        Orientation::Horizontal => "horizontal",
        Orientation::Vertical => "vertical",
    });
    let sort = node.sort_direction().filter(|_| is(&["columnheader", "rowheader"])).and_then(|direction| match direction {
        SortDirection::Ascending => Some("ascending"),
        SortDirection::Descending => Some("descending"),
        // A header that can sort and does not now is written with it (`write_node`), and ARIA asks for the attribute on
        // the sorted header only: https://www.w3.org/TR/wai-aria-1.2/#aria-sort
        SortDirection::Other => None,
    });
    // AccessKit counts places and levels from zero, ARIA from one.
    let from_one = |count: usize| count.saturating_add(1).to_string();
    [
        ("aria-orientation", orientation.map(str::to_owned)),
        ("aria-sort", sort.map(str::to_owned)),
        ("aria-posinset", node.position_in_set().filter(|_| is(&SET_ITEMS)).map(from_one)),
        ("aria-level", node.level().filter(|_| is(&LEVELED)).map(from_one)),
    ]
}

/// The `aria-setsize` of `item`, whose element has the role `role`. AccessKit has the size on the node that holds the
/// set, the nearest of `ancestors` (the parent first) that is not a generic container, and ARIA on each item. `own` is
/// the size of the item's set where its holder does not have it: it has none, or a host wrote another one. -1 is a set
/// of an unknown size.
pub(super) fn set_size<'a>(item: &Node, role: Option<&str>, own: Option<usize>, mut ancestors: impl Iterator<Item = &'a Node>) -> Option<String> {
    item.position_in_set().filter(|_| is_one_of(role, &SET_ITEMS))?;
    let held = ancestors.find(|node| node.role() != Role::GenericContainer).and_then(Node::size_of_set);
    let size = own.or(held).or_else(|| item.size_of_set());
    Some(size.map_or_else(|| "-1".to_owned(), |size| size.to_string()))
}

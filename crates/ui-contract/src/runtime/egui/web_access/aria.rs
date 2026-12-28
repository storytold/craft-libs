//! The ARIA attributes that only some roles take, or that count in another way than AccessKit does. The browser is not
//! needed to tell them, so `tests/it/access/web_aria.rs` reads this file on every system.

use accesskit::{Node, Orientation, SortDirection};

/// The roles ARIA gives an orientation: <https://www.w3.org/TR/wai-aria-1.2/#aria-orientation>.
const ORIENTED: [&str; 9] = ["listbox", "menu", "menubar", "radiogroup", "separator", "slider", "tablist", "toolbar", "tree"];

/// The roles of the items of a set: <https://www.w3.org/TR/wai-aria-1.2/#aria-posinset>. A `row` takes a place in a set
/// only in a tree grid, which the page has none of.
const SET_ITEMS: [&str; 8] = ["listitem", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "radio", "tab", "treeitem"];

/// The orientation, the sort order and the place in its set of `node`, whose element has the role `role`. An attribute
/// that the role does not take, or that `node` says nothing of, has no value.
pub(super) fn placed(node: &Node, role: Option<&str>) -> [(&'static str, Option<String>); 4] {
    let is = |roles: &[&str]| role.is_some_and(|role| roles.contains(&role));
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
    let index = node.position_in_set().filter(|_| is(&SET_ITEMS));
    // ARIA counts from one, and -1 is a set of an unknown size.
    let size = index.map(|_| node.size_of_set().map_or_else(|| "-1".to_owned(), |size| size.to_string()));
    [
        ("aria-orientation", orientation.map(str::to_owned)),
        ("aria-sort", sort.map(str::to_owned)),
        ("aria-posinset", index.map(|index| index.saturating_add(1).to_string())),
        ("aria-setsize", size),
    ]
}

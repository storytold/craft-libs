//! AccessKit policy of collections (17.3 step 16; 17.4, 17.5, 17.7): the header cells as `ColumnHeader` sub-nodes
//! and where AccessKit focus goes inside a collection.

use super::emit::{SubDecl, report_sub};
use super::{Name, Role, SubNode, part_key, sub_node_id};
use crate::runtime::focus::StopKey;
use craft_behavior::{PartKey, PartRef};
use egui::{Context, Id, Rect};

/// A header cell as step 16 reports it.
pub(crate) struct HeaderCell<'a> {
    pub part: PartRef,
    /// The part the cell is keyed by, `<owner key>.header.<part>`: its column's (`ColumnSpec::key_part`).
    pub key_part: std::borrow::Cow<'a, str>,
    pub name: &'a str,
    pub rect: Rect,
    /// The cell does something from the keyboard, so it is a focus stop.
    pub focusable: bool,
    /// Activating the cell sorts.
    pub clickable: bool,
    /// The cell holds the collection's keyboard focus.
    pub active: bool,
    /// The column is the sorted one: `true` when it sorts descending.
    pub sort: Option<bool>,
    /// The tooltip the cell shows: its node's description, and the node is hinted.
    pub tip: Option<&'a str>,
}

/// The `ColumnHeader` sub-nodes of the collection `owner`, clamped into `clip`. The focusable cells are focus stops of
/// the header's roving group. `menu`: a request for the header menu opens one.
pub(crate) fn report_header(ctx: &Context, owner: Id, owner_key: Option<&str>, (enabled, menu, clip): (bool, bool, Rect), cells: &[HeaderCell<'_>]) {
    for cell in cells {
        let mut node = SubNode::new(cell.part, Role::COLUMN_HEADER);
        if let Some(owner) = owner_key {
            node.full_key(part_key(&part_key(owner, "header"), &cell.key_part));
        }
        node.name = Name::Text(cell.name.to_owned());
        node.sort = cell.sort;
        node.sortable = cell.clickable;
        node.description = cell.tip.map(str::to_owned);
        report_sub(
            ctx,
            &SubDecl {
                owner,
                component: "Collection",
                node: &node,
                rect: cell.rect,
                clip,
                enabled,
                focusable: enabled && cell.focusable,
                clickable: enabled && cell.clickable,
                // Every header cell asks for the header menu (`HeaderRow::update`).
                context_menu: enabled && menu,
                active: cell.active,
                face: None,
                label: cell.name,
                parent: owner,
            },
        );
        if cell.tip.is_some() {
            crate::runtime::egui::access::note_hinted(ctx, sub_node_id(owner, cell.part));
        }
    }
}

/// The node AccessKit focus goes to: the focused child or part of the lead row, else the lead row's cell
/// sub-node when the collection selects cells, else the lead row's node.
pub(crate) fn focus_node(row: Id, child: Option<StopKey>, cell: Option<usize>) -> Id {
    match (child, cell) {
        (Some((id, Some(part))), _) => sub_node_id(id, part),
        (Some((id, None)), _) => id,
        (None, Some(column)) => sub_node_id(row, PartKey::CELL.at(column as u64)),
        (None, None) => row,
    }
}

//! The AccessKit node registry: which component takes the requests that target a node.

use super::{Node, current};
use crate::runtime::egui::access::node_key;
use craft_behavior::PartRef;
use egui::{Context, Id};

/// Marks the node of `node`, registered in the running pass, inert: it sits behind the pass's modal layer, so the
/// requests of the next pass that name it reach no one.
pub(crate) fn mark_inert(ctx: &Context, node: Id) {
    current(ctx, |stage| {
        if let Some(entry) = stage.nodes.get_mut(&node_key(node)) {
            entry.inert = true;
        }
    });
}

/// Marks inert the nodes of `viewport`'s running pass keyed `keys` (AccessKit node numbers): controls inside a
/// container that sits behind the pass's modal.
pub(crate) fn mark_inert_in(ctx: &Context, viewport: egui::ViewportId, keys: &[u64]) {
    super::with(ctx, viewport, |stage| {
        for key in keys {
            if let Some(entry) = stage.nodes.get_mut(key) {
                entry.inert = true;
            }
        }
    });
}

/// Makes `owner` the receiver of the requests that target the node of `node` (registered by `register_node`) and names
/// `part` as the target: the row of a collection is a node of the row's component, and the collection acts on it.
pub(crate) fn redirect_node(ctx: &Context, node: Id, owner: Id, part: PartRef) {
    // Journaled after the `register_node` it amends, so a settled view's replay leaves the row's node with the
    // collection, as a run does.
    crate::runtime::replay::journal(ctx, || (node, owner, part), |ctx, &(node, owner, part)| redirect_node(ctx, node, owner, part));
    crate::runtime::replay::note_node_owner(ctx, owner);
    current(ctx, |stage| {
        if let Some(entry) = stage.nodes.get_mut(&node_key(node)) {
            entry.item = Some(node);
            entry.owner = owner;
            entry.part = Some(part);
        }
    });
}

/// Records the expanded state of the node registered by `register_node`: an `Expand` or `Collapse` request on a node
/// with the state asks to change it, and acts as the node's activation. With `toggle`, the part of the owner that opens
/// the popup and has no node of its own, the request goes to that part instead. A submenu row takes the explicit
/// action because normal activation always opens the row.
pub(crate) fn register_expanded(ctx: &Context, node: Id, expanded: Option<bool>, toggle: Option<PartRef>, submenu: bool) {
    crate::runtime::replay::journal(
        ctx,
        || (node, expanded, toggle, submenu),
        |ctx, &(node, expanded, toggle, submenu)| register_expanded(ctx, node, expanded, toggle, submenu),
    );
    current(ctx, |stage| {
        if let Some(entry) = stage.nodes.get_mut(&node_key(node)) {
            entry.expanded = expanded;
            entry.toggle = toggle;
            entry.submenu = submenu;
        }
    });
}

/// Marks the node registered by `register_node` as disabled: a request that would act on it (`Action::acts`) reaches
/// no one, while Focus, the scroll requests and a text selection still go to its owner.
pub(crate) fn register_disabled(ctx: &Context, node: Id) {
    crate::runtime::replay::journal(ctx, || node, |ctx, &node| register_disabled(ctx, node));
    current(ctx, |stage| {
        if let Some(entry) = stage.nodes.get_mut(&node_key(node)) {
            entry.enabled = false;
        }
    });
}

/// Marks the node registered by `register_node` as one a press on which leaves key focus where it is
/// (`Sense::KEEP_FOCUS`): a Click request acts on it and leaves the focus too, as a pointer click does.
pub(crate) fn register_keeps_focus(ctx: &Context, node: Id) {
    crate::runtime::replay::journal(ctx, || node, |ctx, &node| register_keeps_focus(ctx, node));
    current(ctx, |stage| {
        if let Some(entry) = stage.nodes.get_mut(&node_key(node)) {
            entry.keeps_focus = true;
        }
    });
}

/// Marks the node registered by `register_node` as one whose Expand and Collapse are a click on its part
/// (`SubNode::expands_by_click`); a part with a focus stop still takes them as its activation.
pub(crate) fn register_expands_by_click(ctx: &Context, node: Id) {
    crate::runtime::replay::journal(ctx, || node, |ctx, &node| register_expands_by_click(ctx, node));
    current(ctx, |stage| {
        if let Some(entry) = stage.nodes.get_mut(&node_key(node)) {
            entry.expands_by_click = true;
        }
    });
}

/// Registers an AccessKit node so a request that targets it reaches `owner`.
pub(crate) fn register_node(ctx: &Context, node: Id, owner: Id, part: Option<PartRef>, focusable: bool, numeric: bool) {
    crate::runtime::replay::journal(
        ctx,
        || (node, owner, part, focusable, numeric),
        |ctx, &(node, owner, part, focusable, numeric)| register_node(ctx, node, owner, part, focusable, numeric),
    );
    crate::runtime::replay::note_node_owner(ctx, owner);
    // A node drawn while its layer fades out takes no request from the next pass on: a stale Focus cannot move the
    // focus the user has left the layer for.
    let exiting = crate::runtime::overlay::drawing_exiting(ctx);
    current(ctx, |stage| {
        stage.nodes.insert(
            node_key(node),
            Node {
                owner,
                part,
                focusable,
                numeric,
                enabled: true,
                keeps_focus: false,
                expanded: None,
                submenu: false,
                expands_by_click: false,
                toggle: None,
                item: None,
                inert: false,
                exiting,
            },
        );
    });
}

//! A library component's variant that only a prototype action goes to (a "change to" another
//! state) is kept with the library copies, so the action has a destination.
#![allow(clippy::unwrap_used, clippy::panic)]

use super::tests::{arr, e, g, node, o};
use super::*;

fn change_to(dest: u64) -> Kv<'static> {
    o(vec![
        ("event", o(vec![("interactionType", e("ON_CLICK"))])),
        ("actions", arr(vec![o(vec![("transitionNodeID", g(dest)), ("connectionType", e("INTERNAL_NODE")), ("navigationType", e("SWAP_STATE"))])])),
    ])
}

/// The names of the layers in the library copies.
fn library_names(json: &Value) -> Vec<String> {
    let mut names = Vec::new();
    let mut pending: Vec<&Value> = json[FIG_LIBRARY_CONTEXTS_FIELD].as_array().into_iter().flatten().collect();
    while let Some(v) = pending.pop() {
        names.extend(v["name"].as_str().map(str::to_string));
        pending.extend(v["children"].as_array().into_iter().flatten());
    }
    names
}

#[test]
fn a_variant_a_prototype_action_goes_to_is_kept_with_the_library_copies() {
    let nodes = vec![
        node(0, None, "DOCUMENT", "Document", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        node(2, Some((0, "~")), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))]),
        node(30, Some((2, "!")), "FRAME", "Toggle", vec![]),
        node(31, Some((30, "!")), "SYMBOL", "State=On", vec![("prototypeInteractions", arr(vec![change_to(32)]))]),
        node(32, Some((30, "\"")), "SYMBOL", "State=Off", vec![]),
        node(33, Some((30, "#")), "SYMBOL", "State=Unused", vec![]),
        node(10, Some((1, "!")), "INSTANCE", "Toggle", vec![("symbolData", o(vec![("symbolID", g(31))]))]),
    ];
    let mapped = to_rest(&o(vec![("nodeChanges", arr(nodes))]), "Fixture", &Options::default());
    let names = library_names(&mapped.json);
    assert!(names.iter().any(|n| n == "State=On"), "the variant the instance shows: {names:?}");
    assert!(names.iter().any(|n| n == "State=Off"), "the variant its action changes to: {names:?}");
    assert!(!names.iter().any(|n| n == "State=Unused"), "a variant nothing reaches stays out: {names:?}");
}

/// A variant only a deleted interaction goes to stays out: the prototype leaves that interaction
/// out, so nothing reaches the variant.
#[test]
fn a_variant_only_a_deleted_interaction_goes_to_stays_out() {
    let deleted = match change_to(33) {
        Kv::Object(mut fields) => {
            fields.push(("isDeleted", Kv::Bool(true)));
            Kv::Object(fields)
        }
        other => other,
    };
    let nodes = vec![
        node(0, None, "DOCUMENT", "Document", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        node(2, Some((0, "~")), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))]),
        node(30, Some((2, "!")), "FRAME", "Toggle", vec![]),
        node(31, Some((30, "!")), "SYMBOL", "State=On", vec![("prototypeInteractions", arr(vec![change_to(32), deleted]))]),
        node(32, Some((30, "\"")), "SYMBOL", "State=Off", vec![]),
        node(33, Some((30, "#")), "SYMBOL", "State=Deleted link", vec![]),
        node(10, Some((1, "!")), "INSTANCE", "Toggle", vec![("symbolData", o(vec![("symbolID", g(31))]))]),
    ];
    let mapped = to_rest(&o(vec![("nodeChanges", arr(nodes))]), "Fixture", &Options::default());
    let names = library_names(&mapped.json);
    assert!(names.iter().any(|n| n == "State=Off"), "the live action's destination: {names:?}");
    assert!(!names.iter().any(|n| n == "State=Deleted link"), "only a deleted interaction goes there: {names:?}");
}

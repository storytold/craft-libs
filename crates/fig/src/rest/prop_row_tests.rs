//! The component property values and bindings of a nested instance, seen through the rows an outer
//! instance writes for it: a row lists only what it changes.
#![allow(clippy::unwrap_used, clippy::panic)]

use serde_json::Value;

use super::swap_tests::{Fields, SCHEMA, node, row, symbol};
use super::tests::{arr, e, g, named, o, s};
use super::*;
use crate::kiwi::{Schema, encode};

/// The Item's properties: which icon it shows, its label, and whether its dot shows.
const ICON: u64 = 80;
const LABEL: u64 = 81;
const DOT: u64 = 82;

/// The empty property value current files write next to the variable form.
fn unset() -> Kv<'static> {
    o(vec![])
}

fn set_label(text: &str) -> Kv<'static> {
    o(vec![("defID", g(LABEL)), ("value", o(vec![("textValue", o(vec![("characters", s(text))]))]))])
}

fn set_icon(main: u64) -> Kv<'static> {
    let value = o(vec![("symbolIdValue", o(vec![("guid", g(main))]))]);
    o(vec![("defID", g(ICON)), ("value", unset()), ("varValue", o(vec![("value", value), ("dataType", e("SYMBOL_ID"))]))])
}

fn show_dot(on: bool) -> Kv<'static> {
    o(vec![("defID", g(DOT)), ("value", o(vec![("boolValue", Kv::Bool(on))]))])
}

fn prop_entry(def: u64, field: &'static str) -> Kv<'static> {
    let data = o(vec![("value", o(vec![("propRefValue", o(vec![("defId", g(def))]))])), ("dataType", e("PROP_REF"))]);
    o(vec![("variableData", data), ("variableField", e(field))])
}

/// The layer's `field` follows a variable, as sizes and spacings do.
fn variable_entry(field: &'static str) -> Kv<'static> {
    let data = o(vec![("value", o(vec![("alias", o(vec![("guid", g(90))]))])), ("dataType", e("ALIAS"))]);
    o(vec![("variableData", data), ("variableField", e(field))])
}

/// A property binding the row clears: the field without a property.
fn cleared_entry(field: &'static str) -> Kv<'static> {
    o(vec![("variableField", e(field))])
}

fn bindings(entries: Vec<Kv<'static>>) -> (&'static str, Kv<'static>) {
    ("parameterConsumptionMap", o(vec![("entries", arr(entries))]))
}

fn characters(text: &str) -> (&'static str, Kv<'static>) {
    ("textData", o(vec![("characters", s(text))]))
}

/// A List holds one Item set to the Star icon, the label "Second" and no dot, all through the
/// Item's properties. The page holds a List with `rows` over its layers (the Item is 41, its icon
/// 31, its label 32 and its dot 33).
fn map_rows(rows: Vec<Kv<'static>>) -> Value {
    let def = |id: u64, name: &str, ty: &'static str, initial: Fields| {
        o(vec![("id", g(id)), ("name", s(name)), ("type", e(ty)), ("initialValue", o(initial))])
    };
    let defs = vec![
        def(ICON, "Icon", "INSTANCE_SWAP", vec![("guidValue", g(10))]),
        def(LABEL, "Label", "TEXT", vec![("textValue", o(vec![("characters", s("Label"))]))]),
        def(DOT, "Dot", "BOOL", vec![("boolValue", Kv::Bool(true))]),
    ];
    let item = vec![
        ("symbolData", symbol(30, vec![row(&[31], vec![bindings(vec![variable_entry("WIDTH")])])])),
        ("componentPropAssignments", arr(vec![set_icon(20), set_label("Second"), show_dot(false)])),
    ];
    let nodes = vec![
        node(1, None, "DOCUMENT", "Document", vec![]),
        node(2, Some(1), "CANVAS", "Page", vec![]),
        node(10, Some(2), "SYMBOL", "Circle", vec![]),
        node(11, Some(10), "ELLIPSE", "Circle shape", vec![]),
        node(20, Some(2), "SYMBOL", "Star", vec![]),
        node(21, Some(20), "STAR", "Star shape", vec![]),
        node(30, Some(2), "SYMBOL", "Item", vec![("componentPropDefs", arr(defs))]),
        node(
            31,
            Some(30),
            "INSTANCE",
            "Glyph",
            vec![("symbolData", symbol(10, vec![])), bindings(vec![variable_entry("WIDTH"), prop_entry(ICON, "OVERRIDDEN_SYMBOL_ID")])],
        ),
        node(32, Some(30), "TEXT", "Caption", vec![characters("Label"), bindings(vec![prop_entry(LABEL, "TEXT_DATA"), prop_entry(DOT, "VISIBLE")])]),
        node(33, Some(30), "RECTANGLE", "Dot", vec![("visible", Kv::Bool(true)), bindings(vec![prop_entry(DOT, "VISIBLE")])]),
        node(40, Some(2), "SYMBOL", "List", vec![]),
        node(41, Some(40), "INSTANCE", "Item", item),
        node(50, Some(2), "INSTANCE", "Placed", vec![("symbolData", symbol(40, rows))]),
    ];
    mapped(nodes)
}

/// The file JSON of `nodes`.
fn mapped(nodes: Vec<Kv<'static>>) -> Value {
    let schema = Schema::parse(SCHEMA).unwrap();
    // Through the bytes, as a file's message comes.
    let root = schema.find("Message").unwrap();
    let bytes = encode::message(&schema, root, &o(vec![("nodeChanges", arr(nodes))])).unwrap();
    let msg = schema.decode_message(root, &bytes).unwrap();
    to_rest(&msg, "Rows.fig", &Options::default()).json
}

/// What the placed List's Item shows: its icon's shape, its label and whether its dot shows.
fn shown(json: &Value) -> (String, String, bool) {
    let item = &named(json, "Placed")["children"][0]["children"];
    let text = |v: &Value| v.as_str().unwrap().to_string();
    (text(&item[0]["children"][0]["name"]), text(&item[1]["characters"]), item[2]["visible"] == true)
}

fn expect(icon: &str, label: &str, dot: bool) -> (String, String, bool) {
    (icon.into(), label.into(), dot)
}

#[test]
fn a_row_that_changes_a_layers_variables_keeps_its_property_bindings() {
    let sized = || vec![bindings(vec![variable_entry("WIDTH"), cleared_entry("HEIGHT")])];
    let json = map_rows(vec![row(&[41, 31], sized()), row(&[41, 32], sized()), row(&[41, 33], sized())]);
    assert_eq!(shown(&json), expect("Star shape", "Second", false));
    let glyph = &named(&json, "Placed")["children"][0]["children"][0];
    assert_eq!(glyph["componentPropertyReferences"]["mainComponent"], "Icon#1:80");
}

#[test]
fn a_row_that_sets_one_property_keeps_the_others() {
    let json = map_rows(vec![row(&[41], vec![("componentPropAssignments", arr(vec![set_label("Third")]))])]);
    assert_eq!(shown(&json), expect("Star shape", "Third", false));
    let props = &named(&json, "Placed")["children"][0]["componentProperties"];
    assert_eq!(
        (&props["Icon#1:80"]["value"], &props["Label#1:81"]["value"], &props["Dot#1:82"]["value"]),
        (&"1:20".into(), &"Third".into(), &false.into())
    );

    let json = map_rows(vec![row(&[41], vec![("componentPropAssignments", arr(vec![set_icon(10)]))])]);
    assert_eq!(shown(&json), expect("Circle shape", "Second", false));

    // An empty list clears them: the Item shows its component's own defaults.
    let json = map_rows(vec![row(&[41], vec![("componentPropAssignments", arr(vec![]))])]);
    assert_eq!(shown(&json), expect("Circle shape", "Label", true));
    assert!(named(&json, "Placed")["children"][0].get("componentProperties").is_none());
}

#[test]
fn a_row_can_still_drop_a_property_binding() {
    // An empty map drops them all; one that lists a property binding is the whole list the layer
    // keeps; a field without a property clears that field alone.
    let json = map_rows(vec![
        row(&[41, 31], vec![("overriddenSymbolID", g(10)), bindings(vec![])]),
        row(&[41, 32], vec![characters("Edited"), bindings(vec![prop_entry(DOT, "VISIBLE")])]),
        row(&[41, 33], vec![("visible", Kv::Bool(true)), bindings(vec![cleared_entry("VISIBLE")])]),
    ]);
    assert_eq!(shown(&json), expect("Circle shape", "Edited", true));
    let caption = &named(&json, "Placed")["children"][0]["children"][1];
    assert_eq!(caption["visible"], false);
}

#[test]
fn a_row_that_spaces_a_slot_keeps_the_content_the_instance_put_there() {
    const SLOT: u64 = 84;
    let content = o(vec![("slotContentIdValue", o(vec![("guid", g(20))]))]);
    let fill = o(vec![("defID", g(SLOT)), ("value", unset()), ("varValue", o(vec![("value", content), ("dataType", e("SLOT_CONTENT_ID"))]))]);
    let body = o(vec![("id", g(SLOT)), ("name", s("Body")), ("type", e("SLOT"))]);
    let spaced = row(&[31, 11], vec![bindings(vec![variable_entry("STACK_SPACING")])]);
    // A View holds a Card whose slot it filled with a star; the row of the placed View only gives
    // the slot's frame another spacing.
    let json = mapped(vec![
        node(1, None, "DOCUMENT", "Document", vec![]),
        node(2, Some(1), "CANVAS", "Page", vec![]),
        node(3, Some(1), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))]),
        node(10, Some(2), "SYMBOL", "Card", vec![("componentPropDefs", arr(vec![body]))]),
        node(11, Some(10), "FRAME", "Slot", vec![bindings(vec![prop_entry(SLOT, "SLOT_CONTENT_ID")])]),
        node(12, Some(11), "ELLIPSE", "Default content", vec![]),
        node(20, Some(3), "FRAME", "Content", vec![("isSlotContent", Kv::Bool(true))]),
        node(21, Some(20), "STAR", "Own content", vec![]),
        node(30, Some(2), "SYMBOL", "View", vec![]),
        node(31, Some(30), "INSTANCE", "Filled card", vec![("symbolData", symbol(10, vec![])), ("componentPropAssignments", arr(vec![fill]))]),
        node(40, Some(2), "INSTANCE", "Placed", vec![("symbolData", symbol(30, vec![spaced]))]),
    ]);
    let slot = &named(&json, "Placed")["children"][0]["children"][0];
    let content: Vec<_> = slot["children"].as_array().unwrap().iter().map(|n| &n["name"]).collect();
    assert_eq!(content, ["Own content"]);
}

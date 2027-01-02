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
/// The Wrap's property: its title.
const TITLE: u64 = 83;

/// The empty property value current files write next to the variable form.
fn unset() -> Kv<'static> {
    o(vec![])
}

fn set_label(text: &str) -> Kv<'static> {
    set_text(LABEL, text)
}

fn set_text(def: u64, text: &str) -> Kv<'static> {
    o(vec![("defID", g(def)), ("value", o(vec![("textValue", o(vec![("characters", s(text))]))]))])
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
/// 31, its label 32 and its dot 33). The Item is a variant of a set, whose other variant (36) keeps
/// copies of the set's definitions, as files write them, and shows its icon and label only. A Wrap
/// (60) holds a title and an Item set to the Circle icon, the label "Inner" and a dot.
fn map_rows(rows: Vec<Kv<'static>>) -> Value {
    mapped(list_nodes(rows))
}

/// The nodes of [`map_rows`].
fn list_nodes(rows: Vec<Kv<'static>>) -> Vec<Kv<'static>> {
    let def = |id: u64, name: &str, ty: &'static str, initial: Fields| {
        o(vec![("id", g(id)), ("name", s(name)), ("type", e(ty)), ("initialValue", o(initial))])
    };
    let copy = |id: u64, of: u64| o(vec![("id", g(id)), ("parentPropDefId", g(of))]);
    let defs = vec![
        def(ICON, "Icon", "INSTANCE_SWAP", vec![("guidValue", g(10))]),
        def(LABEL, "Label", "TEXT", vec![("textValue", o(vec![("characters", s("Label"))]))]),
        def(DOT, "Dot", "BOOL", vec![("boolValue", Kv::Bool(true))]),
    ];
    let title = def(TITLE, "Title", "TEXT", vec![("textValue", o(vec![("characters", s("Title"))]))]);
    let wrapped = vec![("symbolData", symbol(30, vec![])), ("componentPropAssignments", arr(vec![set_icon(10), set_label("Inner"), show_dot(true)]))];
    let item = vec![
        ("symbolData", symbol(30, vec![row(&[31], vec![bindings(vec![variable_entry("WIDTH")])])])),
        ("componentPropAssignments", arr(vec![set_icon(20), set_label("Second"), show_dot(false)])),
    ];
    vec![
        node(1, None, "DOCUMENT", "Document", vec![]),
        node(2, Some(1), "CANVAS", "Page", vec![]),
        node(10, Some(2), "SYMBOL", "Circle", vec![]),
        node(11, Some(10), "ELLIPSE", "Circle shape", vec![]),
        node(20, Some(2), "SYMBOL", "Star", vec![]),
        node(21, Some(20), "STAR", "Star shape", vec![]),
        node(29, Some(2), "FRAME", "Items", vec![("isStateGroup", Kv::Bool(true)), ("componentPropDefs", arr(defs))]),
        node(30, Some(29), "SYMBOL", "Item", vec![]),
        node(
            31,
            Some(30),
            "INSTANCE",
            "Glyph",
            vec![("symbolData", symbol(10, vec![])), bindings(vec![variable_entry("WIDTH"), prop_entry(ICON, "OVERRIDDEN_SYMBOL_ID")])],
        ),
        node(32, Some(30), "TEXT", "Caption", vec![characters("Label"), bindings(vec![prop_entry(LABEL, "TEXT_DATA"), prop_entry(DOT, "VISIBLE")])]),
        node(33, Some(30), "RECTANGLE", "Dot", vec![("visible", Kv::Bool(true)), bindings(vec![prop_entry(DOT, "VISIBLE")])]),
        node(36, Some(29), "SYMBOL", "Compact", vec![("componentPropDefs", arr(vec![copy(84, ICON), copy(85, LABEL)]))]),
        node(37, Some(36), "INSTANCE", "Glyph", vec![("symbolData", symbol(10, vec![])), bindings(vec![prop_entry(84, "OVERRIDDEN_SYMBOL_ID")])]),
        node(38, Some(36), "TEXT", "Caption", vec![characters("Label"), bindings(vec![prop_entry(85, "TEXT_DATA")])]),
        node(40, Some(2), "SYMBOL", "List", vec![]),
        node(41, Some(40), "INSTANCE", "Item", item),
        node(60, Some(2), "SYMBOL", "Wrap", vec![("componentPropDefs", arr(vec![title]))]),
        node(61, Some(60), "INSTANCE", "Item", wrapped),
        node(62, Some(60), "TEXT", "Heading", vec![characters("Title"), bindings(vec![prop_entry(TITLE, "TEXT_DATA")])]),
        node(50, Some(2), "INSTANCE", "Placed", vec![("symbolData", symbol(40, rows))]),
    ]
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
    parts(&named(json, "Placed")["children"][0])
}

/// What an Item shows.
fn parts(item: &Value) -> (String, String, bool) {
    let item = &item["children"];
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
fn a_row_that_swaps_the_component_drops_the_values_of_the_old_one() {
    let swap = ("overriddenSymbolID", g(60));
    let json = map_rows(vec![row(&[41], vec![swap, ("componentPropAssignments", arr(vec![set_text(TITLE, "Heading set")]))])]);
    let wrap = &named(&json, "Placed")["children"][0];
    // The Item inside the Wrap keeps its own values, not those of the Item the Wrap replaced.
    assert_eq!(parts(&wrap["children"][0]), expect("Circle shape", "Inner", true));
    assert_eq!(wrap["children"][1]["characters"], "Heading set");
    assert_eq!(wrap["componentProperties"].as_object().unwrap().keys().collect::<Vec<_>>(), ["Title#1:83"]);
}

#[test]
fn a_swap_without_property_values_drops_those_of_the_old_component() {
    let json = map_rows(vec![row(&[41], vec![("overriddenSymbolID", g(60))])]);
    let wrap = &named(&json, "Placed")["children"][0];
    assert_eq!(parts(&wrap["children"][0]), expect("Circle shape", "Inner", true));
    assert_eq!(wrap["children"][1]["characters"], "Title");
    assert!(wrap.get("componentProperties").is_none());
}

#[test]
fn a_row_that_undoes_a_swap_sets_the_values_of_the_first_component() {
    // A Section swaps the List's Item to the Wrap; a Screen undoes that, with the empty GUID, and
    // gives the Item a label; the placed Screen adds `last`.
    let item = |last: Fields| {
        let none = o(vec![("sessionID", Kv::Uint(4_294_967_295)), ("localID", Kv::Uint(4_294_967_295))]);
        let undo = vec![("overriddenSymbolID", none), ("componentPropAssignments", arr(vec![set_label("Third")]))];
        let mut nodes = list_nodes(vec![]);
        nodes.extend([
            node(70, Some(2), "SYMBOL", "Section", vec![]),
            node(71, Some(70), "INSTANCE", "List", vec![("symbolData", symbol(40, vec![row(&[41], vec![("overriddenSymbolID", g(60))])]))]),
            node(72, Some(2), "SYMBOL", "Screen", vec![]),
            node(73, Some(72), "INSTANCE", "Section", vec![("symbolData", symbol(70, vec![row(&[71, 41], undo)]))]),
            node(74, Some(2), "INSTANCE", "Placed screen", vec![("symbolData", symbol(72, vec![row(&[73, 71, 41], last)]))]),
        ]);
        named(&mapped(nodes), "Placed screen")["children"][0]["children"][0]["children"][0].clone()
    };
    assert_eq!(parts(&item(vec![])), expect("Star shape", "Third", false));
    // Swapped again, the label was for the component replaced: the Item in the Wrap keeps its own.
    let wrap = item(vec![("overriddenSymbolID", g(60))]);
    assert_eq!(parts(&wrap["children"][0]), expect("Circle shape", "Inner", true));
}

#[test]
fn a_row_that_picks_another_variant_keeps_the_values_the_set_shares() {
    let json = map_rows(vec![row(&[41], vec![("overriddenSymbolID", g(36)), ("componentPropAssignments", arr(vec![set_label("Third")]))])]);
    let compact = &named(&json, "Placed")["children"][0];
    assert_eq!(compact["children"][0]["children"][0]["name"], "Star shape");
    assert_eq!(compact["children"][1]["characters"], "Third");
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

#[test]
fn the_variants_of_a_set_share_its_definitions() {
    // A set of many definitions may have many instances of its variants: reading the definitions
    // again for each would multiply the two.
    let msg = o(vec![(
        "nodeChanges",
        arr(vec![
            node(1, None, "DOCUMENT", "Document", vec![]),
            node(29, Some(1), "FRAME", "Items", vec![("isStateGroup", Kv::Bool(true)), ("componentPropDefs", arr(vec![o(vec![("id", g(ICON))])]))]),
            node(30, Some(29), "SYMBOL", "Item", vec![]),
            node(36, Some(29), "SYMBOL", "Compact", vec![]),
        ]),
    )]);
    let options = Options::default();
    let mut m = Mapper::new(&msg, &options);
    let ([_, item], [_, compact]) = (m.main_props("1:30"), m.main_props("1:36"));
    assert!(item.contains("1:80") && Rc::ptr_eq(&item, &compact));
}

//! A variant's copy of its set's property definition stands for the set's, even where another
//! component in the file uses the same id for a definition of its own.
#![allow(clippy::unwrap_used, clippy::panic)]

use super::tests::{arr, e, g, named, node, o, s};
use super::*;

fn visible_ref(def: u64) -> Kv<'static> {
    let data = o(vec![("value", o(vec![("propRefValue", o(vec![("defId", g(def))]))])), ("dataType", e("PROP_REF"))]);
    o(vec![("entries", arr(vec![o(vec![("variableData", data), ("variableField", e("VISIBLE"))])]))])
}

fn bool_def(id: u64, name: &str, init: bool) -> Kv<'static> {
    o(vec![("id", g(id)), ("name", s(name)), ("initialValue", o(vec![("boolValue", Kv::Bool(init))])), ("type", e("BOOL"))])
}

/// A set (40) defining "Show Grabber" (42, off by default) with a variant (41) whose hidden
/// grabber (43) reads its copy (45) of that definition; an instance (50) of the variant; and an
/// older component (30) that uses id 45 for a definition of its own, read by its grabber (31).
fn file() -> Kv<'static> {
    let nodes = vec![
        node(0, None, "DOCUMENT", "Document", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        node(30, Some((1, "!")), "SYMBOL", "Old Row", vec![("componentPropDefs", arr(vec![bool_def(45, "Show Grabber", false)]))]),
        node(31, Some((30, "!")), "FRAME", "Old Grabber", vec![("visible", Kv::Bool(false)), ("parameterConsumptionMap", visible_ref(45))]),
        node(
            40,
            Some((1, "\"")),
            "FRAME",
            "Row",
            vec![("isStateGroup", Kv::Bool(true)), ("componentPropDefs", arr(vec![bool_def(42, "Show Grabber", false)]))],
        ),
        node(
            41,
            Some((40, "!")),
            "SYMBOL",
            "Height=Tall",
            vec![("componentPropDefs", arr(vec![o(vec![("id", g(45)), ("parentPropDefId", g(42))])]))],
        ),
        node(43, Some((41, "!")), "FRAME", "Grabber", vec![("visible", Kv::Bool(false)), ("parameterConsumptionMap", visible_ref(45))]),
        node(
            50,
            Some((1, "#")),
            "INSTANCE",
            "Row copy",
            vec![
                ("symbolData", o(vec![("symbolID", g(41))])),
                ("componentPropAssignments", arr(vec![o(vec![("defID", g(42)), ("value", o(vec![("boolValue", Kv::Bool(false))]))])])),
            ],
        ),
        node(
            51,
            Some((1, "$")),
            "INSTANCE",
            "Row set by copy",
            vec![
                ("symbolData", o(vec![("symbolID", g(41))])),
                ("componentPropAssignments", arr(vec![o(vec![("defID", g(45)), ("value", o(vec![("boolValue", Kv::Bool(true))]))])])),
            ],
        ),
    ];
    o(vec![("nodeChanges", arr(nodes))])
}

fn visible_ref_of(layer: &Value) -> &str {
    layer["componentPropertyReferences"]["visible"].as_str().unwrap()
}

#[test]
fn a_variants_layer_reads_the_set_definition_its_copy_stands_for() {
    let json = to_rest(&file(), "Fixture", &Options::default()).json;
    let set = named(&json, "Row");
    let instance = named(&json, "Row copy");
    let grabber = &instance["children"][0];
    let main_grabber = &named(&json, "Height=Tall")["children"][0];
    for layer in [grabber, main_grabber] {
        let name = visible_ref_of(layer);
        assert!(set["componentPropertyDefinitions"].get(name).is_some(), "{name} is the set's definition: {}", set["componentPropertyDefinitions"]);
        assert!(instance["componentProperties"].get(name).is_some(), "{name} is the property the instance sets: {}", instance["componentProperties"]);
    }
    assert_eq!(grabber["visible"], false);
}

#[test]
fn a_variant_does_not_define_its_copy_of_the_sets_definition_again() {
    let json = to_rest(&file(), "Fixture", &Options::default()).json;
    let set_defs = named(&json, "Row")["componentPropertyDefinitions"].as_object().unwrap().clone();
    let variant_defs = named(&json, "Height=Tall")["componentPropertyDefinitions"].as_object().cloned().unwrap_or_default();
    assert!(variant_defs.keys().all(|k| set_defs.contains_key(k)), "variant {variant_defs:?}, set {set_defs:?}");
}

#[test]
fn another_components_own_definition_with_that_id_still_holds() {
    let json = to_rest(&file(), "Fixture", &Options::default()).json;
    let old = named(&json, "Old Row");
    let name = visible_ref_of(named(&json, "Old Grabber"));
    assert!(old["componentPropertyDefinitions"].get(name).is_some(), "{name} in {}", old["componentPropertyDefinitions"]);
}

#[test]
fn an_assignment_through_a_copy_sets_the_property_the_layer_reads() {
    let json = to_rest(&file(), "Fixture", &Options::default()).json;
    let instance = named(&json, "Row set by copy");
    let name = visible_ref_of(&instance["children"][0]);
    assert!(instance["componentProperties"].get(name).is_some(), "{name} in {}", instance["componentProperties"]);
}

//! Handing layers over in parts makes the same file as keeping them.
#![allow(clippy::unwrap_used)]

use std::cell::RefCell;

use super::tests::{arr, g, message, named, nested, node, o};
use super::*;

/// Keeps the parts it is given, apart from the tree.
struct Kept {
    part_layers: usize,
    parts: RefCell<Vec<Vec<Value>>>,
}

impl LayerSink for Kept {
    fn part_layers(&self) -> usize {
        self.part_layers
    }

    fn take(&self, layers: Vec<Value>, library: bool) -> Value {
        let mut parts = self.parts.borrow_mut();
        parts.push(layers);
        json!({"part": parts.len() - 1, "library": library})
    }
}

/// `layer` and the layers in it, without stepping into parts.
fn layers_in(layer: &Value) -> usize {
    let children = layer["children"].as_array();
    1 + children.into_iter().flatten().filter(|c| c.get("part").is_none()).map(layers_in).sum::<usize>()
}

/// Put the parts back where they were taken from.
fn put_back(layer: &mut Value, parts: &mut Vec<Vec<Value>>, library: bool) {
    let Some(children) = layer.get_mut("children").and_then(Value::as_array_mut) else { return };
    let mut all = Vec::new();
    for mut child in std::mem::take(children) {
        if let Some(part) = child.get("part").and_then(Value::as_u64) {
            assert_eq!(child["library"], library);
            all.append(&mut parts[part as usize]);
        } else {
            put_back(&mut child, parts, library);
            all.push(child);
        }
    }
    *children = all;
}

/// `msg` mapped in parts of about `part_layers` layers and put together again, with the parts'
/// sizes in layers.
fn in_parts(msg: &Kv, part_layers: usize, max_nodes: usize) -> (Mapped, Vec<usize>) {
    let sink = Kept { part_layers, parts: RefCell::default() };
    let mut out = to_rest_in_parts(msg, "Fixture", &Options { max_nodes, ..Options::default() }, &sink);
    let mut parts = sink.parts.into_inner();
    let sizes = parts.iter().map(|p| p.iter().map(layers_in).sum()).collect();
    for part in &parts {
        assert!(!part.is_empty() && !serde_json::to_string(part).unwrap().contains("\"part\""), "a part holds layers only");
    }
    for page in out.json["document"]["children"].as_array_mut().unwrap() {
        put_back(page, &mut parts, false);
    }
    for context in out.json.get_mut(FIG_LIBRARY_CONTEXTS_FIELD).and_then(Value::as_array_mut).into_iter().flatten() {
        put_back(context, &mut parts, true);
    }
    assert!(parts.iter().all(Vec::is_empty), "every part has its place in the tree");
    (out, sizes)
}

fn assert_same(msg: &Kv, part_layers: usize, max_nodes: usize) -> Vec<usize> {
    let whole = to_rest(msg, "Fixture", &Options { max_nodes, ..Options::default() });
    let (parted, sizes) = in_parts(msg, part_layers, max_nodes);
    assert_eq!(parted.json, whole.json, "parts of {part_layers}, at most {max_nodes} layers");
    assert_eq!(parted.warnings, whole.warnings);
    assert_eq!(serde_json::to_string(&parted.networks).unwrap(), serde_json::to_string(&whole.networks).unwrap());
    sizes
}

#[test]
fn layers_handed_over_in_parts_are_those_kept_whole() {
    let msg = message();
    for part_layers in [0, 1, 2, 3, 5, 8, 1000] {
        assert!(!assert_same(&msg, part_layers, MAX_NODES).is_empty());
    }
    for max_nodes in 1..20 {
        assert_same(&msg, 2, max_nodes);
    }
}

#[test]
fn library_copies_go_in_parts_marked_as_such() {
    let nodes = vec![
        node(0, None, "DOCUMENT", "D", vec![]),
        node(1, Some((0, "!")), "CANVAS", "P", vec![]),
        node(2, Some((0, "~")), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))]),
        node(30, Some((2, "!")), "SYMBOL", "Main", vec![]),
        node(31, Some((30, "!")), "FRAME", "A", vec![]),
        node(32, Some((30, "\"")), "FRAME", "B", vec![]),
        node(10, Some((1, "!")), "INSTANCE", "I", vec![("symbolData", o(vec![("symbolID", g(30))]))]),
    ];
    let msg = o(vec![("nodeChanges", arr(nodes))]);
    // The main's layers and its copies in the instance.
    assert_eq!(assert_same(&msg, 1, MAX_NODES), [1, 1, 1, 1]);
    assert_eq!(assert_same(&msg, 3, MAX_NODES), [3, 3]);
}

#[test]
fn a_long_page_goes_in_parts_of_about_the_size_asked() {
    let mut nodes = vec![node(0, None, "DOCUMENT", "D", vec![]), node(1, Some((0, "!")), "CANVAS", "P", vec![])];
    for i in 0..500 {
        nodes.push(node(10 + 2 * i, Some((1, "!")), "FRAME", "F", vec![]));
        nodes.push(node(11 + 2 * i, Some((10 + 2 * i, "!")), "FRAME", "F", vec![]));
    }
    let sizes = assert_same(&o(vec![("nodeChanges", arr(nodes))]), 40, MAX_NODES);
    assert_eq!(sizes.iter().sum::<usize>(), 1000);
    assert!(sizes.iter().all(|n| *n == 40), "{sizes:?}");
}

#[test]
fn deep_layers_stay_in_the_tree_above_their_parts() {
    for instances in [false, true] {
        let run = move || assert_same(&nested(instances), 10, MAX_NODES);
        let sizes = std::thread::Builder::new().stack_size(1 << 22).spawn(run).unwrap().join().unwrap();
        assert!(sizes.iter().all(|n| *n <= 20), "{sizes:?}");
    }
}

#[test]
fn a_table_is_not_parted_from_its_cells() {
    let mut nodes = vec![
        node(0, None, "DOCUMENT", "D", vec![]),
        node(1, Some((0, "!")), "CANVAS", "P", vec![]),
        node(2, Some((1, "!")), "TABLE", "Table", vec![]),
    ];
    nodes.extend((3..30).map(|i| node(i, Some((2, "!")), "FRAME", "Cell", vec![])));
    let msg = o(vec![("nodeChanges", arr(nodes))]);
    assert_eq!(named(&to_rest(&msg, "x", &Options::default()).json, "Table")["children"].as_array().unwrap().len(), 27);
    assert_eq!(assert_same(&msg, 4, MAX_NODES), [28]);
}

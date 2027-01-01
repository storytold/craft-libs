//! Edits of many layers at once, of files whose entries share large objects, and of the layers a
//! file lists together with something that is no layer.

use super::*;
use craft_pdf::optional_content::layers;

fn print(state: OutputState) -> LayerEdit {
    LayerEdit { print: Some(state), ..edit() }
}

fn many(count: usize, config: Dict) -> (Document, Vec<ObjRef>) {
    let names: Vec<String> = (0..count).map(|i| format!("Layer {i}")).collect();
    layered(&names.iter().map(String::as_str).collect::<Vec<_>>(), config, true)
}

fn nulls(n: usize) -> Object {
    Object::Array(vec![Object::Null; n])
}

/// What a file holds, byte for byte once written.
fn written(doc: &Document) -> Vec<u8> {
    write_full(doc, &SaveOptions::default()).unwrap()
}

/// `count` entries of `/AS` that all name one application for `event`, which has `value` at `key`.
fn one_application_named_often(count: usize, event: &str, key: &str, value: Object) -> (Document, ObjRef) {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), true);
    let mut app = print_app(refs(&l));
    app.set("Event", Object::name(event));
    app.set(key, value);
    let app = doc.add(Object::Dict(app));
    set_config(&mut doc, "AS", Object::Array(vec![Object::Ref(app); count]));
    (doc, l[0])
}

#[test]
fn values_nested_in_a_shared_application_count_before_they_are_copied() {
    let count = 1500;
    let nested = || Object::Array(vec![nulls(count)]);
    let category = || Object::Array(vec![Object::name("Print"), nulls(count)]);
    for (key, value) in [("Other", nested()), ("OCGs", nested()), ("Category", category())] {
        for state in [OutputState::Never, OutputState::WhenVisible] {
            let (mut doc, layer) = one_application_named_often(count, "Print", key, value.clone());
            let before = written(&doc);
            assert_eq!(set_properties(&mut doc, layer, &print(state)), Err(LayerError::TooMuchWork), "{key} {state:?}");
            assert_eq!(written(&doc), before, "{key} {state:?}");
        }
    }
}

#[test]
fn a_shared_application_for_another_event_is_neither_copied_nor_changed() {
    let (mut doc, layer) = one_application_named_often(4000, "View", "Other", Object::Array(vec![nulls(4000)]));
    let before = written(&doc);
    set_properties(&mut doc, layer, &print(OutputState::WhenVisible)).unwrap();
    assert_eq!(written(&doc), before);
}

#[test]
fn a_list_nested_in_the_order_many_times_does_not_stop_an_edit() {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), false);
    let nested = doc.add(nulls(4000));
    set_config(&mut doc, "Order", Object::Array(vec![Object::Ref(nested); 4000]));
    set_properties(&mut doc, l[0], &LayerEdit { visible: Some(false), ..edit() }).unwrap();
    assert!(!properties(&doc, l[0]).unwrap().visible);
    assert!(properties(&doc, l[1]).unwrap().visible);
}

/// `count` layers that all name one `/Usage` with `size` values in it.
fn layers_that_share_a_usage(count: usize, size: usize) -> (Document, Vec<ObjRef>) {
    let (mut doc, l) = many(count, Dict::new());
    let mut usage = Dict::new();
    usage.set("Other", nulls(size));
    let usage = doc.add(Object::Dict(usage));
    for layer in &l {
        set_usage(&mut doc, *layer, Object::Ref(usage));
    }
    (doc, l)
}

#[test]
fn a_run_of_layers_shares_one_work_budget() {
    let (mut doc, l) = layers_that_share_a_usage(600, 2000);
    let before = written(&doc);
    assert_eq!(set_properties_all(&mut doc, &l, &print(OutputState::Never)), Err(LayerError::TooMuchWork));
    assert_eq!(written(&doc), before);
    set_properties_all(&mut doc, &l[..100], &print(OutputState::Never)).unwrap();
    assert_eq!(properties(&doc, l[99]).unwrap().print, OutputState::Never);
    assert_eq!(properties(&doc, l[100]).unwrap().print, OutputState::WhenVisible);
}

#[test]
fn a_layer_named_again_in_one_call_costs_and_changes_nothing_more() {
    let (doc, layer) = shared_print_lists(600);
    let (mut once, mut often) = (doc.clone(), doc);
    set_properties(&mut once, layer, &print(OutputState::WhenVisible)).unwrap();
    set_properties_all(&mut often, &[layer; 8], &print(OutputState::WhenVisible)).unwrap();
    assert_eq!(written(&often), written(&once));
}

#[test]
fn every_layer_of_a_large_file_is_edited_in_one_call() {
    let (mut doc, l) = many(2500, Dict::new());
    let never = LayerEdit { visible: Some(false), locked: Some(true), print: Some(OutputState::Never), export: Some(OutputState::Never), ..edit() };
    set_properties_all(&mut doc, &l, &never).unwrap();
    for layer in [l[0], l[1250], l[2499]] {
        let p = properties(&doc, layer).unwrap();
        assert_eq!((p.visible, p.locked, p.print, p.export), (false, true, OutputState::Never, OutputState::Never));
    }
    assert_eq!(print_applications(&doc).len(), 1);
    assert_eq!(auto_state_groups(&doc, b"Print"), l);
    // The application lists every layer now: changing them all back opens it once too.
    set_properties_all(&mut doc, &l, &print(OutputState::WhenVisible)).unwrap();
    assert!(auto_state_groups(&doc, b"Print").is_empty());
    assert_eq!(auto_state_groups(&doc, b"Export"), l);
}

/// Files an edit meets: no `/AS`; a list in an object of its own; an application of the print
/// state's own that some layers are in; one that also asks for the view state; `/BaseState /OFF`.
fn ordinary_files() -> Vec<(&'static str, Document, Vec<ObjRef>)> {
    let names = ["Walls", "Doors", "Text", "Notes", "Grid"];
    let mut files = Vec::new();
    let (doc, l) = layered(&names, Dict::new(), true);
    files.push(("plain", doc, l));

    let (mut doc, l) = layered(&names, Dict::new(), true);
    let off = doc.add(refs(&[l[1], l[4]]));
    set_config(&mut doc, "OFF", Object::Ref(off));
    set_config(&mut doc, "Locked", Object::Ref(off));
    set_config(&mut doc, "AS", Object::Array(vec![print_application("Print", vec![l[1], l[3]])]));
    files.push(("shared list, own application", doc, l));

    let (mut doc, l) = layered(&names, Dict::new(), true);
    view_state_off(&mut doc, l[2]);
    let apps = [Object::Dict(print_app(refs(&l))), print_application("Export", vec![l[0]]), usage_application("View", "View", l[2])];
    set_config(&mut doc, "AS", Object::Array(apps.to_vec()));
    files.push(("mixed applications", doc, l));

    let (mut doc, l) = layered(&names, Dict::new(), true);
    set_config(&mut doc, "BaseState", Object::name("OFF"));
    set_config(&mut doc, "ON", refs(&[l[0], l[2]]));
    files.push(("off by default", doc, l));
    files
}

#[test]
fn a_run_of_layers_leaves_the_file_their_edits_one_by_one_do() {
    let edits = [
        LayerEdit { visible: Some(false), ..edit() },
        LayerEdit { visible: Some(true), locked: Some(true), ..edit() },
        LayerEdit { locked: Some(false), ..edit() },
        print(OutputState::Never),
        print(OutputState::WhenVisible),
        LayerEdit { print: Some(OutputState::Always), export: Some(OutputState::Never), ..edit() },
        LayerEdit { export: Some(OutputState::WhenVisible), ..edit() },
    ];
    for (name, doc, l) in ordinary_files() {
        for (first, edit) in edits.iter().enumerate() {
            let (mut together, mut in_turn) = (doc.clone(), doc.clone());
            // Two edits in a row, so the second meets what the first wrote.
            for edit in [edit, &edits[(first + 3) % edits.len()]] {
                for run in [&l[..], &l[1..4]] {
                    set_properties_all(&mut together, run, edit).unwrap();
                    run.iter().for_each(|layer| set_properties(&mut in_turn, *layer, edit).unwrap());
                }
                let read = |doc: &Document| l.iter().map(|layer| properties(doc, *layer).unwrap()).collect::<Vec<_>>();
                assert_eq!(read(&together), read(&in_turn), "{name} {edit:?}");
                assert_eq!(config_entry(&together, b"AS"), config_entry(&in_turn, b"AS"), "{name} {edit:?}");
                // Where two lists were one object, which of them keeps that object may differ.
                for key in [&b"ON"[..], b"OFF", b"Locked"] {
                    assert_eq!(config_entry(&together, key), config_entry(&in_turn, key), "{name} {edit:?}");
                }
            }
        }
    }
}

/// A membership dictionary beside the layers in `/OCGs`, which the format does not allow.
fn with_a_listed_membership_dictionary(order: bool) -> (Document, Vec<ObjRef>, ObjRef) {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), order);
    let list = doc.add(refs(&l));
    let membership = membership_over(&mut doc, list);
    set_ocp(&mut doc, "OCGs", refs(&[l[0], membership, l[1], l[0]]));
    (doc, l, membership)
}

#[test]
fn the_layers_of_a_file_leave_out_what_is_no_group_and_can_all_be_edited() {
    let (mut doc, l, membership) = with_a_listed_membership_dictionary(true);
    assert_eq!(layers(&doc).unwrap(), l);
    let before = doc.get(membership);
    let all = layers(&doc).unwrap();
    set_properties_all(&mut doc, &all, &print(OutputState::Never)).unwrap();
    assert!(l.iter().all(|layer| properties(&doc, *layer).unwrap().print == OutputState::Never));
    assert_eq!(doc.get(membership), before);
    let refused = set_properties_all(&mut doc, &[l[0], membership], &print(OutputState::Always));
    assert_eq!(refused, Err(LayerError::NotALayer(membership.num, membership.generation)), "asked for by name");
}

#[test]
fn a_file_without_layers_has_none() {
    assert_eq!(layers(&Document::new_empty()), Ok(vec![]));
}

#[test]
fn a_new_order_does_not_name_a_membership_dictionary() {
    let (mut doc, l, membership) = with_a_listed_membership_dictionary(false);
    let new = add_layer(&mut doc, "New", &edit()).unwrap();
    assert_eq!(config_entry(&doc, b"Order"), refs(&[l[0], l[1], new]));
    assert!(!lists(&config_entry(&doc, b"Order"), membership));
}

//! Edits of many layers at once, of files whose entries share large objects, and of the layers a
//! file lists together with something that is no layer.

use super::*;
use craft_pdf::optional_content::{LayerProperties, all_properties, layers};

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
    assert_eq!(all_properties(&Document::new_empty()), Ok(vec![]));
}

/// What reading each listed layer alone gives.
fn one_by_one(doc: &Document) -> Vec<(ObjRef, LayerProperties)> {
    layers(doc).unwrap().into_iter().map(|layer| (layer, properties(doc, layer).unwrap())).collect()
}

#[test]
fn all_layers_read_together_are_as_read_one_by_one() {
    let (listed_with_a_membership, l, _) = with_a_listed_membership_dictionary(true);
    let mut files = ordinary_files();
    files.push(("a membership dictionary in the list", listed_with_a_membership, l));
    for (name, mut doc, l) in files {
        assert_eq!(all_properties(&doc).unwrap(), one_by_one(&doc), "{name}");
        set_properties(&mut doc, l[1], &LayerEdit { visible: Some(true), locked: Some(true), ..print(OutputState::Never) }).unwrap();
        let all = all_properties(&doc).unwrap();
        assert_eq!(all.iter().map(|(layer, _)| *layer).collect::<Vec<_>>(), l, "{name}");
        assert_eq!(all, one_by_one(&doc), "{name}, edited");
        assert!(all[1].1.locked && all[1].1.print == OutputState::Never, "{name}");
    }
}

#[test]
fn a_layer_in_both_lists_or_without_a_name_reads_the_same_in_a_batch() {
    let (mut doc, l) = layered(&["Walls", "Doors", "Text"], Dict::new(), true);
    set_config(&mut doc, "ON", refs(&[l[0], l[1]]));
    set_config(&mut doc, "OFF", refs(&[l[1]]));
    let mut nameless = doc.get(l[2]).as_dict().cloned().unwrap();
    nameless.set("Name", Object::Int(3));
    doc.set(l[2], Object::Dict(nameless));
    let all = all_properties(&doc).unwrap();
    assert_eq!(all.iter().map(|(_, p)| (p.name.as_str(), p.visible)).collect::<Vec<_>>(), [("Walls", true), ("Doors", false), ("Layer", true)]);
    assert_eq!(all, one_by_one(&doc));
}

#[test]
fn a_long_name_that_many_layers_share_counts_for_each_copy_of_it() {
    let named = |count: usize| {
        let (mut doc, l) = many(count, Dict::new());
        let name = doc.add(Object::String(craft_pdf::cos::PdfString::text(&"n".repeat(2_000_000))));
        for layer in &l {
            let mut group = doc.get(*layer).as_dict().cloned().unwrap();
            group.set("Name", Object::Ref(name));
            doc.set(*layer, Object::Dict(group));
        }
        all_properties(&doc).map(|all| all.len())
    };
    assert_eq!(named(4), Ok(4));
    assert_eq!(named(60), Err(LayerError::TooMuchWork));
}

#[test]
fn a_new_order_names_only_the_layers_the_file_lists() {
    let (mut doc, l, membership) = with_a_listed_membership_dictionary(false);
    let number = doc.add(Object::Int(7));
    let missing = ObjRef::new(9999, 0);
    let alias = doc.add(Object::Ref(l[1]));
    let stream = plain_stream(&mut doc);
    let mut listed = refs(&[l[0], membership, number, missing, alias, stream, l[1], l[0]]).as_array().cloned().unwrap();
    listed.insert(1, Object::Null);
    set_ocp(&mut doc, "OCGs", Object::Array(listed));
    assert_eq!(layers(&doc).unwrap(), l);
    let new = add_layer(&mut doc, "New", &edit()).unwrap();
    assert_eq!(config_entry(&doc, b"Order"), refs(&[l[0], l[1], new]));
    assert!(!lists(&config_entry(&doc, b"Order"), membership));
}

/// A group-like object that is a stream.
fn plain_stream(doc: &mut Document) -> ObjRef {
    let mut dict = Dict::new();
    dict.set("Type", Object::name("OCG"));
    dict.set("Name", Object::String(craft_pdf::cos::PdfString::text("Stream")));
    doc.add(Object::Stream(craft_pdf::cos::Stream { dict, raw: b"data".to_vec().into() }))
}

#[test]
fn a_stream_the_file_lists_is_no_layer_to_list_read_or_edit() {
    let (mut doc, l) = layered(&["Walls"], Dict::new(), true);
    let stream = plain_stream(&mut doc);
    set_ocp(&mut doc, "OCGs", refs(&[l[0], stream]));
    assert_eq!(layers(&doc).unwrap(), l);
    let gone = Err(LayerError::NotALayer(stream.num, stream.generation));
    assert_eq!(properties(&doc, stream).map(|_| ()), gone);
    let before = written(&doc);
    let rename = LayerEdit { name: Some("Renamed".into()), ..edit() };
    assert_eq!(set_properties(&mut doc, stream, &rename), gone);
    assert_eq!(written(&doc), before);
}

#[test]
fn a_usage_application_that_is_a_stream_is_read_and_left_as_it_was() {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), true);
    let mut usage = Dict::new();
    let mut sub = Dict::new();
    sub.set("PrintState", Object::name("OFF"));
    usage.set("Print", Object::Dict(sub));
    let mut group = doc.get(l[0]).as_dict().cloned().unwrap();
    group.set("Usage", Object::Dict(usage));
    doc.set(l[0], Object::Dict(group));
    let app = print_app(refs(&[l[0]]));
    let app = doc.add(Object::Stream(craft_pdf::cos::Stream { dict: app, raw: b"data".to_vec().into() }));
    set_config(&mut doc, "AS", Object::Array(vec![Object::Ref(app)]));
    let streamed = doc.get(app);
    assert_eq!(properties(&doc, l[0]).unwrap().print, OutputState::Never, "the stream's dictionary is the application");
    set_properties(&mut doc, l[0], &print(OutputState::Always)).unwrap();
    assert_eq!(properties(&doc, l[0]).unwrap().print, OutputState::Always);
    assert_eq!(doc.get(app), streamed, "the stream is left as it was");
}

/// `aliases` objects in a row that lead to a configuration with a base state, a lock and an order.
fn configuration_behind(aliases: usize) -> (Document, Vec<ObjRef>, ObjRef) {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), true);
    let mut config = Dict::new();
    config.set("BaseState", Object::name("OFF"));
    config.set("Locked", refs(&[l[1]]));
    config.set("Order", refs(&l));
    let config = doc.add(Object::Dict(config));
    let mut at = config;
    for _ in 0..aliases {
        at = doc.add(Object::Ref(at));
    }
    set_ocp(&mut doc, "D", Object::Ref(at));
    (doc, l, config)
}

#[test]
fn a_configuration_behind_as_many_aliases_as_readers_follow_is_edited_and_not_replaced() {
    for aliases in [1, 31, 32] {
        let (mut doc, l, config) = configuration_behind(aliases);
        set_properties(&mut doc, l[0], &LayerEdit { locked: Some(true), ..edit() }).unwrap();
        let config = doc.get(config).as_dict().cloned().unwrap();
        assert_eq!(config.get(b"BaseState"), Some(&Object::name("OFF")), "{aliases} aliases");
        assert_eq!(config.get(b"Order"), Some(&refs(&l)), "{aliases} aliases");
        assert!(lists(config.get(b"Locked").unwrap(), l[0]) && lists(config.get(b"Locked").unwrap(), l[1]), "{aliases} aliases");
        assert!(properties(&doc, l[0]).unwrap().locked, "{aliases} aliases");
    }
}

#[test]
fn a_configuration_behind_more_aliases_than_readers_follow_is_not_taken_for_absent() {
    let (mut doc, l, _) = configuration_behind(33);
    let before = written(&doc);
    let refused = set_properties(&mut doc, l[0], &LayerEdit { locked: Some(true), ..edit() });
    assert!(matches!(refused, Err(LayerError::Damaged(_))), "{refused:?}");
    assert_eq!(written(&doc), before);
}

/// Layers named `size` bytes each, and what editing every one of them to a name of that size leaves.
fn renamed(layers: usize, size: usize) -> (Result<(), LayerError>, bool) {
    let names: Vec<String> = (0..layers).map(|i| format!("Layer {i}")).collect();
    let (mut doc, l) = layered(&names.iter().map(String::as_str).collect::<Vec<_>>(), Dict::new(), true);
    let before = written(&doc);
    let rename = LayerEdit { name: Some("n".repeat(size)), ..edit() };
    let result = set_properties_all(&mut doc, &l, &rename);
    (result, written(&doc) == before)
}

#[test]
fn names_the_app_supplies_count_against_the_work_of_an_edit() {
    assert_eq!(renamed(1, 1_000_000), (Ok(()), false));
    assert_eq!(renamed(20, 1_000_000), (Ok(()), false), "20 names of 31,250 values are inside the limit");
    assert_eq!(renamed(1, 40_000_000), (Err(LayerError::TooMuchWork), true));
    assert_eq!(renamed(40, 1_000_000), (Err(LayerError::TooMuchWork), true), "each layer's name is a copy of its own");
}

#[test]
fn the_name_of_a_new_layer_counts_against_the_work_of_the_call() {
    let (mut doc, _) = layered(&["Walls"], Dict::new(), true);
    let before = written(&doc);
    assert_eq!(add_layer(&mut doc, &"n".repeat(40_000_000), &edit()), Err(LayerError::TooMuchWork));
    assert_eq!(written(&doc), before);
    let new = add_layer(&mut doc, &"n".repeat(1_000_000), &edit()).unwrap();
    assert_eq!(properties(&doc, new).unwrap().name.len(), 1_000_000);
}

/// A document whose trailer holds a string too large to be copied within the limit on one call.
fn with_a_huge_trailer() -> (Document, Vec<ObjRef>) {
    let (mut doc, l) = many(1, Dict::new());
    let huge = craft_pdf::cos::PdfString { bytes: vec![b'x'; 40_000_000], hex: false };
    doc.trailer_mut().set("Huge", Object::String(huge));
    (doc, l)
}

#[test]
fn a_trailer_too_large_to_copy_is_refused_before_it_is_copied_and_the_document_is_as_it_was() {
    let (mut doc, l) = with_a_huge_trailer();
    let before = written(&doc);
    for change in [LayerEdit { locked: Some(true), ..edit() }, print(OutputState::Never)] {
        assert_eq!(set_properties_all(&mut doc, &l, &change), Err(LayerError::TooMuchWork));
    }
    assert_eq!(add_layer(&mut doc, "New", &edit()), Err(LayerError::TooMuchWork));
    assert_eq!(written(&doc), before);
}

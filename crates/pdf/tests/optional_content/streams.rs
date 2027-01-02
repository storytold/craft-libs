//! A stream where the file's layer data wants a dictionary: the renderer reads the stream's
//! dictionary, so reading does too, and an edit that has to change it is refused, leaving the
//! document as it was.

use super::*;
use craft_pdf::cos::Stream;
use craft_pdf::optional_content::layers;

fn streamed(dict: Dict) -> Object {
    Object::Stream(Stream { dict, raw: b"data".to_vec().into() })
}

fn written(doc: &Document) -> Vec<u8> {
    write_full(doc, &SaveOptions::default()).unwrap()
}

fn catalog(doc: &Document) -> Dict {
    doc.get(doc.root().unwrap()).as_dict().cloned().unwrap()
}

fn properties_dict(doc: &Document) -> Dict {
    catalog(doc).get(b"OCProperties").and_then(Object::as_dict).cloned().unwrap()
}

/// Two layers, the second locked, the default configuration `/BaseState /OFF`.
fn file() -> (Document, Vec<ObjRef>) {
    let mut config = Dict::new();
    config.set("BaseState", Object::name("OFF"));
    let (mut doc, l) = layered(&["Walls", "Doors"], config, true);
    set_config(&mut doc, "Locked", refs(&[l[1]]));
    (doc, l)
}

/// Locks and shows layer 0, and adds a layer: each is refused with `refused` and changes nothing.
fn refuses_every_edit(doc: &mut Document, l: &[ObjRef], refused: impl Fn(&LayerError) -> bool) {
    let before = written(doc);
    for change in [LayerEdit { locked: Some(true), ..edit() }, LayerEdit { visible: Some(true), ..edit() }] {
        let error = set_properties(doc, l[0], &change).unwrap_err();
        assert!(refused(&error), "{change:?}: {error:?}");
        let error = set_properties_all(doc, l, &change).unwrap_err();
        assert!(refused(&error), "{change:?}: {error:?}");
        assert_eq!(written(doc), before, "{change:?}");
        let error = add_layer(doc, "New", &change).unwrap_err();
        assert!(refused(&error), "{change:?}: {error:?}");
        assert_eq!(written(doc), before, "{change:?}");
    }
}

fn damaged(error: &LayerError) -> bool {
    matches!(error, LayerError::Damaged(_))
}

#[test]
fn a_default_configuration_that_is_a_stream_is_read_and_is_not_rewritten_without_its_data() {
    let (mut doc, l) = file();
    let config = properties_dict(&doc).get(b"D").and_then(Object::as_dict).cloned().unwrap();
    let stream = doc.add(streamed(config));
    set_ocp(&mut doc, "D", Object::Ref(stream));
    assert!(!properties(&doc, l[0]).unwrap().visible, "/BaseState /OFF is read from the stream");
    assert!(properties(&doc, l[1]).unwrap().locked, "and so is /Locked");
    refuses_every_edit(&mut doc, &l, damaged);
    let rename = LayerEdit { name: Some("Renamed".into()), ..edit() };
    set_properties(&mut doc, l[0], &rename).unwrap();
    assert_eq!(properties(&doc, l[0]).unwrap().name, "Renamed", "an edit that leaves the stream alone still works");
    assert!(matches!(&*doc.get(stream), Object::Stream(s) if s.raw.as_ref() == b"data"));
}

#[test]
fn an_oc_properties_that_is_a_stream_is_read_and_is_not_rewritten_without_its_data() {
    let (mut doc, l) = file();
    let stream = doc.add(streamed(properties_dict(&doc)));
    let mut root = catalog(&doc);
    root.set("OCProperties", Object::Ref(stream));
    doc.set(doc.root().unwrap(), Object::Dict(root));
    assert_eq!(layers(&doc).unwrap(), l, "the stream's /OCGs are listed");
    assert!(properties(&doc, l[1]).unwrap().locked);
    refuses_every_edit(&mut doc, &l, damaged);
    assert_eq!(layers(&doc).unwrap(), l);
}

#[test]
fn a_catalog_that_is_a_stream_has_no_layers_and_is_not_edited() {
    let (mut doc, l) = file();
    let root = doc.root().unwrap();
    doc.set(root, streamed(catalog(&doc)));
    assert_eq!(layers(&doc).unwrap(), vec![]);
    assert_eq!(properties(&doc, l[0]).map(|_| ()), Err(LayerError::NoCatalog));
    refuses_every_edit(&mut doc, &l, |e| *e == LayerError::NoCatalog);
}

#[test]
fn a_configuration_that_refers_to_itself_is_refused_and_left_as_it_was() {
    let (mut doc, l) = file();
    let itself = doc.add(Object::Null);
    doc.set(itself, Object::Ref(itself));
    set_ocp(&mut doc, "D", Object::Ref(itself));
    assert!(properties(&doc, l[0]).unwrap().visible, "read as no configuration");
    refuses_every_edit(&mut doc, &l, damaged);
}

/// Layer 0 has a `/Usage` that is a stream holding Print and View states, both off, applied by
/// applications of the default configuration.
fn with_usage_stream() -> (Document, Vec<ObjRef>, ObjRef) {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), true);
    let state = |key: &str| {
        let mut sub = Dict::new();
        sub.set(key, Object::name("OFF"));
        Object::Dict(sub)
    };
    let mut usage = Dict::new();
    usage.set("Print", state("PrintState"));
    usage.set("View", state("ViewState"));
    let usage = doc.add(streamed(usage));
    set_usage(&mut doc, l[0], Object::Ref(usage));
    set_config(&mut doc, "AS", Object::Array(vec![usage_application("Print", "Print", l[0]), usage_application("View", "View", l[0])]));
    (doc, l, usage)
}

#[test]
fn a_usage_that_is_a_stream_is_read_and_refuses_the_edit_that_would_change_it() {
    let (mut doc, l, usage) = with_usage_stream();
    let read = properties(&doc, l[0]).unwrap();
    assert_eq!((read.print, read.visible), (OutputState::Never, false), "read as the renderer reads it");
    let streamed = doc.get(usage);
    // The last one asks for the state the stream has already.
    for change in [
        LayerEdit { print: Some(OutputState::Always), ..edit() },
        LayerEdit { visible: Some(true), ..edit() },
        LayerEdit { print: Some(OutputState::Never), ..edit() },
    ] {
        let before = written(&doc);
        let error = set_properties(&mut doc, l[0], &change).unwrap_err();
        assert!(damaged(&error), "{change:?}: {error:?}");
        assert_eq!(written(&doc), before, "{change:?}");
    }
    // Hidden already, so there is no view state to write.
    let before = written(&doc);
    set_properties(&mut doc, l[0], &LayerEdit { visible: Some(false), ..edit() }).unwrap();
    assert_eq!(written(&doc), before);
    let lock = LayerEdit { name: Some("Renamed".into()), locked: Some(true), ..edit() };
    set_properties(&mut doc, l[0], &lock).unwrap();
    assert_eq!(doc.get(usage), streamed, "the stream is left as it was");
    // With no View application the view state is not written, so the stream stands in no one's way.
    set_config(&mut doc, "AS", Object::Array(vec![usage_application("Print", "View", l[0])]));
    assert!(properties(&doc, l[0]).unwrap().visible);
    set_properties(&mut doc, l[0], &LayerEdit { visible: Some(false), ..edit() }).unwrap();
    assert!(!properties(&doc, l[0]).unwrap().visible);
    assert_eq!(doc.get(usage), streamed, "the stream is left as it was");
}

/// Layer 0 is listed by a Print application that is a stream, and has a print state of its own.
fn with_application_stream() -> (Document, Vec<ObjRef>, ObjRef) {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), true);
    let mut sub = Dict::new();
    sub.set("PrintState", Object::name("OFF"));
    let mut usage = Dict::new();
    usage.set("Print", Object::Dict(sub));
    set_usage(&mut doc, l[0], Object::Dict(usage));
    let application = usage_application("Print", "Print", l[0]);
    let application = doc.add(streamed(application.as_dict().cloned().unwrap()));
    set_config(&mut doc, "AS", Object::Array(vec![Object::Ref(application)]));
    (doc, l, application)
}

#[test]
fn an_application_that_is_a_stream_is_read_and_refuses_the_edit_that_would_change_it() {
    let (mut doc, l, application) = with_application_stream();
    assert_eq!(properties(&doc, l[0]).unwrap().print, OutputState::Never, "the stream's dictionary applies the state");
    let streamed = doc.get(application);
    let before = written(&doc);
    // Listing another layer would have to add it to the stream's `/OCGs`; so would unlisting this one.
    let listing = LayerEdit { print: Some(OutputState::Never), ..edit() };
    let error = set_properties(&mut doc, l[1], &listing).unwrap_err();
    assert!(damaged(&error), "{error:?}");
    let unlisting = LayerEdit { print: Some(OutputState::WhenVisible), ..edit() };
    let error = set_properties(&mut doc, l[0], &unlisting).unwrap_err();
    assert!(damaged(&error), "{error:?}");
    assert_eq!(written(&doc), before);
    // This layer is listed already: its state changes in its own group and the stream stays.
    set_properties(&mut doc, l[0], &LayerEdit { print: Some(OutputState::Always), ..edit() }).unwrap();
    assert_eq!(properties(&doc, l[0]).unwrap().print, OutputState::Always);
    assert_eq!(doc.get(application), streamed, "the stream is left as it was");
}

#[test]
fn a_list_an_application_stream_names_can_lose_its_last_layer() {
    let (mut doc, l, _) = with_application_stream();
    let list = doc.add(refs(&[l[0]]));
    let mut application = usage_application("Print", "Print", l[0]).as_dict().cloned().unwrap();
    application.set("OCGs", Object::Ref(list));
    let application = doc.add(streamed(application));
    set_config(&mut doc, "AS", Object::Array(vec![Object::Ref(application)]));
    let before = doc.get(application);
    set_properties(&mut doc, l[0], &LayerEdit { print: Some(OutputState::WhenVisible), ..edit() }).unwrap();
    assert_eq!(*doc.get(list), refs(&[]), "the list is an object of its own");
    assert_eq!(doc.get(application), before, "the stream is left as it was");
}

#[test]
fn a_list_an_application_stream_names_is_edited_unless_something_else_holds_it_too() {
    for held in [false, true] {
        let (mut doc, l, _) = with_application_stream();
        let list = doc.add(refs(&[l[0]]));
        let mut application = usage_application("Print", "Print", l[0]).as_dict().cloned().unwrap();
        application.set("OCGs", Object::Ref(list));
        let application = doc.add(streamed(application));
        set_config(&mut doc, "AS", Object::Array(vec![Object::Ref(application)]));
        if held {
            membership_over(&mut doc, list);
        }
        let (stream, before) = (doc.get(application), written(&doc));
        let done = set_properties(&mut doc, l[1], &LayerEdit { print: Some(OutputState::Never), ..edit() });
        if held {
            assert!(damaged(&done.unwrap_err()), "a copy of the list would have to go into the stream");
            assert_eq!(written(&doc), before);
        } else {
            done.unwrap();
            assert_eq!(*doc.get(list), refs(&l), "the list gains the layer");
            assert_eq!(properties(&doc, l[1]).unwrap().print, OutputState::Never);
        }
        assert_eq!(doc.get(application), stream, "the stream is left as it was");
    }
}

#[test]
fn a_usage_category_that_is_a_stream_refuses_the_edit_that_would_change_it() {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), true);
    let mut print = Dict::new();
    print.set("PrintState", Object::name("OFF"));
    let print = doc.add(streamed(print));
    let mut usage = Dict::new();
    usage.set("Print", Object::Ref(print));
    set_usage(&mut doc, l[0], Object::Dict(usage));
    set_config(&mut doc, "AS", Object::Array(vec![usage_application("Print", "Print", l[0])]));
    assert_eq!(properties(&doc, l[0]).unwrap().print, OutputState::Never, "read from the stream's dictionary");
    let before = written(&doc);
    let error = set_properties(&mut doc, l[0], &LayerEdit { print: Some(OutputState::Always), ..edit() }).unwrap_err();
    assert!(damaged(&error), "{error:?}");
    assert_eq!(written(&doc), before);
}

#[test]
fn a_stream_where_a_list_belongs_is_no_list_and_an_edit_writes_an_array_in_its_place() {
    let (mut doc, l) = layered(&["Walls", "Doors"], Dict::new(), true);
    let stream = doc.add(streamed(Dict::new()));
    set_config(&mut doc, "Locked", Object::Ref(stream));
    let kept = doc.get(stream);
    assert!(!properties(&doc, l[0]).unwrap().locked);
    set_properties(&mut doc, l[0], &LayerEdit { locked: Some(true), ..edit() }).unwrap();
    assert!(properties(&doc, l[0]).unwrap().locked);
    let config = doc.resolve(properties_dict(&doc).get(b"D").unwrap()).as_dict().cloned().unwrap();
    assert_eq!(config.get(b"Locked"), Some(&refs(&[l[0]])), "a list of its own, not a reference to the stream");
    assert_eq!(doc.get(stream), kept, "the stream is left as it was");
}

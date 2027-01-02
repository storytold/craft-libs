//! Small files whose objects are large: many numbers of one object stream at one place in it.

use super::work::{CHARGED, LOADED, MAX_HELD_BYTES, MOST_HELD, Work};
use super::{LayerEdit, LayerError, OutputState, layers, owners::RefCounts, properties, set_properties_all, write::edit_layers};
use crate::cos::{Document, ObjRef};
use std::rc::Rc;

/// The object each stacked number starts at.
const FIRST: u32 = 10;

/// A file whose catalog is `catalog`, with `count` numbers from [`FIRST`] on that all name the one
/// place in an object stream where `body` is.
fn stacked(count: u32, catalog: &str, body: &str) -> Document {
    let numbers = || FIRST..FIRST + count;
    let mut index = "1 0 ".to_string();
    numbers().for_each(|n| index += &format!("{n} {} ", catalog.len() + 1));
    let stream = format!("{index}{catalog} {body} ");
    let mut file = b"%PDF-1.7\n".to_vec();
    let objects_at = file.len() as u32;
    let head = format!("/Type/ObjStm/N {}/First {}", count + 1, index.len());
    file.extend(format!("2 0 obj\n<<{head}/Length {}>>\nstream\n{stream}\nendstream\nendobj\n", stream.len()).bytes());
    let table_at = file.len() as u32;
    let mut table = Vec::new();
    let mut row = |kind: u8, at: u32, index: u16| {
        table.push(kind);
        table.extend(at.to_be_bytes());
        table.extend(index.to_be_bytes());
    };
    row(0, 0, u16::MAX);
    row(2, 2, 0);
    row(1, objects_at, 0);
    row(1, table_at, 0);
    numbers().zip(1..).for_each(|(_, index)| row(2, 2, index));
    let head = format!("/Type/XRef/Size {}/W[1 4 2]/Index[0 4 {FIRST} {count}]/Root 1 0 R", FIRST + count);
    file.extend(format!("3 0 obj\n<<{head}/Length {}>>\nstream\n", table.len()).bytes());
    file.extend(table);
    file.extend(format!("\nendstream\nendobj\nstartxref\n{table_at}\n%%EOF\n").bytes());
    Document::open(file.into()).unwrap()
}

fn names(numbers: impl Iterator<Item = u32>) -> String {
    numbers.map(|n| format!("{n} 0 R ")).collect()
}

fn nulls(count: usize) -> String {
    "null ".repeat(count)
}

/// `count` layers, each with `size` values of its own, in a file with one copy of them.
fn stacked_layers(count: u32, size: usize) -> (Document, Vec<ObjRef>) {
    let listed = names(FIRST..FIRST + count);
    let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[{listed}]/D<<>>>>>>");
    let doc = stacked(count, &catalog, &format!("<</Type/OCG/Name(L)/X[{}]>>", nulls(size)));
    (doc, (FIRST..FIRST + count).map(|n| ObjRef::new(n, 0)).collect())
}

fn hidden() -> LayerEdit {
    LayerEdit { visible: Some(false), ..LayerEdit::default() }
}

#[test]
fn many_large_layers_at_one_place_are_listed_without_keeping_them_all() {
    let (doc, expected) = stacked_layers(200, 5000);
    LOADED.set(0);
    MOST_HELD.set(0);
    assert_eq!(layers(&doc).unwrap(), expected);
    assert!(LOADED.get() > 4 * MAX_HELD_BYTES, "{} bytes loaded", LOADED.get());
    assert!(MOST_HELD.get() <= MAX_HELD_BYTES, "{} bytes kept", MOST_HELD.get());
}

#[test]
fn many_large_layers_at_one_place_are_edited_without_keeping_them_all() {
    let (mut doc, all) = stacked_layers(200, 5000);
    LOADED.set(0);
    MOST_HELD.set(0);
    set_properties_all(&mut doc, &all, &hidden()).unwrap();
    assert!(all.iter().all(|layer| !properties(&doc, *layer).unwrap().visible));
    assert!(LOADED.get() > 4 * MAX_HELD_BYTES, "{} bytes loaded", LOADED.get());
    assert!(MOST_HELD.get() <= MAX_HELD_BYTES, "{} bytes kept", MOST_HELD.get());
}

#[test]
fn copies_of_many_large_layers_are_refused_at_a_total_near_a_million_values() {
    let (mut doc, all) = stacked_layers(300, 5000);
    let rename = LayerEdit { name: Some("Walls".into()), ..LayerEdit::default() };
    assert_eq!(set_properties_all(&mut doc, &all, &rename), Err(LayerError::TooMuchWork));
    assert!(all.iter().all(|layer| !doc.is_edited(layer.num)));
    set_properties_all(&mut doc, &all[..100], &rename).unwrap();
}

/// Ten layers whose own `/Usage` names, as `/View`, an object of more than [`MAX_HELD_BYTES`]:
/// all the same one, or each its own. An application for `event` lists them all.
fn layers_with_a_large_view(each_its_own: bool, event: &str) -> (Document, Vec<ObjRef>) {
    let mut doc = stacked(10, "<</Type/Catalog>>", &format!("<</X[{}]>>", nulls(300_000)));
    let layers: Vec<ObjRef> = (0..10)
        .map(|i| {
            let mut view = crate::cos::Dict::new();
            view.set("View", crate::cos::Object::Ref(ObjRef::new(if each_its_own { FIRST + i } else { FIRST }, 0)));
            let layer = super::add_layer(&mut doc, "L", &LayerEdit::default()).unwrap();
            let mut group = doc.get(layer).as_dict().unwrap().clone();
            group.set("Usage", crate::cos::Object::Dict(view));
            doc.set_existing(layer, crate::cos::Object::Dict(group)).unwrap();
            layer
        })
        .collect();
    let mut application = crate::cos::Dict::new();
    application.set("Event", crate::cos::Object::name(event));
    application.set("Category", crate::cos::Object::Array(vec![crate::cos::Object::name("View")]));
    application.set("OCGs", crate::cos::Object::Array(layers.iter().copied().map(crate::cos::Object::Ref).collect()));
    let root = doc.root().unwrap();
    let mut catalog = doc.get(root).as_dict().unwrap().clone();
    let Some(crate::cos::Object::Dict(ocp)) = catalog.get_mut(b"OCProperties") else { panic!("a direct dictionary") };
    let Some(crate::cos::Object::Dict(config)) = ocp.get_mut(b"D") else { panic!("a direct dictionary") };
    config.set("AS", crate::cos::Object::Array(vec![crate::cos::Object::Dict(application)]));
    doc.set_existing(root, crate::cos::Object::Dict(catalog)).unwrap();
    (doc, layers)
}

#[test]
fn a_large_object_that_every_layer_names_is_loaded_once() {
    let (mut doc, layers) = layers_with_a_large_view(false, "View");
    LOADED.set(0);
    set_properties_all(&mut doc, &layers, &hidden()).unwrap();
    let once = crate::cos::held_bytes(&doc.get(ObjRef::new(FIRST, 0)), doc.bytes(), 0);
    assert!(once > MAX_HELD_BYTES && LOADED.get() < 2 * once, "{} bytes loaded, {once} in one", LOADED.get());
}

#[test]
fn categories_that_every_application_names_are_loaded_once() {
    // Two of them in turn, so neither is the last large object when it is asked for again.
    let layer = FIRST + 2;
    let application = format!("<</Event/Print/Category[{}]/OCGs[{layer} 0 R]>>", names(FIRST..layer));
    let config = format!("<</AS[{}]>>", application.repeat(40));
    let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[{layer} 0 R]/D{config}>>>>");
    let mut doc = stacked(3, &catalog, &format!("<</X[{}]>>", nulls(300_000)));
    LOADED.set(0);
    let edit = LayerEdit { print: Some(OutputState::WhenVisible), ..LayerEdit::default() };
    set_properties_all(&mut doc, &[ObjRef::new(layer, 0)], &edit).unwrap();
    // The layer is as large as each category, and is read before and after the edit.
    let once = crate::cos::held_bytes(&doc.get(ObjRef::new(FIRST, 0)), doc.bytes(), 0);
    assert!(once > MAX_HELD_BYTES && LOADED.get() < 12 * once, "{} bytes loaded, {once} in one", LOADED.get());
}

#[test]
fn an_edit_stops_at_its_total_of_bytes_loaded() {
    let run = |event: &str, loads: usize| {
        let (mut doc, layers) = layers_with_a_large_view(true, event);
        let once = crate::cos::held_bytes(&doc.get(ObjRef::new(FIRST, 0)), doc.bytes(), 0);
        let counts = RefCounts::of(&doc);
        LOADED.set(0);
        let work = Rc::new(Work::with_limits(1 << 20, once * loads));
        let result = work.finish(edit_layers(&mut doc, &layers, &hidden(), &counts, &work));
        (result, LOADED.get(), once)
    };
    let (result, loaded, once) = run("View", 3);
    assert_eq!(result, Err(LayerError::TooMuchWork));
    assert!(loaded <= once * 5, "{loaded} bytes loaded after a total of {}", once * 3);
    // Each view is read to see whether the layer shows, and again to see whether it has a state.
    assert_eq!(run("View", 24).0, Ok(()));
    assert_eq!(run("Print", 3).0, Ok(()), "no View application, so no view is read");
}

/// The number [`hide_the_added_layer`] adds its layer under, the first after the ten objects.
const ADDED: u32 = FIRST + 10;

/// Hides the layer [`ADDED`] in a file with the usage applications `list` and ten objects that
/// each are `body`, allowed to copy `opened` values and load `loads` of those objects.
fn hide_the_added_layer(list: &str, body: &str, has_state: bool, opened: usize, loads: usize) -> Result<(), LayerError> {
    let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[]/D<</AS[{list}]>>>>>>");
    let mut doc = stacked(10, &catalog, body);
    let layer = super::add_layer(&mut doc, "L", &LayerEdit::default()).unwrap();
    assert_eq!(layer, ObjRef::new(ADDED, 0));
    if has_state {
        let mut view = crate::cos::Dict::new();
        view.set("ViewState", crate::cos::Object::name("ON"));
        let mut usage = crate::cos::Dict::new();
        usage.set("View", crate::cos::Object::Dict(view));
        let mut group = doc.get(layer).as_dict().unwrap().clone();
        group.set("Usage", crate::cos::Object::Dict(usage));
        doc.set_existing(layer, crate::cos::Object::Dict(group)).unwrap();
    }
    let once = crate::cos::held_bytes(&doc.get(ObjRef::new(FIRST, 0)), doc.bytes(), 0);
    let counts = RefCounts::of(&doc);
    let work = Rc::new(Work::with_limits(opened, once * loads));
    work.finish(edit_layers(&mut doc, &[layer], &hidden(), &counts, &work))
}

#[test]
fn categories_are_read_only_where_a_layer_with_a_view_state_is_listed() {
    let categories = names(FIRST..ADDED);
    let application = format!("<</Event/View/Category[{categories}]/OCGs[{ADDED} 0 R]>>");
    let hide = |has_state, loads| hide_the_added_layer(&application, &format!("<</X[{}]>>", nulls(300_000)), has_state, 1 << 20, loads);
    assert_eq!(hide(false, 3), Ok(()), "no state to write, so no category is loaded");
    assert_eq!(hide(true, 3), Err(LayerError::TooMuchWork));
    assert_eq!(hide(true, 12), Ok(()));
}

#[test]
fn hiding_a_layer_charges_a_direct_view_category_once() {
    let categories = nulls(1_000);
    let application = format!("<</Event/View/Category[/View {categories}]/OCGs[{ADDED} 0 R]>>");
    // The configuration holds a reference to the application, so editing it copies no categories.
    // The budget fits one category charge and the small edit, but two charges exceed it.
    let list = format!("{FIRST} 0 R");
    assert_eq!(hide_the_added_layer(&list, &application, true, 1_500, 100), Ok(()));
}

#[test]
fn a_search_of_the_view_applications_counts_a_list_each_time_one_names_it() {
    let applications = format!("<</Event/View/Category[/View]/OCGs {FIRST} 0 R>>").repeat(200);
    let hide = |opened| hide_the_added_layer(&applications, &format!("[{}]", nulls(1000)), true, opened, 100);
    assert_eq!(hide(100_000), Err(LayerError::TooMuchWork));
    assert_eq!(hide(1 << 20), Ok(()));
}

#[test]
fn hiding_a_layer_skips_shared_group_lists_of_zoom_only_applications() {
    let applications = format!("<</Event/View/Category[/Zoom]/OCGs {FIRST} 0 R>>").repeat(200);
    let config = format!("<</Type/Catalog/OCProperties<</OCGs[]/D<</AS[{applications}]>>>>>>");
    let mut doc = stacked(1, &config, &format!("[{}]", nulls(10_000)));
    let layer = super::add_layer(&mut doc, "L", &LayerEdit::default()).unwrap();

    set_properties_all(&mut doc, &[layer], &hidden()).unwrap();
    assert!(!properties(&doc, layer).unwrap().visible);
}

#[test]
fn reading_a_layer_stops_at_the_total_of_bytes_loaded_too() {
    // Each application names a category of its own, so none is at hand from the one before.
    let categories = names(FIRST + 1..FIRST + 60);
    let application = format!("<</Event/Print/Category[{categories}]/OCGs[{FIRST} 0 R]>>");
    let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[{FIRST} 0 R]/D<</AS[{application}]>>>>>>");
    let doc = stacked(60, &catalog, &format!("<</X[{}]>>", nulls(300_000)));
    assert_eq!(properties(&doc, ObjRef::new(FIRST, 0)), Err(LayerError::TooMuchWork));
}

#[test]
fn listing_the_layers_stops_at_the_total_of_bytes_loaded_too() {
    let (doc, _) = stacked_layers(60, 300_000);
    assert_eq!(layers(&doc), Err(LayerError::TooMuchWork));
}

/// Whether the objects stacked in `doc` can all be read, `rounds` times, in loads of `limit` bytes.
fn readable_within(doc: &Document, count: u32, rounds: u32, limit: usize) -> Result<(), LayerError> {
    let work = Work::with_limits(0, limit);
    let mut reader = work.reader(doc);
    for _ in 0..rounds {
        (FIRST..FIRST + count).for_each(|n| drop(reader.get(ObjRef::new(n, 0))));
    }
    work.finish(Ok(()))
}

/// Past the depth the parser reads to, after `size` numbers.
fn unreadable(size: usize) -> String {
    format!("[{}{}", "0 ".repeat(size), "[".repeat(300))
}

#[test]
fn objects_that_hold_nothing_are_charged_for_the_text_read_to_find_that_out() {
    let text = 20_000;
    for body in [unreadable(text / 2), format!("{}null", " ".repeat(text))] {
        let doc = stacked(50, "<</Type/Catalog>>", &body);
        assert_eq!(readable_within(&doc, 50, 1, 40 * text), Err(LayerError::TooMuchWork));
        assert_eq!(readable_within(&doc, 2, 1, 40 * text), Ok(()), "a few of them are read");
    }
}

#[test]
fn a_member_of_an_edited_object_stream_is_charged_for_each_decoding() {
    // An edited stream is decoded again for each read of an object in it.
    let mut doc = stacked(1, "<</Type/Catalog>>", &nulls(20_000));
    let stream = ObjRef::new(2, 0);
    let object = crate::cos::Object::clone(&doc.get(stream));
    doc.set_existing(stream, object).unwrap();
    assert_eq!(readable_within(&doc, 1, 1, 1_000_000), Ok(()));
    assert_eq!(readable_within(&doc, 1, 50, 1_000_000), Err(LayerError::TooMuchWork));
}

#[test]
fn a_scan_for_owners_ends_at_its_total_of_reading() {
    let doc = stacked(50, "<</Type/Catalog>>", &format!("{}null", " ".repeat(20_000)));
    let complete = |read| RefCounts::with_limits(&doc, 1000, 100_000, read).complete();
    assert!(!complete(400_000), "fifty nulls after 20,000 spaces each");
    assert!(complete(1 << 30));
}

#[test]
fn a_few_unreadable_objects_leave_a_layer_readable_and_editable() {
    let applications = names(FIRST..FIRST + 3);
    let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[]/D<</AS[{applications}]>>>>>>");
    let mut doc = stacked(3, &catalog, &unreadable(1000));
    let layer = super::add_layer(&mut doc, "L", &LayerEdit::default()).unwrap();
    let edit = LayerEdit { print: Some(OutputState::Never), ..LayerEdit::default() };
    set_properties_all(&mut doc, &[layer], &edit).unwrap();
    assert_eq!(properties(&doc, layer).unwrap().print, OutputState::Never);
}

/// A file with one layer, whose default configuration holds `size` other values, and `config`.
fn one_layer_with(size: usize, config: &str) -> (Document, ObjRef) {
    let config = format!("<</X[{}]{config}>>", nulls(size));
    let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[{FIRST} 0 R]/D{config}>>>>");
    (stacked(1, &catalog, "<</Type/OCG/Name(L)>>"), ObjRef::new(FIRST, 0))
}

#[test]
fn a_direct_value_is_charged_once_however_deep_it_is() {
    let size = 10_000;
    let (mut doc, layer) = one_layer_with(size, "/OFF[]");
    CHARGED.set(0);
    set_properties_all(&mut doc, &[layer], &hidden()).unwrap();
    assert!(CHARGED.get() > size && CHARGED.get() < 2 * size, "{} values charged for {size}", CHARGED.get());
}

#[test]
fn a_file_may_have_as_many_values_copied_as_it_has_bytes() {
    // More than the total for any one-layer file, in a file that has them written out.
    let (mut doc, layer) = one_layer_with(1_200_000, "");
    set_properties_all(&mut doc, &[layer], &hidden()).unwrap();
    assert!(!properties(&doc, layer).unwrap().visible);
}

#[test]
fn values_an_edit_opens_and_has_no_use_for_stay_as_they_were() {
    let print = |state| LayerEdit { print: Some(state), ..LayerEdit::default() };
    for config in ["/AS(odd)", "/AS[<</Event/Print/Category[/Print]/OCGs(odd)>>]"] {
        let (mut doc, layer) = one_layer_with(0, config);
        let root = doc.root().unwrap();
        let before = doc.get(root);
        set_properties_all(&mut doc, &[layer], &print(OutputState::WhenVisible)).unwrap();
        assert_eq!(*doc.get(root), *before, "{config}");
    }
}

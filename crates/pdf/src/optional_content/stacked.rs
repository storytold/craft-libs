//! Small files whose objects are large: many numbers of one object stream at one place in it.

use super::work::{CHARGED, LOADED, MAX_HELD_BYTES, MOST_HELD, Work};
use super::{LayerEdit, LayerError, OutputState, all_properties, layers, owners::RefCounts, properties, set_properties_all, write::edit_layers};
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
/// all the same one, or each its own.
fn layers_with_a_large_view(each_its_own: bool) -> (Document, Vec<ObjRef>) {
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
    (doc, layers)
}

#[test]
fn a_large_object_that_every_layer_names_is_loaded_once() {
    let (mut doc, layers) = layers_with_a_large_view(false);
    LOADED.set(0);
    set_properties_all(&mut doc, &layers, &hidden()).unwrap();
    let once = crate::cos::held_bytes(&doc.get(ObjRef::new(FIRST, 0)), doc.bytes(), 0);
    assert!(once > MAX_HELD_BYTES && LOADED.get() < 2 * once, "{} bytes loaded, {once} in one", LOADED.get());
}

#[test]
fn the_lists_of_the_configuration_are_loaded_once_however_many_layers_are_read() {
    // Each list is too large to keep beside the other, so a read of both for each layer loads both again.
    let loaded = |count: usize| {
        let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[]/D<</OFF {FIRST} 0 R/Locked {} 0 R>>>>>>", FIRST + 1);
        let mut doc = stacked(2, &catalog, &format!("[{}]", nulls(300_000)));
        for _ in 0..count {
            super::add_layer(&mut doc, "L", &LayerEdit::default()).unwrap();
        }
        LOADED.set(0);
        assert_eq!(all_properties(&doc).unwrap().len(), count);
        LOADED.get()
    };
    let one = loaded(1);
    assert!(one > MAX_HELD_BYTES, "{one} bytes loaded");
    assert!(loaded(8) < 2 * one, "{} bytes loaded for 8 layers, {one} for one", loaded(8));
}

#[test]
fn the_usage_applications_are_loaded_once_when_all_layers_are_read() {
    // `/AS` and the groups of each application are four objects, each too large to keep beside another.
    let application = |event: &str, groups: u32| format!("<</Event/{event}/Category[/{event}]/OCGs {groups} 0 R>>");
    let applications = [application("View", FIRST + 1), application("Print", FIRST + 2), application("Export", FIRST + 3)].concat();
    let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[]/D<</AS {FIRST} 0 R>>>>>>");
    let mut doc = stacked(4, &catalog, &format!("[{applications}{}]", nulls(300_000)));
    super::add_layer(&mut doc, "L", &LayerEdit::default()).unwrap();
    LOADED.set(0);
    assert_eq!(all_properties(&doc).unwrap().len(), 1);
    let once = crate::cos::held_bytes(&doc.get(ObjRef::new(FIRST, 0)), doc.bytes(), 0);
    assert!(once > MAX_HELD_BYTES && LOADED.get() < 5 * once, "{} bytes loaded, {once} in one", LOADED.get());
}

#[test]
fn a_large_usage_state_is_loaded_once_for_its_layer() {
    // The object with the view and print states, `/OFF`, `/Locked` and the layer are four objects, each too large to keep beside another.
    let layer = ObjRef::new(FIRST + 3, 0);
    let application = |event: &str| format!("<</Event/{event}/Category[/{event}]/OCGs[{} 0 R]>>", layer.num);
    let config = format!("<</OFF {} 0 R/Locked {} 0 R/AS[{}{}]>>", FIRST + 1, FIRST + 2, application("View"), application("Print"));
    let catalog = format!("<</Type/Catalog/OCProperties<</OCGs[{} 0 R]/D{config}>>>>", layer.num);
    let body = format!("<</Type/OCG/Name(L)/Usage<</View {FIRST} 0 R/Print {FIRST} 0 R>>/ViewState/OFF/PrintState/ON/X[{}]>>", nulls(300_000));
    let doc = stacked(4, &catalog, &body);
    let once = crate::cos::held_bytes(&doc.get(layer), doc.bytes(), 0);
    LOADED.set(0);
    let alone = properties(&doc, layer).unwrap();
    assert_eq!((alone.visible, alone.print), (false, OutputState::Always));
    assert!(once > MAX_HELD_BYTES && LOADED.get() < 5 * once, "{} bytes loaded, {once} in one", LOADED.get());
    LOADED.set(0);
    assert_eq!(all_properties(&doc).unwrap(), [(layer, alone)]);
    assert!(LOADED.get() < 5 * once, "{} bytes loaded, {once} in one", LOADED.get());
}

#[test]
fn every_large_layer_is_loaded_once_when_all_are_read() {
    let (doc, expected) = stacked_layers(200, 5000);
    LOADED.set(0);
    assert_eq!(layers(&doc).unwrap(), expected);
    let listing = LOADED.get();
    LOADED.set(0);
    MOST_HELD.set(0);
    assert_eq!(all_properties(&doc).unwrap().iter().map(|(layer, _)| *layer).collect::<Vec<_>>(), expected);
    assert!(LOADED.get() < listing + listing / 2, "{} bytes loaded, {listing} to list them", LOADED.get());
    assert!(MOST_HELD.get() <= MAX_HELD_BYTES, "{} bytes kept", MOST_HELD.get());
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
    let (mut doc, layers) = layers_with_a_large_view(true);
    let once = crate::cos::held_bytes(&doc.get(ObjRef::new(FIRST, 0)), doc.bytes(), 0);
    let counts = RefCounts::of(&doc);
    let mut run = |loads: usize| {
        LOADED.set(0);
        let work = Rc::new(Work::with_limits(1 << 20, once * loads));
        let result = work.finish(edit_layers(&mut doc, &layers, &hidden(), &counts, &work));
        (result, LOADED.get())
    };
    let (result, loaded) = run(3);
    assert_eq!(result, Err(LayerError::TooMuchWork));
    assert!(loaded <= once * 5, "{loaded} bytes loaded after a total of {}", once * 3);
    assert_eq!(run(12).0, Ok(()));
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

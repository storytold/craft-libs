//! Small files whose objects are large: many numbers of one object stream at one place in it.

use super::work::{LOADED, MAX_HELD_BYTES, MOST_HELD, Work};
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
    assert_eq!(layers(&doc), expected);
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

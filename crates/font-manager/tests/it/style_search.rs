//! storytold/photocraft#17345: a picker that searches styles matches a typed query against each face's "Family Style"
//! name, every word anywhere in it and ignoring case, and lists the matching faces as flat rows named "Family Style",
//! the faces of one family together. A click or Enter on such a row picks that exact style once. A picker that does
//! not search styles lists families as before.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{EditEvent, Preview};
use craft_font_manager::Catalog;
use craft_font_manager::picker::{FontPicker, FontPickerSettings};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Event, Key, Modifiers};

use crate::picker::{catalog_of, classified_face};

/// Three families: Tarvel has a Bold and a Bold Italic, Beta a Regular, an Italic and a Bold Italic, Gamma a Bold
/// alone. The list holds three rows unscrolled (one per family), so each query below finds at most three faces.
fn faces() -> Arc<Catalog> {
    let faces: Vec<Vec<u8>> = [
        ("Tarvel", "Bold", 700),
        ("Tarvel", "Bold Italic", 700),
        ("Beta", "Regular", 400),
        ("Beta", "Italic", 400),
        ("Beta", "Bold Italic", 700),
        ("Gamma", "Bold", 700),
    ]
    .iter()
    .map(|(family, style, weight)| classified_face(family, style, *weight, [0; 10]))
    .collect();
    let bytes: Vec<&[u8]> = faces.iter().map(Vec::as_slice).collect();
    catalog_of(&bytes)
}

/// What the picker reported over the passes.
#[derive(Default)]
struct Seen {
    family: String,
    /// Each pick, with the style it reported.
    picks: Vec<(String, Option<String>)>,
    /// The family each committed or set edit of the field wrote.
    edits: Vec<String>,
    /// The style the live preview shows, while one runs.
    preview_style: Option<String>,
}

fn rig(search_styles: bool) -> (Fixture, Rc<RefCell<Seen>>) {
    let catalog = faces();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = Rc::clone(&seen);
    let mut settings = FontPickerSettings::default();
    let mut fx = Fixture::new(move |ui| {
        let mut seen = shown.borrow_mut();
        let out = FontPicker::new("Font family", Bind::bound(&mut seen.family), &catalog)
            .settings(Bind::bound(&mut settings))
            .search_styles(search_styles)
            .show(ui);
        let edits: Vec<String> = out
            .edit
            .events
            .iter()
            .filter_map(|event| match event {
                EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after.clone()),
                _ => None,
            })
            .collect();
        seen.edits.extend(edits);
        match out.preview {
            Preview::Shows(_) => seen.preview_style = out.preview_style,
            Preview::Ended => seen.preview_style = None,
            _ => {}
        }
        if let Some(family) = out.picked {
            seen.picks.push((family, out.picked_style));
        }
    });
    fx.in_room(Room::Window);
    fx.settle();
    (fx, seen)
}

/// Focuses the field and types `text`, which opens the list on it.
fn type_in(fx: &mut Fixture, text: &str) {
    let field = fx.by_label("Font family").expect("the family field");
    fx.click(&field);
    fx.settle();
    fx.type_text(text);
    fx.settle();
}

fn listed(fx: &Fixture, name: &str) -> bool {
    fx.by_label(name).is_some()
}

#[trial]
fn every_query_word_must_occur_in_one_faces_family_and_style_name() {
    let (mut fx, _) = rig(true);
    type_in(&mut fx, "bold ital");
    assert!(listed(&fx, "Tarvel Bold Italic") && listed(&fx, "Beta Bold Italic"), "every family's Bold Italic is listed");
    assert!(!listed(&fx, "Tarvel Bold"), "a face without the second word is left out");
    assert!(!listed(&fx, "Beta Italic"), "a face without the first word is left out");
    assert!(!listed(&fx, "Gamma Bold"), "a family without the style is left out");
    assert!(!listed(&fx, "Favorite Tarvel") && !listed(&fx, "Expand Tarvel"), "the face is listed in place of its family's row, with no disclosure");
    let found = fx.by_label("Beta Bold Italic").expect("the Beta Bold Italic row");
    assert_eq!(fx.tree().expanded_of(found.node), None, "a found face has nothing to open");

    // Upper case, and inside a word of the family's or of the style's name.
    let (mut fx, _) = rig(true);
    type_in(&mut fx, "AR");
    assert!(listed(&fx, "Tarvel Bold") && listed(&fx, "Tarvel Bold Italic"), "the family's name holds the query: each of its styles is listed");
    assert!(listed(&fx, "Beta Regular"), "the style's name holds the query");
    assert!(!listed(&fx, "Beta Italic") && !listed(&fx, "Gamma Bold"), "neither name holds the query");
}

#[trial]
fn the_faces_of_one_family_are_listed_together() {
    let (mut fx, _) = rig(true);
    // Beta's two italics would sort around Tarvel's by style name alone.
    type_in(&mut fx, "ital");
    let names = ["Beta Italic", "Beta Bold Italic", "Tarvel Bold Italic"];
    let mut rows: Vec<(f32, &str)> = names
        .iter()
        .map(|name| {
            let row = fx.by_label(name).unwrap_or_else(|| panic!("the {name} row"));
            (row.rect.top(), *name)
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let families: Vec<&str> = rows.iter().filter_map(|(_, name)| name.split(' ').next()).collect();
    let runs = 1 + families.windows(2).filter(|pair| pair[0] != pair[1]).count();
    let distinct: HashSet<&str> = families.iter().copied().collect();
    assert_eq!(runs, distinct.len(), "each family's faces form one run of rows: {families:?}");
}

#[trial]
fn a_click_or_enter_on_a_found_face_picks_that_exact_style_once() {
    for (query, by_keys) in [("bold ital", false), ("tarvel bold ital", true)] {
        let (mut fx, seen) = rig(true);
        type_in(&mut fx, query);
        assert!(seen.borrow().picks.is_empty(), "typing picks nothing ({query})");
        if by_keys {
            // The query finds one face, which Enter picks.
            fx.key(Key::Enter, Modifiers::NONE);
        } else {
            let row = fx.by_label("Tarvel Bold Italic").expect("the Tarvel Bold Italic row");
            fx.click(&row);
        }
        fx.settle();
        let seen = seen.borrow();
        assert_eq!(seen.picks, [("Tarvel".to_owned(), Some("Bold Italic".to_owned()))], "one pick, of that face's style ({query})");
        assert_eq!(seen.edits, ["Tarvel"], "one edit of the family ({query})");
        assert!(!listed(&fx, "Tarvel Bold Italic"), "the list closed ({query})");
    }
}

#[trial]
fn a_picker_that_does_not_search_styles_lists_families_as_before() {
    let (mut fx, _) = rig(false);
    type_in(&mut fx, "bold ital");
    assert!(!listed(&fx, "Tarvel Bold Italic") && !listed(&fx, "Favorite Tarvel"), "style names are not searched");

    let (mut fx, _) = rig(false);
    type_in(&mut fx, "tarvel");
    assert!(listed(&fx, "Favorite Tarvel") && listed(&fx, "Expand Tarvel"), "the family's row with its disclosure");
    assert!(!listed(&fx, "Tarvel Bold"), "no face rows while the family is closed");
}

#[trial]
fn a_preview_of_a_found_face_ends_when_a_longer_query_drops_it_and_keeps_its_family() {
    let (mut fx, seen) = rig(true);
    type_in(&mut fx, "tarvel bold");
    let bold = fx.by_label("Tarvel Bold").expect("the Tarvel Bold row");
    fx.frame(vec![Event::PointerMoved(bold.center())]);
    fx.settle();
    assert_eq!(seen.borrow().preview_style.as_deref(), Some("Bold"), "the hovered face previews its style");

    fx.type_text(" ital");
    fx.settle();
    assert!(!listed(&fx, "Tarvel Bold"), "the longer query drops the face");
    assert!(listed(&fx, "Tarvel Bold Italic"), "another face of the family stays listed");
    assert_ne!(seen.borrow().preview_style.as_deref(), Some("Bold"), "the preview does not keep a style no row lists");
}

#[trial]
fn a_familys_found_faces_run_light_to_heavy_whatever_order_the_catalog_scanned_them_in() {
    let faces: Vec<Vec<u8>> = [("Tarvel", "Black", 900), ("Tarvel", "Light", 300), ("Tarvel", "Medium", 500)]
        .iter()
        .map(|(family, style, weight)| classified_face(family, style, *weight, [0; 10]))
        .collect();
    let bytes: Vec<&[u8]> = faces.iter().map(Vec::as_slice).collect();
    let catalog = catalog_of(&bytes);
    let mut fx = Fixture::new(move |ui| {
        let mut family = String::new();
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).search_styles(true).show(ui);
    });
    fx.in_room(Room::Window);
    fx.settle();
    type_in(&mut fx, "tarvel");
    let top = |name: &str| fx.by_label(name).unwrap_or_else(|| panic!("the {name} row")).rect.top();
    assert!(
        top("Tarvel Light") < top("Tarvel Medium") && top("Tarvel Medium") < top("Tarvel Black"),
        "light to heavy, as the expanded family lists them"
    );
}

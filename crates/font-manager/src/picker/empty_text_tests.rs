use std::sync::Arc;

use craft_font_catalog::{Limits, Os, Source};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Key, Modifiers, Shape};

use super::{Catalog, FontClass, FontFilters, FontPicker, FontPickerSettings};
use crate::FontEnv;

fn open(mut filters: FontFilters) -> Fixture {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    // Use the repository's existing bundled Inter face, the same input as the picker suite.
    let inter = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
    catalog.add_bytes(inter.to_vec(), Source::Bundled, &Limits::default()).expect("bundled Inter");
    catalog.rescan();
    let mut family = String::new();
    let mut settings = FontPickerSettings::default();
    let mut fixture = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .show(ui);
    });
    fixture.in_room(Room::Window).settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture
}

fn hint_is_italic(fixture: &mut Fixture, hint: &str) -> bool {
    let shapes = fixture.frame_shapes();
    let mut pending: Vec<_> = shapes.iter().collect();
    while let Some(shape) = pending.pop() {
        match shape {
            Shape::Text(text) if text.galley.job.text == hint => {
                let sections = &text.galley.job.sections;
                assert!(!sections.is_empty(), "the hint has painted text sections");
                return sections.iter().all(|section| section.format.italics);
            }
            Shape::Vec(children) => pending.extend(children),
            Shape::PaintChunk(children) => pending.extend(children.iter().map(|entry| &entry.shape)),
            _ => {}
        }
    }
    panic!("hint was not painted: {hint}");
}

#[trial]
fn search_and_class_filter_share_an_italic_empty_hint() {
    let mut search = open(FontFilters::default());
    search.type_text("ungenerated font test query").settle();
    assert!(hint_is_italic(&mut search, "No matches found."));

    let mut class = open(FontFilters { class: Some(FontClass::SlabSerif), ..Default::default() });
    assert!(hint_is_italic(&mut class, "No matches found."));
}

#[trial]
fn unstarred_favorites_keep_their_existing_hint() {
    let mut favorites = open(FontFilters { favorites: true, ..Default::default() });
    assert!(!hint_is_italic(&mut favorites, "No favorite fonts yet: click the star beside a font to add it."));
}

use std::sync::Arc;

use craft_font_catalog::{Limits, Os, Source};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Key, Modifiers};

use super::{Catalog, FontFilters, FontPicker};
use crate::FontEnv;

fn picker() -> Fixture {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let inter = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
    catalog.add_bytes(inter.to_vec(), Source::Bundled, &Limits::default()).expect("bundled Inter");
    catalog.rescan();
    let mut family = String::from("Inter");
    let mut filters = FontFilters::default();
    let mut fixture = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).show(ui);
    });
    fixture.in_room(Room::Window).settle();
    fixture
}

fn assert_hover_text(fixture: &mut Fixture, control: &str, tooltip: &str) {
    let target = fixture.by_label(control).expect(control);
    fixture.frame(vec![moved(target.center())]).advance(DELAY).settle();
    assert!(fixture.texts().iter().any(|painted| painted.text == tooltip), "missing hover text: {tooltip}");
}

#[trial]
fn the_font_field_has_its_search_tooltip() {
    assert_hover_text(&mut picker(), "Font family", "Search and select fonts");
}

#[trial]
fn the_class_toggle_has_the_same_tooltip_open_or_closed() {
    let mut fixture = picker();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle();

    let collapse = "Collapse Class and Tag List";
    assert!(fixture.by_label("All Classes").is_some());
    assert_hover_text(&mut fixture, collapse, collapse);

    let toggle = fixture.by_label(collapse).expect("class column toggle");
    fixture.click(&toggle).settle();
    assert!(fixture.by_label("All Classes").is_none());
    assert_hover_text(&mut fixture, collapse, collapse);

    for tooltip in ["Show Variable Fonts", "Show favorite fonts", "Show similar fonts"] {
        assert_hover_text(&mut fixture, tooltip, tooltip);
    }
}

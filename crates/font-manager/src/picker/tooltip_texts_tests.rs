use std::sync::Arc;

use craft_font_catalog::{Limits, Os, Source};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::pointer::{gone, moved};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Key, Modifiers};

use super::{Catalog, FontFilters, FontPicker};
use crate::FontEnv;

fn picker() -> Fixture {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let inter = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
    let added = catalog.add_bytes(inter.to_vec(), Source::Bundled, &Limits::default());
    assert!(added.is_ok(), "bundled Inter must load: {added:?}");
    catalog.rescan();
    let mut family = String::from("Inter");
    let mut filters = FontFilters::default();
    let mut fixture = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).show(ui);
    });
    fixture.in_room(Room::Window).settle();
    fixture
}

fn shows_hover_text(fixture: &mut Fixture, control: &str, tooltip: &str) -> bool {
    let Some(target) = fixture.by_label(control) else { return false };
    fixture.frame(vec![moved(target.center())]).advance(DELAY).settle();
    fixture.texts().iter().any(|painted| painted.text == tooltip)
}

#[trial]
fn the_font_field_has_its_search_tooltip() {
    assert!(shows_hover_text(&mut picker(), "Font family", "Search and select fonts"), "the field shows its search tooltip");
}

#[trial]
fn the_class_toggle_has_the_same_tooltip_open_or_closed() {
    let mut fixture = picker();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle();

    let collapse = "Collapse Class and Tag List";
    assert!(fixture.by_label("All Classes").is_some());
    assert!(shows_hover_text(&mut fixture, collapse, collapse), "the expanded class list shows the collapse tooltip");

    if let Some(toggle) = fixture.by_label(collapse) {
        fixture.click(&toggle).settle();
    }
    assert!(fixture.by_label("All Classes").is_none());
    // A click dismisses the tooltip until the pointer leaves its control.
    fixture.frame(vec![gone()]).settle();
    assert!(shows_hover_text(&mut fixture, collapse, collapse), "the collapsed class list shows the same tooltip");

    for tooltip in ["Show Variable Fonts", "Show favorite fonts", "Show similar fonts"] {
        assert!(shows_hover_text(&mut fixture, tooltip, tooltip), "missing hover text: {tooltip}");
    }
}

//! The similar view in the `Toolbar` layout: the reference the Similar toggle takes, the label naming it, the
//! collapsed class column, the disabled Variable and Favorites toggles, and the rows without a disclosure.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_font_catalog::{Limits, Os, Source};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Key, Modifiers};

use super::{Catalog, FontFilters, FontPicker, FontPickerSettings};
use crate::FontEnv;

const INTER_REGULAR: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-SemiBold.ttf");

fn catalog_of(faces: &[&[u8]]) -> Arc<Catalog> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for bytes in faces {
        assert!(catalog.add_bytes(bytes.to_vec(), Source::Bundled, &Limits::default()).is_ok(), "a face loads");
    }
    catalog.rescan();
    catalog
}

/// A library picker on a field showing Inter over Inter (two styles) and Hack, with `filters` bound so the filter
/// bar and the class column show; the bound filters stay readable through the returned cell.
fn rig(filters: FontFilters) -> (Fixture, Rc<RefCell<FontFilters>>) {
    let catalog = catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]);
    let held = Rc::new(RefCell::new(filters));
    let bound = Rc::clone(&held);
    let mut family = "Inter".to_owned();
    let mut settings = FontPickerSettings::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut filters = bound.borrow_mut();
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .show(ui);
    });
    fixture.in_room(Room::Window).settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle();
    (fixture, held)
}

fn similar_of(filters: &Rc<RefCell<FontFilters>>) -> Option<String> {
    filters.borrow().similar.clone()
}

fn painted(fixture: &Fixture, wanted: &str) -> bool {
    fixture.texts().iter().any(|shown| shown.text == wanted)
}

/// Whether the node named `label` shows as disabled to assistive technology.
fn disabled(fixture: &Fixture, label: &str) -> bool {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} toggle is listed"));
    fixture.tree().is_disabled_key(target.node)
}

/// The reference of a Similar toggle turned on with the lead on `Hack`: the row the list rests on, not the field's
/// family.
#[trial]
fn the_similar_toggle_takes_the_row_the_lead_rests_on() {
    let (mut fixture, filters) = rig(FontFilters::default());
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert!(fixture.by_label("Hack").is_some(), "the list is open on its rows");
    let toggle = fixture.by_label("Show similar fonts").expect("the Similar toggle");
    fixture.click(&toggle).settle();
    assert_eq!(similar_of(&filters).as_deref(), Some("Hack"), "the row under the lead names the reference");
}

/// With no row hovered, the Similar toggle takes the field's family: today's reference, kept.
#[trial]
fn the_similar_toggle_falls_back_to_the_field_family() {
    let (mut fixture, filters) = rig(FontFilters::default());
    let toggle = fixture.by_label("Show similar fonts").expect("the Similar toggle");
    fixture.click(&toggle).settle();
    assert_eq!(similar_of(&filters).as_deref(), Some("Inter"), "the field's family names the reference");
}

/// The `Toolbar` layout names the reference above the rows: "Similar to <family>...".
#[trial]
fn the_similar_view_labels_the_reference_family() {
    let (fixture, _) = rig(FontFilters { similar: Some("Inter".to_owned()), ..Default::default() });
    assert!(painted(&fixture, "Similar to Inter..."), "the label names the reference family");
}

/// The reference the label names is the one the toggle took: the row under the lead.
#[trial]
fn the_label_names_the_row_the_toggle_took() {
    let (mut fixture, _) = rig(FontFilters::default());
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let toggle = fixture.by_label("Show similar fonts").expect("the Similar toggle");
    fixture.click(&toggle).settle();
    assert!(painted(&fixture, "Similar to Hack..."), "the label follows the reference");
}

/// The similar view lists families, not classes: the class column is collapsed while it is on.
#[trial]
fn the_class_column_collapses_while_the_similar_view_is_on() {
    let (fixture, _) = rig(FontFilters { similar: Some("Inter".to_owned()), ..Default::default() });
    assert!(!painted(&fixture, "All Classes"), "no class column in the similar view");
}

/// Variable and Favorites narrow a plain list, not a ranked one: their toggles are off-limits while the
/// similar view is on.
#[trial]
fn the_variable_and_favorites_toggles_are_disabled_while_the_similar_view_is_on() {
    let (fixture, _) = rig(FontFilters { similar: Some("Inter".to_owned()), ..Default::default() });
    assert!(disabled(&fixture, "Show Variable Fonts"), "the Variable toggle is disabled");
    assert!(disabled(&fixture, "Show favorite fonts"), "the Favorites toggle is disabled");
}

/// Turning the similar view off gives the class column and both toggles back, as the user had them: the view
/// collapses the column without writing the collapse.
#[trial]
fn turning_the_similar_view_off_restores_the_column_and_both_toggles() {
    let (mut fixture, filters) = rig(FontFilters::default());
    assert!(painted(&fixture, "All Classes"), "the class column shows at first");
    let toggle = fixture.by_label("Show similar fonts").expect("the Similar toggle");
    fixture.click(&toggle).settle();
    assert_eq!(similar_of(&filters).as_deref(), Some("Inter"), "the view is on");
    assert!(!painted(&fixture, "All Classes"), "the class column is collapsed while it is on");
    let toggle = fixture.by_label("Show similar fonts").expect("the Similar toggle");
    fixture.click(&toggle).settle();
    assert_eq!(similar_of(&filters), None, "the view is off");
    assert!(painted(&fixture, "All Classes"), "the class column is back");
    assert!(!disabled(&fixture, "Show Variable Fonts"), "the Variable toggle works again");
    assert!(!disabled(&fixture, "Show favorite fonts"), "the Favorites toggle works again");
}

/// In the similar view a family opens no styles: no disclosure on its row and no style rows under it, even for
/// a family the user had opened before; turning the view off brings both back.
#[trial]
fn the_similar_view_has_no_disclosure_and_no_style_rows() {
    let (mut fixture, _) = rig(FontFilters::default());
    let inter = fixture.by_label("Inter").expect("the Inter row");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Expand, &inter).settle();
    assert!(painted(&fixture, "SemiBold"), "the opened family lists its styles");
    let toggle = fixture.by_label("Show similar fonts").expect("the Similar toggle");
    fixture.click(&toggle).settle();
    assert!(!painted(&fixture, "SemiBold"), "the similar view lists no style rows");
    assert!(fixture.by_label("Expand Inter").is_none() && fixture.by_label("Collapse Inter").is_none(), "the family row has no disclosure");
    let toggle = fixture.by_label("Show similar fonts").expect("the Similar toggle");
    fixture.click(&toggle).settle();
    assert!(painted(&fixture, "SemiBold"), "the opened family lists its styles again");
    assert!(fixture.by_label("Collapse Inter").is_some(), "and its disclosure is back, still opened");
}

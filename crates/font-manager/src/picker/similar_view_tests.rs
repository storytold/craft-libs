//! The similar view in the `Toolbar` layout: the reference the Similar toggle takes, the label naming it, the
//! collapsed class column, the disabled Variable and Favorites toggles, and the rows without a disclosure.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_font_catalog::{Limits, Os, Source};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Event, Key, Modifiers};

use super::{Catalog, FilterLayout, FontFilters, FontPicker, FontPickerKind, FontPickerSettings};
use crate::FontEnv;

const INTER_REGULAR: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-SemiBold.ttf");
const SIMILAR_TOGGLE: &str = "Show similar fonts";

fn catalog_of(faces: &[&[u8]]) -> Arc<Catalog> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for bytes in faces {
        assert!(catalog.add_bytes(bytes.to_vec(), Source::Bundled, &Limits::default()).is_ok(), "a face loads");
    }
    catalog.rescan();
    catalog
}

/// A library picker on a field showing `family` over Inter (two styles) and Hack, with `filters` bound so the
/// filter bar and the class column show; the bound filters stay readable through the returned cell.
fn rig_on(family: &str, filters: FontFilters) -> (Fixture, Rc<RefCell<FontFilters>>) {
    let catalog = catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]);
    let held = Rc::new(RefCell::new(filters));
    let bound = Rc::clone(&held);
    let mut family = family.to_owned();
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

fn rig(filters: FontFilters) -> (Fixture, Rc<RefCell<FontFilters>>) {
    rig_on("Inter", filters)
}

/// The same picker in the `Chips` layout, with the similar filter already on.
fn rig_chips() -> Fixture {
    let catalog = catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]);
    let mut family = "Inter".to_owned();
    let mut filters = FontFilters { similar: Some("Inter".to_owned()), ..Default::default() };
    let mut fixture = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .filters(Bind::bound(&mut filters))
            .filter_layout(FilterLayout::Chips)
            .show(ui);
    });
    fixture.in_room(Room::Window).settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture
}

/// The same picker as the `Plain` box: no filter bar, with `filters` still bound by the host.
fn rig_plain(filters: FontFilters) -> (Fixture, Rc<RefCell<FontFilters>>) {
    let catalog = catalog_of(&[INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR]);
    let held = Rc::new(RefCell::new(filters));
    let bound = Rc::clone(&held);
    let mut family = "Inter".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let mut filters = bound.borrow_mut();
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).filters(Bind::bound(&mut filters)).kind(FontPickerKind::Plain).show(ui);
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

/// The Similar toggle, clicked when the filter bar lists it.
fn click_similar(fixture: &mut Fixture) {
    if let Some(toggle) = fixture.by_label(SIMILAR_TOGGLE) {
        fixture.click(&toggle).settle();
    }
}

/// Whether the node named `label` shows as disabled to assistive technology.
fn disabled(fixture: &Fixture, label: &str) -> bool {
    fixture.by_label(label).is_some_and(|target| fixture.tree().is_disabled_key(target.node))
}

/// The reference of a Similar toggle turned on with the lead on `Hack`: the row the list rests on, not the field's
/// family.
#[trial]
fn the_similar_toggle_takes_the_row_the_lead_rests_on() {
    let (mut fixture, filters) = rig(FontFilters::default());
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert!(fixture.by_label("Hack").is_some(), "the list is open on its rows");
    click_similar(&mut fixture);
    assert_eq!(similar_of(&filters).as_deref(), Some("Hack"), "the row under the lead names the reference");
}

/// With no row under the lead, the Similar toggle takes the field's family: today's reference, kept.
#[trial]
fn the_similar_toggle_falls_back_to_the_field_family() {
    let (mut fixture, filters) = rig(FontFilters::default());
    click_similar(&mut fixture);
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
    click_similar(&mut fixture);
    assert!(painted(&fixture, "Similar to Hack..."), "the label follows the reference");
}

/// The similar view takes a reference it can name: with an empty field and no row under the lead, the toggle
/// stays off and no label shows.
#[trial]
fn the_similar_toggle_stays_off_without_a_reference_family() {
    let (mut fixture, filters) = rig_on("", FontFilters::default());
    click_similar(&mut fixture);
    assert_eq!(similar_of(&filters), None, "an empty reference keeps the view off");
    assert!(!fixture.texts().iter().any(|shown| shown.text.starts_with("Similar to")), "no label names nobody");
}

/// The guard looks at what the reference says, not at how many bytes it is: a field of spaces names no family,
/// so the toggle there stays off.
#[trial]
fn a_blank_field_gives_the_similar_view_no_reference() {
    let (mut fixture, filters) = rig_on("   ", FontFilters::default());
    click_similar(&mut fixture);
    assert_eq!(similar_of(&filters), None, "a blank reference keeps the view off");
    assert!(!fixture.texts().iter().any(|shown| shown.text.starts_with("Similar to")), "no label names nobody");
}

/// A pointer that left the rows ended its own preview, so the toggle it presses has only the field's family to
/// take: the hovered row reaches the view through the lead, not through a pointer that has gone.
#[trial]
fn a_pointer_that_left_the_rows_falls_back_to_the_field_family() {
    let (mut fixture, filters) = rig(FontFilters::default());
    if let Some(hack) = fixture.by_label("Hack") {
        fixture.frame(vec![Event::PointerMoved(hack.center())]).settle();
    }
    click_similar(&mut fixture);
    assert_eq!(similar_of(&filters).as_deref(), Some("Inter"), "the field's family names the reference");
    assert!(painted(&fixture, "Similar to Inter..."), "and the label says the same");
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
    assert!(fixture.by_label("Show Variable Fonts").is_some() && fixture.by_label("Show favorite fonts").is_some(), "both toggles are listed");
    assert!(disabled(&fixture, "Show Variable Fonts"), "the Variable toggle is disabled");
    assert!(disabled(&fixture, "Show favorite fonts"), "the Favorites toggle is disabled");
}

/// Turning the similar view off gives the class column and both toggles back, as the user had them: the view
/// collapses the column without writing the collapse.
#[trial]
fn turning_the_similar_view_off_restores_the_column_and_both_toggles() {
    let (mut fixture, filters) = rig(FontFilters::default());
    assert!(painted(&fixture, "All Classes"), "the class column shows at first");
    click_similar(&mut fixture);
    assert_eq!(similar_of(&filters).as_deref(), Some("Inter"), "the view is on");
    assert!(!painted(&fixture, "All Classes"), "the class column is collapsed while it is on");
    click_similar(&mut fixture);
    assert_eq!(similar_of(&filters), None, "the view is off");
    assert!(painted(&fixture, "All Classes"), "the class column is back");
    assert!(!disabled(&fixture, "Show Variable Fonts"), "the Variable toggle works again");
    assert!(!disabled(&fixture, "Show favorite fonts"), "the Favorites toggle works again");
}

/// The collapse button belongs to the plain list: in the similar view it is off-limits, so a press there cannot
/// write the user's remembered collapse.
#[trial]
fn the_collapse_button_takes_nothing_while_the_similar_view_is_on() {
    let (mut fixture, filters) = rig(FontFilters::default());
    click_similar(&mut fixture);
    assert_eq!(similar_of(&filters).as_deref(), Some("Inter"), "the view is on");
    assert!(disabled(&fixture, "Collapse Class and Tag List"), "the collapse button is disabled");
    if let Some(collapse) = fixture.by_label("Collapse Class and Tag List") {
        fixture.click(&collapse).settle();
    }
    click_similar(&mut fixture);
    assert_eq!(similar_of(&filters), None, "the view is off");
    assert!(painted(&fixture, "All Classes"), "the press left the user's own collapse alone");
}

/// The similar view takes no keyboard expansion either: Right on a family row there opens nothing, so switching the
/// view off does not suddenly list styles the user never opened.
#[trial]
fn the_similar_view_opens_no_family_for_the_keys() {
    let (mut fixture, _) = rig(FontFilters::default());
    click_similar(&mut fixture);
    assert!(painted(&fixture, "Similar to Inter..."), "the view is on");
    fixture.key(Key::ArrowUp, Modifiers::NONE).key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(!painted(&fixture, "SemiBold"), "the keys open nothing in the similar view");
    click_similar(&mut fixture);
    assert!(!painted(&fixture, "SemiBold"), "and the view off lists no styles the keys never opened");
    assert!(fixture.by_label("Expand Inter").is_some(), "the family row is closed, as it was");
}

/// The label is part of the similar view: with the filter off, the filter row says nothing about similarity.
#[trial]
fn the_label_shows_only_while_the_similar_filter_is_on() {
    let (mut fixture, _) = rig(FontFilters::default());
    assert!(!fixture.texts().iter().any(|shown| shown.text.starts_with("Similar to")), "no label while the view is off");
    click_similar(&mut fixture);
    assert!(painted(&fixture, "Similar to Inter..."), "the label shows while the view is on");
}

/// In the similar view a family opens no styles: no disclosure on its row and no style rows under it, even for
/// a family the user had opened before; turning the view off brings both back.
#[trial]
fn the_similar_view_has_no_disclosure_and_no_style_rows() {
    let (mut fixture, _) = rig(FontFilters::default());
    if let Some(inter) = fixture.by_label("Inter") {
        fixture.access(AccessActionKind::Expand, &inter).settle();
    }
    assert!(painted(&fixture, "SemiBold"), "the opened family lists its styles");
    click_similar(&mut fixture);
    assert!(!painted(&fixture, "SemiBold"), "the similar view lists no style rows");
    assert!(fixture.by_label("Expand Inter").is_none() && fixture.by_label("Collapse Inter").is_none(), "the family row has no disclosure");
    click_similar(&mut fixture);
    assert!(painted(&fixture, "SemiBold"), "the opened family lists its styles again");
    assert!(fixture.by_label("Collapse Inter").is_some(), "and its disclosure is back, still opened");
}

/// The `Plain` box shows no filter bar, so the similar view's rules are not its business: a host-bound reference
/// ranks its list and leaves its tree as it was.
#[trial]
fn the_plain_box_keeps_its_disclosure_and_style_rows() {
    let (mut fixture, _) = rig_plain(FontFilters { similar: Some("Inter".to_owned()), ..Default::default() });
    assert!(fixture.by_label(SIMILAR_TOGGLE).is_none(), "the plain box lists no filter bar");
    if let Some(inter) = fixture.by_label("Inter") {
        fixture.access(AccessActionKind::Expand, &inter).settle();
    }
    assert!(painted(&fixture, "SemiBold"), "the plain box lists the styles of the opened family");
    assert!(fixture.by_label("Collapse Inter").is_some(), "and its row keeps its disclosure");
}

/// The rule is one rule: a reference the host bound blank reads as the view being off, so the header, the class
/// column and the tree all stay as they are with no similar filter at all.
#[trial]
fn a_host_bound_blank_reference_reads_as_the_view_off() {
    let (mut fixture, _) = rig(FontFilters { similar: Some(String::new()), ..Default::default() });
    assert!(!fixture.texts().iter().any(|shown| shown.text.starts_with("Similar to")), "no nameless header");
    assert!(painted(&fixture, "All Classes"), "the class column stays open");
    if let Some(inter) = fixture.by_label("Inter") {
        fixture.access(AccessActionKind::Expand, &inter).settle();
    }
    assert!(painted(&fixture, "SemiBold"), "the family still opens its styles");
}

/// The `Chips` layout names its reference on a chip and keeps its tree: the similar filter there opens families
/// as it always did.
#[trial]
fn the_chips_layout_keeps_its_disclosure_and_style_rows() {
    let mut fixture = rig_chips();
    if let Some(inter) = fixture.by_label("Inter") {
        fixture.access(AccessActionKind::Expand, &inter).settle();
    }
    assert!(painted(&fixture, "SemiBold"), "the chips view lists the styles of the opened family");
    assert!(fixture.by_label("Collapse Inter").is_some(), "and its row keeps its disclosure");
}

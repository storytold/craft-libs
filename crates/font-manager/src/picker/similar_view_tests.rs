//! PhotoCraft #17347: Show Similar Fonts in the `Toolbar` layout. The toggle compares with the highlighted row (the
//! one the pointer last hovered, else the current font), a line names that family, the class column collapses and the
//! Variable and Favorites toggles are disabled while the view is on, and the rows have no disclosure.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_font_catalog::{Limits, Os, Source};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Event, Key, Modifiers};

use super::{Catalog, FilterLayout, FontFilters, FontPicker, FontPickerSettings};
use crate::FontEnv;

const INTER_REGULAR: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-SemiBold.ttf");
const SIMILAR: &str = "Show similar fonts";
const VARIABLE: &str = "Show Variable Fonts";
const FAVORITES: &str = "Show favorite fonts";
const COLLAPSE: &str = "Collapse Class and Tag List";

/// An open library picker on Inter (two styles, so its row can open) with Hack beside it, the filters bound and
/// readable through the returned cell.
fn open(layout: FilterLayout) -> (Fixture, Rc<RefCell<FontFilters>>) {
    open_with(layout, FontFilters::default())
}

/// [`open`], with `filters` set before the list first opens.
fn open_with(layout: FilterLayout, filters: FontFilters) -> (Fixture, Rc<RefCell<FontFilters>>) {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for face in [INTER_REGULAR, INTER_SEMIBOLD, epaint_default_fonts::HACK_REGULAR] {
        assert!(catalog.add_bytes(face.to_vec(), Source::Bundled, &Limits::default()).is_ok(), "the face loads");
    }
    catalog.rescan();
    let held = Rc::new(RefCell::new(filters));
    let bound = Rc::clone(&held);
    let mut family = "Inter".to_owned();
    let mut settings = FontPickerSettings::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut filters = bound.borrow_mut();
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .filter_layout(layout)
            .show(ui);
    });
    fixture.in_room(Room::Window).settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle();
    (fixture, held)
}

fn reference(filters: &Rc<RefCell<FontFilters>>) -> Option<String> {
    filters.borrow().similar.clone()
}

fn painted(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|shown| shown.text == text)
}

fn names_a_reference(fixture: &Fixture) -> bool {
    fixture.texts().iter().any(|shown| shown.text.starts_with("Similar to "))
}

fn toggle_similar(fixture: &mut Fixture) {
    let toggle = fixture.by_label(SIMILAR);
    assert!(toggle.is_some(), "the filter bar shows the Similar toggle");
    if let Some(toggle) = toggle {
        fixture.click(&toggle).settle();
    }
}

fn disabled(fixture: &Fixture, label: &str) -> bool {
    let target = fixture.by_label(label);
    assert!(target.is_some(), "the filter bar shows {label}");
    target.is_some_and(|target| fixture.tree().is_disabled_key(target.node))
}

/// Whether the Inter row, which has two styles, offers to open them.
fn inter_opens(fixture: &Fixture) -> bool {
    let tree = fixture.tree();
    tree.keys().into_iter().any(|key| tree.name_of(key) == Some("Inter") && tree.expanded_of(key).is_some())
}

#[trial]
fn without_a_hovered_row_the_view_compares_with_the_current_font() {
    let (mut fixture, filters) = open(FilterLayout::Toolbar);
    assert!(!names_a_reference(&fixture), "no reference is named while the view is off");
    toggle_similar(&mut fixture);
    assert_eq!(reference(&filters).as_deref(), Some("Inter"));
    assert!(painted(&fixture, "Similar to Inter…"), "the line names the current font");
}

#[trial]
fn the_view_compares_with_the_row_the_pointer_hovered() {
    let (mut fixture, filters) = open(FilterLayout::Toolbar);
    let hack = fixture.by_label("Hack");
    assert!(hack.is_some(), "the list shows Hack");
    if let Some(hack) = hack {
        fixture.frame(vec![Event::PointerMoved(hack.center())]).settle();
    }
    // The pointer leaves the rows for the toggle: the row it hovered stays the reference.
    toggle_similar(&mut fixture);
    assert_eq!(reference(&filters).as_deref(), Some("Hack"));
    assert!(painted(&fixture, "Similar to Hack…"), "the line names the hovered row's family");
}

#[trial]
fn the_view_collapses_the_classes_and_disables_two_toggles_until_it_is_off() {
    let (mut fixture, _) = open(FilterLayout::Toolbar);
    assert!(painted(&fixture, "All Classes"), "the class column shows before the view");
    assert!(!disabled(&fixture, VARIABLE) && !disabled(&fixture, FAVORITES) && !disabled(&fixture, COLLAPSE));
    toggle_similar(&mut fixture);
    assert!(!painted(&fixture, "All Classes"), "the class column is collapsed in the view");
    assert!(disabled(&fixture, VARIABLE), "Variable is disabled in the view");
    assert!(disabled(&fixture, FAVORITES), "Favorites is disabled in the view");
    assert!(disabled(&fixture, COLLAPSE), "the collapse toggle takes no press in the view");
    toggle_similar(&mut fixture);
    assert!(!names_a_reference(&fixture), "the line goes with the view");
    assert!(painted(&fixture, "All Classes"), "the class column is back");
    assert!(!disabled(&fixture, VARIABLE) && !disabled(&fixture, FAVORITES) && !disabled(&fixture, COLLAPSE));
}

#[trial]
fn rows_have_no_disclosure_in_the_view() {
    let (mut fixture, _) = open(FilterLayout::Toolbar);
    assert!(inter_opens(&fixture), "a family with several styles can open outside the view");
    toggle_similar(&mut fixture);
    assert!(!inter_opens(&fixture), "no family opens in the view");
    toggle_similar(&mut fixture);
    assert!(inter_opens(&fixture), "the family can open again once the view is off");
}

#[trial]
fn the_chips_layout_keeps_its_own_similar_filter() {
    let (mut fixture, filters) = open(FilterLayout::Chips);
    filters.borrow_mut().similar = Some("Inter".to_owned());
    fixture.settle();
    assert!(painted(&fixture, "≈ Inter"), "the chip names the reference");
    assert!(!names_a_reference(&fixture), "the toolbar's line is not shown");
    assert!(inter_opens(&fixture), "its rows keep their disclosure");
}

#[trial]
fn the_reference_line_still_names_the_other_filters() {
    let (mut fixture, filters) = open(FilterLayout::Toolbar);
    filters.borrow_mut().favorites = true;
    fixture.settle();
    toggle_similar(&mut fixture);
    assert!(painted(&fixture, "Similar to Inter… Filtering Favorites"), "one line names the reference, then the other filters");
}

/// The width of the Hack row.
fn hack_width(fixture: &Fixture) -> f32 {
    let hack = fixture.by_label("Hack");
    assert!(hack.is_some(), "the list shows Hack");
    hack.map_or(0.0, |hack| hack.rect.width())
}

#[trial]
fn the_list_takes_the_class_column_room_however_the_view_began() {
    let (mut toggled, _) = open(FilterLayout::Toolbar);
    let outside = hack_width(&toggled);
    toggle_similar(&mut toggled);
    let after_toggle = hack_width(&toggled);
    assert!(after_toggle > outside, "the rows widen into the collapsed column's room");
    let (started, _) = open_with(FilterLayout::Toolbar, FontFilters { similar: Some("Inter".to_owned()), ..FontFilters::default() });
    let from_start = hack_width(&started);
    assert!((from_start - after_toggle).abs() < 0.5, "a list opened in the view is as wide as one switched into it: {from_start} vs {after_toggle}");
}

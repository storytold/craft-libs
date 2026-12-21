//! Shared picker preferences in actual hosted table cells. These reuse the sibling picker's Inter and Hack fixtures.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{ColumnKey, ColumnWidth, keyed};
use craft_font_manager::picker::{FontFilters, FontPicker, FontPickerSettings, FontPickerStore};
use craft_ui::contract::{Bind, ColumnSpec, SelectMode, Show as _, ShowCollection as _};
use craft_ui::list::ListRow;
use craft_ui::table::Table;
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Key, Modifiers};

use super::picker::catalog_of;

const INTER: &[u8] = include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf");
const FONT: ColumnKey = ColumnKey::new("font");

#[derive(Default)]
struct Store {
    settings: RefCell<FontPickerSettings>,
    filters: RefCell<FontFilters>,
}

impl FontPickerStore for Store {
    fn settings(&self) -> FontPickerSettings {
        self.settings.borrow().clone()
    }

    fn filters(&self) -> FontFilters {
        self.filters.borrow().clone()
    }

    fn set_settings(&self, settings: FontPickerSettings) {
        *self.settings.borrow_mut() = settings;
    }

    fn set_filters(&self, filters: FontFilters) {
        *self.filters.borrow_mut() = filters;
    }
}

#[trial]
fn returned_cell_pickers_share_stars_and_filters_after_escape() {
    let catalog = catalog_of(&[INTER, epaint_default_fonts::HACK_REGULAR]);
    let store = Rc::new(Store::default());
    let shown = Rc::clone(&store);
    let mut fx = Fixture::new(move |ui| {
        let keys = [0_u8, 1];
        let columns = vec![ColumnSpec::new(FONT, "Font", ColumnWidth::fill(1.0))];
        let store = shown.as_ref();
        Table::<u8>::new("Fonts", columns).select(SelectMode::None).show_items(ui, &keyed(&keys, |key| *key), &mut |key, icx| {
            let label = if *key == 0 { "First font" } else { "Second font" };
            let picker = FontPicker::new(label, Bind::given("Inter".to_owned()), &catalog)
                .settings(Bind::given(FontPickerSettings::default()))
                .filters(Bind::given(FontFilters::default()))
                .store(store);
            ListRow::new(label).cells(icx.cells()).cell_field(FONT, picker, |_| {})
        });
    });
    fx.in_room(Room::Window).settle();
    let first = fx.by_label("First font").expect("the first cell's picker");
    fx.click(&first).settle();
    let star = fx.by_label("Favorite Inter").expect("Inter's star");
    fx.click(&star).settle();
    assert!(store.settings().favorites.iter().any(|name| name == "Inter"), "the cell writes the shared star");
    fx.key(Key::Escape, Modifiers::NONE).settle();
    let second = fx.by_label("Second font").expect("the second cell's picker");
    fx.click(&second).settle();
    let favorites = fx.by_label("Show favorite fonts").expect("the shared favorites filter");
    fx.click(&favorites).settle();
    assert!(store.filters().favorites, "the second cell writes the shared filter");
    assert!(fx.by_label("Favorite Inter").is_some(), "the second cell sees the first cell's star");
    assert!(fx.by_label("Favorite Hack").is_none(), "the favorite filter hides the unstarred family");
    fx.key(Key::Escape, Modifiers::NONE).settle();
    let first = fx.by_label("First font").expect("the first cell's picker again");
    fx.click(&first).settle();
    assert!(fx.by_label("Favorite Inter").is_some(), "Escape kept the shared star");
    assert!(fx.by_label("Favorite Hack").is_none(), "the earlier cell also sees the later filter");
}

#[trial]
fn a_store_takes_precedence_for_closed_steps_and_recent_picks() {
    let catalog = catalog_of(&[INTER, epaint_default_fonts::HACK_REGULAR]);
    let store = Rc::new(Store::default());
    store.settings.borrow_mut().favorites.push("Inter".into());
    store.filters.borrow_mut().favorites = true;
    let fallback = Rc::new(Store::default());
    fallback.settings.borrow_mut().favorites.push("Inter".into());
    fallback.filters.borrow_mut().favorites = true;
    let family = Rc::new(RefCell::new("Inter".to_owned()));
    let (shown, old, picked) = (Rc::clone(&store), Rc::clone(&fallback), Rc::clone(&family));
    let mut fx = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut *picked.borrow_mut()), &catalog)
            .settings(Bind::bound(&mut *old.settings.borrow_mut()))
            .filters(Bind::bound(&mut *old.filters.borrow_mut()))
            .store(shown.as_ref())
            .show(ui);
    });
    fx.in_room(Room::Window).settle();
    // Another picker changed the shared favorites after this field had already been shown.
    store.settings.borrow_mut().favorites = vec!["Hack".into()];
    fx.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(family.borrow().as_str(), "Hack", "the closed field walks the current store's filtered list");
    assert!(store.settings().recent.iter().any(|name| name == "Hack"), "the pick records its recent family in the store");
    assert_eq!(store.settings().favorites, ["Hack"], "recording a recent keeps the current shared stars");
    assert_eq!(fallback.settings().favorites, ["Inter"]);
    assert!(fallback.settings().recent.is_empty(), "the supplied binding is not written when the store takes precedence");
}

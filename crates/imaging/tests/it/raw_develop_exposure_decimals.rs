//! RAW Develop's Exposure row: its number field always writes two decimals, with the decimal mark of the user's number
//! format. It is the one row of the column that asks for a count of decimals: the rows beside it keep their field's
//! own look.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::ui::raw_develop::RawDevelopPanel;
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, Target, trial};
use egui::vec2;

/// A host whose numbers read as the region `tag` writes them, so no trial depends on the machine's own region.
fn host(tag: &str) -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag(tag));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// The control column over the default settings, with numbers written as in `region`, and the settings it shows.
fn panel(region: &str) -> (Fixture, Rc<RefCell<RawDevelopSettings>>) {
    let settings = Rc::new(RefCell::new(RawDevelopSettings::default()));
    let held = Rc::clone(&settings);
    let mut fixture = Fixture::new(move |ui| {
        RawDevelopPanel::new(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    // High enough for the Light section and an opened Detail section under the closed ones.
    fixture.host(host(region)).room(vec2(420.0, 1200.0)).settle();
    (fixture, settings)
}

/// The part of `role` named `name`.
fn named(fixture: &Fixture, role: Role, name: &str) -> Target {
    let tree = fixture.tree();
    let found = fixture.by_role(role).into_iter().find(|part| tree.name_of(part.node) == Some(name));
    found.unwrap_or_else(|| panic!("no {role:?} named {name}"))
}

/// What the number field of the row named `name` shows, as the accessibility tree reads it.
fn field_text(fixture: &Fixture, name: &str) -> String {
    let text = fixture.tree().value_of(named(fixture, Role::SPIN_BUTTON, name).node).unwrap_or_default();
    assert!(!text.is_empty(), "the {name} field shows a value");
    text.to_owned()
}

#[trial]
fn the_exposure_field_always_shows_two_decimals_after_the_number_formats_decimal_mark() {
    for (region, mark) in [("en-US", '.'), ("de-DE", ',')] {
        let (mut fixture, settings) = panel(region);
        // The default, half a stop, minus one stop, and a value with more decimals than the field shows.
        for (exposure, decimals) in [(0.0, "00"), (0.5, "50"), (-1.0, "00"), (0.333, "33")] {
            settings.borrow_mut().exposure = exposure;
            fixture.settle();
            let text = field_text(&fixture, "Exposure");
            let shown = text.split_once(mark).map(|(_, decimals)| decimals);
            assert_eq!(shown, Some(decimals), "{region}: Exposure at {exposure} reads {text:?}");
        }
    }
}

#[trial]
fn a_whole_value_shows_no_decimals_in_the_rows_beside_exposure() {
    let (mut fixture, _) = panel("en-US");
    for name in ["Contrast", "Highlights", "Shadows", "Whites", "Blacks"] {
        let text = field_text(&fixture, name);
        assert!(!text.contains('.'), "{name} shows a whole number: {text:?}");
    }
    // Sharpening's Radius moves by tenths and was not measured. Until it is, its whole default reads without a zero
    // after it, as it did before Exposure got its decimals.
    let detail = named(&fixture, Role::BUTTON, "Detail");
    fixture.click(&detail).settle();
    let text = field_text(&fixture, "Radius");
    assert!(!text.contains('.'), "a whole Radius shows no decimals: {text:?}");
}

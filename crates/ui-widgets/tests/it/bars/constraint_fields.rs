//! `ConstraintFields`: the style pick, the typed sides, the swap, the greyed state and the Fixed Size units.

use craft_behavior::PixelSize;
use craft_behavior::geometry::Constraint;
use craft_host::{AppInfo, Host};
use craft_ui::bars::{Bar, BarKind, ConstraintFields};
use craft_ui::contract::{Bind, Entry, Role, ShowContainer as _};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const ROOM: Vec2 = Vec2::new(900.0, 80.0);
const DOCUMENT: PixelSize = PixelSize::new(1000, 500);

fn rig(start: Constraint, units: Option<UnitKind>, enabled: bool) -> (Fixture, Rc<Cell<Constraint>>) {
    let (fixture, state, _) = rig_with_picks(start, units, enabled);
    (fixture, state)
}

/// The last unit the cells reported as picked.
type Picked = Rc<Cell<Option<UnitKind>>>;

/// Like [`rig`], also keeping the last unit the cells reported as picked.
fn rig_with_picks(start: Constraint, units: Option<UnitKind>, enabled: bool) -> (Fixture, Rc<Cell<Constraint>>, Picked) {
    let state = Rc::new(Cell::new(start));
    let picked = Rc::new(Cell::new(None));
    let (seen, picks) = (state.clone(), picked.clone());
    let mut fixture = Fixture::new(move |ui| {
        let list = [
            Entry::new(UnitKind::Pixels, "Pixels"),
            Entry::new(UnitKind::Inches, "Inches"),
            Entry::new(UnitKind::Centimetres, "Centimetres"),
            Entry::new(UnitKind::Percent, "Percent"),
        ];
        let mut value = seen.get();
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let fields = ConstraintFields::new(Bind::bound(&mut value)).enabled(enabled);
            let fields = if let Some(unit) = units { fields.size_units(unit, &list, 100.0, DOCUMENT) } else { fields };
            if let Some(unit) = fields.show(ui).unit_picked {
                picks.set(Some(unit));
            }
        });
        seen.set(value);
    });
    fixture.room(ROOM).settle();
    (fixture, state, picked)
}

/// The Width field, then the Height field.
fn fields(fixture: &Fixture) -> (Target, Target) {
    let mut spins = fixture.by_role(Role::SPIN_BUTTON);
    assert_eq!(spins.len(), 2, "Width and Height are number fields");
    spins.sort_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x));
    let height = spins.pop().unwrap();
    (spins.pop().unwrap(), height)
}

fn type_into(fixture: &mut Fixture, field: &Target, text: &str) {
    fixture.click(field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
}

/// Typed text carries the unit it is meant in: the document's resolution (100 pixels per inch) and extent (1000 by 500
/// pixels) convert it whatever unit the field shows.
#[trial]
fn typed_lengths_convert_through_the_document_in_every_unit() {
    let typed = |unit: UnitKind, text: &str, width: bool| {
        let (mut fixture, state) = rig(Constraint::Size(640.0, 480.0), Some(unit), true);
        let (w, h) = fields(&fixture);
        type_into(&mut fixture, if width { &w } else { &h }, text);
        state.get()
    };
    assert_eq!(typed(UnitKind::Pixels, "2in", true), Constraint::Size(200.0, 480.0), "inches in a Pixels field");
    assert_eq!(typed(UnitKind::Inches, "250px", true), Constraint::Size(250.0, 480.0), "pixels in an Inches field");
    assert_eq!(typed(UnitKind::Inches, "50%", true), Constraint::Size(500.0, 480.0), "percent of the width");
    assert_eq!(typed(UnitKind::Pixels, "50%", false), Constraint::Size(640.0, 250.0), "percent of the height");
}

/// Fixed Ratio sides take up to 999.999 and keep 3 decimals: the value the field shows is the value the binding holds.
/// Typed under an English locale, so "." is the decimal symbol whatever the machine's settings.
#[trial]
fn typed_ratios_clamp_to_999_999_and_keep_three_decimals() {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &["en"]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("en"));
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build());
    let typed = |text: &str| {
        let (mut fixture, state) = rig(Constraint::Ratio(1.0, 1.0), None, true);
        fixture.host(host.clone()).settle();
        let (w, _) = fields(&fixture);
        type_into(&mut fixture, &w, text);
        match state.get() {
            Constraint::Ratio(w, _) => w,
            other => panic!("still Fixed Ratio, got {other:?}"),
        }
    };
    assert_eq!(typed("2000"), 999.999, "above the range clamps to its top");
    assert_eq!(typed("999.5"), 999.5, "a value inside the range is kept");
    assert_eq!(typed("1.23456"), 1.235, "more than 3 decimals round to 3");
    assert_eq!(typed("0"), 0.001, "the bottom of the range");
}

/// A unit named in the typed text becomes the size unit when the menu lists it; a bare number, the field's own unit
/// and a unit the menu lacks leave it.
#[trial]
fn a_typed_unit_the_menu_lists_is_reported_as_picked() {
    let picked = |unit: UnitKind, text: &str| {
        let (mut fixture, _, picked) = rig_with_picks(Constraint::Size(640.0, 480.0), Some(unit), true);
        let (w, _) = fields(&fixture);
        type_into(&mut fixture, &w, text);
        picked.get()
    };
    assert_eq!(picked(UnitKind::Pixels, "3in"), Some(UnitKind::Inches));
    assert_eq!(picked(UnitKind::Pixels, "50%"), Some(UnitKind::Percent));
    assert_eq!(picked(UnitKind::Inches, "250px"), Some(UnitKind::Pixels));
    assert_eq!(picked(UnitKind::Inches, "3"), None, "a bare number keeps the unit");
    assert_eq!(picked(UnitKind::Inches, "4in"), None, "the field's own unit is no pick");
    assert_eq!(picked(UnitKind::Pixels, "30mm"), None, "a unit the menu lacks is no pick");
}

/// With its own Height unit, a unit picked on Width changes Width alone: Height keeps showing and reading its unit,
/// and the pick is reported as Width's (photocraft#18145).
#[trial]
fn a_unit_picked_on_width_leaves_heights_own_unit() {
    let state = Rc::new(Cell::new(Constraint::Size(100.0, 64.0)));
    let units = Rc::new(Cell::new((UnitKind::Pixels, UnitKind::Pixels)));
    let picks = Rc::new(Cell::new((None, None)));
    let (seen, held, reported) = (state.clone(), units.clone(), picks.clone());
    let mut fixture = Fixture::new(move |ui| {
        let list = [Entry::new(UnitKind::Pixels, "Pixels"), Entry::new(UnitKind::Inches, "Inches"), Entry::new(UnitKind::Centimetres, "Centimetres")];
        let mut value = seen.get();
        let (width_unit, height_unit) = held.get();
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let shown =
                ConstraintFields::new(Bind::bound(&mut value)).size_units(width_unit, &list, 100.0, DOCUMENT).height_unit(height_unit).show(ui);
            if shown.unit_picked.is_some() {
                reported.set((shown.width_unit_picked, shown.height_unit_picked));
                held.set((shown.width_unit_picked.unwrap_or(width_unit), shown.height_unit_picked.unwrap_or(height_unit)));
            }
        });
        seen.set(value);
    });
    fixture.room(ROOM).settle();
    let (width, _) = fields(&fixture);
    fixture.frame(vec![pointer::moved(width.center()), pointer::secondary(width.center(), true)]);
    fixture.frame(vec![pointer::secondary(width.center(), false)]);
    fixture.settle();
    let inches = fixture.by_label("Inches").expect("a secondary click on Width opens the units menu");
    fixture.click(&inches).settle();
    assert_eq!(picks.get(), (Some(UnitKind::Inches), None), "the pick belongs to Width");
    assert_eq!(state.get(), Constraint::Size(100.0, 64.0), "a unit pick keeps the size in pixels");

    // Width now reads inches (100 pixels per inch), Height still pixels.
    let (width, height) = fields(&fixture);
    type_into(&mut fixture, &width, "2");
    type_into(&mut fixture, &height, "30");
    assert_eq!(state.get(), Constraint::Size(200.0, 30.0));
}

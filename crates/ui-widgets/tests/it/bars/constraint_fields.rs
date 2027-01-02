//! `ConstraintFields`: the style pick, the typed sides, the swap, the greyed state and the Fixed Size units.

use craft_behavior::PixelSize;
use craft_behavior::geometry::Constraint;
use craft_host::{AppInfo, Host};
use craft_ui::bars::{Bar, BarKind, ConstraintFields};
use craft_ui::contract::{Bind, Entry, Role, ShowContainer as _};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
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
    rig_full(start, units, enabled, 100.0, None)
}

/// Like [`rig`], at `dpi` and, when given, under the `locale`'s number format.
fn rig_at(start: Constraint, units: Option<UnitKind>, enabled: bool, dpi: f64, locale: Option<&str>) -> (Fixture, Rc<Cell<Constraint>>) {
    let (fixture, state, _) = rig_full(start, units, enabled, dpi, locale);
    (fixture, state)
}

fn rig_full(start: Constraint, units: Option<UnitKind>, enabled: bool, dpi: f64, locale: Option<&str>) -> (Fixture, Rc<Cell<Constraint>>, Picked) {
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
            let fields = if let Some(unit) = units { fields.size_units(unit, &list, dpi, DOCUMENT) } else { fields };
            if let Some(unit) = fields.show(ui).unit_picked {
                picks.set(Some(unit));
            }
        });
        seen.set(value);
    });
    if let Some(tag) = locale {
        let catalogs = if tag == "en" { Vec::new() } else { vec![(tag.to_owned(), String::new(), String::new())] };
        let (i18n, problems) = craft_i18n::I18n::from_owned(catalogs, &[tag]);
        assert!(problems.is_empty(), "{problems:?}");
        i18n.set_format(craft_i18n::Format::from_tag(tag));
        fixture.host(Arc::new(Host::builder(AppInfo { id: "constraint-test", name: "Constraint test", version: "0" }).i18n(Arc::new(i18n)).build()));
    }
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

#[trial]
fn unavailable_constraint_fields_hide_the_setting_and_restore_it_when_available() {
    let saved = Rc::new(Cell::new(Constraint::Size(640.0, 480.0)));
    let unavailable = Rc::new(Cell::new(true));
    let (state, hidden) = (saved.clone(), unavailable.clone());
    let mut fixture = Fixture::new(move |ui| {
        let units = [Entry::new(UnitKind::Pixels, "Pixels")];
        let mut constraint = state.get();
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let fields = ConstraintFields::new(Bind::bound(&mut constraint)).size_units(UnitKind::Pixels, &units, 100.0, DOCUMENT);
            let fields = if hidden.get() { fields.unavailable() } else { fields };
            let result = fields.show(ui);
            if hidden.get() {
                assert!(!result.changed && result.unit_picked.is_none());
            }
        });
        state.set(constraint);
    });
    fixture.room(ROOM).settle();
    let style = fixture.by_role(Role::COMBO_BOX)[0];
    assert_eq!(fixture.tree().value_of(style.node), Some("Normal"));
    assert!(fixture.tree().is_disabled_key(style.node));
    let (width, height) = fields(&fixture);
    for side in [width, height] {
        assert!(fixture.tree().is_disabled_key(side.node));
        assert_eq!(fixture.tree().value_of(side.node).unwrap_or_default(), "");
        assert_eq!(fixture.tree().numeric_of(side.node).and_then(|numeric| numeric.value), None);
    }
    let swap = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|button| fixture.tree().name_of(button.node) == Some("Swaps height and width"))
        .expect("the swap button");
    assert!(fixture.tree().is_disabled_key(swap.node));
    fixture.click(&style).settle();
    fixture.click(&swap).settle();
    type_into(&mut fixture, &width, "25");
    assert_eq!(saved.get(), Constraint::Size(640.0, 480.0));

    unavailable.set(false);
    fixture.settle();
    let style = fixture.by_role(Role::COMBO_BOX)[0];
    let (width, height) = fields(&fixture);
    assert_eq!(fixture.tree().value_of(style.node), Some("Fixed Size"));
    assert!(!fixture.tree().is_disabled_key(width.node));
    assert_eq!(fixture.tree().numeric_of(width.node).and_then(|numeric| numeric.value), Some(640.0));
    assert_eq!(fixture.tree().numeric_of(height.node).and_then(|numeric| numeric.value), Some(480.0));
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

/// Number and unit may be separate painted runs inside the same number field.
fn assert_size_field(fixture: &Fixture, field: &Target, number: &str, suffix: &str) {
    let texts: Vec<_> = fixture.texts().iter().filter(|text| field.rect.contains(text.rect.center())).collect();
    let value = texts.iter().find(|text| text.text == number).expect("the visible numeric value");
    let unit = texts.iter().find(|text| text.text == suffix).expect("the visible unit inside this field");
    assert!(value.rect.right() <= unit.rect.left(), "unit follows its value");
}

/// PhotoCraft #18147: the document reader keeps the unit's localized display suffix.
#[trial]
fn fixed_size_paints_pixels_percent_and_four_place_inches() {
    for (unit, number, suffix) in [(UnitKind::Pixels, "100", "px"), (UnitKind::Percent, "50", "%"), (UnitKind::Inches, "1.3889", "in")] {
        let size = if unit == UnitKind::Percent { Constraint::Size(500.0, 250.0) } else { Constraint::Size(100.0, 50.0) };
        let (fixture, _) = rig_at(size, Some(unit), true, 72.0, Some("en"));
        let (width, height) = fields(&fixture);
        assert_size_field(&fixture, &width, number, suffix);
        if unit == UnitKind::Pixels {
            assert_size_field(&fixture, &height, "50", "px");
        }
    }
}

#[trial]
fn fixed_size_inches_follow_the_local_decimal_separator() {
    let (fixture, _) = rig_at(Constraint::Size(100.0, 50.0), Some(UnitKind::Inches), true, 72.0, Some("de"));
    let (width, _) = fields(&fixture);
    assert_size_field(&fixture, &width, "1,3889", "in");
}

#[trial]
fn a_four_place_rounded_commit_keeps_the_exact_pixel_size() {
    for (locale, text) in [("en", "1.3889 in"), ("de", "1,3889 in")] {
        let original = Constraint::Size(100.0, 50.0);
        let (mut fixture, state) = rig_at(original, Some(UnitKind::Inches), true, 72.0, Some(locale));
        let (width, _) = fields(&fixture);
        type_into(&mut fixture, &width, text);
        assert_eq!(state.get(), original, "the display's rounding does not change stored pixels");
        type_into(&mut fixture, &width, if locale == "de" { "2,0000 in" } else { "2.0000 in" });
        assert_eq!(state.get(), Constraint::Size(144.0, 50.0), "a different localized value is parsed and committed");
    }
}

#[trial]
fn retyping_a_displayed_rounding_midpoint_preserves_exact_pixels() {
    for (locale, number, text) in [("en", "0.0312", "0.0312 in"), ("de", "0,0312", "0,0312 in")] {
        let original = Constraint::Size(2.25, 50.0); // At 72 DPI this is exactly 0.03125 inches.
        let (mut fixture, state) = rig_at(original, Some(UnitKind::Inches), true, 72.0, Some(locale));
        let (width, _) = fields(&fixture);
        assert_size_field(&fixture, &width, number, "in");
        type_into(&mut fixture, &width, text);
        assert_eq!(state.get(), original, "retyping the actual midpoint display keeps exact pixels");
        type_into(&mut fixture, &width, if locale == "de" { "2,0000 in" } else { "2.0000 in" });
        assert_eq!(state.get(), Constraint::Size(144.0, 50.0), "the midpoint no-op does not hide a rejected parser");
    }
}

#[trial]
fn ratio_fields_stay_unitless_even_when_host_units_are_inches() {
    let (fixture, _) = rig_at(Constraint::Ratio(2.0, 1.0), Some(UnitKind::Inches), true, 72.0, Some("en"));
    let (width, height) = fields(&fixture);
    for (field, value) in [(&width, "2"), (&height, "1")] {
        let texts: Vec<_> = fixture.texts().iter().filter(|text| field.rect.contains(text.rect.center())).map(|text| text.text.as_str()).collect();
        assert!(texts.contains(&value), "the ratio value is painted inside its own field");
        assert!(
            !texts.iter().any(|text| matches!(*text, "in" | "px" | "%") || text.ends_with(" in") || text.ends_with(" px") || text.ends_with('%')),
            "the ratio field has no separate or combined unit run: {texts:?}"
        );
    }
}

#[trial]
fn other_length_units_keep_their_previous_decimal_precision() {
    for (unit, number, suffix) in [(UnitKind::Centimetres, "3.53", "cm"), (UnitKind::Millimetres, "35.28", "mm")] {
        let (fixture, _) = rig_at(Constraint::Size(100.0, 50.0), Some(unit), true, 72.0, Some("en"));
        let (width, _) = fields(&fixture);
        assert_size_field(&fixture, &width, number, suffix);
    }
}

#[trial]
fn fixed_size_secondary_click_keeps_the_units_menu() {
    let (mut fixture, _) = rig_at(Constraint::Size(100.0, 50.0), Some(UnitKind::Pixels), true, 72.0, Some("en"));
    let (width, _) = fields(&fixture);
    let at = width.center();
    fixture.frame(vec![egui::Event::PointerMoved(at)]);
    for pressed in [true, false] {
        fixture.frame(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
    }
    fixture.idle(3);
    for label in ["Pixels", "Inches", "Centimetres"] {
        assert!(fixture.by_label(label).is_some(), "unit menu retains {label}");
    }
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

/// The names of the Style entries the open menu lists, of those in `asked`.
fn listed(fixture: &mut Fixture, asked: &[&'static str]) -> Vec<&'static str> {
    let style = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&style).settle();
    let mut found: Vec<(f32, &'static str)> = asked.iter().filter_map(|name| fixture.by_label(name).map(|row| (row.rect.min.y, *name))).collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, name)| name).collect()
}

fn swap_button(fixture: &Fixture) -> Option<Target> {
    fixture.by_role(Role::BUTTON).into_iter().find(|button| fixture.tree().name_of(button.node) == Some("Swaps height and width"))
}

/// Two cells that report in one frame both apply: two sides, a side and the swap button, and a side set in the frame in
/// which Escape ends the typing in the other. A style picked in the frame of a side begins with its own sides.
#[trial]
fn cells_that_report_in_one_frame_all_apply() {
    for kind in [Constraint::Ratio as fn(f64, f64) -> Constraint, Constraint::Size] {
        let start = kind(640.0, 480.0);
        let set = |value: f64, field: &Target| access_request_on(AccessActionKind::SetValue(value), field);

        let (mut fixture, state) = rig(start, None, true);
        let (width, height) = fields(&fixture);
        fixture.frame(vec![set(200.0, &width), set(300.0, &height)]).settle();
        assert_eq!(state.get(), kind(200.0, 300.0), "{start:?}: both sides");

        for (is_width, left) in [(true, kind(480.0, 200.0)), (false, kind(200.0, 640.0))] {
            let (mut fixture, state) = rig(start, None, true);
            let (width, height) = fields(&fixture);
            let side = set(200.0, if is_width { &width } else { &height });
            let swap = swap_button(&fixture).expect("the swap button");
            fixture.frame(vec![side, access_request_on(AccessActionKind::Click, &swap)]).settle();
            assert_eq!(state.get(), left, "{start:?}: a side and the swap, Width: {is_width}");
        }

        for (is_width, typed, left) in [(true, kind(9.0, 480.0), kind(640.0, 200.0)), (false, kind(640.0, 9.0), kind(200.0, 480.0))] {
            let (mut fixture, state) = rig(start, None, true);
            let (width, height) = fields(&fixture);
            let (open, other) = if is_width { (width, height) } else { (height, width) };
            fixture.click(&open).key(Key::A, Modifiers::COMMAND).type_text("9").settle();
            assert_eq!(state.get(), typed, "{start:?}: the typed side applies, Width: {is_width}");
            // Setting the other side moves the focus to it. The focus returns in the same frame, so Escape ends the typing.
            let back = access_request_on(AccessActionKind::Focus, &open);
            fixture.frame(vec![set(200.0, &other), back, key_press(Key::Escape, Modifiers::NONE)]).settle();
            assert_eq!(state.get(), left, "{start:?}: a side set while the other is canceled, Width: {is_width}");
        }

        let (mut fixture, state) = rig(start, None, true);
        let (width, _) = fields(&fixture);
        let style = fixture.by_role(Role::COMBO_BOX)[0];
        // The entry 0 of the styles is Normal.
        fixture.frame(vec![set(0.0, &style), set(200.0, &width)]).settle();
        assert_eq!(state.get(), Constraint::Free, "{start:?}: a side and a style");
    }
}

/// PhotoCraft #26609: a slice tool's bar names the ratio style "Fixed Aspect Ratio", has no swap button and shows
/// empty fields in Normal; the cells without the opt-ins keep "Fixed Ratio", the swap button and 1 and 1.
#[trial]
fn the_opt_ins_rename_the_ratio_style_drop_the_swap_and_blank_normal() {
    let rig_of = |start: Constraint, opted: bool| {
        let state = Rc::new(Cell::new(start));
        let seen = state.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut value = seen.get();
            Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                let fields = ConstraintFields::new(Bind::bound(&mut value));
                let fields = if opted { fields.aspect_ratio_label(true).swap(false).blank_normal(true) } else { fields };
                fields.show(ui);
            });
            seen.set(value);
        });
        fixture.room(ROOM).settle();
        (fixture, state)
    };
    let names = ["Normal", "Fixed Ratio", "Fixed Aspect Ratio", "Fixed Size"];

    let (mut plain, _) = rig_of(Constraint::Free, false);
    assert!(swap_button(&plain).is_some(), "the swap button stays by default");
    let (width, height) = fields(&plain);
    for side in [width, height] {
        assert!(plain.tree().is_disabled_key(side.node));
        assert_eq!(plain.tree().numeric_of(side.node).and_then(|numeric| numeric.value), Some(1.0), "Normal shows 1 by default");
    }
    assert_eq!(listed(&mut plain, &names), ["Normal", "Fixed Ratio", "Fixed Size"]);

    let (mut opted, state) = rig_of(Constraint::Free, true);
    assert!(swap_button(&opted).is_none(), "swap(false) leaves the button out");
    let (width, height) = fields(&opted);
    for side in [width, height] {
        assert!(opted.tree().is_disabled_key(side.node), "Normal greys the sides");
        assert_eq!(opted.tree().value_of(side.node).unwrap_or_default(), "", "Normal shows no text");
        assert_eq!(opted.tree().numeric_of(side.node).and_then(|numeric| numeric.value), None, "Normal holds no number");
    }
    assert_eq!(listed(&mut opted, &names), ["Normal", "Fixed Aspect Ratio", "Fixed Size"]);
    // The renamed entry still picks the ratio, and the sides then show and take their values.
    let ratio = opted.by_label("Fixed Aspect Ratio").expect("the open menu lists the ratio style");
    opted.click(&ratio).settle();
    assert_eq!(state.get(), Constraint::Ratio(ConstraintFields::RATIO_START.0, ConstraintFields::RATIO_START.1));
    let (width, height) = fields(&opted);
    assert!(!opted.tree().is_disabled_key(width.node) && !opted.tree().is_disabled_key(height.node));
    type_into(&mut opted, &width, "3");
    assert_eq!(state.get(), Constraint::Ratio(3.0, ConstraintFields::RATIO_START.1));
    let (width, height) = fields(&opted);
    assert_eq!(opted.tree().numeric_of(width.node).and_then(|numeric| numeric.value), Some(3.0));
    assert_eq!(opted.tree().numeric_of(height.node).and_then(|numeric| numeric.value), Some(ConstraintFields::RATIO_START.1));
}

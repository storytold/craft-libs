//! The accessibility emitter: the label scope and merge rule, announcements, modal inertness, viewports.

pub(crate) mod rating_value;
pub(crate) mod scroll_into_view;
pub(crate) mod step_ends;

use craft_behavior::Mixed;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Props as _, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::form::{Field, Help, SliderField, SliderFieldLayout};
use craft_ui::menu::{Menu, MenuRow, menu_rows};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::TextField;

/// A field's help line describes its control, as the label scope's help line does: a screen reader reads the hint
/// that sighted users see under the control.
#[trial]
fn a_field_help_line_describes_its_control() {
    const HINT: &str = "Up to 256 KiB";
    let mut fixture = Fixture::new(|ui| {
        let mut text = String::new();
        Field::new("Limit").help(Help::Text(HINT.into())).show(ui, |ui, _| TextField::new("Limit", Bind::bound(&mut text)).show(ui));
    });
    fixture.settle();
    let field = fixture.by_label("Limit").expect("the field's control");
    assert_eq!(fixture.tree().description_of(field.node), Some(HINT));
}

/// A keyed entry's menu row is keyed under the key of the menu that shows it, `file.<entry key>`, and a row of a
/// submenu, which has no key of its own, under its menu's key too. An entry with no key reports none.
#[trial]
fn a_keyed_entry_names_its_node_under_the_components_key() {
    let rows = vec![
        MenuRow::Entry(Entry::new(10_u8, "Save").key("save")),
        MenuRow::Entry(Entry::new(11_u8, "Revert")),
        MenuRow::Submenu("Export".into(), vec![MenuRow::Entry(Entry::new(20_u8, "PDF").key("pdf"))]),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("File").automation_key("file").opened_by(&opener, Trigger::Click).show(ui, |ui, _| menu_rows(ui, &rows));
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let save = fixture.tree().find_key("file.save");
    assert_eq!(save.len(), 1, "the keyed menu row is keyed under the menu's key");
    assert_eq!(fixture.tree().name_of(save[0]), Some("Save"));
    let revert = fixture.by_label("Revert").expect("the menu is open");
    assert_eq!(fixture.tree().key_of(revert.node), None, "a row with no entry key reports none");

    let export = fixture.by_label("Export").expect("the submenu row").center();
    fixture.frame(vec![pointer::moved(export)]).settle();
    let pdf = fixture.tree().find_key("file.pdf");
    assert_eq!(pdf.len(), 1, "a submenu's row is keyed under the menu it opens from");
    assert_eq!(fixture.tree().name_of(pdf[0]), Some("PDF"));
}

/// A popup may key its entries under its opener without duplicating the opener's key.
#[trial]
fn menu_rows_use_the_opener_key_without_keying_the_menu() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Sort").automation_key("sort").show(ui);
        let entries = [Entry::new(1_u8, "Name").key("name")];
        Menu::new("Sort menu").rows_key(Some("sort".into())).opened_by(&opener, Trigger::Click).pick(ui, &entries);
    });
    fixture.settle();
    let opener = fixture.by_label("Sort").expect("the opener");
    fixture.click(&opener).settle();
    assert_eq!(fixture.tree().find_key("sort").len(), 1);
    assert_eq!(fixture.tree().find_key("sort.name").len(), 1);
}

#[trial]
fn a_slider_field_reports_its_unit_only_for_a_number() {
    const UNIT: &str = "turns";
    for (value, enabled, has_unit) in [(Mixed::Same(20.0), true, true), (Mixed::Same(20.0), false, false), (Mixed::Mixed, true, false)] {
        let mut fixture = Fixture::new(move |ui| {
            SliderField::new("Size", Bind::given(value), 0.0..=100.0)
                .layout(SliderFieldLayout::Stacked)
                .unit(UNIT)
                .unit_beside(UNIT)
                .blank_when_disabled()
                .enabled(enabled)
                .show(ui);
        });
        fixture.settle();
        let tree = fixture.tree();
        let field = tree.keys().into_iter().find(|&key| tree.role_of(key) == Some(Role::SPIN_BUTTON)).expect("the number field");
        assert_eq!(tree.value_of(field).is_some_and(|text| text.contains(UNIT)), has_unit, "reported unit for {value:?}, enabled={enabled}");
        assert_eq!(fixture.texts().iter().any(|run| run.text == UNIT), has_unit, "visible unit for {value:?}, enabled={enabled}");
    }
}

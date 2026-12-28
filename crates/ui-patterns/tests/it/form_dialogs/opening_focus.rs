//! The row a parameter dialog opens on (`Param::opening_focus`): it takes the focus the first field would, with its
//! number selected, and leaves it to the first field while it is hidden or disabled; the rows nested under its options
//! are not part of it (storytold/photocraft#25771).

use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind};
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::SliderScale;
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

/// A dialog of `params` over fresh values, opened and settled.
fn open(params: Vec<Param>) -> (Rc<RefCell<DialogFields>>, Fixture) {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ParamDialog::new("match", "Match", params.clone()).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.settle();
    (values, fixture)
}

fn slider(key: &str, label: &'static str) -> Param {
    Param::new(key, label, ParamKind::range(0.0, 200.0, 100.0, SliderScale::Linear))
}

/// Whether the control named `label` holds the focus.
fn focused(fixture: &Fixture, label: &str) -> bool {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} control"));
    fixture.tree().focused_key() == target.node
}

/// A dialog opens on the row that asks for it, not on its first number field, and the row's number is selected: typing
/// right away replaces that row's value and leaves the first row's.
#[trial]
fn a_dialog_opens_on_the_row_that_takes_the_opening_focus_with_its_number_selected() {
    let (values, mut fixture) = open(vec![slider("luminance", "Luminance"), slider("fade", "Fade").opening_focus(), slider("last", "Last")]);
    fixture.type_text("40").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("fade"), Some(40.0), "typing replaced the whole number of the row the dialog opened on");
    assert_ne!(values.borrow().number("luminance"), Some(40.0), "the first field was not typed into");
}

/// A row with no field takes the opening focus on its control, before the fields above and below it.
#[trial]
fn a_check_row_that_takes_the_opening_focus_is_focused_before_the_fields() {
    let (_, fixture) = open(vec![slider("luminance", "Luminance"), Param::new("neutralize", "Neutralize", ParamKind::bool(false)).opening_focus()]);
    assert!(focused(&fixture, "Neutralize"), "the check box holds the focus as the dialog opens");
}

/// A hidden row takes no focus: the dialog opens on its first field, as it does with no such row.
#[trial]
fn a_hidden_opening_row_leaves_the_focus_to_the_first_field() {
    let (values, mut fixture) = open(vec![
        slider("luminance", "Luminance"),
        Param::new("advanced", "Advanced", ParamKind::bool(false)),
        slider("fade", "Fade").visible_when("advanced", true).opening_focus(),
    ]);
    fixture.type_text("40").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("luminance"), Some(40.0), "the first field took the typing");
}

/// A radio row of two options with a number row under its first.
fn radio_over_amount(radio: impl FnOnce(Param) -> Param) -> Vec<Param> {
    let options = vec![("percent".to_owned(), "Percent".into()), ("fit".to_owned(), "Fit".into())];
    vec![
        slider("luminance", "Luminance"),
        radio(Param::new("mode", "Mode", ParamKind::radio(options, Some("percent".to_owned())))),
        slider("amount", "Amount").under_option("percent"),
    ]
}

/// A radio row that takes the opening focus takes it on its own option: the number row nested under that option is
/// another row, and a field there does not take the focus from the radio.
#[trial]
fn a_radio_row_takes_the_opening_focus_itself_not_the_row_nested_under_its_option() {
    let (values, mut fixture) = open(radio_over_amount(Param::opening_focus));
    assert!(focused(&fixture, "Percent"), "the radio row's chosen option holds the focus as the dialog opens");
    fixture.type_text("40").key(Key::Tab, Modifiers::NONE).settle();
    assert_ne!(values.borrow().number("amount"), Some(40.0), "the nested number row was not typed into");
}

/// A disabled row takes no opening focus, even where one of its controls is still a stop (an option that tells why
/// it is disabled): the dialog opens on its first field.
#[trial]
fn a_disabled_opening_row_leaves_the_focus_to_the_first_field() {
    let mut params = radio_over_amount(|radio| radio.enabled_when("unlocked", true).disabled_option("fit", "Fit needs a selection").opening_focus());
    params.push(Param::new("unlocked", "Unlocked", ParamKind::bool(false)));
    let (values, mut fixture) = open(params);
    fixture.type_text("40").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("luminance"), Some(40.0), "the first field took the typing");
}

/// A row in a disabled region takes no opening focus either: its own conditions leave it enabled, the region disables
/// it, and its option that tells why it is disabled is still a stop. The dialog opens on its first enabled field.
#[trial]
fn an_opening_row_in_a_disabled_region_leaves_the_focus_to_the_first_field() {
    use craft_ui::patterns::form_dialogs::{FormDialog, ParamRows};
    let options = vec![("percent".to_owned(), "Percent".into()), ("fit".to_owned(), "Fit".into())];
    let radio = Param::new("mode", "Mode", ParamKind::radio(options, Some("percent".to_owned())));
    let rows = [radio.disabled_option("fit", "Fit needs a selection").opening_focus()];
    let name = Rc::new(RefCell::new(String::new()));
    let (shown, values) = (name.clone(), RefCell::new(DialogFields::new()));
    let mut fixture = Fixture::new(move |ui| {
        let _ = FormDialog::new("Match", Bind::bound(&mut *shown.borrow_mut())).show(ui, |ui, _, name| {
            craft_ui::layout_components::Stack::new().enabled(false).show(ui, |ui, _| {
                let _ = ParamRows::new("Options", &rows, Bind::bound(&mut *values.borrow_mut())).show(ui);
            });
            let _ = craft_ui::text::TextField::new("Name", Bind::bound(name)).show(ui);
            true
        });
    });
    fixture.settle();
    fixture.type_text("abc").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(&*name.borrow(), "abc", "the enabled field took the typing");
}

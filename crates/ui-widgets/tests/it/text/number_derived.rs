//! A derived number (an automatic leading) shows in parentheses until it is edited, and an edit starts from the plain number.

use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, NumberPick};
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// The value the automatic setting works out.
const COMPUTED: f64 = 87.6;

/// A derived field is read out in parentheses with its unit; focusing it shows the plain number to edit, and a
/// committed number is the field's value.
#[trial]
fn a_derived_number_shows_in_parentheses_and_edits_from_the_plain_number() {
    let value = Rc::new(Cell::new(Some(COMPUTED)));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (shown, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        let out = NumberField::new("Leading", Bind::bound(&mut current)).id_salt("leading").unit_kind(UnitKind::Points).derived(true).show(ui);
        seen.set(out.response.id);
        shown.set(current);
    });
    fixture.settle();
    assert_eq!(fixture.tree().value(id.get()), Some("(87.6 pt)"), "an idle derived field reads out its value in parentheses");
    assert_eq!(fixture.tree().numeric(id.get()).and_then(|numeric| numeric.value), Some(COMPUTED), "its numeric value is the plain number");

    let field = fixture.by_label("Leading").expect("the Leading number field");
    fixture.click(&field).settle();
    assert_eq!(fixture.tree().value(id.get()), Some("87.6"), "an edit starts from the plain number");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(12.0), "the committed number is the field's value");
    assert_eq!(fixture.tree().numeric(id.get()).and_then(|numeric| numeric.value), Some(12.0), "the field reports the committed number");
}

/// A derived reading that is wider than the field's text area with its padding, "(12.5 pt)" in a one-cell field, takes
/// room from the padding and shows whole inside the field, and the field is as wide as the same field showing the plain
/// number with its unit. Guards against sizing the text area by the plain number, which cut the closing parenthesis.
#[trial]
fn a_derived_number_shows_whole_inside_its_field() {
    let boxes = Rc::new(Cell::new([egui::Rect::NOTHING; 2]));
    let seen = boxes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut derived = Some(12.5);
        let mut plain = Some(12.5);
        let at = NumberField::new("Leading", Bind::bound(&mut derived)).unit_kind(UnitKind::Points).derived(true).show(ui).response.rect;
        let beside = NumberField::new("Size", Bind::bound(&mut plain)).unit_kind(UnitKind::Points).show(ui).response.rect;
        seen.set([at, beside]);
    });
    fixture.settle();
    fixture.idle(3);
    let [field, plain] = boxes.get();
    let text = fixture.texts().iter().find(|text| text.text == "(12.5 pt)").expect("the derived reading is painted").clone();
    assert!(field.contains_rect(text.rect), "the reading {:?} lies inside the field {field:?}", text.rect);
    assert!(text.clip.contains_rect(text.rect), "the reading {:?} is not cut by its clip {:?}", text.rect, text.clip);
    assert_eq!(field.width(), plain.width(), "the derived field is as wide as the same field with the plain number");
}

/// A blank value is no number to derive: the field shows it as it would without `derived`, never as empty
/// parentheses, and an edit from the blank still starts from nothing.
#[trial]
fn a_blank_derived_number_shows_no_parentheses() {
    let value = Rc::new(Cell::new(None::<f64>));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (shown, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        let out = NumberField::new("Leading", Bind::bound(&mut current)).id_salt("leading").unit_kind(UnitKind::Points).derived(true).show(ui);
        seen.set(out.response.id);
        shown.set(current);
    });
    fixture.settle();
    let text = fixture.tree().value(id.get()).unwrap_or_default().to_owned();
    assert!(!text.contains('('), "a blank value is not shown as a derived value: {text:?}");
    let field = fixture.by_label("Leading").expect("the Leading number field");
    fixture.click(&field).settle();
    fixture.type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(12.0), "a number typed over the blank is the field's value");
}

/// A derived field given a word reads that word in parentheses at rest, with no number and no unit, and that text is
/// its accessible value; focusing it still shows the plain number to edit, and a typed number is the field's value.
/// Guards the word against falling back to the parenthesised number ("(87.6 pt)").
#[trial]
fn a_derived_word_reads_in_parentheses_and_edits_from_the_plain_number() {
    let value = Rc::new(Cell::new(Some(COMPUTED)));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (shown, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        let out = NumberField::new("Leading", Bind::bound(&mut current))
            .id_salt("leading")
            .unit_kind(UnitKind::Points)
            .derived(true)
            .derived_word("Auto")
            .show(ui);
        seen.set(out.response.id);
        shown.set(current);
    });
    fixture.settle();
    assert_eq!(fixture.tree().value(id.get()), Some("(Auto)"), "an idle derived field reads out its word in parentheses");
    assert!(fixture.texts().iter().any(|text| text.text == "(Auto)"), "the word is painted in parentheses");
    assert!(
        !fixture.texts().iter().any(|text| text.text.contains("87") || text.text.contains("pt")),
        "neither the number nor the unit is painted at rest: {:?}",
        fixture.texts().iter().map(|text| text.text.clone()).collect::<Vec<_>>()
    );

    let field = fixture.by_label("Leading").expect("the Leading number field");
    fixture.click(&field).settle();
    assert_eq!(fixture.tree().value(id.get()), Some("87.6"), "an edit starts from the plain number");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(12.0), "the committed number is the field's value");
}

/// A derived field given a word reads it for a blank too (an automatic leading over several font sizes, in a plain
/// length field): "(Auto)", with no unit after it; an edit starts from the blank, and a number typed over it is the
/// field's value.
#[trial]
fn a_blank_derived_word_field_reads_the_word_in_parentheses() {
    let value = Rc::new(Cell::new(None::<f64>));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (shown, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        let out = NumberField::new("Leading", Bind::bound(&mut current))
            .id_salt("leading")
            .unit_kind(UnitKind::Points)
            .derived(true)
            .derived_word("Auto")
            .show(ui);
        seen.set(out.response.id);
        shown.set(current);
    });
    fixture.settle();
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(texts.iter().any(|text| text == "(Auto)"), "the field reads (Auto): {texts:?}");
    assert!(!texts.iter().any(|text| text == "pt"), "no unit follows the word: {texts:?}");
    assert_eq!(fixture.tree().value(id.get()), Some("(Auto)"), "a screen reader reads (Auto) too");

    let field = fixture.by_label("Leading").expect("the Leading number field");
    fixture.click(&field).settle();
    fixture.type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(12.0), "a number typed over (Auto) is the field's value");
}

/// The one name of the named leading field below, tied to its presets row.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Auto;

/// The presets row of [`Auto`].
const AUTO_ROW: u32 = 0;

impl craft_ui::text::NumberName for Auto {
    fn id(self) -> u32 {
        AUTO_ROW
    }

    fn from_id(id: u32) -> Option<Self> {
        (id == AUTO_ROW).then_some(Auto)
    }
}

/// A derived field given a word reads it for a name too (an automatic leading over several font sizes, held as the
/// Auto name): "(Auto)", with no unit after it; an edit starts from the plain name, and a number typed over it is the
/// field's value. Without the word a name reads plain, as before.
#[trial]
fn a_derived_word_reads_over_a_name() {
    use craft_ui::contract::Entry;
    use craft_ui::text::NamedOr;

    for word in [true, false] {
        let value = Rc::new(Cell::new(NamedOr::Named(Auto)));
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let (shown, seen) = (value.clone(), id.clone());
        let presets = vec![Entry::new(NumberPick::Choice(AUTO_ROW), "Auto"), Entry::new(NumberPick::Number(12.0), "12")];
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            let field = NumberField::named("Leading", Bind::bound(&mut current))
                .id_salt("leading")
                .unit_kind(UnitKind::Points)
                .presets(&presets)
                .derived(true);
            let field = if word { field.derived_word("Auto") } else { field };
            let out = field.show(ui);
            seen.set(out.response.id);
            shown.set(current);
        });
        fixture.settle();
        let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
        let reads = if word { "(Auto)" } else { "Auto" };
        assert!(texts.iter().any(|text| text == reads), "word {word}: the field reads {reads}: {texts:?}");
        if !word {
            continue;
        }
        assert!(!texts.iter().any(|text| text == "pt"), "no unit follows the word: {texts:?}");
        assert_eq!(fixture.tree().value(id.get()), Some("(Auto)"), "a screen reader reads (Auto) too");

        let field = fixture.by_label("Leading").expect("the Leading number field");
        fixture.click(&field).settle();
        assert_eq!(fixture.tree().value(id.get()), Some("Auto"), "an edit starts from the plain name");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("12").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), NamedOr::Number(12.0), "a number typed over (Auto) is the field's value");
    }
}

/// A content-sized field fitted to its value is measured for the word it shows at rest over a name: "(Auto)" takes a
/// wider field than the plain "Auto" of the same field without the word, and shows whole inside it.
#[trial]
fn a_content_sized_field_is_measured_for_its_derived_word() {
    use craft_ui::contract::{Entry, Sizing};
    use craft_ui::text::{NamedOr, NumberFit};

    let boxes = Rc::new(Cell::new([egui::Rect::NOTHING; 2]));
    let seen = boxes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let presets = vec![Entry::new(NumberPick::Choice(AUTO_ROW), "Auto")];
        let field = |ui: &mut egui::Ui, label: &str, word: bool| {
            let mut value = NamedOr::Named(Auto);
            let field = NumberField::named(label.to_owned(), Bind::bound(&mut value))
                .presets(&presets)
                .derived(true)
                .fit(NumberFit::Value)
                .sizing(Sizing::Content);
            let field = if word { field.derived_word("Auto") } else { field };
            field.show(ui).response.rect
        };
        let derived = field(ui, "Leading", true);
        let plain = field(ui, "Kerning", false);
        seen.set([derived, plain]);
    });
    fixture.settle();
    fixture.idle(3);
    let [derived, plain] = boxes.get();
    assert!(derived.width() > plain.width(), "the field with the word {derived:?} is wider than the plain one {plain:?}");
    let text = fixture.texts().iter().find(|text| text.text == "(Auto)").expect("the derived word is painted").clone();
    assert!(derived.contains_rect(text.rect), "the word {:?} lies inside the field {derived:?}", text.rect);
    assert!(text.clip.contains_rect(text.rect), "the word {:?} is not cut by its clip {:?}", text.rect, text.clip);
}

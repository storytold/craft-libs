//! The number field's looks an app sets at its root: the inline look (`NumberLook::Inline`), where the number and its
//! unit are one run of the text part, so editing reaches the unit's text as it reaches the number's; and the measured
//! precision (`NumberPrecision::Measured`).

use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::runtime::env::{InchSpelling, LengthUnits, UnitKind};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, NumberLook, NumberPrecision};
use egui::{Id, Key, Modifiers, Rect};
use std::cell::Cell;
use std::rc::Rc;

/// A length field in points under the inline look: the fixture, the bound value, and the field's id and rect.
struct Inline {
    fixture: Fixture,
    value: Rc<Cell<Option<f64>>>,
    field: Rc<Cell<(Id, Rect)>>,
}

impl Inline {
    fn new() -> Inline {
        let (value, field) = (Rc::new(Cell::new(Some(720.0))), Rc::new(Cell::new((Id::NULL, Rect::NOTHING))));
        let (v, f) = (value.clone(), field.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = v.get();
            let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0);
            let out = NumberField::length("Width", Bind::bound(&mut shown), lengths).id_salt("width").show(ui);
            v.set(shown);
            f.set((out.response.id, out.response.rect));
        });
        fixture.root_value(NumberLook::Inline);
        fixture.settle();
        Inline { fixture, value, field }
    }

    /// The field's text as the tree reads it, and the runs painted inside the field.
    fn shown(&self) -> (String, Vec<String>) {
        let (id, rect) = self.field.get();
        let text = self.fixture.tree().value(id).unwrap_or_default().to_owned();
        let runs = self.fixture.texts().iter().filter(|run| rect.contains_rect(run.rect)).map(|run| run.text.clone()).collect();
        (text, runs)
    }
}

/// At rest the field paints one run, the number with its unit, from the field's start; the unit is no run of its own.
#[trial]
fn an_inline_field_paints_its_number_and_unit_as_one_run_at_its_start() {
    let inline = Inline::new();
    let (text, runs) = inline.shown();
    let (_, rect) = inline.field.get();
    assert!(text.starts_with("720") && text.len() > "720".len(), "the field's text holds the number and its unit: {text:?}");
    assert_eq!(runs, std::slice::from_ref(&text), "the field paints its text as one run, no unit apart");
    let run = inline.fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or(Rect::NOTHING);
    assert!(run.center().x < rect.center().x, "the run starts at the field's start: {run:?} in {rect:?}");
}

/// Focus selects the whole run, unit included; typed text replaces it and commits, and the unit comes back with the
/// new number. A caret edit inside the run keeps the unit's text and commits the edited number.
#[trial]
fn an_inline_field_edits_its_whole_run_and_commits_the_number() {
    let mut inline = Inline::new();
    let (before, _) = inline.shown();
    let (id, rect) = inline.field.get();
    let fixture = &mut inline.fixture;
    fixture.click_at(rect.center());
    fixture.key(Key::A, Modifiers::COMMAND);
    let selection = fixture.tree().text_selection(id).map(|(anchor, focus)| anchor.1.abs_diff(focus.1));
    assert_eq!(selection, Some(before.chars().count()), "select all covers the number and its unit");
    fixture.type_text("36");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_eq!(inline.value.get(), Some(36.0), "the typed number commits");
    let (after, runs) = inline.shown();
    assert_eq!(after.strip_prefix("36"), before.strip_prefix("720"), "the unit follows the new number: {after:?}");
    assert_eq!(runs, std::slice::from_ref(&after), "the field shows the same one run");

    let fixture = &mut inline.fixture;
    fixture.key(Key::Home, Modifiers::NONE);
    fixture.key(Key::Delete, Modifiers::NONE);
    fixture.type_text("4");
    assert_eq!(fixture.tree().value(id).map(|text| text.strip_prefix("46") == after.strip_prefix("36")), Some(true));
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_eq!(inline.value.get(), Some(46.0), "the number edited inside the run commits without its unit");
}

/// Whether the latest frame painted a shape over the whole of `rect`: the field's box.
fn boxed(fixture: &Fixture, rect: Rect) -> bool {
    fixture.shape_bounds().iter().any(|shape| shape.expand(1.0).contains_rect(rect) && rect.expand(1.0).contains_rect(*shape))
}

/// The plain look paints the value at the field's end with no box at rest; focus, an edit, shows the box.
#[trial]
fn a_plain_field_shows_its_value_at_its_end_and_its_box_only_in_an_edit() {
    let field = Rc::new(Cell::new((Id::NULL, Rect::NOTHING)));
    let f = field.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Scale", Bind::bound(&mut Some(0.5))).range(0.0..=1.0).id_salt("scale").show(ui);
        f.set((out.response.id, out.response.rect));
    });
    fixture.root_value(NumberLook::Plain);
    fixture.settle();
    let (_, rect) = field.get();
    let run = fixture.texts().iter().find(|run| run.text.starts_with("0")).map(|run| run.rect).unwrap_or(Rect::NOTHING);
    assert!(rect.contains_rect(run) && run.center().x > rect.center().x, "the value ends at the field's end: {run:?} in {rect:?}");
    assert!(!boxed(&fixture, rect), "no box at rest");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(boxed(&fixture, field.get().1), "the focused field shows its box");
}

/// At the measured precision a percentage reads whole where the standard precision writes one decimal: the same
/// field shows fewer digits.
#[trial]
fn a_percent_at_the_measured_precision_reads_whole() {
    let number = |precision: Option<NumberPrecision>| {
        let mut fixture = Fixture::new(|ui| {
            NumberField::new("Opacity", Bind::bound(&mut Some(60.0f64))).unit_kind(UnitKind::Percent).range(0.0..=100.0).show(ui);
        });
        if let Some(precision) = precision {
            fixture.root_value(precision);
        }
        fixture.settle();
        fixture.texts().iter().map(|run| run.text.clone()).find(|text| text.starts_with("60")).unwrap_or_default()
    };
    let (standard, measured) = (number(None), number(Some(NumberPrecision::Measured)));
    assert!(standard.starts_with("60") && measured.starts_with("60"), "both show the value: {standard:?} {measured:?}");
    assert!(measured.len() < standard.len() && !measured.contains(['.', ',']), "the measured percent is whole: {measured:?}, standard {standard:?}");
}

/// At the measured precision a length shows more of its decimals than the standard precision, and none past the
/// value's own ("720", not "720.000").
#[trial]
fn a_length_at_the_measured_precision_shows_finer_decimals() {
    let number = |value: f64, precision: Option<NumberPrecision>| {
        let mut fixture = Fixture::new(move |ui| {
            let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0);
            NumberField::length("X", Bind::bound(&mut Some(value)), lengths).show(ui);
        });
        if let Some(precision) = precision {
            fixture.root_value(precision);
        }
        fixture.settle();
        let tree = fixture.tree();
        tree.keys()
            .into_iter()
            .find_map(|key| tree.value_of(key).filter(|text| text.starts_with(&value.trunc().to_string())).map(str::to_owned))
            .unwrap_or_default()
    };
    let (standard, measured) = (number(357.1138, None), number(357.1138, Some(NumberPrecision::Measured)));
    let digits = |text: &str| text.chars().filter(char::is_ascii_digit).count();
    assert!(digits(&measured) > digits(&standard), "the measured length shows more decimals: {measured:?}, standard {standard:?}");
    let whole = number(720.0, Some(NumberPrecision::Measured));
    assert!(!whole.is_empty() && whole == number(720.0, None), "a whole length shows no trailing zeros: {whole:?}");
}

/// At the stepped precision a field with a codec of its own writes each of the codec's decimals in full ("1.00"), as a
/// stepped field writes its step's; the standard precision trims them ("1").
#[trial]
fn a_codec_field_at_the_stepped_precision_writes_its_decimals_in_full() {
    let shown = |precision: Option<NumberPrecision>| {
        let mut fixture = Fixture::new(|ui| {
            let codec = craft_behavior::NumberCodec::new(craft_behavior::Reader::new(), 2);
            NumberField::new("Duration", Bind::bound(&mut Some(1.0f64))).codec(codec).id_salt("duration").show(ui);
        });
        if let Some(precision) = precision {
            fixture.root_value(precision);
        }
        fixture.settle();
        fixture.texts().iter().map(|run| run.text.clone()).find(|text| text.starts_with('1')).unwrap_or_default()
    };
    let (standard, stepped) = (shown(None), shown(Some(NumberPrecision::Stepped)));
    assert!(!standard.contains(['.', ',']), "the standard precision trims the codec's zeros: {standard:?}");
    assert!(stepped.len() > standard.len() && stepped.contains(['.', ',']), "the stepped precision writes them: {stepped:?}");
}

/// Alt with an arrow key takes a tenth of the step only where the field can show it. A field shows twelve decimals at
/// most, so a step in the twelfth moves whole at the stepped precision and in a field that shows twelve. One in the
/// eleventh moves by its tenth in that field, and whole at the stepped precision, which shows the step's eleven.
#[trial]
fn a_fine_step_past_the_twelfth_decimal_moves_by_the_whole_step() {
    let moved_in = |step: f64, most: Option<usize>| {
        let value = Rc::new(Cell::new(Some(0.0)));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = NumberField::new("Offset", Bind::bound(&mut now)).range(0.0..=1.0).step(step).commit_decimals(12);
            match most {
                Some(most) => field.max_decimals(most).show(ui),
                None => field.show(ui),
            };
            held.set(now);
        });
        fixture.root_value(NumberPrecision::Stepped);
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.key(Key::ArrowUp, Modifiers::ALT).settle();
        value.get().unwrap_or_default()
    };
    for most in [None, Some(12)] {
        let (twelfth, sixfold) = (moved_in(1e-12, most), moved_in(6e-12, most));
        assert!((twelfth - 1e-12).abs() < 1e-15, "{most:?}: a step in the twelfth decimal moves whole: {twelfth:e}");
        assert!((sixfold - 6e-12).abs() < 1e-15, "{most:?}: and so does one whose tenth would round up to a shown decimal: {sixfold:e}");
    }
    let (eleventh, stepped) = (moved_in(1e-11, Some(12)), moved_in(1e-11, None));
    assert!((eleventh - 1e-12).abs() < 1e-15, "a step in the eleventh moves by its tenth where twelve show: {eleventh:e}");
    assert!((stepped - 1e-11).abs() < 1e-15, "and whole where only the step's eleven show: {stepped:e}");
    let rounded = moved_in(1.26e-10, None);
    assert!((rounded - 1.3e-11).abs() < 1e-15, "a tenth of 1.26e-11 moves by the twelve decimals that show: {rounded:e}");
}

/// At the hundredths precision a point size shows the second decimal the standard precision rounds away, an inch
/// length drops the standard's third, and a percentage reads whole.
#[trial]
fn the_hundredths_precision_shows_two_decimals_and_whole_percents() {
    let shown = |value: f64, kind: UnitKind, precision: Option<NumberPrecision>| {
        let mut fixture = Fixture::new(move |ui| {
            if kind == UnitKind::Percent {
                NumberField::new("Opacity", Bind::bound(&mut Some(value))).unit_kind(kind).range(0.0..=100.0).show(ui);
            } else {
                NumberField::length("X", Bind::bound(&mut Some(value)), LengthUnits::new(kind, kind, 72.0)).show(ui);
            }
        });
        if let Some(precision) = precision {
            fixture.root_value(precision);
        }
        fixture.settle();
        let tree = fixture.tree();
        let decimals = tree
            .keys()
            .into_iter()
            .find_map(|key| tree.value_of(key).filter(|text| text.starts_with(&value.trunc().to_string())).map(str::to_owned))
            .unwrap_or_default();
        decimals.split(['.', ',']).nth(1).map_or(0, |after| after.chars().take_while(char::is_ascii_digit).count())
    };
    let hundredths = Some(NumberPrecision::Hundredths);
    assert!(shown(0.75, UnitKind::Points, hundredths) > shown(0.75, UnitKind::Points, None), "a point size keeps its hundredths");
    assert!(shown(2.7778, UnitKind::Inches, hundredths) < shown(2.7778, UnitKind::Inches, None), "an inch length drops its thousandths");
    assert!(shown(60.4, UnitKind::Percent, hundredths) < shown(60.4, UnitKind::Percent, None), "a percentage reads whole");
}

/// Under the inch mark a length in inches is written with the mark, not the abbreviation, and a typed abbreviation
/// still reads as inches.
#[trial]
fn inches_under_the_inch_mark_read_and_write_with_it() {
    let value = Rc::new(Cell::new(Some(144.0)));
    let v = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = v.get();
        let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
        NumberField::length("Height", Bind::bound(&mut shown), lengths).show(ui);
        v.set(shown);
    });
    fixture.root_value(NumberLook::Inline);
    fixture.root_value(InchSpelling::Mark);
    fixture.settle();
    let text = |fixture: &Fixture| {
        let tree = fixture.tree();
        tree.keys().into_iter().find_map(|key| tree.value_of(key).filter(|text| text.starts_with('2') || text.starts_with('3')).map(str::to_owned))
    };
    let shown = text(&fixture).unwrap_or_default();
    assert!(shown.contains('″') && !shown.contains("in"), "inches show the mark: {shown:?}");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("3 in");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value.get(), Some(216.0), "a typed abbreviation reads as inches");
}

/// A field written in metres under the inline look reads "30mm" as millimetres: its unit's text ends the typed unit
/// but is not the whole of it.
#[trial]
fn an_inline_metres_field_reads_a_typed_millimetre_length_whole() {
    let value = Rc::new(Cell::new(Some(72.0)));
    let v = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = v.get();
        let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Metres, 72.0);
        NumberField::length("Width", Bind::bound(&mut shown), lengths).show(ui);
        v.set(shown);
    });
    fixture.root_value(NumberLook::Inline);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("30mm");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    let points = value.get().unwrap_or_default();
    let millimetres = 30.0 / 25.4 * 72.0;
    assert!((points - millimetres).abs() < 0.5, "30 mm, not 30 m: {points} pt");
}

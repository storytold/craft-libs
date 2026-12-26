//! Text AccessKit and the field's visible states: value, `SetValue`, selection, INVALID, selectable text.

use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::TextField;
use std::cell::Cell;
use std::rc::Rc;

/// A masked field's node carries no value, where the same field unmasked carries its text.
#[trial]
fn a_masked_field_exposes_no_value() {
    let (open, masked) = (Rc::new(Cell::new(egui::Id::NULL)), Rc::new(Cell::new(egui::Id::NULL)));
    let (plain, hidden) = (open.clone(), masked.clone());
    let mut fixture = Fixture::new(move |ui| {
        plain.set(TextField::new("Name", Bind::given("secret".to_owned())).id_salt("name").show(ui).response.id);
        hidden.set(TextField::new("Password", Bind::given("secret".to_owned())).id_salt("password").masked().show(ui).response.id);
    });
    fixture.settle();
    assert_eq!(fixture.tree().value(open.get()), Some("secret"));
    assert_eq!(fixture.tree().value(masked.get()), None, "a masked node has no value to read out");
}

/// A number field in a side-labelled field that keeps its own name is named by it and described by the caption; without
/// `keeps_name` the caption names it.
#[trial]
fn a_number_field_that_keeps_its_name_is_described_by_its_caption() {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::form::Field;
    use craft_ui::testing::access::{NodeKey, name};
    use craft_ui::text::NumberField;

    for keeps in [true, false] {
        let field = Rc::new(Cell::new(egui::Id::NULL));
        let seen = field.clone();
        let mut fixture = Fixture::new(move |ui| {
            Field::new("X").show(ui, |ui, _| {
                let mut value = Some(12.0);
                let out = NumberField::new("Clone Source X Offset", Bind::bound(&mut value)).id_salt("x").keeps_name(keeps).show(ui);
                seen.set(out.response.id);
            });
        });
        fixture.settle();
        let tree = fixture.tree();
        let node = NodeKey::of(field.get());
        let described: Vec<Option<&str>> = tree.described_by(field.get()).into_iter().map(|key| tree.name_of(key)).collect();
        if keeps {
            assert_eq!(name(tree, node), Some("Clone Source X Offset"), "the field keeps its own name");
            assert!(described.contains(&Some("X")), "the caption describes the field: {described:?}");
        } else {
            assert_eq!(name(tree, node), Some("X"), "the caption names the field");
        }
    }
}

/// A number field whose value is not a number shows the dash and its node carries no numeric value, only the range;
/// with a number it carries that number.
#[trial]
fn a_number_field_with_no_number_has_no_numeric_value() {
    use craft_ui::text::NumberField;

    for (value, read) in [(f64::NAN, None), (12.0, Some(12.0))] {
        let field = Rc::new(Cell::new(egui::Id::NULL));
        let seen = field.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = Some(value);
            seen.set(NumberField::new("Offset", Bind::bound(&mut shown)).id_salt("offset").show(ui).response.id);
        });
        fixture.settle();
        let numeric = fixture.tree().numeric(field.get()).expect("the field's node is numeric");
        assert_eq!(numeric.value, read, "the numeric value of a field holding {value}");
    }
}

/// An idle readout paints its own text, including any units supplied through the formatter.
#[trial]
fn a_readout_reports_its_formatted_value_alongside_the_number() {
    use craft_ui::text::{NumberFace, NumberField};

    let field = Rc::new(Cell::new(egui::Id::NULL));
    let seen = field.clone();
    let offset = 15.8;
    let reading = |value: f64| format!("{value:+.1} ms");
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Offset", Bind::given(Some(offset))).face(NumberFace::Readout).format(reading).show(ui);
        seen.set(out.response.id);
    });
    fixture.settle();
    let numeric = fixture.tree().numeric(field.get()).expect("the offset is adjustable");
    assert_eq!(numeric.value, Some(offset));
    assert_eq!(numeric.text, Some(reading(offset)));
}

/// Display clamping bounds finite values without turning a blank non-finite value into a range endpoint.
#[trial]
fn display_clamping_keeps_nonfinite_values_blank_and_bounds_finite_values() {
    use craft_ui::text::NumberField;

    for value in [12.0, 1000.0, -1000.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut unclamped_text = None;
        for clamp in [false, true] {
            let field = Rc::new(Cell::new(egui::Id::NULL));
            let seen = field.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut shown = Some(value);
                seen.set(
                    NumberField::new("Bounded", Bind::bound(&mut shown))
                        .id_salt("bounded")
                        .range(1.0..=500.0)
                        .clamp_display(clamp)
                        .show(ui)
                        .response
                        .id,
                );
            });
            fixture.settle();
            let tree = fixture.tree();
            let numeric = tree.numeric(field.get()).expect("the field's node is numeric");
            let expected = value.is_finite().then(|| if clamp { value.clamp(1.0, 500.0) } else { value });
            assert_eq!(numeric.value, expected, "value {value}, display clamp {clamp}");
            let text = tree.value(field.get()).map(str::to_owned);
            if !clamp {
                unclamped_text = Some(text);
            } else if !value.is_finite() {
                assert_eq!(Some(text), unclamped_text, "non-finite values keep the unclamped blank display");
            }
        }
    }
}

/// A number field's value reads its number, then the unit it draws after it ("160 pt"), as the field shows them; a
/// value that is not a number shows the dash alone, draws no unit and reads its text alone. Guards against the text
/// part's value, which is the editable text, leaving out the unit.
#[trial]
fn a_number_field_reads_its_unit_after_its_number() {
    use craft_ui::runtime::env::UnitKind;
    use craft_ui::text::NumberField;

    for value in [160.0, f64::NAN] {
        let field = Rc::new(Cell::new((egui::Id::NULL, egui::Rect::NOTHING)));
        let seen = field.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = Some(value);
            let out = NumberField::new("Radius", Bind::bound(&mut shown)).unit_kind(UnitKind::Points).id_salt("radius").show(ui);
            seen.set((out.response.id, out.response.rect));
        });
        fixture.settle();
        let (id, rect) = field.get();
        let tree = fixture.tree();
        let read = tree.value(id).unwrap_or_default();
        if value.is_finite() {
            let mut painted: Vec<_> = fixture.texts().iter().filter(|text| !text.text.is_empty() && rect.contains_rect(text.rect)).collect();
            painted.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
            let shown: Vec<&str> = painted.iter().map(|text| text.text.as_str()).collect();
            assert_eq!(shown.len(), 2, "the number and its unit: {shown:?}");
            assert_eq!(read, shown.join(" "), "the value reads the number, then the unit");
        } else {
            assert_eq!(read, tree.run_texts(id).concat(), "a field that draws no unit reads its text alone");
        }
    }
}

/// A plainly typed field (`plain_edit`) edits the number alone, and its value still reads the unit once: at rest, where
/// the shown text carries it, with its edit menu opening and open, while it is edited, after a step puts a draft in, and
/// with the unit typed by hand.
#[trial]
fn a_plainly_typed_field_reads_its_unit_once_while_it_is_edited() {
    // a unit typed by hand, in any case, is read as typed, not twice; a typed sum and digits of another script get
    // the unit
    reads_its_unit_once_while_edited("dB", &["-3", "-3 dB", "-3 DB", "-3+1", "-\u{663}"]);
    // a custom unit that ends in a digit or a parenthesis is still a unit typed by hand
    reads_its_unit_once_while_edited("m2", &["3", "3 m2"]);
    reads_its_unit_once_while_edited("dB(A)", &["3", "3 dB(A)"]);
}

fn reads_its_unit_once_while_edited(unit: &'static str, typed: &[&str]) {
    use craft_ui::text::{FieldLook, NumberField};
    use egui::{Key, Modifiers};

    let field = Rc::new(Cell::new(egui::Id::NULL));
    let seen = field.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = Some(-6.0);
        let out = NumberField::new("Level", Bind::bound(&mut shown))
            .range(-96.0..=24.0)
            .step(1.0)
            .unit(unit)
            .plain_edit(true)
            .applies_on_commit()
            .look(FieldLook::Inline)
            .id_salt("level")
            .show(ui);
        seen.set(out.response.id);
    });
    fixture.settle();
    let read = |fixture: &Fixture| fixture.tree().value(field.get()).unwrap_or_default().to_owned();
    assert_eq!(read(&fixture).matches(unit).count(), 1, "at rest: {:?}", read(&fixture));
    let target = fixture.by_label("Level").expect("the field");
    // the edit menu takes the focus, and the field shows the number alone under it
    let at = target.center();
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    // the frame that opens the menu, where the text part still shows the number with its unit
    assert_eq!(read(&fixture).matches(unit).count(), 1, "menu opening: {:?}", read(&fixture));
    fixture.settle();
    assert!(fixture.by_label("Select All").is_some(), "the edit menu is open");
    assert_eq!(read(&fixture).matches(unit).count(), 1, "menu open: {:?}", read(&fixture));
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    fixture.click(&target).settle();
    assert_eq!(read(&fixture).matches(unit).count(), 1, "edited: {:?}", read(&fixture));
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let stepped = read(&fixture);
    assert_eq!(stepped.matches(unit).count(), 1, "stepped: {stepped:?}");
    assert!(stepped.contains('5'), "the value reads the stepped number: {stepped:?}");
    for typed in typed {
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        let read = read(&fixture);
        assert_eq!(read.to_lowercase().matches(&unit.to_lowercase()).count(), 1, "{unit:?} field, {typed:?} typed: {read:?}");
    }
}

/// A plainly typed field (`plain_edit`) reads its unit once on every frame of an edit and of each way it ends. A pass
/// that ends an edit still shows the edit text, after the focus or the draft has gone, so single frames are read.
#[trial]
fn a_plainly_typed_fields_unit_reads_once_on_every_frame_an_edit_ends() {
    use craft_ui::text::{FieldLook, NumberField};
    use egui::{Event, Key, Modifiers};

    let key = |key| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }).to_vec();
    for commits in [false, true] {
        for typed in ["", "-3", "-3 dB", "+2"] {
            for end in ["Enter", "Escape", "Tab", "ArrowUp", "ArrowDown", "press elsewhere", "menu, Escape", "menu, Select All"] {
                let value = Rc::new(Cell::new(Some(-6.0)));
                let field = Rc::new(Cell::new(egui::Id::NULL));
                let (held, seen) = (value.clone(), field.clone());
                let mut fixture = Fixture::new(move |ui| {
                    let mut shown = held.get();
                    let number = NumberField::new("Level", Bind::bound(&mut shown))
                        .range(-96.0..=24.0)
                        .step(1.0)
                        .unit("dB")
                        .plain_edit(true)
                        .look(FieldLook::Inline)
                        .id_salt("level");
                    let number = if commits { number.applies_on_commit() } else { number };
                    seen.set(number.show(ui).response.id);
                    held.set(shown);
                    TextField::new("Other", Bind::given(String::new())).id_salt("other").show(ui);
                });
                fixture.settle();
                let level = fixture.by_label("Level").expect("the field").center();
                let other = fixture.by_label("Other").expect("the other field").center();
                let frame = |fixture: &mut Fixture, step: &str, events: Vec<Event>| {
                    fixture.frame(events);
                    let read = fixture.tree().value(field.get()).unwrap_or_default();
                    assert_eq!(read.matches("dB").count(), 1, "commits {commits}, {typed:?} typed, {end}, {step}: {read:?}");
                };
                frame(&mut fixture, "down", vec![pointer::moved(level), pointer::press(level)]);
                frame(&mut fixture, "up", vec![pointer::release(level)]);
                frame(&mut fixture, "edited", vec![]);
                if !typed.is_empty() {
                    frame(&mut fixture, "typed", vec![Event::Text(typed.to_owned())]);
                    frame(&mut fixture, "after typing", vec![]);
                }
                match end {
                    "Enter" => frame(&mut fixture, end, key(Key::Enter)),
                    "Escape" => frame(&mut fixture, end, key(Key::Escape)),
                    "Tab" => frame(&mut fixture, end, key(Key::Tab)),
                    "ArrowUp" => frame(&mut fixture, end, key(Key::ArrowUp)),
                    "ArrowDown" => frame(&mut fixture, end, key(Key::ArrowDown)),
                    "press elsewhere" => {
                        frame(&mut fixture, "move away", vec![pointer::moved(other)]);
                        frame(&mut fixture, "press elsewhere", vec![pointer::press(other)]);
                        frame(&mut fixture, "release elsewhere", vec![pointer::release(other)]);
                    }
                    _ => {
                        frame(&mut fixture, "menu press", vec![pointer::secondary(level, true)]);
                        frame(&mut fixture, "menu release", vec![pointer::secondary(level, false)]);
                        frame(&mut fixture, "menu open", vec![]);
                        if end == "menu, Escape" {
                            frame(&mut fixture, "menu closing", key(Key::Escape));
                        } else {
                            let all = fixture.by_label("Select All").expect("the edit menu is open").center();
                            frame(&mut fixture, "to the item", vec![pointer::moved(all)]);
                            frame(&mut fixture, "item press", vec![pointer::press(all)]);
                            frame(&mut fixture, "item release", vec![pointer::release(all)]);
                        }
                    }
                }
                for _ in 0..3 {
                    frame(&mut fixture, "after", vec![]);
                }
            }
        }
    }
}

/// A plainly typed field's resting text that does not end in its unit, a derived value's "(-6 dB)" or a format's
/// bare "-6.0", is read as shown: no unit follows it, also on each frame where a scrub or the wheel moves the value
/// while the text part still shows the reading before.
#[trial]
fn a_plainly_typed_fields_derived_reading_gets_no_second_unit() {
    use craft_ui::text::{FieldLook, NumberField};
    use egui::{Event, vec2};

    for (derived, units) in [(true, 1), (false, 0)] {
        let value = Rc::new(Cell::new(Some(-6.0)));
        let field = Rc::new(Cell::new(egui::Id::NULL));
        let (held, seen) = (value.clone(), field.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = held.get();
            let number = NumberField::new("Level", Bind::bound(&mut shown)).range(-96.0..=24.0).step(1.0).unit("dB").plain_edit(true);
            let number = if derived { number.derived(true) } else { number.format(|value| format!("{value:.1}")) };
            seen.set(number.look(FieldLook::Inline).id_salt("level").show(ui).response.id);
            held.set(shown);
        });
        fixture.settle();
        let at = fixture.by_label("Level").expect("the field").center();
        let frame = |fixture: &mut Fixture, step: &str, events: Vec<Event>| {
            fixture.frame(events);
            let read = fixture.tree().value(field.get()).unwrap_or_default();
            assert_eq!(read.matches("dB").count(), units, "derived {derived}, {step}: {read:?}");
        };
        frame(&mut fixture, "rest", vec![]);
        frame(&mut fixture, "down", vec![pointer::moved(at), pointer::press(at)]);
        frame(&mut fixture, "drag", vec![pointer::moved(at + vec2(10.0, 0.0))]);
        frame(&mut fixture, "drag on", vec![pointer::moved(at + vec2(20.0, 0.0))]);
        frame(&mut fixture, "up", vec![pointer::release(at + vec2(20.0, 0.0))]);
        frame(&mut fixture, "after the scrub", vec![]);
        let scrubbed = value.get();
        assert_ne!(scrubbed, Some(-6.0), "derived {derived}: the scrub moved the value");
        frame(&mut fixture, "over", vec![pointer::moved(at)]);
        frame(&mut fixture, "wheel", vec![pointer::wheel_lines(1.0)]);
        frame(&mut fixture, "wheel on", vec![pointer::wheel_lines(1.0)]);
        frame(&mut fixture, "after the wheel", vec![]);
        assert_ne!(value.get(), scrubbed, "derived {derived}: the wheel moved the value");
    }
}

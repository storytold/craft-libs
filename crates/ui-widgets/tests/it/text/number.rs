//! The number field's own logic: stepping, the range on typed values, presets and the label scrub across a pointer warp.

use craft_host::{AppInfo, Host};
use craft_ui::contract::{Bind, Entry, FieldLayout, GlyphLabel, InsideLabel, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{click, drag};
use craft_ui::testing::{Frames, trial};
use craft_ui::text::{FieldLook, NumberField, NumberPick};
use egui::{Event, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::sync::Arc;

const START: f64 = 10.0;

/// A number field of a fixed id, driven frame by frame.
struct Rig {
    frames: Frames,
    value: RefCell<Option<f64>>,
    rect: Cell<Rect>,
    picked: Cell<Option<NumberPick>>,
    range: Option<RangeInclusive<f64>>,
    presets: Vec<Entry<NumberPick>>,
    /// The field writes whole numbers (`fixed_decimals(0)`).
    whole: bool,
}

impl Rig {
    fn new(start: f64, range: Option<RangeInclusive<f64>>) -> Rig {
        let mut rig = Rig {
            frames: Frames::new(),
            value: RefCell::new(Some(start)),
            rect: Cell::new(Rect::NOTHING),
            picked: Cell::new(None),
            range,
            presets: Vec::new(),
            whole: false,
        };
        rig.idle(3);
        rig
    }

    fn frame(&mut self, events: Vec<Event>) {
        let Rig { frames, value, rect, picked, range, presets, whole } = self;
        frames.frame(events, |ui| show(ui, value, rect, picked, range, presets, *whole));
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn focus(&mut self) {
        let Rig { frames, value, rect, picked, range, presets, whole } = self;
        let at = rect.get().center();
        click(frames, at, &mut |ui| show(ui, value, rect, picked, range, presets, *whole));
        self.idle(2);
    }

    fn drag(&mut self, by: Vec2) {
        let Rig { frames, value, rect, picked, range, presets, whole } = self;
        let from = rect.get().center();
        drag(frames, from, by, &mut |ui| show(ui, value, rect, picked, range, presets, *whole));
        self.idle(2);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![key_press(key, modifiers)]);
        self.idle(3);
    }

    fn value(&self) -> Option<f64> {
        *self.value.borrow()
    }
}

fn show(
    ui: &mut Ui,
    value: &RefCell<Option<f64>>,
    rect: &Cell<Rect>,
    picked: &Cell<Option<NumberPick>>,
    range: &Option<RangeInclusive<f64>>,
    presets: &[Entry<NumberPick>],
    whole: bool,
) {
    let mut guard = value.borrow_mut();
    let mut field = NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size");
    if let Some(range) = range {
        field = field.range(range.clone());
    }
    if !presets.is_empty() {
        field = field.presets(presets);
    }
    if whole {
        field = field.fixed_decimals(0);
    }
    let out = field.show(ui);
    rect.set(out.response.rect);
    if out.preset.is_some() {
        picked.set(out.preset);
    }
}

/// The window losing focus while a value is typed keeps the draft and commits nothing; back in the window, typing
/// goes on from the draft. The draft is a sum, which applies only on commit (a plain number applies as typed), so
/// the value tells whether the blur committed it.
#[trial]
fn a_window_blur_mid_typing_keeps_the_typed_draft() {
    let mut rig = Rig::new(5.0, None);
    rig.focus();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.frame(vec![Event::Text("1+1".into())]);
    rig.idle(1);
    rig.frame(vec![Event::WindowFocused(false)]);
    rig.idle(2);
    assert_eq!(rig.value(), Some(5.0), "the blur commits nothing");
    assert!(rig.frames.texts().iter().any(|text| text.text == "1+1"), "the field still shows the typed draft");
    rig.frame(vec![Event::WindowFocused(true)]);
    rig.idle(1);
    rig.frame(vec![Event::Text("0".into())]);
    rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(rig.value(), Some(11.0), "typing went on from the draft");
}

/// An arrow goes to the next multiple of the step in its direction, Shift moves ten steps, and the range holds.
#[trial]
fn arrows_step_to_the_next_multiple_and_stay_in_range() {
    let mut rig = Rig::new(5.1, Some(0.0..=7.0));
    rig.focus();
    rig.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.value(), Some(5.0), "down from 5.1 goes to 5");
    rig.key(Key::ArrowUp, Modifiers::NONE);
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(7.0), "up reaches the end of the range");
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(7.0), "up at the end stays there");
    rig.key(Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(rig.value(), Some(0.0), "Shift moves ten steps and stops at the start of the range");
}

/// A host that keeps an f32 fraction and binds it as a percent hands the field 50.99999904632568 for 51%. The arrows
/// treat that as 51, so each one moves a whole step after the value goes back through f32.
#[trial]
fn arrows_step_a_percent_that_round_trips_through_f32() {
    let fraction = std::rc::Rc::new(Cell::new(0.51_f32));
    let host = std::rc::Rc::clone(&fraction);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut percent = Some(f64::from(host.get()) * 100.0);
        NumberField::new("Opacity", Bind::bound(&mut percent)).range(0.0..=100.0).step(1.0).id_salt("opacity").show(ui);
        if let Some(percent) = percent {
            host.set((percent / 100.0) as f32);
        }
    });
    fixture.settle();
    let target = fixture.by_label("Opacity").expect("the percent field");
    fixture.click(&target).key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(fraction.get(), 0.52, "up from 51% goes to 52%");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(fraction.get(), 0.53, "up again goes to 53%");
    fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fraction.get(), 0.5, "down three times goes to 50%");
    fraction.set(0.49);
    fixture.settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fraction.get(), 0.48, "down from 49%, stored a hair above it, goes to 48%");
}

/// A large f64 value a quarter of a step off the grid still goes to the next multiple in the direction of the move.
#[trial]
fn arrows_step_a_large_value_off_the_grid_to_the_next_multiple() {
    let mut rig = Rig::new(10_000_000.25, None);
    rig.focus();
    rig.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.value(), Some(10_000_000.0), "down from a quarter past a multiple goes to that multiple");
    let mut rig = Rig::new(9_999_999.75, None);
    rig.focus();
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(10_000_000.0), "up from a quarter below a multiple goes to that multiple");
}

/// A drag on a field that is not in edit scrubs it; once a click has put it in edit, a drag is the text's.
#[trial]
fn a_drag_scrubs_a_field_not_in_edit_and_is_the_text_s_in_edit() {
    let mut rig = Rig::new(START, None);
    rig.drag(Vec2::new(30.0, 0.0));
    let scrubbed = rig.value().unwrap_or_default();
    assert!(scrubbed > START, "a drag to the right on the field raised the value");
    rig.focus();
    rig.drag(Vec2::new(30.0, 0.0));
    assert_eq!(rig.value(), Some(scrubbed), "a drag in edit leaves the value");
}

/// Alt steps a tenth where the field's decimals show it, and a whole step on a whole-number field.
#[trial]
fn a_fine_step_moves_only_as_far_as_the_decimals_show() {
    let mut rig = Rig::new(5.0, None);
    rig.focus();
    rig.key(Key::ArrowUp, Modifiers::ALT);
    let fine = rig.value().unwrap_or_default() - 5.0;
    let mut whole = Rig::new(5.0, None);
    whole.whole = true;
    whole.focus();
    whole.key(Key::ArrowUp, Modifiers::ALT);
    let plain = whole.value().unwrap_or_default() - 5.0;
    assert!(fine > 0.0 && fine < 1.0, "Alt moves a share of the step on a field with decimals");
    assert_eq!(plain, 1.0, "a whole-number field takes the plain step");
}

/// A field of `kind` (plain without one) under `host`'s locale, with `text` typed over its value and committed.
fn typed(host: Option<Arc<Host>>, kind: Option<UnitKind>, text: &str) -> Option<f64> {
    typed_with(host, text, |field| match kind {
        Some(kind) => field.unit_kind(kind),
        None => field,
    })
}

/// A field set up by `configure` under `host`'s locale, with `text` typed over its value and committed.
fn typed_with(host: Option<Arc<Host>>, text: &str, configure: impl for<'a> Fn(NumberField<'a>) -> NumberField<'a>) -> Option<f64> {
    let mut frames = Frames::new();
    if let Some(host) = host {
        frames.host(host);
    }
    let value = RefCell::new(Some(START));
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let mut guard = value.borrow_mut();
        let field = configure(NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size"));
        at.set(field.show(ui).response.rect.center());
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![Event::Text(text.into())], &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    value.into_inner()
}

/// Under a decimal-comma locale the comma is the decimal separator.
#[trial]
fn a_localised_decimal_types_in() {
    let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.save\tSpeichern\n".to_owned())], &["de"]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("de"));
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build());
    assert_eq!(typed(Some(host), None, "12,5"), Some(12.5));
}

/// A field that truncates typed values cuts them toward zero to its committed decimals, and keeps a value already at
/// that precision.
#[trial]
fn a_truncating_field_cuts_a_typed_value_toward_zero_and_keeps_one_at_the_precision() {
    for (text, decimals, want) in [
        ("2.5", 0, 2.0),
        ("-2.5", 0, -2.0),
        ("1.159", 2, 1.15),
        ("1.15", 2, 1.15),
        ("-1.15", 2, -1.15),
        ("0.29", 2, 0.29),
        ("1.2345678919", 9, 1.234567891),
    ] {
        let committed = typed_with(Some(region_host("en")), text, |field| field.truncate_typed().commit_decimals(decimals));
        assert_eq!(committed, Some(want), "{text} at {decimals} decimals");
    }
}

/// A whole-only field over 1 to 100 under `host`'s locale, with `text` typed over 50 and committed with Tab: the value
/// kept and the range alert the commit reported.
fn whole_typed(host: Option<Arc<Host>>, text: &str) -> (Option<f64>, Option<craft_ui::text::RangeAlert>) {
    let mut frames = Frames::new();
    if let Some(host) = host {
        frames.host(host);
    }
    let value = RefCell::new(Some(50.0));
    let alert = RefCell::new(None);
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let mut guard = value.borrow_mut();
        let out = NumberField::new("Opacity", Bind::bound(&mut *guard)).id_salt("opacity").range(1.0..=100.0).whole_only(true).show(ui);
        at.set(out.response.rect.center());
        if out.out_of_range.is_some() {
            *alert.borrow_mut() = out.out_of_range.clone();
        }
        // Where Tab takes the focus, so the field commits.
        NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![Event::Text(text.into())], &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    (value.into_inner(), alert.into_inner())
}

/// A host whose number format is the region `tag`'s, whatever the machine's region is.
fn region_host(tag: &str) -> Arc<Host> {
    // English is the source language, not a catalog: one catalog loaded, the format set apart.
    let (i18n, problems) = craft_i18n::I18n::from_owned(
        [(
            "de".to_owned(),
            String::new(),
            "@id	trial.save	Speichern
"
            .to_owned(),
        )],
        &["de"],
    );
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag(tag));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// A field that takes whole numbers only rounds a typed fraction to the nearest whole number, half up, and reports it
/// as it reports a value past the range, written with the locale's decimal symbol; a zero fraction or a trailing
/// separator is a whole number and reports nothing. A fraction past the range is held to its end.
#[trial]
fn a_whole_only_field_rounds_a_typed_fraction_and_reports_it() {
    let comma = region_host("de");
    for (text, kept) in [
        ("12,3", 12.0),
        ("12,4", 12.0),
        ("12,5", 13.0),
        ("12,7", 13.0),
        ("1,5", 2.0),
        ("99,5", 100.0),
        ("50,01", 50.0),
        ("0,4", 1.0),
        ("150,5", 100.0),
    ] {
        let (value, alert) = whole_typed(Some(Arc::clone(&comma)), text);
        assert_eq!(value, Some(kept), "{text}");
        let alert = alert.unwrap_or_else(|| panic!("{text} is reported"));
        assert!(alert.whole && alert.kept == kept && alert.typed != kept, "{text}: {alert:?}");
    }
    for (text, kept) in [("50,0", 50.0), ("50,00", 50.0), ("12,", 12.0)] {
        assert_eq!(whole_typed(Some(Arc::clone(&comma)), text), (Some(kept), None), "{text} is a whole number");
    }
    for (text, kept) in [("12.3", 12.0), ("12.7", 13.0)] {
        let (value, alert) = whole_typed(Some(region_host("en")), text);
        assert_eq!(value, Some(kept), "{text} under a decimal point");
        assert!(alert.is_some(), "{text} is reported");
    }
    assert_eq!(whole_typed(Some(region_host("en")), "42"), (Some(42.0), None), "a whole number in range reports nothing");
}

/// A field over 0 to 100 with a popup slider.
fn with_slider(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
    NumberField::new("Opacity", data.bind("value", Some(50.0))).range(0.0..=100.0).popup_slider(0.0..=100.0).show(ui).into()
}

/// Pressing the popup slider's chevron and dragging moves the value at once, and the release closes the slider.
#[trial]
fn a_drag_from_the_slider_chevron_moves_the_value_and_its_release_closes_the_slider() {
    use craft_ui::contract::Role;
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider", with_slider));
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
    fixture.drag_hold_at(chevron, Vec2::new(30.0, 0.0));
    fixture.settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the press opened the slider");
    assert!(fixture.data().value("value", Some(50.0)).is_some_and(|value| value > 50.0), "the drag moved the value at once");
    fixture.release_at(chevron + Vec2::new(30.0, 0.0));
    fixture.settle();
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "the release closed the slider");
}

/// A glyph label inside the field is a scrub handle at the field's start: it lies before the text without
/// overlapping it, and a drag on it scrubs the value, in edit too.
#[trial]
fn an_inside_glyph_label_scrubs_the_field_in_edit_too() {
    let value = std::rc::Rc::new(Cell::new(Some(START)));
    let id = std::rc::Rc::new(Cell::new(None));
    let (shown, seen) = (value.clone(), id.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("W"))).layout(FieldLayout::Inside).scrub(true);
        Field::new("Width").side(side).show(ui, |ui, _| {
            let mut now = shown.get();
            let out = NumberField::new("Width", Bind::bound(&mut now)).id_salt("width").scrub_by_label().show(ui);
            shown.set(now);
            seen.set(Some(out.response.id));
        });
    });
    fixture.settle();
    let field = id.get().unwrap_or_else(|| panic!("the field ran"));
    let glyph = fixture.part_rect(field, InsideLabel::PART).unwrap_or_else(|| panic!("the field declares the inside label's slot"));
    let painted = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect);
    let number = painted("10").unwrap_or_else(|| panic!("the field shows its value"));
    let mark = painted("W").unwrap_or_else(|| panic!("the field shows the glyph"));
    assert!(glyph.contains_rect(mark), "the glyph is painted in its slot: {mark:?} {glyph:?}");
    assert!(glyph.max.x <= number.min.x, "the glyph lies before the value without overlap: {glyph:?} {number:?}");
    let target = fixture.by_label("Width").unwrap_or_else(|| panic!("the label names the field"));
    fixture.click(&target);
    assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == field), "a click puts the field in edit");
    fixture.drag_at(glyph.center(), Vec2::new(30.0, 0.0));
    fixture.idle(2);
    assert!(value.get().unwrap_or_default() > START, "a drag on the glyph in edit raised the value");
}

/// The one name of `named_field`'s values, tied to its presets row.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Metrics;

impl craft_ui::text::NumberName for Metrics {
    fn id(self) -> u32 {
        METRICS_ROW
    }

    fn from_id(id: u32) -> Option<Self> {
        (id == METRICS_ROW).then_some(Metrics)
    }
}

const METRICS_ROW: u32 = 7;

/// A field that holds a name shows its presets row's label as its text, and typing the name over a number commits the
/// name (kerning's Metrics).
#[trial]
fn a_named_value_shows_its_row_label_and_the_typed_name_commits_it() {
    use craft_ui::text::NamedOr;
    let value = std::rc::Rc::new(RefCell::new(NamedOr::Named(Metrics)));
    let (held, id) = (value.clone(), std::rc::Rc::new(Cell::new(egui::Id::NULL)));
    let shown_id = id.clone();
    let presets = vec![Entry::new(NumberPick::Choice(METRICS_ROW), "Metrics"), Entry::new(NumberPick::Number(25.0), "25")];
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut guard = held.borrow_mut();
        let field = NumberField::named("Kerning", Bind::bound(&mut *guard)).id_salt("kerning").presets(&presets);
        shown_id.set(field.show(ui).response.id);
    });
    fixture.settle();
    assert_eq!(fixture.tree().value(id.get()), Some("Metrics"), "a named value shows its row's label");
    *value.borrow_mut() = NamedOr::Number(5.0);
    fixture.settle();
    let field = fixture.by_label("Kerning").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("metrics").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), NamedOr::Named(Metrics), "the typed name commits the name");
}

/// A value the binding's check calls an error stays: the commit goes through, the field reads invalid and its row shows
/// the message.
#[trial]
fn a_value_the_check_calls_an_error_commits_and_shows_invalid_with_its_message() {
    use craft_ui::contract::{ShowContainer as _, Validity};
    use craft_ui::form::Field;
    use craft_ui::runtime::env::Message;
    const TOO_MANY: &str = "Enter a number from 1 to 10";
    let value = std::rc::Rc::new(RefCell::new(Some(START)));
    let (held, id) = (value.clone(), std::rc::Rc::new(Cell::new(egui::Id::NULL)));
    let shown_id = id.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let check = |count: &Option<f64>| match count {
            Some(n) if *n > 10.0 => Validity::Error(Message::new(TOO_MANY)),
            _ => Validity::Ok,
        };
        let shown = *held.borrow();
        let out = Field::new("Number").show(ui, |ui, _| NumberField::new("Number", Bind::given(shown).check(check)).id_salt("number").show(ui)).inner;
        if let Some(out) = out {
            shown_id.set(out.response.id);
            if let Some(typed) = out.value().copied() {
                *held.borrow_mut() = typed;
            }
        }
    });
    fixture.settle();
    assert!(!fixture.tree().invalid(id.get()), "a value in range reads valid");
    let field = fixture.by_label("Number").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(12.0), "the commit went through");
    assert!(fixture.tree().invalid(id.get()), "the field reads invalid");
    assert!(fixture.texts().iter().any(|text| text.text == TOO_MANY), "the row shows the message");
}

/// A field's unit keeps its place at the end of the value area, apart from the number, which centres in the room
/// before it: two fields of one range end their units at the same place whether they show "5" or "100", so a column
/// of fields lines its units up. Guards against the unit following the number's end.
#[trial]
fn the_unit_keeps_its_place_at_the_end_of_the_field() {
    use craft_ui::testing::Fixture;
    let boxes: std::rc::Rc<RefCell<Vec<Rect>>> = std::rc::Rc::default();
    let b = boxes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut v = b.borrow_mut();
        v.clear();
        for (at, value) in [5.0, 100.0].into_iter().enumerate() {
            let mut shown = Some(value);
            let field = NumberField::new("N", Bind::bound(&mut shown)).range(0.0..=100.0).unit_kind(UnitKind::Points).id_salt(at);
            v.push(field.show(ui).response.rect);
        }
    });
    fixture.settle();
    fixture.idle(3);
    let texts = fixture.texts();
    let ends: Vec<f32> = boxes
        .borrow()
        .iter()
        .zip(["5", "100"])
        .map(|(field, shown)| {
            let number = texts.iter().find(|text| field.contains_rect(text.rect) && text.text == shown).expect("the number is painted");
            let unit = texts.iter().find(|text| field.contains_rect(text.rect) && text.text != shown).expect("the unit is painted");
            assert!(unit.rect.left() > number.rect.right(), "the unit {:?} stands apart from {shown}", unit.text);
            assert!(number.rect.center().x < field.center().x, "{shown} centres in the room before the unit");
            field.right() - unit.rect.right()
        })
        .collect();
    assert!((ends[0] - ends[1]).abs() < 0.5, "the units end at one place from the field's end: {ends:?}");
}

/// A field's digits sit on its centre line at both control sizes when the text row is taller than the part (here
/// egui's own fonts, far larger than the field's; on a Mac, the OS interface face's tall row in a small field): the
/// row is centred on the part, not allocated from the part's top. The side label follows the digits' baseline, so
/// this keeps it level too.
#[trial]
fn the_digits_sit_on_the_field_centre_line() {
    use craft_theme::ControlSize;
    use craft_ui::testing::Fixture;
    let boxes: std::rc::Rc<RefCell<Vec<Rect>>> = std::rc::Rc::default();
    let b = boxes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut v = b.borrow_mut();
        v.clear();
        for (at, size) in [ControlSize::Sm, ControlSize::Md].into_iter().enumerate() {
            v.push(NumberField::new("N", Bind::bound(&mut Some(100.0))).size(size).id_salt(at).show(ui).response.rect);
        }
    });
    fixture.ctx().all_styles_mut(|style| style.text_styles.values_mut().for_each(|font| font.size *= 3.0));
    fixture.settle();
    fixture.idle(3);
    for field in boxes.borrow().iter() {
        let digits = fixture.texts().iter().find(|text| field.intersects(text.rect) && text.text == "100").expect("the digits are painted");
        let off = digits.rect.center().y - field.center().y;
        assert!(off.abs() <= 0.5, "the digits sit {off} pt off the centre line of {field:?}");
    }
}

/// A typed value past the range commits the range's end and reports it in that pass only, for Enter, Tab and a focus
/// loss to another control's press; arrows, the wheel and a scrub that run into the end never report it.
#[trial]
fn a_typed_value_past_the_range_commits_the_end_and_reports_it_once() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use craft_ui::text::RangeAlert;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(50.0)));
    let alerts: Rc<RefCell<Vec<RangeAlert>>> = Rc::default();
    let (held, seen) = (value.clone(), alerts.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Amount", Bind::bound(&mut now))
            .id_salt("amount")
            .range(0.0..=100.0)
            .unit_kind(UnitKind::Percent)
            .commit_decimals(0)
            .show(ui);
        held.set(now);
        seen.borrow_mut().extend(out.out_of_range.clone());
        NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
    });
    fixture.settle();
    let amount = fixture.by_label("Amount").expect("the field");
    let other = fixture.by_label("Other").expect("the other field");
    let type_over = |fixture: &mut Fixture, text: &str| {
        fixture.click(&amount).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    };

    type_over(&mut fixture, "250");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(100.0), "a typed value past the end commits the end");
    {
        let alerts = alerts.borrow();
        assert_eq!(alerts.len(), 1, "Enter reports it in one pass: {alerts:?}");
        let alert = &alerts[0];
        assert_eq!((alert.typed, alert.kept, alert.range.clone()), (250.0, 100.0, 0.0..=100.0));
        assert!(alert.whole, "the field commits whole numbers");
        assert_eq!(alert.unit, None, "the field sets no unit label of its own");
        assert_eq!(alert.unit_kind, Some(UnitKind::Percent));
    }

    type_over(&mut fixture, "-5");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(0.0), "Tab commits the start");
    assert_eq!(alerts.borrow().len(), 2, "Tab reports it");
    assert_eq!(alerts.borrow()[1].typed, -5.0);

    type_over(&mut fixture, "300");
    fixture.click(&other).settle();
    assert_eq!(value.get(), Some(100.0), "a press on another control commits the end");
    assert_eq!(alerts.borrow().len(), 3, "the focus loss reports it");

    type_over(&mut fixture, "95");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    fixture.key(Key::PageUp, Modifiers::NONE).key(Key::PageUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(100.0), "Page Up runs into the end");
    fixture.frame(vec![moved(amount.rect.center())]);
    for _ in 0..3 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    fixture.settle();
    fixture.click(&other).settle();
    fixture.drag_at(amount.rect.center(), Vec2::new(60.0, 0.0));
    fixture.settle();
    assert_eq!(alerts.borrow().len(), 3, "a value in range, keys, the wheel and a scrub report nothing: {:?}", alerts.borrow());
}

/// A draft that is no number owes no range alert, though "150" was typed over the field before it: text over it,
/// text and the key that leaves in one pass. A number typed again after the refused text owes the alert again. In
/// every case the field holds a value in its range.
#[trial]
fn a_draft_that_is_no_number_owes_no_range_alert() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::input::text;
    use craft_ui::text::RangeAlert;
    use std::rc::Rc;

    /// A step run after the typing: it gets the fixture and a way to type text.
    type Step<'a> = &'a dyn Fn(&mut Fixture, &dyn Fn(&mut Fixture, &str));

    /// Types "150" over the field without leaving it, then runs `then`; returns the alerts and the value after.
    fn after_150(then: Step<'_>) -> (usize, Option<f64>) {
        let value = Rc::new(Cell::new(Some(50.0)));
        let alerts: Rc<RefCell<Vec<RangeAlert>>> = Rc::default();
        let (held, seen) = (value.clone(), alerts.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let out = NumberField::new("Amount", Bind::bound(&mut now)).id_salt("amount").range(0.0..=100.0).commit_decimals(0).show(ui);
            held.set(now);
            seen.borrow_mut().extend(out.out_of_range.clone());
            // Where Tab takes the focus, so the field commits.
            NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
        });
        fixture.settle();
        let amount = fixture.by_label("Amount").expect("the field");
        let type_over = |fixture: &mut Fixture, typed: &str| {
            fixture.click(&amount).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed);
        };
        type_over(&mut fixture, "150");
        then(&mut fixture, &type_over);
        fixture.settle();
        let count = alerts.borrow().len();
        (count, value.get())
    }

    let tab = |fixture: &mut Fixture| {
        fixture.key(Key::Tab, Modifiers::NONE);
    };
    let cases: [(&str, Step<'_>, usize); 4] = [
        (
            "text typed over it, then Tab",
            &|fixture: &mut Fixture, type_over: &dyn Fn(&mut Fixture, &str)| {
                type_over(fixture, "abc");
                tab(fixture);
            },
            0,
        ),
        (
            "text, then the number again, then Tab",
            &|fixture: &mut Fixture, type_over: &dyn Fn(&mut Fixture, &str)| {
                type_over(fixture, "abc");
                type_over(fixture, "150");
                tab(fixture);
            },
            1,
        ),
        (
            "Select All, text and Enter in one pass",
            &|fixture: &mut Fixture, _: &dyn Fn(&mut Fixture, &str)| {
                fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), text("abc"), key_press(Key::Enter, Modifiers::NONE)]);
            },
            0,
        ),
        (
            "Select All, text and Tab in one pass",
            &|fixture: &mut Fixture, _: &dyn Fn(&mut Fixture, &str)| {
                fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), text("abc"), key_press(Key::Tab, Modifiers::NONE)]);
            },
            0,
        ),
    ];
    for (case, then, owed) in cases {
        let (alerts, value) = after_150(then);
        assert_eq!(alerts, owed, "{case}: the range alerts reported");
        assert!(value.is_some_and(|value| (0.0..=100.0).contains(&value)), "{case}: the field holds a value in its range: {value:?}");
    }
}

/// The name of an edit event's step.
fn step_name<V>(event: &craft_behavior::EditEvent<V>) -> &'static str {
    use craft_behavior::EditEvent;
    match event {
        EditEvent::Begin { .. } => "begin",
        EditEvent::Update { .. } => "update",
        EditEvent::Commit { .. } => "commit",
        EditEvent::Cancel { .. } => "cancel",
        EditEvent::Set { .. } => "set",
        _ => "other",
    }
}

/// Wheel notches over a field are one edit gesture, one undo step: Begin, then Updates, and one Commit when the
/// wheel gesture ends. A value written from outside while the run is open cancels it, and the end then commits
/// nothing. A notch in the pass whose gap ends a run begins the next run.
#[trial]
fn a_wheel_run_on_a_field_is_one_edit_gesture() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::rc::Rc;
    let value = Rc::new(RefCell::new(Some(START)));
    let steps: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (held, seen) = (value.clone(), steps.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = held.borrow_mut();
        let out = NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size").range(0.0..=100.0).show(ui);
        for event in &out.edit.events {
            seen.borrow_mut().push(step_name(event));
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.frame(vec![moved(field.rect.center())]);
    steps.borrow_mut().clear();
    for _ in 0..3 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    assert_ne!(*value.borrow(), Some(START), "the notches moved the value");
    {
        let steps = steps.borrow();
        assert!(steps.len() >= 2 && steps[0] == "begin", "the first notch begins the run: {steps:?}");
        assert!(steps[1..].iter().all(|step| *step == "update"), "later notches update it, nothing commits yet: {steps:?}");
    }
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    {
        let steps = steps.borrow();
        assert_eq!(steps.iter().filter(|step| **step == "begin").count(), 1, "one run: {steps:?}");
        assert_eq!(steps.iter().filter(|step| **step == "commit").count(), 1, "the gesture's end commits once: {steps:?}");
        assert_eq!(steps.last(), Some(&"commit"), "{steps:?}");
        assert!(!steps.contains(&"set"), "no notch is a one-shot set: {steps:?}");
    }

    steps.borrow_mut().clear();
    for _ in 0..2 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    *value.borrow_mut() = Some(77.0);
    fixture.idle(2);
    assert!(steps.borrow().contains(&"cancel"), "a value written from outside cancels the run: {:?}", steps.borrow());
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert!(!steps.borrow().contains(&"commit"), "the end commits no cancelled run: {:?}", steps.borrow());
    assert_eq!(*value.borrow(), Some(77.0), "the outside value stays");

    // The pass that sees the gap end one run also carries the next notch: the first run commits, the notch begins
    // the second.
    steps.borrow_mut().clear();
    for _ in 0..2 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    fixture.advance(GESTURE_GAP * 2.0).frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let gestures: Vec<&str> = steps.borrow().iter().copied().filter(|step| matches!(*step, "begin" | "commit")).collect();
    assert_eq!(gestures, ["begin", "commit", "begin", "commit"], "two edit gestures, the first committed: {:?}", steps.borrow());
}

/// An arrow over a typed sum applies the sum first and steps from it, and the field keeps focus.
#[trial]
fn arrow_keys_step_from_a_typed_sum() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(100.0)));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (held, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").range(0.0..=1000.0).show(ui);
        held.set(now);
        seen.set(out.response.id);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("5+5").settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(11.0), "Arrow Up applies 5+5 and steps from 10");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(10.0), "Arrow Down steps back");
    assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == id.get()), "the field keeps focus");

    let mut rig = Rig::new(3.0, None);
    rig.focus();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.frame(vec![Event::Text("abc".into())]);
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(3.0), "an invalid draft cannot be stepped");
    assert!(rig.frames.texts().iter().any(|text| text.text == "abc"), "the invalid draft stays visible");
}

/// The inline scrub underline follows the installed face's descent, not the bottom of its line box.
#[trial]
fn an_inline_scrub_underline_sits_at_the_fonts_descent() {
    use craft_ui::testing::{Fixture, pointer};
    use egui::Shape;
    let mut fixture = Fixture::new(|ui| {
        NumberField::new("Size", Bind::given(Some(10.0))).look(FieldLook::Inline).show(ui);
    });
    fixture.settle();
    // Give the installed test face a generous line gap in memory. Its existing font bytes remain the fixture; the gap
    // makes the line-box bottom observably different from the baseline plus descent.
    let mut definitions = fixture.ctx().fonts(|fonts| fonts.definitions().clone());
    let name = definitions.families.get(&egui::FontFamily::Proportional).and_then(|names| names.first()).expect("a proportional face").clone();
    let face = definitions.font_data.get_mut(&name).expect("the leading face");
    let data = std::sync::Arc::make_mut(face);
    let mut bytes = data.bytes().to_vec();
    let tables = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let offset = |tag: &[u8; 4]| {
        (0..tables).find_map(|i| {
            let at = 12 + i * 16;
            (&bytes[at..at + 4] == tag).then(|| u32::from_be_bytes(bytes[at + 8..at + 12].try_into().expect("offset")) as usize)
        })
    };
    let head = offset(b"head").expect("font head");
    let hhea = offset(b"hhea").expect("font horizontal metrics");
    let os2 = offset(b"OS/2");
    let em = u16::from_be_bytes([bytes[head + 18], bytes[head + 19]]).min(i16::MAX as u16) as i16;
    bytes[hhea + 8..hhea + 10].copy_from_slice(&em.to_be_bytes());
    if let Some(os2) = os2 {
        bytes[os2 + 72..os2 + 74].copy_from_slice(&em.to_be_bytes());
    }
    data.font = std::sync::Arc::new(bytes);
    fixture.ctx().set_fonts(definitions);
    fixture.settle();
    let field = fixture.by_label("Size").expect("the inline field is accessible");
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(field.center())]);
    let text = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Text(text) if text.galley.text().contains("10") => Some(text),
            _ => None,
        })
        .expect("the value is painted");
    let row = text.galley.rows.first().expect("the value has a row");
    let glyph = row.row.glyphs.first().expect("the value has glyphs");
    let font = &text.galley.job.sections.first().expect("the run has a format").format.font_id;
    let descent = craft_ui::testing::text::font_descent(fixture.ctx(), font).expect("the face has vertical metrics");
    let baseline = text.pos.y + row.pos.y + glyph.pos.y;
    let bounds = text.galley.rect.translate(text.pos.to_vec2());
    assert!((bounds.bottom() - baseline - descent).abs() > 0.5, "the fixture separates the line bottom from the font descent");
    let underline = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::LineSegment { points: [a, b], .. }
                if (a.x - bounds.left()).abs() < 1.0 && (b.x - bounds.right()).abs() < 1.0 && (a.y - b.y).abs() < 0.5 =>
            {
                Some(a.y)
            }
            _ => None,
        })
        .expect("hover paints the value underline");
    assert!(descent > 0.0, "the face descends below its baseline");
    assert!((underline - baseline - descent).abs() < 0.5, "underline {underline}, baseline {baseline}, descent {descent}");
}

#[trial]
fn an_inline_field_opens_with_its_value_selected_and_leaves_its_edit_on_enter() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(10.0)));
    let rerun = Rc::new(Cell::new(false));
    let (held, asks) = (value.clone(), rerun.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Size", Bind::bound(&mut now)).look(FieldLook::Inline).show(ui);
        held.set(now);
        if asks.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the step's frame runs twice");
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the inline field");
    fixture.drag_at(field.center(), Vec2::new(30.0, 0.0)).settle();
    let scrubbed = value.get().expect("a value");
    assert!(scrubbed > 10.0, "a drag scrubs the idle field");
    assert!(fixture.focused_stop().is_none(), "scrubbing does not enter edit");
    let field = fixture.by_label("Size").expect("the scrubbed field");
    fixture.advance(1.0).click(&field).settle();
    fixture.type_text("2+3").settle();
    assert_eq!(value.get(), Some(scrubbed), "typing replaces the selected value without applying the draft");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(5.0), "Enter applies the replacement");
    assert!(fixture.focused_stop().is_none(), "Enter leaves the edit, as a hot number does");
    let field = fixture.by_label("Size").expect("the applied field");
    fixture.advance(1.0).click(&field).settle();
    fixture.type_text("4").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(4.0), "a click back in selects the whole value again, so typing replaces it");
    let field = fixture.by_label("Size").expect("the retyped field");
    fixture.advance(1.0).click(&field).settle();
    rerun.set(true);
    fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)]);
    assert_eq!(fixture.passes(), 2, "the step's frame ran twice");
    rerun.set(false);
    fixture.settle();
    assert_eq!(value.get(), Some(5.0), "an arrow applies its step immediately");
    fixture.type_text("7").settle();
    assert_eq!(value.get(), Some(5.0), "a typed number waits for Enter");
    fixture.type_text("+1").settle();
    assert_eq!(value.get(), Some(5.0), "the typed sum waits for Enter");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(8.0), "typing replaced the selected stepped value");
}

/// An inline field in a window in the background that a host drives (a control channel) has the focus only on the
/// frames that carry the input: Left moves the caret from the end of the clicked value instead of stepping it, Backspace
/// takes the digit before the caret, nothing applies before Enter, and a click still selects the whole value.
#[trial]
fn an_inline_field_in_a_background_window_keeps_its_caret_keys_and_selection_between_inputs() {
    use craft_ui::testing::{Fixture, pointer};
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(125.0)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Size", Bind::bound(&mut now)).look(FieldLook::Inline).fixed_decimals(0).show(ui);
        held.set(now);
    });
    fixture.settle();
    let background = |fixture: &mut Fixture| {
        fixture.frame(vec![pointer::window_blurred()]);
        fixture.idle(4);
        fixture.frame(vec![Event::WindowFocused(true)]);
    };
    let field = fixture.by_label("Size").expect("the inline field");
    fixture.click(&field);
    background(&mut fixture);
    for key in [Key::ArrowLeft, Key::ArrowLeft, Key::Backspace] {
        fixture.key(key, Modifiers::NONE);
        background(&mut fixture);
        assert_eq!(value.get(), Some(125.0), "nothing applies before Enter ({key:?})");
    }
    fixture.type_text("7");
    background(&mut fixture);
    assert_eq!(value.get(), Some(125.0), "the typed digit waits for Enter");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(725.0), "125 with its first digit replaced");

    // An inline field leaves its edit on Enter, so the next click starts one.
    let field = fixture.by_label("Size").expect("the edited field");
    fixture.advance(1.0).click(&field);
    background(&mut fixture);
    fixture.type_text("7");
    background(&mut fixture);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(7.0), "the click selected the whole value, so typing replaced it");
}

/// A drag on the popup slider of a field whose app applies each update, as the Layers panel's Opacity does, runs each
/// drag frame once: an edit of a given value reruns the frame only when something read it earlier in the frame.
#[trial]
fn a_popup_slider_drag_on_a_given_value_runs_one_pass_a_frame() {
    use craft_ui::contract::Role;
    use craft_ui::testing::pointer::moved;
    let model = std::rc::Rc::new(Cell::new(50.0));
    let host = model.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let out = NumberField::new("Opacity", Bind::given(Some(host.get()))).range(0.0..=100.0).popup_slider(0.0..=100.0).show(ui);
        if let Some(value) = out.edit.events.value().copied().flatten() {
            host.set(value);
        }
    });
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
    fixture.drag_hold_at(chevron, Vec2::new(10.0, 0.0));
    fixture.settle();
    let before = model.get();
    let mut passes = Vec::new();
    for step in 1..=6 {
        fixture.frame(vec![moved(chevron + Vec2::new(10.0 + 5.0 * step as f32, 0.0))]);
        passes.push(fixture.passes());
    }
    assert!(model.get() > before, "the drag moved the app's value");
    assert!(passes.iter().all(|&n| n == 1), "slider drag frames ran {passes:?} passes");
}

/// The wheel over a field's open presets list scrolls the list, though the field keeps focus after Enter: the focused
/// field's share of the wheel stops at a popup opened above it.
#[trial]
fn the_wheel_over_an_open_presets_list_scrolls_the_list_while_the_field_keeps_focus() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let value = std::rc::Rc::new(Cell::new(Some(START)));
    let held = value.clone();
    let presets: Vec<Entry<NumberPick>> = (1..=60).map(|n| Entry::new(NumberPick::Number(f64::from(n)), format!("{n} px"))).collect();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").presets(&presets).show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("500").key(Key::Enter, Modifiers::NONE).settle();
    let focus = fixture.focused_stop();
    assert!(focus.is_some(), "the field keeps focus after Enter");
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the presets chevron").center();
    fixture.click_at(chevron).settle();
    assert_eq!(fixture.focused_stop(), focus, "opening the list leaves focus on the field");
    let first_row = |fixture: &Fixture| fixture.by_label("1 px").map(|row| row.rect);
    let before = first_row(&fixture).expect("the list is open");
    let committed = value.get();
    fixture.frame(vec![moved(before.center())]);
    for _ in 0..3 {
        fixture.frame(vec![wheel_lines(-1.0)]);
    }
    fixture.settle();
    assert!(first_row(&fixture).is_none_or(|row| row.top() < before.top()), "the list scrolled");
    assert_eq!(value.get(), committed, "the field's value stays");
}

/// Alt+Down opens a field's presets for the keyboard, Enter picks the one the lead is on and the field keeps focus,
/// and Escape closes the list again with the draft and the focus left as they were.
#[trial]
fn alt_down_opens_the_presets_enter_picks_without_the_dialog_and_escape_returns() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(START)));
    let picked: Rc<Cell<Option<NumberPick>>> = Rc::default();
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (held, pick, seen) = (value.clone(), picked.clone(), id.clone());
    let presets = vec![Entry::new(NumberPick::Number(12.0), "12 px"), Entry::new(NumberPick::Number(24.0), "24 px")];
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").presets(&presets).show(ui);
        held.set(now);
        seen.set(out.response.id);
        if out.preset.is_some() {
            pick.set(out.preset);
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let focus = fixture.focused_stop();
    assert!(focus.is_some(), "Tab puts the field in focus");

    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("12 px").is_some(), "Alt+Down opens the presets");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(matches!(picked.take(), Some(NumberPick::Number(n)) if n == 12.0), "Enter picks the first preset, the lead of an unchosen list");
    assert!(fixture.by_label("12 px").is_none(), "and closes the list");
    assert_eq!(fixture.focused_stop(), focus, "the field has the focus again");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("5").settle();
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("12 px").is_some(), "Alt+Down opens the presets over a draft");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("12 px").is_none(), "Escape closes the list");
    assert!(picked.take().is_none(), "and picks nothing");
    assert_eq!(fixture.tree().value(id.get()), Some("5"), "the draft stays in the field");
    assert_eq!(fixture.focused_stop(), focus, "and the field keeps the focus");
}

/// A percent field shows one decimal and its sign right after the number ("100.0%"), not the sign apart at the end of
/// the field.
#[trial]
fn a_percent_field_reads_one_decimal_then_the_sign() {
    let mut fixture = craft_ui::testing::Fixture::new(|ui| {
        NumberField::new("Scale", Bind::bound(&mut Some(100.0f64))).unit_kind(UnitKind::Percent).range(1.0..=1000.0).show(ui);
    });
    fixture.settle();
    let painted = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect);
    let number = painted("100.0")
        .unwrap_or_else(|| panic!("the value shows one decimal: {:?}", fixture.texts().iter().map(|r| r.text.clone()).collect::<Vec<_>>()));
    let sign = painted("%").unwrap_or_else(|| panic!("the field shows the sign"));
    assert!(sign.min.x - number.max.x <= 5.0, "the sign follows the number closely: {number:?} {sign:?}");
}

/// The number a slider field paints, and the field's and slider's targets.
fn slider_number(fixture: &craft_ui::testing::Fixture) -> (String, craft_ui::testing::Target, craft_ui::testing::Target) {
    use craft_ui::runtime::access::Role;
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().unwrap_or_else(|| panic!("the slider field shows its number field"));
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().unwrap_or_else(|| panic!("the slider field shows its slider"));
    let texts = fixture.texts();
    let number = texts.iter().find(|run| field.rect.contains(run.rect.center()) && run.text.starts_with(|c: char| c.is_ascii_digit()));
    let number = number.unwrap_or_else(|| panic!("the field shows its value: {:?}", texts.iter().map(|r| r.text.to_string()).collect::<Vec<_>>()));
    (number.text.to_string(), field, slider)
}

/// A slider field over a percent shows its percent look by default, at most one decimal: with a step of a hundredth
/// it shows "66.7" over 66.7, and with `field_decimals(FieldDecimals::Step)` the two decimals its step needs, "66.70".
/// With a step of 1 it shows "67", and a drag and a typed value land on whole steps.
#[trial]
fn a_slider_fields_step_decimals_win_over_the_percent_look_and_keep_the_snap() {
    use craft_ui::form::{FieldDecimals, SliderField};
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let shown = |step: f64, decimals: FieldDecimals| {
        let value = Rc::new(Cell::new(66.7_f64));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            SliderField::new("Saturation", Bind::bound(&mut now), 0.0..=100.0)
                .step(step)
                .unit_kind(UnitKind::Percent)
                .field_decimals(decimals)
                .show(ui);
            held.set(now);
        });
        fixture.settle();
        (fixture, value)
    };
    // The percent look shows the decimals the field commits, up to one: a step of 1 commits none, so the look alone
    // already reads "67" there. A step of a hundredth commits two, past the look's one: that is where the step's
    // decimals have to win over the look.
    let (look, _) = shown(0.01, FieldDecimals::Look);
    assert_eq!(slider_number(&look).0, "66.7", "by default a percent keeps the look's one decimal");
    let (fine, _) = shown(0.01, FieldDecimals::Step);
    assert_eq!(slider_number(&fine).0, "66.70", "the step's two decimals win over the percent look");

    let (mut fixture, value) = shown(1.0, FieldDecimals::Step);
    let (number, field, slider) = slider_number(&fixture);
    assert_eq!(number, "67", "a step of 1 shows whole numbers");

    fixture.drag_at(slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.3, 0.0), Vec2::new(slider.rect.width() * 0.137, 0.0));
    fixture.settle();
    let dragged = value.get();
    assert!((dragged - 66.7).abs() > 0.5, "the drag moved the value: {dragged}");
    assert_eq!(dragged, dragged.round(), "a drag lands on a whole step");
    assert_eq!(slider_number(&fixture).0, format!("{dragged}"), "and the field shows it whole");

    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("40.4");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), 40.0, "a typed value snaps to the step");
}

/// A slider field whose number field shows fewer decimals than its step needs still scrubs by the step: over a step of
/// a hundredth, with `FieldDecimals::Fixed(0)` the field shows "50" and a 40-point drag on it moves the value by 0.4,
/// not by nothing.
#[trial]
fn a_slider_fields_scrub_keeps_the_steps_decimals_where_the_field_shows_fewer() {
    use craft_ui::form::{FieldDecimals, SliderField};
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(50.0_f64));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        SliderField::new("Saturation", Bind::bound(&mut now), 0.0..=100.0).step(0.01).field_decimals(FieldDecimals::Fixed(0)).show(ui);
        held.set(now);
    });
    fixture.settle();
    let (number, field, _) = slider_number(&fixture);
    assert_eq!(number, "50", "the field shows whole numbers over a step of a hundredth");
    fixture.drag_at(field.center(), Vec2::new(-40.0, 0.0));
    fixture.settle();
    let dragged = value.get();
    assert!((dragged - 49.6).abs() < 1e-9, "a 40-point drag on the field moves the value by 40 hundredths: {dragged}");
    assert_ne!(dragged, dragged.round(), "the value keeps the step's hundredth, not a whole number");
}

/// A per-point drag rate changes the distance, not the written precision of the field's value.
#[trial]
fn a_slider_fields_scrub_rate_does_not_set_its_value_precision() {
    use craft_behavior::{NumberCodec, Reader};
    use craft_ui::form::SliderField;
    use craft_ui::testing::Fixture;
    use craft_ui::value_drag::{DragModifier, DragModifiers};
    use std::rc::Rc;

    let drag = |modifiers: Modifiers, distance: f32| {
        let value = Rc::new(Cell::new(0.0_f64));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            SliderField::new("Exposure", Bind::bound(&mut now), -5.0..=5.0)
                .step(0.01)
                .number_codec(NumberCodec::new(Reader::new(), 2))
                .scrub_step(10.0 / 257.0)
                .pointer_modifiers(DragModifiers::new(Some(DragModifier::Shift), None))
                .show(ui);
            held.set(now);
        });
        fixture.settle();
        let (_, field, _) = slider_number(&fixture);
        fixture.hold(modifiers).drag_at(field.center(), Vec2::new(distance, 0.0)).settle();
        value.get()
    };
    let plain = drag(Modifiers::NONE, 40.0);
    let fine = drag(Modifiers::SHIFT, 40.0);
    assert!((plain - 1.56).abs() < 1e-9, "the per-point rate moves the plain drag to 1.56: {plain}");
    assert!((fine - 0.16).abs() < 1e-9, "Shift uses a tenth of the rate, rounded to the field's hundredths: {fine}");
    assert_eq!(drag(Modifiers::NONE, -250.0), -5.0, "the drag still clamps at the range end");
}

/// A percent field whose committed values carry no decimals (`commit_decimals(0)`, a paint bar's Opacity) shows none,
/// "10%"; one that sets no decimals of its own keeps the one-decimal look, "10.0%".
#[trial]
fn a_percent_field_shows_the_decimals_its_caller_commits() {
    let shown = |commit: Option<usize>| {
        let mut value = Some(10.0f64);
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let field = NumberField::new("Opacity", Bind::bound(&mut value)).unit_kind(UnitKind::Percent).range(0.0..=100.0);
            let _ = match commit {
                Some(decimals) => field.commit_decimals(decimals).show(ui),
                None => field.show(ui),
            };
        });
        fixture.settle();
        fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()
    };
    let whole = shown(Some(0));
    assert!(whole.iter().any(|text| text == "10") && !whole.iter().any(|text| text == "10.0"), "commit_decimals(0) shows 10%: {whole:?}");
    let default = shown(None);
    assert!(default.iter().any(|text| text == "10.0"), "with no decimals set the field shows 10.0%: {default:?}");
}

/// A floor label is displayed at rest while editing still uses and commits the numeric value.
#[trial]
fn floor_text_keeps_the_underlying_number_editable() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(RefCell::new(-96.0_f64));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.borrow_mut();
        NumberField::named("Level", Bind::bound(&mut *value)).range(-96.0..=15.0).floor_text("floor").show(ui);
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|text| text.text.contains("floor")), "the floor is shown");
    let field = fixture.by_label("Level").expect("level field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("-12").key(Key::Enter, Modifiers::NONE).settle();
    assert!(*value.borrow() > -96.0, "typing commits a number above the floor");
    assert!(!fixture.texts().iter().any(|text| text.text.contains("floor")), "the floor label leaves when the value rises");
}

/// How many times Enter in a focused number field, after a typed 12, reached the scope's default action, and the value
/// it committed, under the root's `NumberEnter`; and how many times Enter in a plain text field beside it did.
fn enter_reaches_the_default(enter: craft_ui::text::NumberEnter) -> (u32, Option<f64>, u32) {
    use craft_ui::text::TextField;
    let value = std::rc::Rc::new(RefCell::new(Some(START)));
    let defaults = std::rc::Rc::new(Cell::new(0u32));
    let (held, seen) = (value.clone(), defaults.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let shown = *held.borrow();
        if let Some(typed) = NumberField::new("Number", Bind::given(shown)).id_salt("number").show(ui).value().copied() {
            *held.borrow_mut() = typed;
        }
        TextField::new("Name", Bind::given(String::from("a"))).id_salt("name").show(ui);
        if craft_ui::testing::focus::take_submit(ui.ctx()) {
            seen.set(seen.get() + 1);
        }
    });
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.values.set(enter);
    fixture.root(root).settle();
    let number = fixture.by_label("Number").expect("the number field");
    fixture.click(&number).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    let from_number = defaults.get();
    let name = fixture.by_label("Name").expect("the text field");
    fixture.click(&name).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let committed = *value.borrow();
    (from_number, committed, defaults.get() - from_number)
}

/// board-q151: with the root's `NumberEnter::Commits` (an app whose windows never close on Enter), Enter in a focused
/// number field commits the typed value and never reaches the scope's default action; by default it goes on to it.
/// Enter in a plain text field reaches it either way.
#[trial]
fn the_roots_number_enter_decides_whether_a_number_fields_enter_reaches_the_default_action() {
    use craft_ui::text::NumberEnter;
    let (number, committed, text) = enter_reaches_the_default(NumberEnter::Commits);
    assert_eq!((number, committed), (0, Some(12.0)), "Commits: Enter commits 12 and leaves the default action alone");
    assert!(text > 0, "Commits: Enter in a plain text field still reaches the default action");
    let (number, committed, text) = enter_reaches_the_default(NumberEnter::DefaultAction);
    assert!(number > 0 && committed == Some(12.0), "by default Enter commits and goes on to the default action: {number} {committed:?}");
    assert!(text > 0, "by default Enter in a plain text field reaches the default action");
}

#[trial]
fn changing_a_number_fields_edit_target_clears_the_old_draft_with_equal_values() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for expression in ["10+", "9+9"] {
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let (shown_target, shown_values, shown_id) = (target.clone(), values.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
            shown_id.set(out.response.id);
            model.set(value);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(expression).settle();
        assert!(fixture.texts().iter().any(|text| text.text == expression));
        assert_eq!(values[0].get(), Some(START));

        let stable = id.get();
        target.set(1);
        fixture.settle();
        assert_eq!(id.get(), stable);
        assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == stable));
        assert!(!fixture.texts().iter().any(|text| text.text == expression));
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)));

        fixture.key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(13.0)));
    }
}

/// The editor's Undo and Redo belong to the object being edited, even when the next object has the same value.
#[trial]
fn changing_a_number_fields_edit_target_discards_the_old_objects_undo_history() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let (shown_target, shown_values) = (target.clone(), values.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let model = &shown_values[current];
        let mut value = model.get();
        NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
        model.set(value);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("9+9").settle();
    assert!(fixture.texts().iter().any(|text| text.text == "9+9"));
    // Advance the fixture's manual clock so the editor seals this typing group in its history.
    fixture.advance(2.0).settle();
    fixture.type_text("+1").advance(2.0).settle();
    assert!(fixture.texts().iter().any(|text| text.text == "9+9+1"));
    target.set(1);
    fixture.settle();
    assert!(!fixture.texts().iter().any(|text| text.text == "9+9"));

    for modifiers in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::COMMAND] {
        fixture.key(Key::Z, modifiers).settle();
        assert!(!fixture.texts().iter().any(|text| text.text.starts_with("9+9")), "Undo and Redo cannot restore another object's draft");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)), "neither object adopts the old draft");
    }
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(13.0)), "the new object still accepts a fresh edit");
}

/// Reappearing after a hidden pass forgets the old object's editor history and composition, even for equal values.
#[trial]
fn a_hidden_number_field_discards_the_old_objects_history_when_switching_targets() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for composing in [false, true] {
        let visible = Rc::new(Cell::new(true));
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let (shown_visible, shown_target, shown_values, shown_id) = (visible.clone(), target.clone(), values.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            if !shown_visible.get() {
                return;
            }
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
            shown_id.set(out.response.id);
            model.set(value);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("9+9").settle();
        // Seal separate typing groups using only the fixture's manual clock.
        fixture.advance(2.0).settle();
        fixture.type_text("+1").advance(2.0).settle();
        assert!(fixture.texts().iter().any(|text| text.text == "9+9+1"));
        if composing {
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "99".into(), active_range_chars: None })]).settle();
            assert!(fixture.texts().iter().any(|text| text.text.contains("99")), "A has a live composition");
        }
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)));

        let stable = id.get();
        visible.set(false);
        fixture.idle(1);
        assert!(fixture.by_label("Size").is_none(), "the field is hidden for a pass");
        target.set(1);
        visible.set(true);
        fixture.settle();
        let field = fixture.by_label("Size").expect("the reappearing number field");
        assert_eq!(id.get(), stable, "the same widget edits B");
        fixture.click(&field).settle();
        assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == stable), "B can be refocused");
        assert!(!fixture.texts().iter().any(|text| text.text.starts_with("9+9") || text.text.contains("99")));
        if composing {
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Commit("99".into()))]).settle();
        }
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)), "Enter cannot adopt A's draft or composition");

        for modifiers in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::COMMAND] {
            fixture.key(Key::Z, modifiers).settle();
            assert!(
                !fixture.texts().iter().any(|text| text.text.starts_with("9+9") || text.text.contains("99")),
                "Undo and Redo cannot restore A's draft"
            );
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)), "neither object adopts A's draft");
        }
        fixture.key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(13.0)), "B still accepts fresh input");
    }
}

/// A composition begun for one object cannot commit into another object through the same field.
#[trial]
fn changing_a_number_fields_edit_target_discards_the_old_objects_composition() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for (leave, queued) in [(false, true), (false, false), (true, false)] {
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
        let (shown_target, shown_values) = (target.clone(), values.clone());
        let mut other = String::new();
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
            model.set(value);
            craft_ui::text::TextField::new("Other", Bind::bound(&mut other)).show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "99".into(), active_range_chars: None })]).settle();
        assert!(fixture.texts().iter().any(|text| text.text.contains("99")), "the old object has a live preedit");
        target.set(1);
        if queued {
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "88".into(), active_range_chars: None })]).settle();
            assert!(!fixture.texts().iter().any(|text| text.text.contains("88")), "preedit queued in the switch frame belongs to the old target");
        }
        if leave {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        } else {
            fixture.settle();
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Commit("99".into()))]).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        }
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)), "the old composition cannot reach the new target (leave={leave})");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("13").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(values[1].get(), Some(13.0), "the new target still accepts fresh input");
    }
}

/// Opt-in float channels use the ordinary number field, including focus, stepping, scrubbing and accessibility.
type ExactNumber = (craft_ui::testing::Fixture, std::rc::Rc<RefCell<Option<f64>>>, std::rc::Rc<Cell<Option<egui::Id>>>);

fn exact_number(start: f32) -> ExactNumber {
    let value = std::rc::Rc::new(RefCell::new(Some(f64::from(start))));
    let owner = std::rc::Rc::new(Cell::new(None));
    let shown = std::rc::Rc::clone(&value);
    let field_owner = std::rc::Rc::clone(&owner);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let field = NumberField::new("Exact", Bind::bound(&mut *held))
            .round_trip_f32(true)
            .sizing(craft_ui::contract::Sizing::Content)
            .step(1.0)
            .snap_typed(true)
            .commit_decimals(0)
            .fixed_decimals(0)
            .id_salt("exact");
        field_owner.set(Some(field.show(ui).response.id));
        let mut other = Some(0.0);
        NumberField::new("Other", Bind::bound(&mut other)).show(ui);
    });
    fixture.settle();
    (fixture, value, owner)
}

#[trial]
fn exact_float_focus_and_typed_edits_do_not_snap_or_round_components() {
    let tiny = 1e-8_f32;
    let (mut fixture, value, _) = exact_number(tiny);
    let target = fixture.by_label("Exact").expect("the exact field");
    fixture.click(&target).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(f64::from(tiny)), "focus and blur retain every component bit");
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("-").settle();
    assert_eq!(*value.borrow(), Some(f64::from(tiny)), "a partial draft retains the last finite component");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    for (text, expected) in [("0.1234567", 0.1234567_f32), ("2.5", 2.5), ("-0.25", -0.25)] {
        fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), Some(f64::from(expected)), "{text}");
    }
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text(&"9".repeat(100)).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(-0.25), "an overflowing draft never replaces a finite component");

    // All digits remain in the editor and accessibility value when the number cell scrolls them.
    for number in [f32::MIN, f32::MAX, f32::from_bits(1)] {
        let (mut fixture, value, _) = exact_number(number);
        let field = fixture.by_label("Exact").expect("the exact field");
        let ordinary = fixture.by_label("Other").expect("the ordinary number cell");
        let text = number.to_string();
        assert!(field.rect.width() <= ordinary.rect.width(), "exact text keeps the ordinary number-cell width");
        assert_eq!(fixture.tree().value_of(field.node), Some(text.as_str()), "accessibility retains every exact digit");
        fixture.click(&field).key(Key::Home, Modifiers::NONE).key(Key::End, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), Some(f64::from(number)), "moving through the long text changes no bits");
        fixture.key(Key::Backspace, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
        let shortened = text[..text.len() - 1].parse::<f32>().expect("removing the last digit leaves a finite number");
        assert_eq!(*value.borrow(), Some(f64::from(shortened)), "End reaches the last digit of the scrolling editor");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(&text).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), Some(f64::from(number)), "typing the complete spelling restores every component bit");
    }

    // Picas stored and Points shown have an exact scale of 12, but shortest-f32 display text still loses a bit
    // when parsed and divided. Neither focus/blur nor committing that unchanged text is a stored-value edit.
    let stored = f64::from(1.5000002_f32);
    let value = std::rc::Rc::new(RefCell::new(Some(stored)));
    let host = std::rc::Rc::clone(&value);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut held = host.borrow_mut();
        let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Picas, UnitKind::Points, 72.0);
        NumberField::length("Exact length", Bind::bound(&mut *held), lengths).round_trip_f32(true).show(ui);
        let mut other = Some(0.0);
        NumberField::new("Other", Bind::bound(&mut other)).show(ui);
    });
    fixture.settle();
    let target = fixture.by_label("Exact length").expect("the scaled exact field");
    fixture.click(&target).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(stored), "focus and blur preserve the original stored f32 across a length scale");
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("18.000004").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(stored), "unchanged shortest shown text maps to the original stored f32");
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("21").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(1.75), "a changed shown value still edits the stored value");
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), None, "empty text still clears an optional exact length");
}

#[trial]
fn exact_float_steps_wheel_scrub_and_accessibility_keep_the_fractional_origin() {
    use craft_ui::testing::focus::{AccessActionKind, set_value};
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let origin = 0.1234567_f32;
    let (mut fixture, value, owner) = exact_number(origin);
    let target = fixture.by_label("Exact").expect("the exact field");
    fixture.click(&target).key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(f64::from((f64::from(origin) + 1.0) as f32)));
    fixture.access(AccessActionKind::Decrement, &target).settle();
    let back = value.borrow().expect("a number") as f32;
    assert!((back - origin).abs() < 1e-7, "stepping back retains the fraction within f32 arithmetic");
    fixture.frame(vec![set_value(owner.get().expect("the field owner"), f64::from(origin))]).settle();
    fixture.frame(vec![moved(target.rect.center()), wheel_lines(1.0)]).settle();
    assert_eq!(*value.borrow(), Some(f64::from((f64::from(origin) + 1.0) as f32)), "a wheel notch adds a step instead of snapping to a grid");
    for invalid in [f64::NAN, f64::INFINITY, f64::MAX] {
        let before = *value.borrow();
        fixture.frame(vec![set_value(owner.get().expect("the field owner"), invalid)]).settle();
        assert_eq!(*value.borrow(), before, "a non-finite float set is refused");
    }
    let (mut zero, zero_value, _) = exact_number(0.0);
    let (mut fractional, fractional_value, _) = exact_number(origin);
    let a = zero.by_label("Exact").expect("the zero field").rect.center();
    let b = fractional.by_label("Exact").expect("the fractional field").rect.center();
    zero.drag_at(a, Vec2::new(30.0, 0.0)).settle();
    fractional.drag_at(b, Vec2::new(30.0, 0.0)).settle();
    let delta = fractional_value.borrow().expect("fractional number") - zero_value.borrow().expect("zero number");
    assert!((delta - f64::from(origin)).abs() < 2e-6, "scrubbing is relative to the unrounded component");
    assert_ne!(*zero_value.borrow(), Some(0.0), "the drag actually scrubs");
}

#[trial]
fn exact_float_writes_stay_inside_a_nonrepresentable_range_endpoint() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::focus::set_value;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::rc::Rc;
    let value = Rc::new(RefCell::new(Some(0.05)));
    let held = Rc::clone(&value);
    let owner = Rc::new(Cell::new(None));
    let field_owner = Rc::clone(&owner);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.borrow_mut();
        let out = NumberField::new("Bounded exact", Bind::bound(&mut *now)).range(0.0..=0.1).step(1.0).round_trip_f32(true).show(ui);
        field_owner.set(Some(out.response.id));
        let mut other = Some(0.0);
        NumberField::new("Other", Bind::bound(&mut other)).show(ui);
    });
    fixture.settle();
    for action in 0..5 {
        *value.borrow_mut() = Some(0.05);
        fixture.settle();
        let target = fixture.by_label("Bounded exact").expect("the bounded field");
        match action {
            0 => {
                fixture.frame(vec![set_value(owner.get().unwrap(), 0.1)]).settle();
            }
            1 => {
                fixture.click(&target).key(Key::ArrowUp, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
            }
            2 => {
                // A plain wheel belongs to the focused field; the previous Tab focused Other.
                fixture.click(&target).frame(vec![moved(target.rect.center()), wheel_lines(1.0)]).settle();
            }
            3 => {
                fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("0.1").key(Key::Tab, Modifiers::NONE).settle();
            }
            _ => {
                fixture.drag_at(target.rect.center(), Vec2::new(30.0, 0.0)).settle();
            }
        }
        let actual = value.borrow().expect("a finite component");
        assert!((0.0..=0.1).contains(&actual), "input route {action} escaped the configured range: {actual}");
        assert_eq!(actual, f64::from(actual as f32), "input route {action}: the in-range value remains exactly representable as f32");
        assert!(actual > 0.05, "input route {action} really changed the value");
    }

    for (range, held) in [(1e39..=2e39, 1e39), (-2e39..=-1e39, -1e39)] {
        for exact in [false, true] {
            let value = Rc::new(RefCell::new(None::<f64>));
            let host = Rc::clone(&value);
            let range = range.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = host.borrow_mut();
                NumberField::new("Outside f32", Bind::bound(&mut *now)).range(range.clone()).round_trip_f32(exact).show(ui);
                let mut other = None::<f64>;
                NumberField::new("Other", Bind::bound(&mut other)).show(ui);
            });
            fixture.settle();
            let field = fixture.by_label("Outside f32").expect("the field with no representable f32 in its range");
            fixture.click(&field).type_text("1").key(Key::Tab, Modifiers::NONE).settle();
            if exact {
                assert_eq!(*value.borrow(), None, "typed exact input must refuse an unrepresentable interval");
            } else {
                assert_eq!(*value.borrow(), Some(held), "default f64 range holding remains unchanged");
            }
        }
    }
}

/// A click on the text of a font size box (`PresetClick::OpensList`) opens its presets list, by pointer and by an
/// accessibility click alike; a plain field with presets keeps the click for the caret.
#[trial]
fn a_click_on_the_text_opens_the_presets_list_when_the_field_asks_for_it() {
    use craft_ui::testing::Fixture;
    use craft_ui::text::PresetClick;
    let open_after_click = |preset_click: PresetClick| {
        let presets: Vec<Entry<NumberPick>> = [8, 12, 18].map(|n| Entry::new(NumberPick::Number(f64::from(n)), format!("{n}"))).to_vec();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = Some(START);
            NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").presets(&presets).preset_click(preset_click).show(ui);
        });
        fixture.in_room(craft_ui::testing::Room::Window);
        fixture.settle();
        let field = fixture.by_label("Size").expect("the field");
        fixture.click(&field).settle();
        fixture.by_label("12").is_some()
    };
    assert!(!open_after_click(PresetClick::Caret), "a plain field keeps a click on its text for the caret");
    assert!(open_after_click(PresetClick::OpensList), "a font size box opens its list on a click on its text");
}

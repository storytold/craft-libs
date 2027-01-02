//! A host that stores a proposal at the field's precision has not changed the document under the gesture.

use crate::label::kit::Field;
use craft_behavior::{CancelReason, EditEvent, NumberCodec, Reader};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use craft_ui::text::NumberField;
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;

const ROW: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(310.0, 40.0) };

const START: f64 = 10.0;

/// The decimals of the field's codec.
const DECIMALS: usize = 2;

/// How far the host moves a value it overwrites.
const OVERWRITE: f64 = 5.0;

/// What the host stores for a proposal: its value as the float32 the document keeps, at the precision of the field.
fn stored(value: f64) -> f64 {
    f64::from(value as f32)
}

/// Scrubs a given-bound field by its label; the host applies each event after `host` changed what it stores.
/// Returns the cancel reasons and whether a commit arrived.
fn scrub(truncate: bool, host: impl Fn(f64) -> f64) -> (Vec<CancelReason>, bool) {
    let mut frames = Frames::new();
    let mut doc = Some(START);
    let cancels = RefCell::new(Vec::new());
    let committed = RefCell::new(false);
    let mut show = |ui: &mut Ui| {
        Field::new("Size", SideLabel::new()).id_salt("row").show_at(ui, ROW, |ui, _| {
            let codec = NumberCodec::new(Reader::new(), DECIMALS);
            let field = NumberField::new("Size", Bind::given(doc)).codec(codec).scrub_by_label().id_salt("scrubbed");
            let field = if truncate { field.truncate_display(0) } else { field };
            let out = field.show(ui);
            for event in &out.events {
                match event {
                    EditEvent::Update { value, .. } => doc = value.map(&host),
                    EditEvent::Commit { after, .. } => {
                        doc = after.map(&host);
                        *committed.borrow_mut() = true;
                    }
                    EditEvent::Cancel { reason, .. } => cancels.borrow_mut().push(*reason),
                    _ => {}
                }
            }
        });
    };
    frames.idle(4, &mut show);
    let from = ROW.min + Vec2::new(4.0, 12.0);
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    for travel in [20.0_f32, 23.37, 29.173, 36.357] {
        frames.frame(vec![moved(from + Vec2::new(travel, 0.0))], &mut show);
    }
    frames.frame(vec![release(from + Vec2::new(36.357, 0.0))], &mut show);
    frames.idle(2, &mut show);
    (cancels.take(), committed.take())
}

/// A drag whose proposals the host stores at a float32's precision ends with a commit; a host that writes a different
/// value cancels with `HostChanged`.
#[trial]
fn a_write_back_at_the_codecs_precision_is_the_gestures_own() {
    let (cancels, committed) = scrub(false, stored);
    assert!(cancels.is_empty() && committed, "rounded write-back: cancels {cancels:?}, committed {committed}");
    let (cancels, _) = scrub(false, |value| value + OVERWRITE);
    assert_eq!(cancels, vec![CancelReason::HostChanged], "a different value is a host change");
}

#[trial]
fn a_shortened_number_readout_does_not_hide_a_host_change_during_a_scrub() {
    // Keep the rounded whole number the same but replace the value at the field's normal precision.
    let (cancels, committed) = scrub(true, |value| value + if value >= value.round() { -0.1 } else { 0.1 });
    assert_eq!(cancels, vec![CancelReason::HostChanged]);
    assert!(!committed, "the scrub must not commit over the host's write");
}

/// A slider field whose host keeps the value in float32 (a percentage stored as a fraction) gets each proposal back
/// rounded to it: the drag runs on and ends with one commit, with no host-change cancel.
#[trial]
fn a_slider_fields_drag_survives_a_float32_write_back() {
    use craft_ui::form::SliderField;
    use craft_ui::runtime::access::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let doc = Rc::new(RefCell::new(0.5_f32));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&doc), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let given = f64::from(*held.borrow()) * 100.0;
        let out = SliderField::new("Density", Bind::given(given), 0.0..=100.0).show(ui);
        for event in &out.events {
            if let Some(value) = event.landed() {
                *held.borrow_mut() = (value / 100.0) as f32;
            }
            seen.borrow_mut().push(event.clone());
        }
    });
    fixture.settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the slider").rect;
    fixture.drag_at(track.left_center() + Vec2::new(track.width() * 0.3, 0.0), Vec2::new(track.width() * 0.237, 0.0));
    fixture.settle();
    let events = events.borrow();
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "no cancel: {events:?}");
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(), 1, "one commit: {events:?}");
    assert!((f64::from(*doc.borrow()) - 0.5).abs() > 0.01, "the drag moved the value");
}

/// A thumb row whose host keeps the row in float32 (a levels gamma stored by the engine at that
/// precision) gets each proposal back rounded to it: the drag runs on and ends with one commit,
/// with no host-change cancel (photocraft#23843).
#[trial]
fn a_thumb_rows_drag_survives_a_float32_write_back() {
    use craft_behavior::Mixed;
    use craft_ui::runtime::access::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::value_drag::{Thumb, ThumbRow};
    use egui::Rect;
    use std::rc::Rc;
    let doc = Rc::new(RefCell::new([0.0_f32, 1.0, 255.0]));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&doc), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let given: [Mixed<f64>; 3] = Mixed::each(held.borrow().map(f64::from));
        let out = ThumbRow::new(Bind::given(given), 0.0..=255.0).thumbs([Thumb::new("Black"), Thumb::new("Gamma"), Thumb::new("White")]).show(ui);
        for event in &out.edit.events {
            if let Some(value) = event.landed() {
                *held.borrow_mut() = value.map(|v| match v {
                    Mixed::Same(x) => x as f32,
                    Mixed::Mixed => f32::NAN,
                });
            }
            seen.borrow_mut().push(event.clone());
        }
    });
    fixture.settle();
    let thumbs: Vec<Rect> = fixture.by_role(Role::SLIDER).iter().map(|t| t.rect).collect();
    let middle = thumbs.get(1).copied().expect("the middle thumb");
    fixture.drag_at(middle.center(), Vec2::new(40.0, 0.0));
    fixture.idle(3);
    let events = events.borrow();
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "no cancel: {events:?}");
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(), 1, "one commit: {events:?}");
    assert!((f64::from(doc.borrow()[1]) - 1.0).abs() > 0.01, "the drag moved the middle thumb: {:?}", doc.borrow());
}

#[trial]
fn typed_slider_value_keeps_precision_independent_of_step() {
    use craft_ui::form::SliderField;
    use craft_ui::testing::Fixture;
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(20.0));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        SliderField::new("Size", Bind::bound(&mut now), 0.0..=100.0).step(1.0).typed_decimals(4).show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("36.1231");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!((value.get() - 36.1231_f64).abs() < 0.00001, "typed value: {}", value.get());
    let slider = fixture.by_role(craft_ui::runtime::access::Role::SLIDER).into_iter().next().expect("the slider");
    assert_eq!(fixture.tree().value_of(slider.node), Some("36.1231"), "the slider reads the number the field shows");
}

/// A slider reads the number its field shows: whole where the field is told to show whole numbers over finer typed
/// values, and rounded the same way on a boundary (0.295 is a little less than that in binary).
#[trial]
fn a_slider_reads_the_decimals_its_field_shows() {
    use craft_ui::form::{FieldDecimals, SliderField};
    use craft_ui::runtime::access::Role;
    use craft_ui::testing::Fixture;
    for (value, decimals, read) in
        [(36.12, FieldDecimals::Look, "36.12"), (36.12, FieldDecimals::Fixed(0), "36"), (0.295, FieldDecimals::Look, "0.29")]
    {
        let mut fixture = Fixture::new(move |ui| {
            SliderField::new("Size", Bind::given(value), 0.0..=100.0).step(1.0).typed_decimals(2).field_decimals(decimals).show(ui);
        });
        fixture.settle();
        for role in [Role::SLIDER, Role::SPIN_BUTTON] {
            let control = fixture.by_role(role).into_iter().next().expect("the control");
            assert_eq!(fixture.tree().value_of(control.node), Some(read), "{decimals:?} {role:?}");
        }
    }
}

/// `truncate_display` wins over `FieldDecimals::AtMost`: a percent cut at two decimals keeps the zeros it writes in full
/// ("66.70%"), as it does with the default look.
#[trial]
fn a_cut_slider_field_keeps_its_zeros_with_a_most_of_its_own() {
    use craft_ui::form::{FieldDecimals, SliderField};
    use craft_ui::runtime::access::Role;
    use craft_ui::runtime::env::UnitKind;
    use craft_ui::testing::Fixture;
    for decimals in [FieldDecimals::Look, FieldDecimals::AtMost(4)] {
        let mut fixture = Fixture::new(move |ui| {
            SliderField::new("Opacity", Bind::given(66.7), 0.0..=100.0)
                .step(0.01)
                .unit_kind(UnitKind::Percent)
                .field_decimals(decimals)
                .truncate_display(2)
                .show(ui);
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field");
        let read = fixture.tree().value_of(field.node).unwrap_or_default();
        assert!(read.starts_with("66.70"), "{decimals:?} writes both decimals: {read:?}");
    }
}

/// Where the number field does not show the typed decimals (a codec of its own, a length, exact floats), the slider
/// reads its value as it does without them.
#[trial]
fn a_slider_keeps_its_own_text_where_the_field_does_not_show_the_typed_decimals() {
    use craft_ui::form::SliderField;
    use craft_ui::runtime::access::Role;
    use craft_ui::runtime::env::{LengthUnits, UnitKind};
    use craft_ui::testing::Fixture;
    type Setup = fn(SliderField<'static>) -> SliderField<'static>;
    let setups: [(&str, Setup); 3] = [
        ("codec", |field| field.number_codec(craft_behavior::NumberCodec::new(craft_behavior::Reader::new(), 1))),
        ("length", |field| field.lengths(LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0))),
        ("exact", |field| field.round_trip_f32(true)),
    ];
    for (name, setup) in setups {
        let read = [None, Some(2)].map(|decimals| {
            let mut fixture = Fixture::new(move |ui| {
                let field = setup(SliderField::new("Size", Bind::given(36.12), 0.0..=100.0).step(1.0));
                match decimals {
                    Some(decimals) => field.typed_decimals(decimals).show(ui),
                    None => field.show(ui),
                };
            });
            fixture.settle();
            let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
            fixture.tree().value_of(slider.node).map(str::to_owned)
        });
        assert!(read[0].is_some() && read[0] == read[1], "{name}: {read:?}");
    }
}

/// A slider field whose typed numbers wait for the commit applies none of them while they are typed, and Escape leaves
/// the value as it was; without the option each typed number applies at once.
#[trial]
fn a_slider_field_can_keep_typed_numbers_until_it_commits() {
    use craft_ui::form::SliderField;
    use craft_ui::testing::Fixture;
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    use std::rc::Rc;
    for waits in [true, false] {
        let value = Rc::new(Cell::new(20.0));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            SliderField::new("Size", Bind::bound(&mut now), 0.0..=100.0).step(1.0).typed_decimals(2).commit_typed(waits).show(ui);
            held.set(now);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("36.12").settle();
        assert_eq!(value.get(), if waits { 20.0 } else { 36.12 }, "waits {waits}: typed");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(value.get(), 20.0, "waits {waits}: Escape");
    }
}

#[trial]
fn exact_slider_fields_keep_distinct_sub_epsilon_float_edits() {
    use craft_ui::form::SliderField;
    use craft_ui::runtime::access::Role;
    use craft_ui::testing::Fixture;
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(0.1234567_f32));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = f64::from(held.get());
        SliderField::new("Exact density", Bind::bound(&mut now), 0.0..=1.0).round_trip_f32(true).show(ui);
        held.set(now as f32);
    });
    fixture.settle();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let field = fields.first().expect("the exact numeric child");
    fixture.click(field).key(Key::A, Modifiers::COMMAND).type_text("0.1234568").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), 0.1234568_f32);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(value.get(), 0.1234568_f32, "the host's identical f32 echo keeps the edit");
}

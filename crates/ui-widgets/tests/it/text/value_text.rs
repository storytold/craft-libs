//! An app's own text for a number (`ValueText`): on a number field, on the controls that hold one, and for an area.

use super::hooks::{focused, press, shown_text, typed};
use craft_behavior::geometry::Constraint;
use craft_behavior::{CanvasView, Mixed, TextCx, ValueText, kurbo};
use craft_ui::bars::ConstraintFields;
use craft_ui::contract::{Bind, Change, Entry, Props as _, Role, Show as _, Sizing};
use craft_ui::form::{SliderField, SliderFieldLayout};
use craft_ui::pickers::UnitSelect;
use craft_ui::runtime::env::{Overrides, UnitKind, with_env};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{LinkedFields, LinkedLayout, NumberField, ZoomField};
use egui::{Key, Modifiers, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// Picas and points, "1p6", read and written by the app.
static PICAS: ValueText = ValueText::new("trial.picas", read_picas, write_picas).unit(|_, _| String::new());

fn read_picas(text: &str, cx: &TextCx<'_>) -> Option<f64> {
    match text.split_once('p') {
        Some((picas, points)) if !points.starts_with('t') => {
            let part = |text: &str| if text.trim().is_empty() { Some(0.0) } else { cx.read(text) };
            Some(part(picas)? + part(points)? / 12.0)
        }
        _ => cx.read(text),
    }
}

fn write_picas(value: f64, _: &TextCx<'_>) -> String {
    let points = (value * 12.0).round();
    format!("{}p{}", (points / 12.0).trunc(), (points % 12.0).abs())
}

#[trial]
fn the_app_reads_and_writes_picas() {
    let (mut fixture, value) = focused(2.0, |field| field.unit_kind(UnitKind::Picas).value_text(&PICAS));
    assert_eq!(shown_text(&mut fixture), "2p0");
    fixture.frame(typed("1p6"));
    fixture.frame(press(Key::Enter));
    fixture.settle();
    assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (Some(1.5), "1p6"));
    let id = fixture.focused_stop().expect("the field has the focus").0;
    assert_eq!(fixture.tree().value(id), Some("1p6"), "a screen reader reads the app's text");
}

/// The same for every number field in an area, the one a shared slider field builds inside included.
static PICAS_HERE: Change<NumberField<'static, Option<f64>>> = NumberField::change("trial.picas-here", |field, _| field.value_text(&PICAS));

#[trial]
fn an_areas_text_reaches_a_field_inside_a_shared_control() {
    let mut fixture = Fixture::new(|ui| {
        let set = |over: &mut Overrides| {
            over.change(&PICAS_HERE);
        };
        with_env(ui, set, |ui| {
            SliderField::new("Indent", Bind::given(1.5), 0.0..=10.0).id_salt("indent").show(ui);
        });
    });
    fixture.settle();
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(texts.iter().any(|text| text == "1p6"), "{texts:?}");
}

/// An area's text is wider than the numbers it stands for.
static LONG_TEXT: ValueText = ValueText::new(
    "trial.long-text",
    |text, cx| cx.read(text.trim_end_matches(" of the page")),
    |value, cx| format!("{} of the page", cx.write(value)),
);
static LONG_HERE: Change<NumberField<'static, Option<f64>>> = NumberField::change("trial.long-here", |field, _| field.value_text(&LONG_TEXT));

/// A slider field gives its number the room an area's text takes.
#[trial]
fn an_areas_wider_text_has_room_in_a_slider_field() {
    let field_and_text = |long: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let set = |over: &mut Overrides| {
                if long {
                    over.change(&LONG_HERE);
                }
            };
            with_env(ui, set, |ui| {
                SliderField::new("Indent", Bind::given(1.5), 0.0..=10.0)
                    .layout(SliderFieldLayout::Inline)
                    .field_sizing(Sizing::Content)
                    .id_salt("indent")
                    .show(ui);
            });
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).first().expect("the number field").rect;
        let text = fixture.texts().iter().find(|run| field.contains(run.rect.center())).map(|run| (run.rect, run.text.clone())).expect("its text");
        (field, text)
    };
    let (short, _) = field_and_text(false);
    let (long, (text_rect, text)) = field_and_text(true);
    assert_eq!(text, "1.5 of the page");
    assert!(long.width() > short.width(), "{long:?} beside {short:?}");
    assert!(long.x_range().contains(text_rect.left()) && long.x_range().contains(text_rect.right()), "{text_rect:?} in {long:?}");
}

/// Marks each number and says its unit, so a trial sees which fields an app's text reached and what it was told.
static MARKED: ValueText = ValueText::new(
    "trial.marked",
    |text, cx| cx.read(text.trim_end_matches(char::is_alphabetic).trim_end_matches('*')),
    |value, cx| format!("{}*{}", cx.write(value), UnitKind::of(cx).map_or("none", |unit| if unit == UnitKind::Centimetres { "cm" } else { "other" })),
)
.unit(|_, _| String::new());

/// The texts of `show` that [`MARKED`] wrote.
fn marked(show: impl Fn(&mut egui::Ui) + 'static) -> Vec<String> {
    let mut fixture = Fixture::new(move |ui| show(ui));
    fixture.settle();
    fixture.texts().iter().map(|run| run.text.clone()).filter(|text| text.contains('*')).collect()
}

/// Every control that holds a number field takes the app's text for one instance, and tells it the unit shown.
#[trial]
fn each_control_with_a_number_field_takes_a_text() {
    let slider = marked(|ui| {
        SliderField::new("Indent", Bind::given(1.5), 0.0..=10.0).unit_kind(UnitKind::Centimetres).value_text(&MARKED).show(ui);
    });
    assert_eq!(slider, ["1.5*cm"]);
    let unit = marked(|ui| {
        let units = [Entry::new(UnitKind::Centimetres, "cm"), Entry::new(UnitKind::Inches, "in")];
        UnitSelect::new("Width", Bind::given(Some(2.5)), Bind::given(UnitKind::Centimetres), &units).value_text(&MARKED).show(ui);
    });
    assert_eq!(unit, ["2.5*cm"]);
    for layout in [LinkedLayout::Row, LinkedLayout::Sliders] {
        let linked = marked(move |ui| {
            LinkedFields::new("Size", Bind::given(Mixed::each([Some(4.0), Some(3.0)])), Bind::given(false))
                .captions(["W", "H"])
                .layout(layout)
                .range(0.0..=10.0)
                .unit_kind(UnitKind::Centimetres)
                .scales([4.0, 3.0], ["W%".into(), "H%".into()])
                .value_text(&MARKED)
                .show(ui);
        });
        assert_eq!(linked, ["4*cm", "3*cm"], "{layout:?}: the percentages keep their own text");
    }
    let zoom = marked(|ui| {
        let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
        let view = CanvasView::new(canvas, kurbo::Point::new(50.0, 50.0), 1.0);
        let _ = ZoomField::new("Zoom", Some(view), kurbo::Size::new(100.0, 100.0)).value_text(&MARKED).show(ui);
    });
    assert_eq!(zoom.len(), 1, "{zoom:?}");
    let sides = marked(|ui| {
        let _ = ConstraintFields::new(Bind::given(Constraint::Ratio(4.0, 3.0))).value_text(&MARKED).show(ui);
    });
    assert_eq!(sides, ["4*none", "3*none"]);
}

/// A text set on one control wins over an area's text for the field inside it.
#[trial]
fn a_controls_own_text_wins_over_an_areas() {
    let texts = marked(|ui| {
        with_env(
            ui,
            |over| {
                over.change(&LONG_HERE);
            },
            |ui| {
                SliderField::new("Indent", Bind::given(1.5), 0.0..=10.0).unit_kind(UnitKind::Centimetres).value_text(&MARKED).show(ui);
            },
        );
    });
    assert_eq!(texts, ["1.5*cm"]);
}

/// The app's text at rest and the text an edit starts from can differ.
static PLAIN_IN_EDIT: ValueText = ValueText::new(
    "trial.plain-in-edit",
    |text, cx| cx.read(text),
    |value, cx| if cx.editing() { cx.number(value, 0..=2) } else { cx.number(value, 2..=2) },
);

#[trial]
fn a_field_shows_another_text_while_it_is_edited() {
    let mut fixture = Fixture::new(|ui| {
        NumberField::new("Size", Bind::given(Some(1.5))).id_salt("size").value_text(&PLAIN_IN_EDIT).show(ui);
        NumberField::new("Other", Bind::given(Some(1.0))).id_salt("other").show(ui);
    });
    fixture.settle();
    assert_eq!(shown_text(&mut fixture), "1.50");
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    assert_eq!(shown_text(&mut fixture), "1.5");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(shown_text(&mut fixture), "1.50");
}

static MANY_PLACES: ValueText =
    ValueText::new("trial.many-places", |text, cx| cx.read(text), |value, cx| cx.number(value, 0..=40)).decimals(|_| Some(0..=40));

/// More decimals than a field shows count as the most it shows.
#[trial]
fn more_decimals_than_a_field_shows_are_the_most_it_shows() {
    let (fixture, _) = focused(1.0 / 3.0, |field| field.value_text(&MANY_PLACES));
    let field = fixture.focused_stop().expect("the field has the focus").0;
    assert_eq!(fixture.tree().value(field), Some("0.333333333333"));
}

/// Asks for the unit shown, as a text for lengths can.
static NEEDS_UNIT: ValueText = ValueText::new(
    "trial.needs-unit",
    |text, cx| cx.read(text),
    |value, cx| format!("{}*{}", cx.write(value), if UnitKind::of(cx).expect("the unit shown") == UnitKind::Inches { "in" } else { "other" }),
);
static NEEDS_UNIT_HERE: Change<NumberField<'static, Option<f64>>> =
    NumberField::change("trial.needs-unit-here", |field, _| field.value_text(&NEEDS_UNIT));

/// `UnitSelect` tells the text its unit wherever it asks, for a text of its own and for an area's.
#[trial]
fn a_unit_select_always_tells_the_unit() {
    for own in [true, false] {
        let texts = marked(move |ui| {
            let units = [Entry::new(UnitKind::Centimetres, "cm"), Entry::new(UnitKind::Inches, "in")];
            let change = |over: &mut Overrides| {
                if !own {
                    over.change(&NEEDS_UNIT_HERE);
                }
            };
            with_env(ui, change, |ui| {
                let select = UnitSelect::new("Width", Bind::given(Some(2.5)), Bind::given(UnitKind::Inches), &units);
                let select = if own { select.value_text(&NEEDS_UNIT) } else { select };
                select.show(ui);
            });
        });
        assert_eq!(texts.len(), 1, "own: {own}, {texts:?}");
        assert!(texts[0].starts_with("2.5*in"), "own: {own}, {texts:?}");
    }
}

/// Up to two decimals.
static HUNDREDTHS: ValueText = ValueText::new("trial.hundredths", |text, cx| cx.read(text), |value, cx| cx.write(value)).decimals(|_| Some(0..=2));
static HUNDREDTHS_HERE: Change<NumberField<'static, Option<f64>>> =
    NumberField::change("trial.hundredths-here", |field, _| field.value_text(&HUNDREDTHS));

/// A fixed size keeps its own decimals under an app's text, so a small step changes it as it does without one.
#[trial]
fn a_fixed_size_steps_the_same_under_a_text() {
    let stepped = |own: bool, area: bool| {
        let size = Rc::new(Cell::new(Constraint::Size(64.0, 64.0)));
        let held = size.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let change = |over: &mut Overrides| {
                if area {
                    over.change(&HUNDREDTHS_HERE);
                }
            };
            with_env(ui, change, |ui| {
                let fields = ConstraintFields::new(Bind::bound(&mut now));
                let _ = if own { fields.value_text(&HUNDREDTHS) } else { fields }.show(ui);
            });
            held.set(now);
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).first().expect("a side").clone();
        fixture.click(&field).settle();
        for _ in 0..2 {
            fixture.key(Key::ArrowUp, Modifiers::ALT).settle();
        }
        size.get()
    };
    let plain = stepped(false, false);
    assert_ne!(plain, Constraint::Size(64.0, 64.0));
    assert_eq!((stepped(true, false), stepped(false, true)), (plain, plain));
}

/// Never under ten.
static TEN_AND_UP: ValueText = ValueText::new("trial.ten-and-up", |text, cx| cx.read(text).map(|value| value.max(10.0)), |value, cx| cx.write(value));

/// A leading plus that adds waits for Enter, also where the app holds what it reads to a range.
#[trial]
fn a_relative_plus_waits_under_a_text_with_a_range() {
    let (mut fixture, value) = focused(20.0, |field| field.value_text(&TEN_AND_UP));
    for text in ["+", "1"] {
        fixture.frame(typed(text)).settle();
    }
    assert_eq!(value.get(), Some(20.0));
    fixture.frame(press(Key::Enter)).settle();
    assert_eq!(value.get(), Some(21.0));
}

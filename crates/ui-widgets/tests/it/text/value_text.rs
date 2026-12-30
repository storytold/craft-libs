//! An app's own text for a number (`ValueText`): on a number field and for an area.

use super::hooks::{focused, press, shown_text, typed};
use craft_behavior::{TextCx, ValueText};
use craft_ui::contract::{Bind, Change, Props as _, Role, Show as _, Sizing};
use craft_ui::form::{SliderField, SliderFieldLayout};
use craft_ui::runtime::env::{Overrides, UnitKind, with_env};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers};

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

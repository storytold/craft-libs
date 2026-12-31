//! A settings form with a section inside: its fields share one label column, the section's fields included.

use craft_behavior::Mixed;
use craft_ui::choice::{Checkbox, Segmented};
use craft_ui::contract::{
    Bind, Change, Entry, FormLabelColumn, LabelKind, LabelScheme, LeastWidth, Props as _, Scroll, Show as _, ShowContainer as _, SideLabel, Sizing,
};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::with_env;
use craft_ui::sections::Section;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{LinkedFields, LinkedLayout, NumberField};
use egui::{Ui, Vec2};

fn slider(ui: &mut Ui, label: &'static str) {
    Field::new(label).show(ui, |ui, _| {
        SliderField::new(label, Bind::given(50.0), 0.0..=100.0).layout(SliderFieldLayout::Inline).step(1.0).unit("%").show(ui);
    });
}

/// A form whose first field has a narrower least control than the sliders after it, in a scrolling body.
fn form(ui: &mut Ui) {
    Stack::new().label("Panel").fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
        FieldGroup::new("Settings").show(ui, |ui, _| {
            Field::new("Mode:").show(ui, |ui, _| {
                Select::new("Mode:", Bind::given(0), &[Entry::new(0, "Black and White"), Entry::new(1, "Color")]).show(ui);
            });
            slider(ui, "Threshold");
            Section::new("Advanced").open(Bind::given(true)).show(ui, |ui, _| {
                slider(ui, "Paths");
                Field::new("Method:").show(ui, |ui, _| {
                    Segmented::new("Method:", Bind::given(0), &[Entry::new(0, "Abutting"), Entry::new(1, "Overlapping")]).show(ui);
                });
                Field::new("Create:").show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        Checkbox::new(Bind::given(true)).label("Fills").show(ui);
                        Checkbox::new(Bind::given(false)).label("Strokes").show(ui);
                    });
                });
            });
        });
    });
}

/// Regression: a field measured before a wider control of its group had reported left its own least control out of the
/// measure, and the real run, which knew the group's widest, reported it. The group measured again in every third
/// frame, and a window that showed it kept drawing. The narrow rooms stack the sliders under their labels; the wide one
/// has them beside.
#[trial]
fn a_settled_form_runs_one_pass_a_frame_at_every_width() {
    for width in [200.0, 240.0, 260.0, 360.0] {
        assert_settles(form, width);
    }
}

/// Asserts that `show` in a room `width` wide comes to rest: one pass a frame, and no further frame asked for.
#[track_caller]
fn assert_settles(show: fn(&mut Ui), width: f32) -> Fixture {
    let mut fixture = Fixture::new(show);
    fixture.room(Vec2::new(width, 420.0));
    for _ in 0..6 {
        fixture.frame(Vec::new());
    }
    let passes: Vec<usize> = (0..6).map(|_| fixture.frame(Vec::new()).passes()).collect();
    assert_eq!(passes, [1; 6], "a form {width} wide settles");
    assert!(!fixture.repaint_requested(), "a settled form {width} wide asks for no frame");
    fixture
}

/// Composites with a link toggle, with number fields, sliders and scales, and a field below them settle as their
/// captions share a column.
#[trial]
fn a_form_with_linked_fields_settles() {
    fn linked(ui: &mut Ui, name: &'static str, layout: LinkedLayout) {
        LinkedFields::new(name, Bind::given(Mixed::each([Some(12.0), Some(24.0)])), Bind::given(false))
            .captions(["Height", "Width"])
            .layout(layout)
            .range(0.01..=1000.0)
            .scales([12.0, 24.0], ["Scale Height".into(), "Scale Width".into()])
            .show(ui);
    }

    for width in [240.0, 320.0, 480.0] {
        assert_settles(
            |ui| {
                FieldGroup::new("Settings").show(ui, |ui, _| {
                    linked(ui, "Size", LinkedLayout::Column);
                    linked(ui, "Track", LinkedLayout::Sliders);
                    slider(ui, "Threshold");
                });
            },
            width,
        );
    }
}

/// The linked controls can need a narrower caption column than the select does, especially when the room is only
/// just wide enough for the linked controls and their captions.
#[trial]
fn linked_fields_and_a_following_field_align_in_a_settled_form() {
    static WIDE_NUMBERS: Change<NumberField<'static>> =
        NumberField::change("test.wide-linked-numbers", |field, _| field.least_width(LeastWidth::Points(180)));

    for width in [232.0, 248.0, 264.0, 360.0] {
        let fixture = assert_settles(
            |ui| {
                with_env(
                    ui,
                    |scope| {
                        scope.change(&WIDE_NUMBERS);
                        scope.values.set(FormLabelColumn::at_least(110.0));
                    },
                    |ui| {
                        FieldGroup::new("Settings").labels(LabelScheme::Form).show(ui, |ui, _| {
                            LinkedFields::new("Margins", Bind::given(Mixed::each([Some(12.0); 2])), Bind::given(true))
                                .captions(["Top", "Left"])
                                .layout(LinkedLayout::Column)
                                .linkable(false)
                                .sizing(Sizing::FillWidth)
                                .show(ui);
                            Field::new("Mode").show(ui, |ui, _| {
                                Select::new("Mode", Bind::given(0), &[Entry::new(0, "Color")]).box_width(LeastWidth::Points(70)).show(ui);
                            });
                        });
                    },
                );
            },
            width,
        );
        let control = |name| fixture.by_label(name).expect("the caption names a control").rect;
        let edge = control("Mode").min.x;
        for name in ["Top", "Left", "Mode"] {
            let rect = control(name);
            let caption = fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == name).expect("the caption is painted").rect;
            assert!(
                caption.max.x <= rect.min.x + 0.5 && caption.max.y > rect.min.y && caption.min.y < rect.max.y,
                "{name} is beside its control at width {width}: {caption:?} {rect:?}"
            );
            assert!((rect.min.x - edge).abs() <= 0.5, "{name} starts at the control column at width {width}: {rect:?} {edge}");
        }
    }
}

/// A field without a visible label that comes first is measured before any caption gave the column a width. The caption
/// after it can leave its control no room beside the column.
#[trial]
fn a_form_whose_first_field_has_a_hidden_label_settles() {
    for width in [200.0, 240.0, 280.0, 320.0, 480.0] {
        assert_settles(
            |ui| {
                FieldGroup::new("Settings").show(ui, |ui, _| {
                    Field::new("Amount").side(SideLabel::new().kind(LabelKind::Hidden)).show(ui, |ui, _| {
                        SliderField::new("Amount", Bind::given(50.0), 0.0..=100.0).layout(SliderFieldLayout::Inline).show(ui);
                    });
                    Field::new("Corner radius").show(ui, |ui, _| {
                        Select::new("Corner radius", Bind::given(0), &[Entry::new(0, "Small")]).show(ui);
                    });
                });
            },
            width,
        );
    }
}

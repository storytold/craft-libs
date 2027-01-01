//! The label scheme a container sets: a form's rows and an inspector's rows, and the captions of a bar.

use craft_ui::bars::{Bar, BarKind};
use craft_ui::choice::{Checkbox, Radio, RadioGroup};
use craft_ui::contract::{
    Bind, Entry, FieldLayout, FormControls, GlyphColon, GlyphLabel, InspectorLabelColumn, LabelGap, LabelKind, LabelScheme, Props as _, Show as _,
    ShowContainer as _, SideLabel, Sizing,
};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{HexField, NumberField, TextField};
use egui::{Rect, Ui, Vec2};

const SHORT: &str = "Size";
const LONG: &str = "Corner radius";
/// How far two edges may differ and still line up, in points.
const SLACK: f32 = 0.5;

/// Two fields of different caption lengths in a group under `scheme`.
fn rows(scheme: LabelScheme) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Shape").labels(scheme).show(ui, |ui, _| {
            for name in [SHORT, LONG] {
                Field::new(name).show(ui, |ui, _| {
                    NumberField::new(name, Bind::given(Some(8.0))).show(ui);
                });
            }
        });
    });
    fixture.settle();
    fixture
}

fn colons(fixture: &Fixture) -> usize {
    fixture.texts().iter().filter(|run| run.text.trim() == ":").count()
}

fn caption(fixture: &Fixture, text: &str) -> Rect {
    fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text:?} is painted"))
}

fn control(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("{name:?} names its control")).rect
}

/// A form sets each caption against its control with a colon and keeps the control's width; an inspector starts each
/// caption at the row's start with no colon and lets the control fill the rest of the row.
#[trial]
fn a_form_and_an_inspector_lay_out_the_same_rows_their_own_way() {
    let form = rows(LabelScheme::Form);
    assert_eq!(colons(&form), 2, "a form's captions end with a colon");
    assert!(caption(&form, SHORT).min.x > caption(&form, LONG).min.x + SLACK, "a form's shorter caption sits against its control");
    let kept = control(&form, SHORT);

    let inspector = rows(LabelScheme::Inspector);
    assert_eq!(colons(&inspector), 0, "an inspector's captions take no colon");
    assert!((caption(&inspector, SHORT).min.x - caption(&inspector, LONG).min.x).abs() <= SLACK, "an inspector's captions start at the row's start");
    let (short, long) = (control(&inspector, SHORT), control(&inspector, LONG));
    assert!((short.min.x - long.min.x).abs() <= SLACK, "the controls share one column: {short:?} {long:?}");
    assert!(short.width() > kept.width() + SLACK, "an inspector's control fills the row, a form's keeps its width: {short:?} {kept:?}");
}

/// Under `LabelGap::Section` an inspector's controls stand farther from the widest caption than under the default
/// gap, so a readout's value does not run into its name.
#[trial]
fn a_section_label_gap_sets_the_controls_apart_from_the_widest_caption() {
    let gap = |wide: LabelGap| {
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(wide);
                },
                |ui| {
                    FieldGroup::new("Shape").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                        for name in [SHORT, LONG] {
                            Field::new(name).show(ui, |ui, _| {
                                NumberField::new(name, Bind::given(Some(8.0))).show(ui);
                            });
                        }
                    })
                },
            );
        });
        fixture.settle();
        control(&fixture, LONG).min.x - caption(&fixture, LONG).max.x
    };
    let (inline, section) = (gap(LabelGap::Inline), gap(LabelGap::Section));
    assert!(inline >= 0.0, "the control follows its caption: {inline}");
    assert!(section > inline + SLACK, "the section gap sets the control farther off: {section} against {inline}");
}

/// The rows of one group can have different gaps after their captions. The column keeps the widest caption's width in
/// every room, also in one that fits each row at its own gap but not the widest control at the widest gap.
#[trial]
fn rows_with_different_label_gaps_keep_one_column() {
    let start = |width: f32| {
        let mut fixture = Fixture::new(|ui| {
            FieldGroup::new("Shape").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                Field::new(SHORT).show(ui, |ui, _| {
                    SliderField::new(SHORT, Bind::given(50.0), 0.0..=100.0).layout(SliderFieldLayout::Inline).show(ui);
                });
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(LabelGap::Section);
                    },
                    |ui| {
                        Field::new(LONG).show(ui, |ui, _| {
                            NumberField::new(LONG, Bind::given(Some(8.0))).show(ui);
                        });
                    },
                );
            });
        });
        fixture.room(Vec2::new(width, 200.0));
        fixture.settle();
        let slider = control(&fixture, SHORT);
        let beside = slider.min.y < caption(&fixture, SHORT).max.y;
        (control(&fixture, LONG).min.x, beside.then_some(slider.min.x))
    };
    let (wide, slider) = start(500.0);
    assert!(slider.is_some_and(|slider| slider + SLACK < wide), "the row with the wider gap starts further off: {slider:?} against {wide}");
    let mut stacked = 0;
    for width in (240..=360).step_by(3) {
        let (at, slider_at) = start(width as f32);
        assert!((at - wide).abs() <= SLACK, "the control starts at {at} in a room {width} wide, at {wide} in a wide one");
        match slider_at {
            Some(at) => assert!((at - slider.unwrap_or_default()).abs() <= SLACK, "the slider starts at {at} in a room {width} wide, not {slider:?}"),
            None => stacked += 1,
        }
    }
    assert!((1..41).contains(&stacked), "the rooms hold both a stacked slider and one beside its label: {stacked} of 41 stack it");
}

/// A slider that stacks because of its own wider gap keeps the column at the widest caption's width for the rows with a
/// narrower gap, also where that caption takes more than half the room.
#[trial]
fn a_row_that_stacks_at_its_own_gap_keeps_the_column_whole() {
    const WIDEST: &str = "Corner radius of every selected shape and text frame";
    let start = |width: f32| {
        let mut fixture = Fixture::new(|ui| {
            FieldGroup::new("Shape").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                Field::new(WIDEST).show(ui, |ui, _| {
                    NumberField::new(WIDEST, Bind::given(Some(8.0))).show(ui);
                });
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(LabelGap::Section);
                    },
                    |ui| {
                        Field::new(SHORT).show(ui, |ui, _| {
                            SliderField::new(SHORT, Bind::given(50.0), 0.0..=100.0).layout(SliderFieldLayout::Inline).show(ui);
                        });
                    },
                );
            });
        });
        fixture.room(Vec2::new(width, 200.0));
        fixture.settle();
        let stacked = control(&fixture, SHORT).min.y >= caption(&fixture, SHORT).max.y;
        (control(&fixture, WIDEST).min.x, stacked)
    };
    let (wide, stacked) = start(1200.0);
    assert!(!stacked, "the slider sits beside its label in a wide room");
    // The rooms around the narrowest one that holds the caption and the slider side by side.
    let rooms: Vec<(f32, bool)> = (0..40).map(|step| start(wide + 160.0 + 3.0 * step as f32)).collect();
    assert!(rooms.iter().any(|(_, stacked)| *stacked), "the slider stacks in a narrow room: {rooms:?}");
    assert!(rooms.iter().any(|(_, stacked)| !*stacked), "the slider sits beside its label in a wider room: {rooms:?}");
    for (at, _) in rooms.iter().filter(|(_, stacked)| *stacked) {
        assert!((at - wide).abs() <= SLACK, "beside a stacked slider the control starts at {at}, not at {wide}");
    }
}

/// An inline form sets each caption at the row's start with a colon, its control right after it at its own width: the
/// controls share no column.
#[trial]
fn an_inline_form_sets_each_control_right_after_its_caption() {
    let form = rows(LabelScheme::Form);
    let inline = rows(LabelScheme::Inline);
    assert_eq!(colons(&inline), 2, "an inline form's captions end with a colon");
    assert!((caption(&inline, SHORT).min.x - caption(&inline, LONG).min.x).abs() <= SLACK, "the captions start at the row's start");
    let (short, long) = (control(&inline, SHORT), control(&inline, LONG));
    assert!(short.min.x + SLACK < long.min.x, "no shared column: the short caption's control comes first: {short:?} {long:?}");
    assert!((short.width() - control(&form, SHORT).width()).abs() <= SLACK, "the control keeps its width");
}

fn glyph_field(ui: &mut Ui) {
    let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("X")));
    Field::new("Horizontal position").side(side).show(ui, |ui, _| {
        NumberField::new("Horizontal position", Bind::given(Some(10.0))).show(ui);
    });
}

/// In a bar every caption ends with a colon, a glyph's as well ("X:"); elsewhere a glyph takes none.
#[trial]
fn a_glyph_caption_takes_a_colon_in_a_bar_only() {
    let mut bar = Fixture::new(|ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| glyph_field(ui));
    });
    bar.settle();
    assert_eq!(colons(&bar), 1, "the glyph caption in a bar ends with a colon");
    let colon = bar.texts().iter().find(|run| run.text.trim() == ":").map(|run| run.rect).unwrap_or(Rect::NOTHING);
    let field = control(&bar, "Horizontal position");
    assert!(
        colon.min.x >= caption(&bar, "X").max.x - SLACK && colon.max.x <= field.min.x + SLACK,
        "the colon follows the glyph, clear of the control: {colon:?} {field:?}"
    );
    let mut plain = Fixture::new(glyph_field);
    plain.settle();
    assert_eq!(colons(&plain), 0, "a glyph caption outside a bar takes no colon");
}

/// Under `GlyphColon::Form` a glyph caption takes a form's colon as a word label does ("X:"), and a glyph that is a mark
/// of its own keeps the bar's rule: the "#" before a hex value stays bare. Without it, neither takes one.
#[trial]
fn a_glyph_caption_takes_a_forms_colon_under_the_form_rule_and_the_hex_hash_does_not() {
    let form = |rule: Option<GlyphColon>| {
        let mut fixture = Fixture::new(|ui| {
            FieldGroup::new("Transform").labels(LabelScheme::Form).show(ui, |ui, _| {
                Field::new("Horizontal position").side(SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::caption("X")))).show(ui, |ui, _| {
                    NumberField::new("Horizontal position", Bind::given(Some(10.0))).show(ui);
                });
                Field::new("Hex color").side(HexField::hash_label_in(ui)).show(ui, |ui, _| {
                    HexField::hex("Hex color", Bind::given(craft_theme::Rgba([0x33, 0x66, 0x99, 0xff]))).show(ui);
                });
            });
        });
        if let Some(rule) = rule {
            fixture.root_value(rule);
        }
        fixture.settle();
        fixture
    };
    assert_eq!(colons(&form(None)), 0, "by default a glyph takes no colon outside a bar");
    let opted = form(Some(GlyphColon::Form));
    assert_eq!(colons(&opted), 1, "only the caption takes the colon; the hash stays bare");
    let colon = opted.texts().iter().find(|run| run.text.trim() == ":").map(|run| run.rect).unwrap_or(Rect::NOTHING);
    let field = control(&opted, "Horizontal position");
    assert!(
        colon.min.x >= caption(&opted, "X").max.x - SLACK && colon.max.x <= field.min.x + SLACK && field.y_range().contains(colon.center().y),
        "the colon follows the X, clear of its field: {colon:?} {field:?}"
    );
}

/// A check box row of a form starts its box in the control column, where the rows labelled beside it start their
/// controls, whether the check box carries its label or a field's label follows it. In an inspector, in a form with no
/// labelled row, and as a radio group's member, it stays at the row's start.
#[trial]
fn a_forms_check_box_row_starts_in_the_control_column() {
    let check = |scheme: LabelScheme, labelled: bool| {
        let mut fixture = Fixture::new(move |ui| {
            FieldGroup::new("Export").labels(scheme).show(ui, |ui, _| {
                if labelled {
                    Field::new(LONG).show(ui, |ui, _| {
                        NumberField::new(LONG, Bind::given(Some(8.0))).show(ui);
                    });
                }
                Checkbox::new(Bind::given(true)).label("Embed Color Profile").show(ui);
                Field::new("Snap to grid").layout(FieldLayout::After).show(ui, |ui, _| {
                    Checkbox::new(Bind::given(true)).show(ui);
                });
                RadioGroup::new("Artboards", Bind::given(true)).show(ui, |ui, _| {
                    Radio::new(true).label("All").show(ui);
                });
            });
        });
        fixture.settle();
        let boxed = fixture.by_label("Embed Color Profile").expect("the check box").rect;
        let fielded = fixture.by_label("Snap to grid").expect("the field's check box").rect;
        let text = |name: &str| fixture.texts().iter().find(|run| run.text == name).map(|run| run.rect).expect("the label is painted");
        let texts = (text("Embed Color Profile"), text("Snap to grid"));
        let field = labelled.then(|| fixture.by_label(LONG).expect("the field").rect);
        let radio = fixture.by_label("All").expect("the radio button").rect;
        (boxed, fielded, texts, field, radio)
    };
    let (form, fielded, (text, field_text), field, radio) = check(LabelScheme::Form, true);
    let field = field.expect("the labelled row");
    assert!(radio.min.x < field.min.x - SLACK, "a radio group's member stays at the row's start: {radio:?}");
    assert!((form.min.x - field.min.x).abs() <= SLACK, "a form's check box starts at the control edge: {form:?} {field:?}");
    assert!((fielded.min.x - field.min.x).abs() <= SLACK, "a field's check box starts at the control edge: {fielded:?} {field:?}");
    assert!(text.min.x > form.min.x && field_text.min.x > fielded.min.x, "each label follows its box: {text:?} {field_text:?}");
    let (inspector, fielded, _, field, _) = check(LabelScheme::Inspector, true);
    let field = field.expect("the labelled row");
    assert!(inspector.min.x < field.min.x - SLACK, "an inspector's check box stays at the row's start");
    assert!((fielded.min.x - inspector.min.x).abs() <= SLACK, "so does an inspector's field check box: {fielded:?}");
    let (alone, fielded, _, _, _) = check(LabelScheme::Form, false);
    assert!((alone.min.x - inspector.min.x).abs() <= SLACK, "with no labelled row the box stays at the row's start: {alone:?}");
    assert!((fielded.min.x - inspector.min.x).abs() <= SLACK, "and so does a field's: {fielded:?}");
}

/// A field as wide as its content (`Sizing::Content`) in an inspector group keeps its control whole when a longer label
/// later in the group widens the label column: the field grows by the column, so its control starts where the other
/// rows' controls start and nothing paints it under a clip that cuts it.
#[trial]
fn a_content_wide_field_grows_with_its_groups_label_column() {
    let mut fixture = Fixture::new(|ui| {
        FieldGroup::new("Transition").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            Field::new(SHORT).sizing(Sizing::Content).show(ui, |ui, _| {
                Checkbox::new(Bind::given(true)).sizing(Sizing::Content).show(ui);
            });
            Field::new(LONG).show(ui, |ui, _| {
                NumberField::new(LONG, Bind::given(Some(8.0))).show(ui);
            });
        });
    });
    fixture.settle();
    let (check, number) = (control(&fixture, SHORT), control(&fixture, LONG));
    assert!((check.min.x - number.min.x).abs() <= SLACK, "the check box starts in the group's control column: {check:?} {number:?}");
    let shapes = fixture.frame_clipped_shapes();
    let cut =
        shapes.iter().filter(|(_, shape)| check.intersects(shape.visual_bounding_rect())).find(|(clip, _)| !clip.expand(SLACK).contains_rect(check));
    assert!(cut.is_none(), "the check box {check:?} paints under a clip that cuts it: {cut:?}");
}

/// Under `FormControls::Fill` a form's select and text field fill the width their captions leave, so they end at one
/// edge past where they ended on their own; a number field keeps its own width. An inspector's rows are the same either
/// way.
#[trial]
fn form_controls_fill_widens_a_forms_word_controls_and_keeps_its_number_fields() {
    let form = |scheme: LabelScheme, controls: FormControls| {
        let mut fixture = Fixture::new(move |ui| {
            let formats = [Entry::new(0u8, "H.264"), Entry::new(1, "HEVC")];
            FieldGroup::new("Export").labels(scheme).show(ui, |ui, _| {
                Field::new("File Name").show(ui, |ui, _| {
                    TextField::new("File Name", Bind::given(String::from("Main Edit"))).show(ui);
                });
                Field::new("Format").show(ui, |ui, _| {
                    Select::new("Format", Bind::given(0u8), &formats).show(ui);
                });
                Field::new(SHORT).show(ui, |ui, _| {
                    NumberField::new(SHORT, Bind::given(Some(8.0))).show(ui);
                });
            });
        });
        fixture.root_value(controls);
        fixture.settle();
        (control(&fixture, "File Name"), control(&fixture, "Format"), control(&fixture, SHORT))
    };
    let (own_name, own_format, own_number) = form(LabelScheme::Form, FormControls::Own);
    let (name, format, number) = form(LabelScheme::Form, FormControls::Fill);
    assert!(name.width() > own_name.width() + SLACK && format.width() > own_format.width() + SLACK, "the word controls widen: {name:?} {format:?}");
    assert!((name.max.x - format.max.x).abs() <= SLACK, "they end at one edge: {name:?} {format:?}");
    assert!((number.width() - own_number.width()).abs() <= SLACK, "the number field keeps its width: {number:?} {own_number:?}");
    let inspector = form(LabelScheme::Inspector, FormControls::Own);
    assert_eq!(form(LabelScheme::Inspector, FormControls::Fill), inspector, "an inspector's rows do not change");
}

/// The x where an inspector's controls start, its group's labels `names` under `column`, in a room 360 wide; a form
/// group with the same labels under the same value as well.
fn controls_start(column: InspectorLabelColumn, scheme: LabelScheme, names: &'static [&'static str]) -> f32 {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(column);
            },
            |ui| {
                FieldGroup::new("Shape").labels(scheme).show(ui, |ui, _| {
                    for name in names {
                        Field::new(*name).show(ui, |ui, _| {
                            NumberField::new(*name, Bind::given(Some(8.0))).show(ui);
                        });
                    }
                });
            },
        );
    });
    fixture.room(egui::vec2(360.0, 300.0)).settle();
    control(&fixture, names[0]).min.x
}

/// By default an inspector's label column is as wide as its widest shown label, so its controls move with the labels
/// shown. `InspectorLabelColumn::at_least` keeps the column at least that wide, so the controls hold one place whether
/// the long label shows or not; a form ignores it.
#[trial]
fn an_inspector_label_column_floor_holds_its_controls_in_place() {
    let measured = InspectorLabelColumn::MEASURED;
    let (short, both) =
        (controls_start(measured, LabelScheme::Inspector, &[SHORT]), controls_start(measured, LabelScheme::Inspector, &[SHORT, LONG]));
    assert!(both > short + SLACK, "by default the column follows the widest shown label: {short} vs {both}");

    let floor = InspectorLabelColumn::at_least(120.0);
    let (short, both) = (controls_start(floor, LabelScheme::Inspector, &[SHORT]), controls_start(floor, LabelScheme::Inspector, &[SHORT, LONG]));
    assert!((short - both).abs() <= SLACK, "under a floor the controls hold their place: {short} vs {both}");
    assert!(short >= 120.0, "the column is at least the floor wide: the controls start at {short}");

    let form = controls_start(InspectorLabelColumn::MEASURED, LabelScheme::Form, &[SHORT]);
    let floored_form = controls_start(floor, LabelScheme::Form, &[SHORT]);
    assert!((form - floored_form).abs() <= SLACK, "a form keeps its column: {form} vs {floored_form}");
}

/// `FormLabelColumn::at_least` keeps a form's caption column at least that wide; an inspector ignores it.
#[trial]
fn a_form_caption_column_floor_moves_its_controls_out() {
    let start = |floor: craft_ui::contract::FormLabelColumn, scheme: LabelScheme| {
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(floor);
                },
                |ui| {
                    FieldGroup::new("Shape").labels(scheme).show(ui, |ui, _| {
                        Field::new(SHORT).show(ui, |ui, _| {
                            NumberField::new(SHORT, Bind::given(Some(8.0))).show(ui);
                        });
                    });
                },
            );
        });
        fixture.room(egui::vec2(360.0, 300.0)).settle();
        control(&fixture, SHORT).min.x
    };
    let measured = craft_ui::contract::FormLabelColumn::MEASURED;
    let floor = craft_ui::contract::FormLabelColumn::at_least(140.0);
    assert!(start(measured, LabelScheme::Form) < 140.0, "a short caption leaves a narrow column");
    assert!(start(floor, LabelScheme::Form) >= 140.0, "the floor widens the form's column");
    assert!((start(measured, LabelScheme::Inspector) - start(floor, LabelScheme::Inspector)).abs() <= SLACK, "an inspector keeps its column");
}

/// A form's two rows with the captions placed by `align` and, with `bare`, no colon.
fn aligned(align: craft_ui::contract::CaptionAlign, bare: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(align);
                if bare {
                    overrides.values.set(craft_ui::contract::CaptionColon::Bare);
                }
            },
            |ui| {
                FieldGroup::new("Shape").labels(LabelScheme::Form).show(ui, |ui, _| {
                    for name in [SHORT, LONG] {
                        Field::new(name).show(ui, |ui, _| {
                            NumberField::new(name, Bind::given(Some(8.0))).show(ui);
                        });
                    }
                });
            },
        );
    });
    fixture.settle();
    fixture
}

/// A form's captions stand against their controls by default, centred in the column under `CaptionAlign::Centre` and at
/// the row's start under `CaptionAlign::Start`; `CaptionColon::Bare` drops their colons. The controls keep one column.
#[trial]
fn a_forms_captions_follow_their_alignment_and_colon() {
    use craft_ui::contract::CaptionAlign;
    let start = aligned(CaptionAlign::Start, false);
    assert!((caption(&start, SHORT).min.x - caption(&start, LONG).min.x).abs() <= SLACK, "the captions start together");
    assert_eq!(colons(&start), 2, "and keep their colons");
    let centre = aligned(CaptionAlign::Centre, true);
    assert_eq!(colons(&centre), 0, "bare captions take no colon");
    let (short, long) = (caption(&centre, SHORT), caption(&centre, LONG));
    assert!((short.center().x - long.center().x).abs() <= 1.0, "centred captions share a middle: {short:?} {long:?}");
    let end = aligned(CaptionAlign::End, false);
    assert!(caption(&end, SHORT).min.x > caption(&end, LONG).min.x + SLACK, "the default stands the shorter caption against its control");
    let (one, two) = (control(&centre, SHORT), control(&centre, LONG));
    assert!((one.min.x - two.min.x).abs() <= SLACK, "the controls share one column: {one:?} {two:?}");
}

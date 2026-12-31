//! A settings form with a section inside: its fields share one label column, the section's fields included.

use craft_behavior::Mixed;
use craft_ui::choice::{Checkbox, Segmented};
use craft_ui::contract::{
    Bind, Bracket, Change, Entry, FormLabelColumn, LabelKind, LabelScheme, LeastWidth, Props as _, Scroll, Show as _, ShowContainer as _, SideLabel,
    Sizing,
};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::with_env;
use craft_ui::sections::Section;
use craft_ui::testing::{Fixture, is_measuring, trial};
use craft_ui::text::{LinkedFields, LinkedLayout, NumberField, link_toggle};
use egui::{Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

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

/// Regression: a caption that wraps in the shared column answered the measure with one line until the label step had
/// decided that it wraps, so the form dropped its kept measure in every third frame. Here the caption is wider than half
/// the room, which the column never passes.
#[trial]
fn a_form_whose_caption_is_wider_than_half_the_room_settles() {
    for width in [160.0, 200.0, 240.0] {
        assert_settles(
            |ui| {
                FieldGroup::new("Settings").labels(LabelScheme::Form).show(ui, |ui, _| {
                    Field::new("Corner radius of all the selected shapes").show(ui, |ui, _| {
                        Select::new("Corner radius", Bind::given(0), &[Entry::new(0, "Small")]).box_width(LeastWidth::Points(60)).show(ui);
                    });
                });
            },
            width,
        );
    }
}

/// The linked fields' wide controls cap the column below the first field's caption, which wraps there.
#[trial]
fn a_form_whose_long_caption_wraps_above_wide_linked_fields_settles() {
    static WIDE_NUMBERS: Change<NumberField<'static>> =
        NumberField::change("test.wide-linked-numbers-after", |field, _| field.least_width(LeastWidth::Points(180)));

    for width in [260.0, 300.0, 340.0] {
        assert_settles(
            |ui| {
                with_env(
                    ui,
                    |scope| {
                        scope.change(&WIDE_NUMBERS);
                    },
                    |ui| {
                        FieldGroup::new("Settings").labels(LabelScheme::Form).show(ui, |ui, _| {
                            Field::new("Corner radius of all").show(ui, |ui, _| {
                                Select::new("Corner radius of all", Bind::given(0), &[Entry::new(0, "Small")])
                                    .box_width(LeastWidth::Points(70))
                                    .show(ui);
                            });
                            LinkedFields::new("Margins", Bind::given(Mixed::each([Some(12.0); 2])), Bind::given(true))
                                .captions(["Top", "Left"])
                                .layout(LinkedLayout::Column)
                                .linkable(false)
                                .sizing(Sizing::FillWidth)
                                .show(ui);
                        });
                    },
                );
            },
            width,
        );
    }
}

/// A field with a long caption above two linked fields with wide number boxes and a link toggle.
fn form_with_linked_cells(ui: &mut Ui, layout: LinkedLayout) {
    static WIDE_NUMBERS: Change<NumberField<'static>> =
        NumberField::change("test.wide-linked-numbers-in-cells", |field, _| field.least_width(LeastWidth::Points(180)));

    with_env(
        ui,
        |scope| {
            scope.change(&WIDE_NUMBERS);
        },
        |ui| {
            FieldGroup::new("Settings").labels(LabelScheme::Form).show(ui, |ui, _| {
                Field::new("Corner radius of all").show(ui, |ui, _| {
                    Select::new("Corner radius of all", Bind::given(0), &[Entry::new(0, "Small")]).box_width(LeastWidth::Points(70)).show(ui);
                });
                LinkedFields::new("Margins", Bind::given(Mixed::each([Some(12.0); 2])), Bind::given(true))
                    .captions(["Top", "Left"])
                    .layout(layout)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
            });
        },
    );
}

/// The captions of linked fields share the column of the fields around in every room whose cells hold a caption beside
/// its number box: the column leaves the link toggle its room, and with two columns of cells it fits the narrower cell.
#[trial]
fn linked_controls_in_cells_line_up_with_the_other_fields() {
    let column: fn(&mut Ui) = |ui| form_with_linked_cells(ui, LinkedLayout::Column);
    let columns: fn(&mut Ui) = |ui| form_with_linked_cells(ui, LinkedLayout::Columns);
    let rooms = [(column, [264.0, 290.0, 330.0, 420.0]), (columns, [510.0, 560.0, 640.0, 760.0])];
    for (form, widths) in rooms {
        for width in widths {
            let fixture = assert_settles(form, width);
            let start = |name| fixture.by_label(name).expect("the caption names a control").rect.min.x;
            let (field, linked) = (start("Corner radius of all"), start("Top"));
            assert!((field - linked).abs() <= 0.5, "the linked field starts at {linked}, the field above it at {field}, in a room {width} wide");
        }
    }
}

/// In a room too narrow for a linked caption beside its number box, the linked fields leave the column to the other
/// fields: it is wider there than in a room where it makes way for them.
#[trial]
fn a_linked_cell_too_narrow_for_its_caption_does_not_narrow_the_column() {
    let start = |width: f32| {
        let fixture = assert_settles(|ui| form_with_linked_cells(ui, LinkedLayout::Column), width);
        fixture.by_label("Corner radius of all").expect("the caption names a control").rect.min.x
    };
    let (narrow, wider) = (start(228.0), start(264.0));
    assert!(narrow > wider, "the control starts at {narrow} in the narrow room, at {wider} in the wider one");
}

#[trial]
fn a_form_with_a_linked_cell_narrower_than_its_control_settles() {
    static WIDE_NUMBERS: Change<NumberField<'static>> =
        NumberField::change("test.wide-numbers-in-mixed-cells", |field, _| field.least_width(LeastWidth::Points(180)));

    assert_settles(
        |ui| {
            with_env(
                ui,
                |scope| {
                    scope.change(&WIDE_NUMBERS);
                    scope.values.set(FormLabelColumn::at_least(140.0));
                },
                |ui| {
                    FieldGroup::new("Settings").labels(LabelScheme::Form).show(ui, |ui, _| {
                        for (name, captions, layout) in
                            [("Size", ["Height", "Width"], LinkedLayout::Column), ("Margins", ["Top", "Left"], LinkedLayout::Columns)]
                        {
                            LinkedFields::new(name, Bind::given(Mixed::each([Some(12.0); 2])), Bind::given(false))
                                .captions(captions)
                                .layout(layout)
                                .linkable(false)
                                .sizing(Sizing::FillWidth)
                                .show(ui);
                        }
                    });
                },
            );
        },
        300.0,
    );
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

/// A row of `tile_rows` as a pass showed it.
struct TileRow {
    caption: &'static str,
    rect: Rect,
    controls: Vec<Rect>,
}

/// What ran of `tile_rows`.
#[derive(Default)]
struct TileRows {
    /// The rows of the last pass.
    shown: RefCell<Vec<TileRow>>,
    /// The runs of the rows inside measuring runs.
    sweeps: Cell<usize>,
}

/// The rows of a form for the tile of a pattern: a width and a height beside their link toggle, a pair of pick lists, and
/// a number with the widest caption. The first rows read the shared column before the rows after them report to it, and
/// the pick lists leave the column once their caption goes above them, so a group of the rows takes several sweeps to
/// settle.
fn tile_rows(ui: &mut Ui, rows: &TileRows) {
    if is_measuring(ui.ctx()) {
        rows.sweeps.set(rows.sweeps.get() + 1);
    } else {
        rows.shown.borrow_mut().clear();
    }
    let row = |ui: &mut Ui, caption: &'static str, controls: &dyn Fn(&mut Ui) -> Vec<Rect>| {
        let field = Field::new(caption).show(ui, |ui, _| controls(ui));
        if !is_measuring(ui.ctx()) {
            rows.shown.borrow_mut().push(TileRow { caption, rect: field.output.rect, controls: field.inner.unwrap_or_default() });
        }
    };
    let number = |ui: &mut Ui, caption: &'static str| {
        row(ui, caption, &|ui| vec![NumberField::new(caption, Bind::given(Some(36.0))).show(ui).edit.response.rect]);
    };
    let pick = |ui: &mut Ui, name: &'static str, [first, second]: [&'static str; 2]| {
        Select::new(name, Bind::given(0), &[Entry::new(0, first), Entry::new(1, second)]).show(ui).response.rect
    };
    Row::new().bracket(Bracket::Unlinked).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            number(ui, "Width");
            number(ui, "Height");
        });
        link_toggle("Constrain proportions", Bind::given(false)).show(ui);
    });
    row(ui, "Overlap", &|ui| {
        let lists = Row::new().show(ui, |ui, _| {
            vec![pick(ui, "Horizontal", ["Left in Front", "Right in Front"]), pick(ui, "Vertical", ["Top in Front", "Bottom in Front"])]
        });
        lists.inner.unwrap_or_default()
    });
    number(ui, "Dim Copies to");
}

/// At every width, from the first frame at that width on, each row of the form is as high as its caption and its controls
/// as they show, so no control lies over a caption. The rows settle in at most three sweeps: the first finds the widest
/// caption, the second the rows whose caption goes above their controls beside it, and the third measures every row at
/// both. The form is at rest after that frame.
#[trial]
fn every_row_holds_its_caption_and_its_controls_at_every_width() {
    const SLACK: f32 = 0.5;

    let ran: Rc<TileRows> = Rc::default();
    let run = Rc::clone(&ran);
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Tile").show(ui, |ui, _| tile_rows(ui, &run));
    });
    for width in 160..=320_u16 {
        fixture.room(Vec2::new(f32::from(width), 420.0));
        for frame in 0..4 {
            let (passes, sweeps) = (fixture.frame(Vec::new()).passes(), ran.sweeps.take());
            if frame == 0 {
                assert!(sweeps <= 3, "the rows settle in {sweeps} sweeps at width {width}");
            } else {
                assert_eq!((passes, sweeps), (1, 0), "the form is at rest in frame {frame} at width {width}");
            }
            let rows = ran.shown.borrow();
            assert_eq!(rows.len(), 4, "every row shows at width {width}");
            let captions: Vec<Rect> = rows
                .iter()
                .map(|row| fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == row.caption).expect("the caption is painted").rect)
                .collect();
            for (row, caption) in rows.iter().zip(&captions) {
                for part in row.controls.iter().chain([caption]) {
                    assert!(
                        row.rect.expand(SLACK).contains_rect(*part),
                        "{} at {:?} holds {part:?} in frame {frame} at width {width}",
                        row.caption,
                        row.rect
                    );
                }
                for control in rows.iter().flat_map(|row| &row.controls) {
                    assert!(
                        !control.shrink(SLACK).intersects(*caption),
                        "no control lies over {} in frame {frame} at width {width}: {control:?} {caption:?}",
                        row.caption
                    );
                }
            }
        }
        assert!(!fixture.repaint_requested(), "a form {width} wide at rest asks for no frame");
    }
}

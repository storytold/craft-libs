//! A group's label column reaches the labelled rows of the plain containers inside it: a stack, a row, a nested
//! box. A nested group keeps its own column, and a field's control keeps its own labels. The value and unit columns
//! of content-sized number fields reach through a field's body.

use super::group::Group;
use super::kit::{Dial, Seen, Wide};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, ContainerProps, Entry, LabelScheme, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::UnitSelect;
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, Frames, last_pass_measuring_runs, trial};
use craft_ui::text::{NumberField, NumberPick, link_toggle};
use egui::{Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// How far two edges may differ and still line up, in points.
const SLACK: f32 = 0.5;

/// A long caption and controls with different least widths still share an edge without squeezing the wider control.
#[trial]
fn a_wrapping_label_column_leaves_room_for_each_controls_least_width() {
    for (room, name) in [(180.0, "A long caption that must wrap in the available column"), (140.0, "Some label")] {
        let wide = Rc::new(std::cell::Cell::new(Rect::NOTHING));
        let dial = Rc::new(RefCell::new(Seen::default()));
        let (held_wide, held_dial) = (wide.clone(), dial.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut value = 1.0;
            FieldGroup::new("Group").show(ui, |ui, cx| {
                let shown = cx.labelled(ui, "wide", name.into(), SideLabel::new(), Wide::new());
                held_wide.set(shown.rect);
                cx.labelled(ui, "dial", "Short".into(), SideLabel::new(), Dial::new(&mut value, &held_dial));
            });
        });
        fixture.room(Vec2::new(room, 300.0)).settle();
        let (wide, dial) = (wide.get(), dial.borrow().rect);
        let group = fixture.by_label("Group").expect("the group is shown").rect;
        assert!((wide.left() - dial.left()).abs() <= SLACK, "controls share the column edge: {wide:?} {dial:?}");
        assert!(dial.width() >= super::kit::SIZE.x - SLACK, "the wider control keeps its least width: {dial:?}");
        assert!(
            wide.right() <= group.right() + SLACK && dial.right() <= group.right() + SLACK,
            "the group holds both controls: {group:?} {wide:?} {dial:?}"
        );
        assert!(group.right() <= room + SLACK, "the group stays within the offered room: {group:?}");
    }
}

/// A field and a leaf in one label group keep the same placement when the shared column forces a stack.
#[trial]
fn a_field_and_leaf_in_a_stacked_group_both_stack() {
    let leaf = Rc::new(std::cell::Cell::new(Rect::NOTHING));
    let seen = leaf.clone();
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Group").show(ui, |ui, cx| {
            Field::new("A long field caption that cannot fit beside a control").show(ui, |ui, _| {
                NumberField::new("Number", Bind::given(Some(8.0))).show(ui);
            });
            let output = cx.labelled(ui, "leaf", "Other".into(), SideLabel::new(), Wide::new());
            seen.set(output.rect);
        });
    });
    fixture.room(Vec2::new(180.0, 300.0)).settle();
    let label = caption(&fixture, "Other");
    let leaf = leaf.get();
    assert!(label.bottom() <= leaf.top() + SLACK, "the leaf stacks with the field: {label:?} {leaf:?}");
}

fn number(ui: &mut egui::Ui, caption: &'static str) {
    Field::new(caption).show(ui, |ui, _| {
        NumberField::new(caption, Bind::given(Some(8.0))).show(ui);
    });
}

/// A field `caption` holding a content-sized number field over `range`, with `unit` after the number.
fn sized(ui: &mut egui::Ui, caption: &'static str, range: std::ops::RangeInclusive<f64>, unit: Option<UnitKind>) {
    Field::new(caption).show(ui, |ui, _| {
        let field = NumberField::new(caption, Bind::given(Some(8.0))).range(range.clone()).sizing(Sizing::Content);
        match unit {
            Some(unit) => field.unit_kind(unit),
            None => field,
        }
        .show(ui);
    });
}

fn control(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("{name:?} names its control")).rect
}

fn caption(fixture: &Fixture, text: &str) -> Rect {
    fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text:?} is painted"))
}

/// The rows directly in a group, in a stack inside it and in a row inside it share one control edge; a nested group
/// lines up its own rows; the labelled row inside a field's control reads no column.
#[trial]
fn a_groups_label_column_reaches_the_rows_of_its_plain_containers() {
    let mut fixture = Fixture::new(|ui| {
        FieldGroup::new("Outer").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            number(ui, "Size");
            Stack::new().show(ui, |ui, _| number(ui, "Corner radius"));
            Row::new().show(ui, |ui, _| {
                number(ui, "Width");
                Button::new("Link").show(ui);
            });
            FieldGroup::new("Inner").show(ui, |ui, _| number(ui, "X"));
            Field::new("Fill").show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| number(ui, "A"));
            });
        });
    });
    fixture.settle();
    let edge = control(&fixture, "Size").min.x;
    for name in ["Corner radius", "Width"] {
        let at = control(&fixture, name).min.x;
        assert!((at - edge).abs() <= SLACK, "{name:?} starts at the group's control edge: {at} {edge}");
    }
    let nested = control(&fixture, "X").min.x;
    assert!(nested < edge - SLACK, "a nested group's short label keeps its own column: {nested} {edge}");
    let inside = control(&fixture, "A").min.x - caption(&fixture, "A").min.x;
    let long = caption(&fixture, "Corner radius").width();
    assert!(inside < long - SLACK, "the field's own labelled row reads no group column: {inside} {long}");
}

/// A content-sized row holding a stack of labelled rows measures at the group's widest label: the member after the
/// stack starts clear of a wide control under a short label that measured before the long one.
#[trial]
fn a_row_after_a_stack_of_labelled_rows_clears_their_controls() {
    let mut frames = Frames::new();
    let wide = RefCell::new(Seen::default());
    let mut value = 1.0;
    let mut link = Rect::NOTHING;
    frames.idle(4, |ui| {
        Group::new(ContainerProps::new().label_column(true)).id_salt("held").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Stack::new().show(ui, |ui, cx| {
                    cx.labelled(ui, "short", "A".into(), SideLabel::new(), Dial::new(&mut value, &wide));
                    cx.labelled(ui, "long", "Hue and saturation".into(), SideLabel::new(), Button::new("OK"));
                });
                link = Button::new("Link").show(ui).response.rect;
            });
        });
    });
    let control = wide.borrow().rect;
    assert!(control.is_positive(), "the wide control is shown");
    assert!(link.min.x >= control.max.x - SLACK, "the row's next member starts clear of the wide control: {link:?} {control:?}");
}

/// A content-sized row of labelled rows that runs before the group's widest label measures at the group's final
/// column: its labels stay beside their controls, the member after them starts clear, and a settled frame measures
/// nothing again.
#[trial]
fn a_row_before_the_groups_widest_label_measures_at_its_final_column() {
    let mut fixture = Fixture::new(|ui| {
        FieldGroup::new("Image size").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    number(ui, "Width");
                    number(ui, "Height");
                });
                Button::new("Link").show(ui);
            });
            number(ui, "Resample method");
        });
    });
    fixture.settle();
    let (label, field) = (caption(&fixture, "Width"), control(&fixture, "Width"));
    assert!(label.max.x <= field.min.x + SLACK, "Width's label sits before its field: {label:?} {field:?}");
    assert!(label.center().y > field.min.y && label.center().y < field.max.y, "Width's label sits on its field's line: {label:?} {field:?}");
    let resample = control(&fixture, "Resample method").min.x;
    assert!((field.min.x - resample).abs() <= SLACK, "Width's field starts at the group's control edge: {} {resample}", field.min.x);
    let link = fixture.by_label("Link").expect("the link button is shown").rect;
    assert!(link.min.x >= field.max.x - SLACK, "the row's next member starts clear of the field: {link:?} {field:?}");
    fixture.frame(vec![]);
    let runs = last_pass_measuring_runs(fixture.ctx());
    assert!(runs.is_empty(), "a settled frame takes the kept measurements: {runs:?}");
}

/// Content-sized number fields share the widest value and the widest unit across the fields of a group: they end at
/// one edge and their units start at one place, "°" beside "%" and "-128" beside "100"; the same fields outside a
/// group keep their own widths.
#[trial]
fn content_sized_fields_line_up_their_values_and_units_across_a_group() {
    let mut fixture = Fixture::new(|ui| {
        FieldGroup::new("HSB").show(ui, |ui, _| {
            sized(ui, "Hue", 0.0..=360.0, Some(UnitKind::Degrees));
            sized(ui, "Saturation", 0.0..=100.0, Some(UnitKind::Percent));
        });
        FieldGroup::new("Lab").show(ui, |ui, _| {
            sized(ui, "L", 0.0..=100.0, None);
            sized(ui, "a", -128.0..=127.0, None);
        });
        Stack::new().show(ui, |ui, _| {
            sized(ui, "Lightness", 0.0..=100.0, None);
            sized(ui, "Green-red", -128.0..=127.0, None);
        });
    });
    fixture.settle();
    for (one, other) in [("Hue", "Saturation"), ("L", "a")] {
        let (one, other) = (control(&fixture, one), control(&fixture, other));
        assert!((one.max.x - other.max.x).abs() <= SLACK, "the fields of a group end at one edge: {one:?} {other:?}");
    }
    let (degrees, percent) = (caption(&fixture, "°"), caption(&fixture, "%"));
    assert!((degrees.min.x - percent.min.x).abs() <= SLACK, "the units start at one place: {degrees:?} {percent:?}");
    let (short, long) = (control(&fixture, "Lightness"), control(&fixture, "Green-red"));
    assert!(long.width() > short.width() + SLACK, "outside a group each field takes its own value: {short:?} {long:?}");
}

/// A field that measured before a wider value of a later field in its group shows at the group's width, and a
/// content-sized row around it makes room: the member after the row's stack starts clear of both fields. A field
/// directly in a content-sized group, with a presets chevron after its value, stays inside the group when a later
/// field's value is wider. A settled frame measures nothing again.
#[trial]
fn a_field_before_the_groups_widest_value_shows_at_its_width() {
    let presets = [Entry::new(NumberPick::Number(25.0), "25")];
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Channels").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    sized(ui, "L", 0.0..=100.0, None);
                    sized(ui, "a", -12800.0..=12700.0, None);
                });
                Button::new("Link").show(ui);
            });
        });
        Row::new().show(ui, |ui, _| {
            FieldGroup::new("View").show(ui, |ui, _| {
                NumberField::new("Zoom", Bind::given(Some(8.0))).range(0.0..=100.0).sizing(Sizing::Content).presets(&presets).show(ui);
                NumberField::new("Offset", Bind::given(Some(8.0))).range(-1_280_000.0..=1_270_000.0).sizing(Sizing::Content).show(ui);
            });
            Button::new("Fit").show(ui);
        });
    });
    fixture.settle();
    let (first, wide) = (control(&fixture, "L"), control(&fixture, "a"));
    assert!((first.max.x - wide.max.x).abs() <= SLACK, "the first field takes the later field's width: {first:?} {wide:?}");
    let link = fixture.by_label("Link").expect("the link button is shown").rect;
    assert!(link.min.x >= wide.max.x - SLACK, "the row's next member starts clear of the fields: {link:?} {wide:?}");
    let (group, zoom) = (fixture.by_label("View").expect("the group is shown").rect, control(&fixture, "Zoom"));
    assert!(zoom.max.x <= group.max.x + SLACK, "the field with a chevron stays inside its group: {zoom:?} {group:?}");
    fixture.frame(vec![]);
    let runs = last_pass_measuring_runs(fixture.ctx());
    assert!(runs.is_empty(), "a settled frame takes the kept measurements: {runs:?}");
}

/// A field `caption` holding a unit select, its select named "`caption` unit".
fn unit(ui: &mut egui::Ui, caption: &'static str, units: &[Entry<UnitKind>]) {
    Field::new(caption).show(ui, |ui, _| {
        UnitSelect::new(caption, Bind::given(Some(8.0)), Bind::given(UnitKind::Pixels), units).unit_label(format!("{caption} unit")).show(ui);
    });
}

/// In a content-sized form, the labelled rows of a stack inside a row (Image Size's Width and Height beside their
/// link) take the placement their measure took, at the form's final label column: each label sits beside its
/// controls, each control is as tall as a direct row's, and the next row starts under the one before. At 1x and 1.25x.
#[trial]
fn a_stack_of_labelled_rows_in_a_row_lays_out_as_it_measured() {
    for scale in [1.0, 1.25] {
        let units = [Entry::new(UnitKind::Pixels, "Pixels"), Entry::new(UnitKind::Percent, "Percent")];
        let mut fixture = Fixture::new(move |ui| {
            Row::new().show(ui, |ui, _| {
                FieldGroup::new("Image size").show(ui, |ui, _| {
                    number(ui, "Size");
                    Row::new().show(ui, |ui, _| {
                        Stack::new().show(ui, |ui, _| {
                            unit(ui, "Width", &units);
                            unit(ui, "Height", &units);
                        });
                        link_toggle("Link", Bind::given(true)).show(ui);
                    });
                    unit(ui, "Resolution", &units);
                    number(ui, "Canvas extension color");
                });
            });
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).pixels_per_point(scale);
        fixture.settle();
        let reference = control(&fixture, "Resolution");
        let mut above = f32::NEG_INFINITY;
        for name in ["Width", "Height", "Resolution"] {
            let (label, field, select) = (caption(&fixture, name), control(&fixture, name), control(&fixture, &format!("{name} unit")));
            for part in [field, select] {
                assert!(part.height() >= reference.height() - SLACK, "{name}'s controls are a full row tall at {scale}x: {part:?} {reference:?}");
            }
            assert!(label.max.x <= field.min.x + SLACK, "{name}'s label sits before its field at {scale}x: {label:?} {field:?}");
            assert!(
                label.min.y < field.max.y && label.max.y > field.min.y,
                "{name}'s label sits on its field's line at {scale}x: {label:?} {field:?}"
            );
            assert!(label.min.y >= above - SLACK, "{name}'s row starts under the row before at {scale}x: {label:?} {above}");
            above = field.max.y.max(select.max.y);
        }
        let link = fixture.by_label("Link").expect("the link toggle is shown").rect;
        let select = control(&fixture, "Width unit");
        assert!(link.min.x >= select.max.x - SLACK, "the link starts clear of the selects at {scale}x: {link:?} {select:?}");
    }
}

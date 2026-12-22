//! A row of controls that wraps at its width, under a hidden label or beside a label, and a button whose label wraps, in
//! a group whose label column widens after the row: the row takes the lines it shows at the group's final column.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, LabelKind, Props as _, Role, Show as _, ShowContainer as _, SideLabel, Sizing, WrapWidth};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Rect, Vec2};

/// How far two edges may differ and still line up, in points.
const SLACK: f32 = 0.5;

const STATUS: &str = "The status of the row runs on";
const LONG: &str = "Maximum number of layers";

fn rect(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("{name:?} is shown")).rect
}

fn caption(fixture: &Fixture, text: &str) -> Rect {
    fixture.texts().iter().find(|run| run.text.starts_with(text)).map(|run| run.rect).unwrap_or_else(|| panic!("{text:?} is painted"))
}

/// The group's first label is short and its widest comes last, so its wrapping rows are measured beside a narrower
/// column than the one they show at. At every width the next row starts under the wrapped row's last line, and some
/// width wraps both rows.
#[trial]
fn a_wrapping_row_in_a_label_group_takes_the_lines_it_shows() {
    let mut fixture = Fixture::new(|ui| {
        FieldGroup::new("Group").show(ui, |ui, _| {
            Field::new("W").show(ui, |ui, _| NumberField::new("W", Bind::given(Some(1.0))).show(ui));
            Field::new("Status").side(SideLabel::new().kind(LabelKind::Hidden)).show(ui, |ui, _| {
                Row::new().wrap(true).wrap_width(WrapWidth::Room).show(ui, |ui, _| {
                    Text::new(STATUS).show(ui);
                    Button::new("Use the same").show(ui);
                });
            });
            Field::new("Note").show(ui, |ui, _| {
                Row::new().wrap(true).wrap_width(WrapWidth::Room).show(ui, |ui, _| {
                    Button::new("First choice").show(ui);
                    Button::new("Second choice").show(ui);
                });
            });
            Field::new(LONG).show(ui, |ui, _| NumberField::new(LONG, Bind::given(Some(2.0))).show(ui));
        });
    });
    let (mut status_wrapped, mut note_wrapped) = (false, false);
    for room in (0..=32).map(|step| 200.0 + 10.0 * step as f32) {
        fixture.room(Vec2::new(room, 600.0));
        fixture.settle();
        let (text, same) = (caption(&fixture, STATUS), rect(&fixture, "Use the same"));
        let (first, second) = (rect(&fixture, "First choice"), rect(&fixture, "Second choice"));
        status_wrapped |= same.top() >= text.bottom() - SLACK;
        note_wrapped |= second.top() >= first.bottom() - SLACK;
        let status = text.bottom().max(same.bottom());
        let note = caption(&fixture, "Note");
        assert!(note.top().min(first.top()) >= status - SLACK, "at {room}: Note starts under the status row: {status} {note:?} {first:?}");
        let (long, field) = (caption(&fixture, LONG), rect(&fixture, LONG));
        let choices = first.bottom().max(second.bottom());
        assert!(long.top().min(field.top()) >= choices - SLACK, "at {room}: the last row starts under Note's: {choices} {long:?} {field:?}");
    }
    assert!(status_wrapped && note_wrapped, "some width wraps both rows: status {status_wrapped}, note {note_wrapped}");
}

/// A button whose label wraps onto a limited number of lines keeps to its row in such a group too: at every width its
/// lines lie inside it and the next row starts under it, and some width wraps its label.
#[trial]
fn a_button_whose_label_wraps_in_a_label_group_takes_the_lines_it_shows() {
    const LABEL: &str = "Mow the lawn, feed the hens and dig up the beds";
    let mut fixture = Fixture::new(|ui| {
        FieldGroup::new("Group").show(ui, |ui, _| {
            Field::new("Note").show(ui, |ui, _| Button::new(LABEL).label_lines(3).sizing(Sizing::FillWidth).show(ui));
            Field::new(LONG).show(ui, |ui, _| NumberField::new(LONG, Bind::given(Some(2.0))).show(ui));
        });
    });
    let (mut least, mut most) = (f32::INFINITY, 0.0_f32);
    for room in (0..=32).map(|step| 200.0 + 10.0 * step as f32) {
        fixture.room(Vec2::new(room, 600.0));
        fixture.settle();
        let button = fixture.by_role(Role::BUTTON)[0].rect;
        let lines = caption(&fixture, LABEL);
        assert!(button.expand(SLACK).contains_rect(lines), "at {room}: the label's lines lie inside the button: {lines:?} in {button:?}");
        let next = caption(&fixture, LONG).top().min(rect(&fixture, LONG).top());
        assert!(next >= button.bottom() - SLACK, "at {room}: the next row starts under the button: {next} {button:?}");
        (least, most) = (least.min(button.height()), most.max(button.height()));
    }
    assert!(most > least + SLACK, "some width wraps the label: the button is {least} to {most} tall");
}

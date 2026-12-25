//! A label that follows its control and wraps in a narrow room: the row takes the wrapped label's height.

use craft_theme::Size;
use craft_ui::choice::{Checkbox, Switch};
use craft_ui::contract::{Bind, FieldLayout, Props as _, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Ui, Vec2};

/// How far two edges may differ and still line up, in points.
const SLACK: f32 = 0.5;

/// The widest beside label of the form: it sets the label column the row after its control starts past.
const WIDE: &str = "Spacing";
const SNAP: &str = "Snap to grid";
const NEXT: &str = "Name";

/// The control a row shows with `SNAP` after it.
#[derive(Clone, Copy, Debug)]
enum Row {
    /// A field laid out `After` around a check box.
    FieldCheckbox,
    /// A field laid out `After` around a switch.
    FieldSwitch,
    /// A switch that carries its own label.
    Switch,
}

impl Row {
    fn show(self, ui: &mut Ui) {
        match self {
            Row::FieldCheckbox => {
                Field::new(SNAP).layout(FieldLayout::After).id_salt("snap").show(ui, |ui, _| {
                    Checkbox::new(Bind::given(true)).show(ui);
                });
            }
            Row::FieldSwitch => {
                Field::new(SNAP).layout(FieldLayout::After).id_salt("snap").show(ui, |ui, _| {
                    Switch::new(Bind::given(true)).show(ui);
                });
            }
            Row::Switch => {
                Switch::new(Bind::given(true)).label(SNAP).show(ui);
            }
        }
    }
}

fn number(ui: &mut Ui, name: &'static str, value: f64) {
    Field::new(name).show(ui, |ui, _| NumberField::new(name, Bind::given(Some(value))).show(ui));
}

/// In a form 90 pt wide at comfortable density, too narrow for the label on one line even from the row's start, the
/// row's label wraps after its control, whether the form's widest label comes before the row or after it. Every line shows whole inside its
/// clip, and the row after starts under the wrapped label.
#[trial]
fn a_wrapped_label_after_its_control_takes_its_rows_height() {
    for row in [Row::FieldCheckbox, Row::FieldSwitch, Row::Switch] {
        for wide_first in [true, false] {
            let mut fixture = Fixture::new(move |ui| {
                FieldGroup::new("Canvas").show(ui, |ui, _| {
                    if wide_first {
                        number(ui, WIDE, 1.0);
                    }
                    row.show(ui);
                    number(ui, NEXT, 2.0);
                    if !wide_first {
                        number(ui, WIDE, 1.0);
                    }
                });
            });
            fixture.room(Vec2::new(90.0, 600.0)).density(Size::Comfortable);
            fixture.settle();
            let case = format!("{row:?}, widest label first: {wide_first}");
            let texts = fixture.texts();
            let snap = texts.iter().find(|run| run.text == SNAP).unwrap_or_else(|| panic!("{case}: {SNAP:?} is painted: {texts:?}"));
            let line = texts.iter().find(|run| run.text == WIDE).map_or(0.0, |run| run.rect.height());
            assert!(snap.rect.height() > line + SLACK, "{case}: the label wraps in the room after its control: {:?}", snap.rect);
            assert!(
                snap.clip.min.y <= snap.rect.min.y + SLACK && snap.clip.max.y >= snap.rect.max.y - SLACK,
                "{case}: every line of the label shows whole: {:?} under the clip {:?}",
                snap.rect,
                snap.clip
            );
            let next = texts.iter().find(|run| run.text == NEXT).map(|run| run.rect).unwrap_or_else(|| panic!("{case}: {NEXT:?} is painted"));
            assert!(next.min.y >= snap.rect.max.y - SLACK, "{case}: the row after starts under the wrapped label: {:?} {next:?}", snap.rect);
        }
    }
}

/// photocraft#18833: in a form whose label column is wide, a row too narrow for the column, its check box and its
/// label on one line starts at its own edge rather than in the control column, so its label is not squeezed into a
/// sliver and broken inside words. Holds for a field laid out `After` and for a labelled check box that starts a row
/// with a field after it.
#[trial]
fn a_label_after_its_control_is_not_squeezed_by_a_wide_label_column() {
    const LONG: &str = "Largest memory for documents";
    const PREVIEWS: &str = "Low resolution previews";
    const PERCENT: &str = "Memory usage percent";
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Performance").show(ui, |ui, _| {
            number(ui, LONG, 1.0);
            Field::new(PREVIEWS).layout(FieldLayout::After).id_salt("previews").show(ui, |ui, _| {
                Checkbox::new(Bind::given(true)).show(ui);
            });
            craft_ui::layout_components::Row::new().show(ui, |ui, _| {
                Checkbox::new(Bind::given(true)).label(PERCENT).show(ui);
                NumberField::new("Percent", Bind::given(Some(70.0))).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 600.0));
    fixture.settle();
    let texts = fixture.texts();
    let line = texts.iter().find(|run| run.text == LONG).map_or(0.0, |run| run.rect.height());
    for name in [PREVIEWS, PERCENT] {
        let run = texts.iter().find(|run| run.text == name).unwrap_or_else(|| panic!("{name:?} is painted: {texts:?}"));
        assert!(run.rect.height() < line * 1.5, "{name:?} stays on one line: {:?}, a line is {line}", run.rect);
        assert!(run.clip.contains_rect(run.rect.shrink(SLACK)), "{name:?} shows whole: {:?} under the clip {:?}", run.rect, run.clip);
    }
}

/// photocraft#18833: a labelled check box that starts a content-sized row (with its field after it) before the form's
/// widest label shows its label whole on one line at every width the form is resized to; it showed only its first
/// letter, the rest wrapped into a sliver past the label column and clipped to the row.
#[trial]
fn a_check_box_starting_a_row_shows_its_label_whole_as_the_form_is_resized() {
    const LONG: &str = "GPU Memory (MB, 0 = Automatic)";
    const PERCENT: &str = "Memory Usage Percent";
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Performance").show(ui, |ui, _| {
            craft_ui::layout_components::Stack::new().show(ui, |ui, _| {
                craft_ui::layout_components::Row::new().show(ui, |ui, _| {
                    Checkbox::new(Bind::given(true)).label(PERCENT).show(ui);
                    NumberField::new("Percent", Bind::given(Some(70.0))).show(ui);
                });
            });
            number(ui, LONG, 1.0);
        });
    });
    for width in [1200.0, 500.0, 1500.0] {
        fixture.room(Vec2::new(width, 600.0));
        fixture.settle();
        let texts = fixture.texts();
        let line = texts.iter().find(|run| run.text == LONG).map_or(0.0, |run| run.rect.height());
        let run = texts.iter().find(|run| run.text == PERCENT).unwrap_or_else(|| panic!("at {width}: {PERCENT:?} is painted: {texts:?}"));
        assert!(run.rect.height() < line * 1.5, "at {width}: {PERCENT:?} stays on one line: {:?}, a line is {line}", run.rect);
        assert!(run.clip.contains_rect(run.rect.shrink(SLACK)), "at {width}: {PERCENT:?} shows whole: {:?} under the clip {:?}", run.rect, run.clip);
    }
}

/// A lamp switch shows no text beside it yet keeps its label as its switch's accessible name; a track switch with the
/// same label shows it.
#[trial]
fn a_lamp_switch_keeps_its_label_as_its_name_only() {
    use craft_ui::choice::SwitchLook;
    use craft_ui::contract::Role;
    let shown = |look: SwitchLook| {
        let mut fixture = Fixture::new(move |ui| {
            Switch::new(Bind::given(true)).look(look).label(SNAP).show(ui);
        });
        fixture.settle();
        let named = fixture.by_label(SNAP).map(|node| node.node);
        let switch = fixture.by_role(Role::SWITCH).first().map(|node| node.node);
        assert!(named.is_some() && named == switch, "{look:?}: the switch is named by its label");
        fixture.texts().iter().any(|run| run.text == SNAP)
    };
    assert!(shown(SwitchLook::Track), "a track switch shows its label");
    assert!(!shown(SwitchLook::Lamp), "a lamp shows no label text");
}

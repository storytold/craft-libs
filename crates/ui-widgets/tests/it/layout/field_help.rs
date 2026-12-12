//! A field's help line wraps in the control column it is drawn in, and the field is tall enough for every line it
//! wraps to. In a field group the rows above the widest label read a narrower label column while the group measures
//! them: a check box row with its label after it, and a row beside a shorter label, still show their whole help.

use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, FieldLayout, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::{Field, FieldGroup, Help};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};

/// Half a pixel at the scales the box runs.
const ROUNDING: f32 = 0.5;

const WORDS: &str = "On the desktop, exports to files and packages are written in the background while you keep editing, \
                     except 3D exports; off, you wait for every one of them to finish before you can edit again.";

/// Help lines of every length from a short phrase to the whole of `WORDS`, cut at word ends.
fn helps() -> Vec<String> {
    WORDS.char_indices().filter(|(_, c)| *c == ' ').map(|(at, _)| WORDS[..at].to_owned()).filter(|help| help.len() > 40).collect()
}

/// A help line painted with part of it outside the clip it paints under.
#[derive(Debug)]
#[allow(dead_code, reason = "read through the failure message")]
struct Cut {
    help: String,
    rows: usize,
    rect: Rect,
    clip: Rect,
}

/// How the rows with help lines are labelled.
#[derive(Clone, Copy)]
struct Rows {
    layout: FieldLayout,
    /// The rows' labels are hidden.
    hidden: bool,
    /// A row with a short visible side label comes first, so the rows read a column narrower than the widest.
    lead: bool,
}

/// A field group whose rows, labelled as `rows` says, each show one of `helps()` above a last row with a long side
/// label: how many help lines it painted, how many wrapped, and the ones cut off.
fn cut_helps(rows: Rows) -> (usize, usize, Vec<Cut>) {
    let Rows { layout, hidden, lead } = rows;
    let helps = helps();
    let shown = helps.clone();
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Export").show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                if lead {
                    Field::new("Short").show(ui, |ui, _| {
                        Button::new("First").show(ui);
                    });
                }
                for (at, help) in shown.iter().enumerate() {
                    let field = Field::new("Row").id_salt(at).help(Help::Text(Label::from(help.clone()))).layout(layout);
                    let field = if hidden { field.side(SideLabel::new().layout(layout).kind(LabelKind::Hidden)) } else { field };
                    field.show(ui, |ui, _| {
                        if layout == FieldLayout::After {
                            Checkbox::new(Bind::given(true)).show(ui);
                        } else {
                            Button::new("Choose").show(ui);
                        }
                    });
                }
                Field::new("The longest label of the group").show(ui, |ui, _| {
                    Button::new("Last").show(ui);
                });
            });
        });
    });
    fixture.room(Vec2::new(720.0, 4000.0)).settle();
    let (mut seen, mut wrapped, mut cut) = (0, 0, Vec::new());
    for (clip, shape) in fixture.frame_clipped_shapes() {
        let egui::Shape::Text(text) = shape else { continue };
        if !helps.iter().any(|help| help == text.galley.text()) {
            continue;
        }
        seen += 1;
        wrapped += usize::from(text.galley.rows.len() > 1);
        let rect = text.galley.rect.translate(text.pos.to_vec2());
        if rect.max.y > clip.max.y + ROUNDING || rect.max.x > clip.max.x + ROUNDING {
            cut.push(Cut { help: text.galley.text().to_owned(), rows: text.galley.rows.len(), rect, clip });
        }
    }
    (seen, wrapped, cut)
}

fn assert_whole(rows: Rows) {
    let (seen, wrapped, cut) = cut_helps(rows);
    assert_eq!(seen, helps().len(), "every help line painted");
    assert!(wrapped > 0, "some help lines wrap in this room");
    assert!(cut.is_empty(), "help lines cut off: {cut:#?}");
}

#[trial]
fn a_help_line_after_a_check_box_above_the_widest_label_shows_every_line() {
    assert_whole(Rows { layout: FieldLayout::After, hidden: false, lead: false });
    assert_whole(Rows { layout: FieldLayout::After, hidden: false, lead: true });
}

#[trial]
fn a_help_line_beside_a_shorter_label_than_the_widest_shows_every_line() {
    assert_whole(Rows { layout: FieldLayout::Beside, hidden: false, lead: false });
}

/// A hidden side label still takes the column, so the control and its help start in the control column: before any
/// row reported the column, and past a column narrower than the widest.
#[trial]
fn a_help_line_beside_a_hidden_label_above_the_widest_label_shows_every_line() {
    assert_whole(Rows { layout: FieldLayout::Beside, hidden: true, lead: false });
    assert_whole(Rows { layout: FieldLayout::Beside, hidden: true, lead: true });
}

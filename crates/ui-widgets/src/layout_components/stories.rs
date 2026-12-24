//! Stories of the layout components `Row`, `Stack` and `Grid`.

use super::{Grid, Row, Stack};
use crate::buttons::Link;
use crate::contract::{Bind, Bracket, Gap, LeastWidth, MostHeight, Pad, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, WrapWidth};
use crate::display::{Elide, Text};
use crate::form::{Field, FieldGroup};
use crate::layout::{CellAlign, GridFit, empty_cell};
use crate::story_kit::sample::{outlined, words};
use crate::style::TypeRole;
use crate::testing::{StoryData, StoryOutput, story};
use crate::text::{NumberField, link_toggle};
use craft_behavior::ColumnWidth;
use egui::Ui;

/// The gap and padding tier the Row and Stack stories edit.
fn spacing(data: &mut StoryData, gap: Gap, gaps: &'static [(&'static str, Gap)]) -> (Gap, Pad) {
    let gap = *data.choice("gap", gap, gaps);
    let pad = *data.choice(
        "pad",
        Pad::Regular,
        &[("None", Pad::None), ("Control", Pad::Control), ("Regular", Pad::Regular), ("Roomy", Pad::Roomy), ("Page", Pad::Page)],
    );
    (gap, pad)
}

#[story(Row, covers = [Default])]
fn row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (gap, pad) = spacing(data, Gap::Row, &[("Row", Gap::Row), ("Tight", Gap::Tight), ("Section", Gap::Section)]);
    outlined(ui, |ui| Row::new().gap(gap).pad(pad).show(ui, |ui, _| words(ui, 0..3)).into())
}

#[story(Stack<'static>, covers = [Default])]
fn stack(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (gap, pad) = spacing(data, Gap::Stack, &[("Row", Gap::Row), ("Tight", Gap::Tight), ("Stack", Gap::Stack), ("Section", Gap::Section)]);
    outlined(ui, |ui| Stack::new().gap(gap).pad(pad).show(ui, |ui, _| words(ui, 0..3)).into())
}

#[story(Stack<'static>, covers = [])]
fn stack_footer(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| Stack::new().gap(Gap::Stack).pad(Pad::Regular).footer(|ui, _| words(ui, 2..3)).show(ui, |ui, _| words(ui, 0..2)).into())
}

/// A bracketed row: the width and height of a form linked to their chain, which sits halfway between the two fields'
/// controls. The bracket is drawn while they are linked.
#[story(Row, covers = [], title = "Linked rows")]
fn row_bracket(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let linked = *data.choice("linked", true, &[("Linked", true), ("Unlinked", false)]);
    outlined(ui, |ui| {
        FieldGroup::new("Size")
            .show(ui, |ui, _| {
                Row::new().bracket(if linked { Bracket::Linked } else { Bracket::Unlinked }).show(ui, |ui, _| {
                    Stack::new().show(ui, |ui, _| {
                        for name in ["Width", "Height"] {
                            Field::new(name).show(ui, |ui, _| {
                                NumberField::new(name, Bind::given(Some(800.0))).sizing(Sizing::Content).show(ui);
                            });
                        }
                    });
                    link_toggle("Constrain proportions", Bind::given(linked)).show(ui);
                });
            })
            .into()
    })
}

/// A side menu beside a page: the menu as wide as its widest item and as tall as the row, its footer at the bottom.
#[story(Stack<'static>, covers = [])]
fn stack_fill_height(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| {
        // design: allow[contract/allocate, literal-size/vec2](the story gives the stack a fixed stage box to show fill-height sizing)
        ui.allocate_ui(egui::vec2(360.0, 200.0), |ui| {
            Row::new().fill().show(ui, |ui, _| {
                Stack::new()
                    .sizing(Sizing::FillHeight)
                    .gap(Gap::Tight)
                    .pad(Pad::Regular)
                    .footer(|ui, _| words(ui, 2..3))
                    .show(ui, |ui, _| words(ui, 0..2));
                Stack::new().fill().pad(Pad::Regular).show(ui, |ui, _| words(ui, 3..4));
            })
        })
        .inner
        .into()
    })
}

/// Mixer strips a role's width wide: each column is a strip wide whatever its content asks, one word or a field that
/// fills, and as tall as the row.
#[story(Stack<'static>, covers = [], title = "Role width")]
fn stack_role_width(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| {
        // design: allow[contract/allocate, literal-size/vec2](the story gives the strips a fixed stage box to show their height)
        ui.allocate_ui(egui::vec2(360.0, 200.0), |ui| {
            Row::new().fill().show(ui, |ui, _| {
                let strip = || Stack::new().sizing(Sizing::RoleWidth(LeastWidth::Strip)).gap(Gap::Tight).pad(Pad::Control);
                strip().show(ui, |ui, _| words(ui, 0..1));
                strip().show(ui, |ui, _| {
                    words(ui, 1..2);
                    NumberField::new("Gain", Bind::given(Some(0.0))).sizing(Sizing::FillWidth).show(ui);
                });
            })
        })
        .inner
        .into()
    })
}

/// Clip strips at most a role's width: four columns in a stage too short for four strips narrow together to share it,
/// each still wider than its content's least.
#[story(Stack<'static>, covers = [], title = "Role width at most")]
fn stack_role_width_at_most(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| {
        // design: allow[contract/allocate, literal-size/vec2](the story gives the strips a stage box shorter than four strips)
        ui.allocate_ui(egui::vec2(300.0, 200.0), |ui| {
            Row::new().fill().show(ui, |ui, _| {
                for at in 0..4 {
                    Stack::new().sizing(Sizing::RoleWidthAtMost(LeastWidth::Strip)).gap(Gap::Tight).pad(Pad::Control).show(ui, |ui, _| {
                        words(ui, at..at + 1);
                    });
                }
            })
        })
        .inner
        .into()
    })
}

/// Two panels side by side that share a row's width 55 : 45 by their fill weights, as an information panel beside a
/// histogram.
#[story(Row, covers = [], title = "Shared by weight")]
fn a_row_shared_by_weight(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| {
        // design: allow[contract/allocate, literal-size/vec2](the story gives the row a fixed stage box to show its weighted split)
        ui.allocate_ui(egui::vec2(400.0, 120.0), |ui| {
            Row::new().fill().show(ui, |ui, _| {
                Stack::new().fill().fill_weight(55.0).pad(Pad::Regular).show(ui, |ui, _| words(ui, 0..2));
                Stack::new().fill().fill_weight(45.0).pad(Pad::Regular).show(ui, |ui, _| words(ui, 2..4));
            })
        })
        .inner
        .into()
    })
}

/// A row of panels under a picture with a most height of half the room: few rows take their content height, many stop
/// at half the room and scroll, and the picture above keeps the rest.
#[story(Row, covers = [], title = "Most height")]
fn row_most_height(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let repeats = *data.choice("rows", 1usize, &[("Few", 1), ("Many", 4)]);
    outlined(ui, |ui| {
        // design: allow[contract/allocate, literal-size/vec2](the story gives the row a fixed stage box to show its most height)
        ui.allocate_ui(egui::vec2(360.0, 200.0), |ui| {
            Stack::new().fill().show(ui, |ui, _| {
                Stack::new().fill().pad(Pad::Regular).show(ui, |ui, _| words(ui, 0..1));
                Row::new().fill_width().most_height(MostHeight::Share(0.5)).show(ui, |ui, _| {
                    Stack::new().fill().scroll(Scroll::vertical()).pad(Pad::Regular).show(ui, |ui, _| {
                        for _ in 0..repeats {
                            words(ui, 0..4);
                        }
                    });
                });
            })
        })
        .inner
        .into()
    })
}

/// A stack held at a width role whatever it holds: a scene browser beside a picture, its long row cut to the width.
#[story(Stack<'static>, covers = [], title = "Width")]
fn stack_width(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| {
        Stack::new()
            .width(LeastWidth::SideMenu)
            .pad(Pad::Regular)
            .show(ui, |ui, _| {
                words(ui, 0..1);
                let _ = Text::new("Environment lighting from a captured sky, turned to the light's angle").elide(Elide::End).show(ui);
            })
            .into()
    })
}

/// The two width roles of a content-sized stack: a side menu held at its least width with short items, and a column
/// of settings whose paragraph breaks at the column's line length instead of widening it. The column also holds a
/// dialog's least width, wider than its line length: where a paragraph's lines break moves with the text size, and the
/// least width keeps the story as wide in every density and text size, so it only grows as the text does. The two stand
/// one above the other: side by side they are wider than a trial's room, which then squeezes the column by as much as
/// a denser side menu grows, and its paragraph breaks narrower.
#[story(Stack<'static>, covers = [], title = "Width roles")]
fn stack_width_roles(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| {
        Stack::new()
            .gap(Gap::Section)
            .show(ui, |ui, _| {
                Stack::new().least_width(LeastWidth::SideMenu).gap(Gap::Tight).pad(Pad::Regular).show(ui, |ui, _| words(ui, 0..2));
                let column = Stack::new().wrap_width(WrapWidth::Column).least_width(LeastWidth::Dialog);
                column.gap(Gap::Stack).pad(Pad::Regular).show(ui, |ui, _| {
                    let _ = Text::new(
                        "Save a copy in another format. Printing goes through a PDF you can print from any viewer, and the pages \
                         picked here are the ones that print.",
                    )
                    .show(ui);
                    words(ui, 2..3);
                });
            })
            .into()
    })
}

const COLUMNS: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::Fixed(60.0)];

#[story(Grid, covers = [Default])]
fn grid(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| Grid::new(&COLUMNS).pad(Pad::Regular).show(ui, |ui, _| words(ui, 0..4)).into())
}

const FACTS: [ColumnWidth; 3] = [ColumnWidth::fill(1.0), ColumnWidth::Content, ColumnWidth::Content];

/// A read-only table of facts: a striped grid whose first column holds links.
#[story(Grid, covers = [])]
fn grid_striped(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const PEOPLE: [(&str, &str, &str); 5] =
        [("Ada", "128", "2024"), ("Grace", "64", "2025"), ("Katherine", "32", "2025"), ("Margaret", "16", "2026"), ("Mary", "8", "2026")];
    outlined(ui, |ui| {
        Grid::new(&FACTS)
            .striped(true)
            .gap(Gap::Stack)
            .show(ui, |ui, _| {
                for heading in ["Name", "Changes", "Since"] {
                    Text::new(heading).role(TypeRole::BodyStrong).show(ui);
                }
                for (name, changes, since) in PEOPLE {
                    Link::new(name).show(ui);
                    Text::new(changes).show(ui);
                    Text::new(since).show(ui);
                }
            })
            .into()
    })
}

const FIXED: [ColumnWidth; 3] = [ColumnWidth::Content, ColumnWidth::Content, ColumnWidth::Content];

/// A grid whose arrangement is fixed: in a room narrower than its columns it keeps them beside each other and
/// overflows, and its second row leaves the first cell empty, so the cells after it stay in their columns.
#[story(Grid, covers = [])]
fn grid_fixed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| {
        Grid::new(&FIXED)
            .fit(GridFit::Fixed)
            .pad(Pad::Regular)
            .show(ui, |ui, _| {
                words(ui, 0..3);
                empty_cell(ui);
                words(ui, 2..4);
            })
            .into()
    })
}

const EVEN: [ColumnWidth; 6] = [ColumnWidth::Even; 6];

/// A grid of even columns: a row of parameter captions of different lengths, each column as wide as the longest.
#[story(Grid, covers = [])]
fn grid_even(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const CAPTIONS: [&str; 6] = ["Rate", "Feedback", "Mix", "Low cut frequency", "Gain", "Width"];
    outlined(ui, |ui| {
        Grid::new(&EVEN)
            .pad(Pad::Regular)
            .show(ui, |ui, _| {
                for caption in CAPTIONS {
                    Text::new(caption).show(ui);
                }
            })
            .into()
    })
}

const TOP: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::Content];

/// A grid whose cells stand at the top of their row: a short column of words beside a taller one starts level with it.
#[story(Grid, covers = [])]
fn grid_cells_top(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    outlined(ui, |ui| {
        Grid::new(&TOP)
            .cells(CellAlign::Top)
            .pad(Pad::Regular)
            .show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| words(ui, 0..1));
                Stack::new().show(ui, |ui, _| words(ui, 0..4));
            })
            .into()
    })
}

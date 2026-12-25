//! Fill propagates down a column whose width is given: a content-sized column there passes the width on, so its fill
//! children take it and the column with them. Where the width comes from content (a popover's body, a row) the
//! column holds its fill children and shows them across the width it settles on. A collection that fills the width
//! follows the same rule as a container.

use craft_behavior::{IconId, keyed};
use craft_theme::Srgba;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, LeastWidth, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow};
use craft_ui::popover::Popover;
use craft_ui::table::{MetadataGroup, MetadataRow, MetadataTable};
use craft_ui::testing::{Frames, last_pass_measuring_runs, measuring_runs, trial};
use craft_ui::text::TextField;
use egui::{Rect, Ui};
use std::cell::Cell;

const SNAP: f32 = 1.0;
const LONG: &str = "A heading as long as the column should settle on, wider than any control in it";

/// The widths of one column's stack, text, divider, table and button.
#[derive(Clone, Copy, Default)]
struct Widths {
    column: f32,
    text: f32,
    divider: f32,
    table: f32,
    button: f32,
}

/// A column of text, divider, table and button; without `groups` (in a body that scrolls, where a collection may not
/// sit) it has no table.
fn column(ui: &mut Ui, fill_width: bool, groups: Option<&[MetadataGroup]>, seen: &Cell<Widths>) {
    let stack = if fill_width { Stack::new().fill_width().id_salt("fill") } else { Stack::new().id_salt("hug") };
    let shown = stack.show(ui, |ui, _| {
        let text = Text::new(LONG).show(ui).rect.width();
        let divider = Divider::horizontal().show(ui).rect.width();
        let table = groups.map_or(0.0, |groups| MetadataTable::new("Metadata", groups).show(ui).response.rect.width());
        let button = Button::new("Action").show(ui).rect.width();
        Widths { text, divider, table, button, ..Widths::default() }
    });
    if let Some(widths) = shown.inner {
        seen.set(Widths { column: shown.output.rect.width(), ..widths });
    }
}

fn groups() -> Vec<MetadataGroup> {
    vec![MetadataGroup::new("Camera", vec![MetadataRow::new("Exposure", "1/250 s"), MetadataRow::new("ISO", "200")])]
}

/// Shows `body` for `n` frames in a column given the width of the screen, and returns that width.
fn given(frames: &mut Frames, n: usize, mut body: impl FnMut(&mut Ui)) -> f32 {
    let room = Cell::new(0.0);
    frames.idle(n, |ui| {
        Stack::new().fill().show_at(ui, ui.available_rect_before_wrap(), |ui, _| {
            room.set(ui.available_width());
            body(ui);
        });
    });
    room.get()
}

#[trial]
fn a_content_column_takes_the_width_a_column_gives_it_when_a_child_fills() {
    let groups = groups();
    let seen = Cell::new(Widths::default());
    let (nested, in_row, row_text) = (Cell::new(0.0), Cell::new(0.0), Cell::new(0.0));
    let room = given(&mut Frames::new(), 4, |ui| {
        column(ui, false, Some(&groups), &seen);
        Stack::new().id_salt("outer").show(ui, |ui, _| {
            Stack::new().id_salt("inner").show(ui, |ui, _| nested.set(Divider::horizontal().show(ui).rect.width()));
        });
        Row::new().show(ui, |ui, _| {
            let shown = Stack::new().id_salt("in row").show(ui, |ui, _| {
                row_text.set(Text::new("Caption").show(ui).rect.width());
                Divider::horizontal().show(ui);
            });
            in_row.set(shown.output.rect.width());
        });
    });
    let hug = seen.get();
    assert!((hug.column - room).abs() <= SNAP, "a content column holding fill children takes the width it is given");
    assert!((hug.divider - room).abs() <= SNAP && (hug.table - room).abs() <= SNAP, "its fill children take that width");
    assert!(hug.button < hug.column, "a button keeps its own width");
    assert!((nested.get() - room).abs() <= SNAP, "the width reaches down through nested content columns");
    assert!((in_row.get() - row_text.get()).abs() <= SNAP, "a row stops it: a content column in a row is as wide as its content");

    let fill = Cell::new(Widths::default());
    given(&mut Frames::new(), 4, |ui| column(ui, true, Some(&groups), &fill));
    assert!((fill.get().button - hug.button).abs() <= SNAP, "a button keeps its own width in either column");
}

/// A popover sizes from its content: the column in it is as wide as its widest content-sized child, and its fill
/// children show across that width, never setting it.
#[trial]
fn a_content_column_in_a_popover_holds_its_fill_children() {
    let seen = Cell::new(Widths::default());
    Frames::new().idle(4, |ui| {
        Popover::new("Column", Bind::given(true)).show(ui, |ui, _| column(ui, false, None, &seen));
    });
    let hug = seen.get();
    assert!(hug.column > 0.0, "the popover shows its column");
    assert!((hug.column - hug.text).abs() <= SNAP, "the column is as wide as its widest content-sized child");
    assert!((hug.divider - hug.column).abs() <= SNAP, "a divider in it shows across it");
    assert!(hug.button < hug.column, "a button keeps its own width");
}

/// A fill-width well on a fill-width row (a colour bar: the well, then its eyedropper) in a popover that sizes to its
/// content takes the content's width: the popover stays narrower than the screen and as wide as its widest
/// content-sized member, and the well spans the row's rest inside it.
#[trial]
fn a_fill_width_well_in_a_popover_takes_the_contents_width_not_the_screens() {
    let (screen, frame, button, well, dropper) =
        (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    Frames::new().idle(4, |ui| {
        screen.set(ui.ctx().content_rect());
        let shown = Popover::new("Settings", Bind::given(true)).show(ui, |ui, _| {
            button.set(Button::new(LONG).show(ui).rect);
            Row::new().fill_width().show(ui, |ui, _| {
                well.set(Swatch::new("Colour", Srgba::rgb(0.2, 0.4, 0.8)).sizing(Sizing::FillWidth).show(ui).response.rect);
                dropper.set(IconButton::new(IconId::new("eyedropper")).label("Pick").show(ui).rect);
            });
        });
        frame.set(shown.output.response.rect);
    });
    let (screen, frame, button, well, dropper) = (screen.get(), frame.get(), button.get(), well.get(), dropper.get());
    assert!(frame.is_positive() && well.is_positive(), "the popover shows its well: {frame:?} {well:?}");
    assert!(frame.width() < screen.width(), "the popover is narrower than the screen: {frame:?} in {screen:?}");
    assert!(frame.width() + SNAP >= button.width(), "the popover is as wide as its widest content-sized member: {frame:?} vs {button:?}");
    let row = well.union(dropper);
    assert!(frame.contains_rect(row), "the well and its eyedropper lie inside the popover: {row:?} in {frame:?}");
    assert!(row.width() <= button.width() + SNAP, "the fill-width row never sets the width, its widest member does: {row:?} vs {button:?}");
    assert!(well.width() > well.height(), "the well spans the row's rest, wider than its square: {well:?}");
}

/// A box the overlay places at its least width lays the column in it out across that width: a search field in the
/// column's header and the list under it span the box's inner width, as they do in a column given its width, and the
/// box keeps its least width rather than its content's.
#[trial]
fn a_box_placed_at_a_least_width_lays_its_column_out_across_it() {
    const SEARCH: &str = "Search";
    let (frame, column, field, list) = (Cell::new(Rect::NOTHING), Cell::new(0.0), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let least = Cell::new(0.0);
    let mut query = String::new();
    Frames::new().idle(4, |ui| {
        least.set(LeastWidth::Palette.points(craft_ui::runtime::env::Env::of(ui).tokens.tokens()));
        let shown = Popover::new("Box", Bind::given(true)).least_width(LeastWidth::Palette).show(ui, |ui, _| {
            let keys = [0_usize, 1];
            let source = keyed(&keys, |key: &usize| *key);
            let column_shown = Stack::new()
                .fill_width()
                .least_width(LeastWidth::Palette)
                .id_salt("column")
                .header(|ui, _| {
                    let text = TextField::search(SEARCH, Bind::bound(&mut query)).id_salt("search").sizing(Sizing::FillWidth);
                    field.set(text.show(ui).response.rect);
                })
                .show(ui, |ui, _| {
                    let rows = List::new("Rows").sizing(Sizing::FillWidth).natural_height(true);
                    list.set(rows.show_items(ui, &source, &mut |key, _| ListRow::new(ROWS[*key])).response.rect);
                });
            column.set(column_shown.output.rect.width());
        });
        frame.set(shown.output.response.rect);
    });
    let (frame, column, field, list) = (frame.get(), column.get(), field.get(), list.get());
    assert!(frame.is_positive() && field.is_positive() && list.is_positive(), "the box shows its field and rows: {frame:?} {field:?} {list:?}");
    let pad = field.left() - frame.left();
    assert!(pad > 0.0 && pad < frame.width() / 10.0, "the field starts inside the box's padding: {field:?} in {frame:?}");
    assert!((frame.width() - least.get() - 2.0 * pad).abs() <= SNAP, "the box keeps its least width: {} against {}", frame.width(), least.get());
    assert!((field.right() - frame.right() + pad).abs() <= SNAP, "the field spans the box's inner width: {field:?} in {frame:?}");
    assert!(
        (list.left() - field.left()).abs() <= SNAP && (list.right() - field.right()).abs() <= SNAP,
        "the rows span it too: {list:?} under {field:?}"
    );
    assert!((column - field.width()).abs() <= SNAP, "the column is as wide as the field in it: {column} against {}", field.width());
}

/// Passing the width on runs no measuring run of its own: a content column in a given column measures as often as a
/// fill-width one, and a settled frame measures nothing.
#[trial]
fn a_content_column_that_passes_its_width_measures_as_often_as_a_fill_width_one() {
    let groups = groups();
    let runs = |fill_width: bool| {
        let mut frames = Frames::new();
        let seen = Cell::new(Widths::default());
        given(&mut frames, 1, |ui| column(ui, fill_width, Some(&groups), &seen));
        let first: u32 = measuring_runs(&frames.ctx).iter().map(|(_, runs)| runs).sum();
        given(&mut frames, 5, |ui| column(ui, fill_width, Some(&groups), &seen));
        (first, last_pass_measuring_runs(&frames.ctx))
    };
    let ((hug, hug_settled), (fill, fill_settled)) = (runs(false), runs(true));
    assert!(hug > 0, "the first frame measures the column");
    assert_eq!(hug, fill, "the content column measures as often as the fill-width one");
    assert!(hug_settled.is_empty() && fill_settled.is_empty(), "a settled frame measures nothing: {hug_settled:?} {fill_settled:?}");
}

/// Two columns that share the width.
static HALVES: [craft_behavior::ColumnWidth; 2] = [craft_behavior::ColumnWidth::fill(1.0), craft_behavior::ColumnWidth::fill(1.0)];
/// Two columns that share the width a quarter and three quarters.
static QUARTERS: [craft_behavior::ColumnWidth; 2] = [craft_behavior::ColumnWidth::fill(1.0), craft_behavior::ColumnWidth::fill(3.0)];
/// Two fill columns, the first of no weight.
static WEIGHTLESS_FIRST: [craft_behavior::ColumnWidth; 2] = [craft_behavior::ColumnWidth::fill(0.0), craft_behavior::ColumnWidth::fill(1.0)];
/// Two fill columns of no weight.
static WEIGHTLESS: [craft_behavior::ColumnWidth; 2] = [craft_behavior::ColumnWidth::fill(0.0), craft_behavior::ColumnWidth::fill(0.0)];

/// What a popover whose only content is a fill grid showed: its rect, each of its two fields' rect with its glyph
/// label's, and whether that grid asked its columns for their least widths.
struct FillGridPopover {
    popover: Rect,
    fields: [(Rect, Rect); 2],
    /// The field containers that fill the two grid columns.
    columns: [Rect; 2],
    probed: bool,
}

/// A popover whose only content is a fill-width grid over `columns`, each column holding a field with the glyph of
/// `glyphs` beside it; `least` gives the popover a least width.
fn fill_grid_popover(columns: &'static [craft_behavior::ColumnWidth; 2], glyphs: [&'static str; 2], least: Option<LeastWidth>) -> FillGridPopover {
    use craft_ui::contract::{GlyphLabel, LabelKind, SideLabel};
    use craft_ui::form::Field;
    use craft_ui::layout_components::Grid;
    use craft_ui::text::NumberField;
    let grid = egui::Id::unique("fill grid");
    let fields: std::rc::Rc<std::cell::RefCell<Vec<(Rect, Rect)>>> = std::rc::Rc::default();
    let seen = fields.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut seen = seen.borrow_mut();
        seen.clear();
        let popover = Popover::new("Size", Bind::given(true)).at_point(egui::pos2(40.0, 40.0));
        let popover = match least {
            Some(least) => popover.least_width(least),
            None => popover,
        };
        popover.show(ui, |ui, _| {
            Grid::new(columns).id(grid).fill_width().show(ui, |ui, _| {
                for glyph in glyphs {
                    let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text(glyph)));
                    let mut control = Rect::NOTHING;
                    let shown = Field::new(format!("Field {glyph}")).side(side).sizing(Sizing::FillWidth).show(ui, |ui, _| {
                        let field = NumberField::new(format!("Value {glyph}"), Bind::given(Some(1200.0))).sizing(Sizing::FillWidth);
                        control = field.show(ui).response.rect;
                    });
                    seen.push((control, shown.output.rect));
                }
            });
        });
    });
    fixture.room(egui::vec2(800.0, 600.0)).record_paint();
    fixture.settle();
    let popover = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|target| target.rect).expect("the popover shows");
    let texts = fixture.texts();
    let label = |glyph: &str| texts.iter().find(|text| text.text.trim_end_matches(':') == glyph).map(|text| text.rect).expect("the glyph shows");
    let fields = fields.borrow();
    let [(w, w_column), (h, h_column)] = fields[..] else { panic!("two fields show: {fields:?}") };
    let layout = craft_ui::runtime::memory::sub(grid, "layout");
    let probed = craft_ui::testing::shrink_least_runs(fixture.ctx()).iter().any(|(id, _)| *id == layout);
    FillGridPopover { popover, fields: [(w, label(glyphs[0])), (h, label(glyphs[1]))], columns: [w_column, h_column], probed }
}

/// A content-sized popover whose only content is a fill grid gives no fill column less than its least: each field
/// shows whole inside the popover with its glyph beside it on its line, and the two fields do not overlap. It holds
/// with and without a least width on the popover, when the columns share the width unevenly, and when one or both have
/// no weight. Guards against the
/// popover's width, shared by weight, laying a column out narrower than its cells took, so its field dropped under its
/// glyph and ran out of the popover.
#[trial]
fn a_popover_holding_only_a_fill_grid_shows_its_fields_beside_their_labels() {
    for (columns, least) in [(&HALVES, None), (&HALVES, Some(LeastWidth::Palette)), (&QUARTERS, None), (&WEIGHTLESS_FIRST, None), (&WEIGHTLESS, None)]
    {
        let shown = fill_grid_popover(columns, ["W", "H"], least);
        let (popover, [(w, w_label), (h, h_label)]) = (shown.popover, shown.fields);
        assert!(shown.probed, "{least:?} {columns:?}: the squeezed grid asks its columns for their least widths");
        for (field, label) in [(w, w_label), (h, h_label)] {
            assert!(
                popover.contains_rect(field),
                "{least:?} {columns:?}: the field {field:?} beside {label:?} shows whole inside the popover {popover:?}; W {w:?} {w_label:?}, H {h:?} {h_label:?}"
            );
            assert!(
                label.right() <= field.left() + 0.5 && field.y_range().contains(label.center().y),
                "{least:?} {columns:?}: the glyph {label:?} stands beside its field {field:?}"
            );
        }
        assert!(!w.intersects(h) && w.right() <= h_label.left() + 0.5, "{least:?} {columns:?}: the fields do not overlap: {w:?} {h_label:?} {h:?}");
    }
}

/// A balanced fill grid in a content-sized popover asks no column for its least width and shows both fields whole.
#[trial]
fn a_popover_holding_a_balanced_fill_grid_shows_its_fields_without_probing_its_columns() {
    let shown = fill_grid_popover(&HALVES, ["W", "W"], None);
    assert!(!shown.probed, "a grid whose columns took their shares does not ask them for their least widths");
    let [(w, _), (h, _)] = shown.fields;
    assert!(shown.popover.contains_rect(w) && shown.popover.contains_rect(h), "both fields show whole: {w:?} {h:?} in {:?}", shown.popover);
}

/// A content-sized popover keeps a fill column's declared least and shows the other field whole beside its glyph.
#[trial]
fn a_popover_holding_a_fill_grid_keeps_a_declared_column_least_beside_the_other_field() {
    /// Two equal-weight columns whose first keeps a declared least width.
    const COLUMNS: [craft_behavior::ColumnWidth; 2] =
        [craft_behavior::ColumnWidth::fill_at_least(1.0, 150.0), craft_behavior::ColumnWidth::fill(1.0)];
    let shown = fill_grid_popover(&COLUMNS, ["W", "H"], None);
    let [(w, _), (h, h_label)] = shown.fields;
    assert!(shown.columns[0].width() >= COLUMNS[0].least(), "the first field's column keeps its declared least: {:?}", shown.columns[0]);
    assert!(shown.popover.contains_rect(w) && shown.popover.contains_rect(h), "both fields show whole: {w:?} {h:?} in {:?}", shown.popover);
    assert!(h_label.right() <= h.left() && h.y_range().contains(h_label.center().y), "the second field stands beside its glyph: {h_label:?} {h:?}");
    assert!(
        !w.intersects(h) && w.right() <= h_label.left() && !shown.columns[0].intersects(shown.columns[1]),
        "the fields and their columns do not overlap: {w:?} {h_label:?} {h:?}, {:?}",
        shown.columns
    );
}

const ROWS: [&str; 2] = ["Exposure", "ISO"];

/// A column of a long heading over a fill-width list of short rows, or over a fill-width stack of the same rows when
/// `list` is false. Records the widths of the column, the heading and the list or stack.
fn list_column(ui: &mut Ui, list: bool, seen: &Cell<(f32, f32, f32)>) {
    let shown = Stack::new().id_salt("column").show(ui, |ui, _| {
        let text = Text::new(LONG).show(ui).rect.width();
        let filled = if list {
            let keys = [0_usize, 1];
            let source = keyed(&keys, |key: &usize| *key);
            let rows = List::new("Rows").sizing(Sizing::FillWidth).natural_height(true);
            rows.show_items(ui, &source, &mut |key, _| ListRow::new(ROWS[*key])).response.rect.width()
        } else {
            let stack = Stack::new().fill_width().id_salt("rows").show(ui, |ui, _| ROWS.iter().for_each(|row| _ = Text::new(*row).show(ui)));
            stack.output.rect.width()
        };
        (text, filled)
    });
    if let Some((text, filled)) = shown.inner {
        seen.set((shown.output.rect.width(), text, filled));
    }
}

/// A fill-width collection follows the column it sits in: in a popover's column it measures from its rows, never sets
/// the column's width and shows across it; in a column given its width it takes that width.
#[trial]
fn a_fill_width_list_is_held_in_a_content_column_and_takes_a_given_one() {
    let seen = Cell::new((0.0, 0.0, 0.0));
    Frames::new().idle(4, |ui| {
        Popover::new("Column", Bind::given(true)).show(ui, |ui, _| list_column(ui, true, &seen));
    });
    let (column, text, list) = seen.get();
    assert!(column > 0.0, "the popover shows its column");
    assert!((column - text).abs() <= SNAP, "the column is as wide as its heading, not the screen: {column} vs {text}");
    assert!((list - column).abs() <= SNAP, "the list shows across the column: {list} vs {column}");

    let given_seen = Cell::new((0.0, 0.0, 0.0));
    let room = given(&mut Frames::new(), 4, |ui| list_column(ui, true, &given_seen));
    let (_, _, list) = given_seen.get();
    assert!((list - room).abs() <= SNAP, "in a given column the list takes the width it is given: {list} vs {room}");
}

/// Holding a fill-width list costs the column no measuring run of its own: it measures as often as the same column
/// holding a fill-width stack, and a settled frame measures nothing.
#[trial]
fn a_column_holding_a_fill_width_list_measures_as_often_as_one_holding_a_stack() {
    let runs = |list: bool| {
        let mut frames = Frames::new();
        let seen = Cell::new((0.0, 0.0, 0.0));
        let show = |frames: &mut Frames, n: usize| {
            frames.idle(n, |ui| {
                Popover::new("Column", Bind::given(true)).show(ui, |ui, _| list_column(ui, list, &seen));
            });
        };
        show(&mut frames, 1);
        let first: u32 = measuring_runs(&frames.ctx).iter().map(|(_, runs)| runs).sum();
        show(&mut frames, 5);
        (first, last_pass_measuring_runs(&frames.ctx))
    };
    let ((list, list_settled), (stack, stack_settled)) = (runs(true), runs(false));
    assert!(stack > 0, "the first frame measures the column");
    assert!(list <= stack, "the list's column measures no more than the stack's: {list} vs {stack}");
    assert!(list_settled.is_empty() && stack_settled.is_empty(), "a settled frame measures nothing: {list_settled:?} {stack_settled:?}");
}

/// A content-sized stack shown at a rect is given that rect's width: a fill-width list and a fill-width stack in it
/// take the width, as they do in a column that fills (a split view's pane).
#[trial]
fn a_stack_shown_at_a_rect_gives_its_fill_children_the_rect_width() {
    let (list, stack, wide) = (Cell::new(0.0), Cell::new(0.0), Cell::new(0.0));
    Frames::new().idle(4, |ui| {
        let rect = egui::Rect::from_min_size(ui.available_rect_before_wrap().min, egui::vec2(600.0, 300.0));
        wide.set(rect.width());
        Stack::new().id_salt("pane").show_at(ui, rect, |ui, _| {
            let keys = [0_usize, 1];
            let source = keyed(&keys, |key: &usize| *key);
            let rows = List::new("Rows").sizing(Sizing::FillWidth).natural_height(true);
            list.set(rows.show_items(ui, &source, &mut |key, _| ListRow::new(ROWS[*key])).response.rect.width());
            let shown = Stack::new().fill_width().id_salt("rows").show(ui, |ui, _| _ = Text::new("Caption").show(ui));
            stack.set(shown.output.rect.width());
        });
    });
    assert!((list.get() - wide.get()).abs() <= SNAP, "the list takes the rect's width: {} vs {}", list.get(), wide.get());
    assert!((stack.get() - wide.get()).abs() <= SNAP, "the stack takes the rect's width: {} vs {}", stack.get(), wide.get());
}

/// A content column with a column of buttons beside its body (a dialog's side buttons) holds its fill children to the
/// body: they show across the body's width and end before the buttons start.
#[trial]
fn a_fill_child_beside_an_end_column_keeps_to_the_body() {
    let (child, text, button) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    Frames::new().idle(4, |ui| {
        Stack::new().footer(|ui, _| button.set(Button::new("OK").show(ui).rect)).footer_beside().show(ui, |ui, _| {
            let shown = Stack::new().fill_width().show(ui, |ui, _| text.set(Text::new(LONG).show(ui).rect));
            child.set(shown.output.rect);
        });
    });
    let (child, text, button) = (child.get(), text.get(), button.get());
    assert!(child.is_positive() && button.is_positive(), "the column and its button are shown");
    assert!(child.max.x <= button.min.x + SNAP, "the fill child ends before the buttons start: {child:?} {button:?}");
    assert!((child.width() - text.width()).abs() <= SNAP, "the fill child shows across the body: {child:?} {text:?}");
}

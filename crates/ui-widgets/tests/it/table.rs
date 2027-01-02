//! The table's header row and column widths: a double click on a column's edge fits the column to its widest cell in
//! view, the header menu hides, shows and resets columns, Ctrl or Cmd with an arrow moves the focused column, and the
//! metadata table's name column follows its widest name up to a third of the table. A header menu too tall for either
//! side of its point covers the point instead of scrolling.

use craft_behavior::{ColumnKey, ColumnWidth, keyed};
use craft_host::target::Os;
use craft_ui::contract::{Bind, CollectionEvent, ColumnEvent, ColumnLayout, ColumnSort, ColumnSpec, Role, ShowCollection as _};
use craft_ui::list::ListRow;
use craft_ui::runtime::env::with_env;
use craft_ui::table::{LabelChips, MetadataGroup, MetadataRow, MetadataTable, Table};
use craft_ui::testing::{Fixture, Room, pointer, trial};
use craft_ui::text::TextField;
use egui::{Key, Modifiers, Pos2, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A text field in a table cell receives typing and reports its edit to the row's owner.
#[trial]
fn a_table_cell_text_field_reports_edits() {
    use craft_behavior::{EditEvent, Selection};
    use craft_ui::contract::{ReorderRule, SpaceAction};
    use craft_ui::text::TextField;
    let edited = Rc::new(RefCell::new(None::<String>));
    let seen = edited.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, "Pages", ColumnWidth::fill(1.0))];
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        Table::new("Files", columns)
            .selection(Bind::given(Selection::single(0)))
            .reorder(ReorderRule::new())
            .deletable(true)
            .space(SpaceAction::Preview)
            .show_items(ui, &source, &mut |_, icx| {
                let seen = seen.clone();
                ListRow::new("File").cells(icx.cells()).cell_field(SIZE, TextField::new("Page range", Bind::given(String::new())), move |out| {
                    for event in out.events {
                        if let EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } | EditEvent::Set { after: value, .. } = event
                        {
                            *seen.borrow_mut() = Some(value);
                        }
                    }
                })
            });
    });
    fixture.in_room(Room::Dialog).settle();
    let field = fixture.by_label("Page range").expect("the cell field");
    fixture.click(&field).type_text("1").settle();
    assert_eq!(edited.borrow().as_deref(), Some("1"), "typing reports an edit before Enter");
}

/// A numeric column that takes its widest cell's width shows that cell whole: the cell paints tabular figures, which
/// the width counts. Measured with proportional figures, the widest number of a column came out short and elided.
#[trial]
fn a_numeric_content_column_shows_its_widest_number_whole() {
    const NUMBERS: [&str; 4] = ["313,219", "10,421", "1,111", "4"];
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, "+", ColumnWidth::Content).numeric()];
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = Table::new("Counts", columns)
            .show_items(ui, &source, &mut |key, icx| ListRow::new("Someone").cells(icx.cells()).cell(SIZE, NUMBERS[*key]));
    });
    fixture.in_room(Room::Dialog).settle();
    for number in NUMBERS {
        assert!(fixture.texts().iter().any(|painted| painted.text == number), "{number} shows whole");
    }
}

#[trial]
fn a_table_cell_can_show_a_field_followed_by_text() {
    use craft_ui::contract::Bind;
    use craft_ui::text::TextField;
    for (direction, column) in [
        (craft_i18n::Direction::Ltr, NAME),
        (craft_i18n::Direction::Rtl, NAME),
        (craft_i18n::Direction::Ltr, SIZE),
        (craft_i18n::Direction::Rtl, SIZE),
    ] {
        let mut fixture = Fixture::new(move |ui| {
            let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, "Pages", ColumnWidth::Content)];
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            Table::new("Files", columns).show_items(ui, &source, &mut |_, icx| {
                ListRow::new("File").cells(icx.cells()).cell_field_suffix(column.clone(), "2 of 3").cell_field(
                    column.clone(),
                    TextField::new("Page range", Bind::given(String::new())).placeholder("Choose pages 1–3"),
                    |_| {},
                )
            });
        });
        fixture.in_room(Room::Dialog).direction(direction).settle();
        let field = fixture.by_label("Page range").expect("the range field");
        let count = fixture.texts().iter().find(|text| text.text == "2 of 3").expect("the count is painted").rect;
        assert!(
            if direction == craft_i18n::Direction::Ltr { field.rect.right() <= count.left() } else { count.right() <= field.rect.left() },
            "field {:?} and count {count:?} follow reading order",
            field.rect
        );
        assert!(field.rect.width() >= 80.0, "the field keeps room for a range: {:?}", field.rect);
    }
}

#[trial]
fn an_accessibility_focused_table_cell_field_reports_typing() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Bind;
    use craft_ui::testing::focus::AccessActionKind;
    use craft_ui::text::TextField;
    let edited = Rc::new(RefCell::new(None::<String>));
    let seen = edited.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, "Pages", ColumnWidth::Content)];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        Table::new("Files", columns).show_items(ui, &source, &mut |_, icx| {
            let seen = seen.clone();
            ListRow::new("File").cells(icx.cells()).cell_field(
                SIZE,
                TextField::new("Page range", Bind::given(String::new())).placeholder("All pages"),
                move |out| {
                    for event in out.events {
                        if let EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } | EditEvent::Set { after: value, .. } = event
                        {
                            *seen.borrow_mut() = Some(value);
                        }
                    }
                },
            )
        });
    });
    fixture.in_room(Room::Dialog).settle();
    let field = fixture.by_label("Page range").expect("the field");
    fixture.access(AccessActionKind::Focus, &field).type_text("1").settle();
    assert_eq!(edited.borrow().as_deref(), Some("1"), "typing after accessibility focus reports the edit");
}

const NAME: ColumnKey = ColumnKey::new("name");
const SIZE: ColumnKey = ColumnKey::new("size");
const DATE: ColumnKey = ColumnKey::new("date");
const LONG: &str = "A file name far longer than the column it starts in";

/// A table of `names` whose name column starts `controls` control heights wide; the app applies the widths the
/// table reports. Returns the fixture and the column events seen.
fn files(names: &'static [&'static str], controls: f32) -> (Fixture, Rc<RefCell<Vec<ColumnEvent>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let width: Rc<Cell<Option<f32>>> = Rc::new(Cell::new(None));
    let seen = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let name = width.get().map_or(ColumnWidth::Controls(controls), ColumnWidth::Fixed);
        let columns = vec![ColumnSpec::new(NAME, "Name", name).resizable(), ColumnSpec::new(SIZE, "Size", ColumnWidth::Controls(4.0)).resizable()];
        let keys: Vec<usize> = (0..names.len()).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let out = Table::new("Files", columns).show_items(ui, &source, &mut |key, icx| ListRow::new(names[*key]).cells(icx.cells()));
        for event in out.events {
            if let CollectionEvent::Column(column) = event {
                if let ColumnEvent::Resized { key, width: wide, .. } = &column
                    && *key == NAME
                {
                    width.set(Some(*wide));
                }
                seen.borrow_mut().push(column);
            }
        }
    });
    fixture.in_room(Room::Dialog).settle();
    (fixture, events)
}

fn elided(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().find(|painted| painted.text == text).is_some_and(|painted| painted.elided)
}

/// Double clicks the end edge of the header cell `label`; returns the cell's width before.
fn fit(fixture: &mut Fixture, label: &str) -> f32 {
    let cell = fixture.by_label(label).expect("the header cell's node").rect;
    let edge = Pos2::new(cell.right() - 1.0, cell.center().y);
    fixture.click_at(edge).click_at(edge).settle();
    cell.width()
}

fn resized(events: &RefCell<Vec<ColumnEvent>>) -> Option<f32> {
    events.borrow().iter().rev().find_map(|event| match event {
        ColumnEvent::Resized { key, width, .. } if *key == NAME => Some(*width),
        _ => None,
    })
}

/// A double click on a narrow column's edge widens it until its longest name in view shows whole; on a wide column of
/// short names it narrows it, never below its header label.
#[trial]
fn a_double_click_on_a_column_edge_fits_the_column_to_its_widest_cell() {
    let (mut fixture, events) = files(&["A", LONG], 2.0);
    assert!(elided(&fixture, LONG), "the long name is cut in the narrow column");
    let before = fit(&mut fixture, "Name");
    let after = resized(&events).expect("the fit reports the column's new width");
    assert!(after > before, "the column grew: {before} -> {after}");
    assert!(!elided(&fixture, LONG), "the long name shows whole");
    assert!(events.borrow().iter().all(|event| !matches!(event, ColumnEvent::Sort { .. })), "the double click sorts nothing");

    let (mut fixture, events) = files(&["A", "B"], 12.0);
    let before = fit(&mut fixture, "Name");
    let after = resized(&events).expect("the fit reports the column's new width");
    assert!(after < before, "the column narrowed to its short names: {before} -> {after}");
    assert!(!elided(&fixture, "Name"), "the header label still shows whole");
}

/// The left edge of the painted run `text`.
fn left_of(fixture: &Fixture, text: &str) -> f32 {
    fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect.left()).expect("the text was painted")
}

/// A metadata table of one group with `names`, each with the value "v{n}"; returns the fixture and the table's rect.
fn metadata(names: &'static [&'static str]) -> (Fixture, Rc<Cell<Rect>>) {
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let held = rect.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = names.iter().enumerate().map(|(at, name)| MetadataRow::new(*name, format!("v{at}"))).collect();
        let groups = vec![MetadataGroup::new("Camera", rows)];
        held.set(MetadataTable::new("Metadata", &groups).show(ui).response.rect);
    });
    fixture.in_room(Room::Dialog).settle();
    (fixture, rect)
}

/// The name column is as wide as its widest name while that is narrower than a third of the table, and a third of the
/// table when a name is wider. An idle table measures its rows once, not every pass.
#[trial]
fn the_metadata_name_column_fits_its_widest_name_up_to_a_third_of_the_table() {
    let (mut short, rect) = metadata(&["ISO", "Exposure"]);
    let table = rect.get();
    assert!(!elided(&short, "Exposure"), "a short name shows whole");
    let short_value = left_of(&short, "v1");
    let name_end = short.texts().iter().find(|painted| painted.text == "Exposure").expect("the name was painted").rect.right();
    let padding = short_value - name_end;
    assert!(short_value - table.left() < table.width() / 3.0, "short names leave the values more than two thirds");
    short.idle(2);
    assert!(craft_ui::runtime::measure::widest_runs(short.ctx()).is_empty(), "an idle table keeps its rows' measure");

    let (long, _) = metadata(&["ISO", LONG]);
    assert!(elided(&long, LONG), "a name wider than a third of the table is cut");
    let long_value = left_of(&long, "v1");
    assert!(long_value > short_value, "a longer name widens the name column");
    assert!(long_value - table.left() <= table.width() / 3.0 + padding, "the name column stops at a third of the table");
}

/// The search field sits at the top of the metadata table, inset at its sides only, and the first group's row starts
/// where the field ends: no gap above the first group. A field's wrapped value keeps its row a text row high.
#[trial]
fn the_metadata_filter_sits_in_the_header_with_no_gap_above_the_first_group() {
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let held = rect.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut filter = String::new();
        let groups = vec![MetadataGroup::new("Camera", vec![MetadataRow::new("Make", "FUJIFILM")])];
        held.set(MetadataTable::new("Metadata", &groups).filter(Bind::bound(&mut filter)).show(ui).response.rect);
    });
    fixture.in_room(Room::Dialog).settle();
    let whole = rect.get();
    let field = fixture.by_label("Filter fields").expect("the search field's node").rect;
    let group = fixture.by_label("Camera").expect("the group's row").rect;
    assert!((field.top() - whole.top()).abs() < 0.5, "nothing above the field: {field:?} in {whole:?}");
    assert!(field.left() > whole.left(), "the field is inset at its start: {field:?} in {whole:?}");
    assert!((group.top() - field.bottom()).abs() < 0.5, "the first group starts where the field ends: {group:?} under {field:?}");
    let make = fixture.by_label("Make").expect("the field's row").rect;
    assert!((make.height() - group.height()).abs() < 0.5, "a row with a one-line wrapped value is as tall as a text row: {make:?}, {group:?}");
}

/// A table sorted by its hideable Size column, with movable Name and Date columns; the app drops its sort on
/// `Unsorted`. Returns the fixture and the column events seen.
fn sorted_files() -> (Fixture, Rc<RefCell<Vec<ColumnEvent>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let sort = Rc::new(RefCell::new(Some(ColumnSort::ascending(SIZE))));
    let seen = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::Controls(6.0)).movable(),
            ColumnSpec::new(SIZE, "Size", ColumnWidth::Controls(4.0)).sortable().hideable(),
            ColumnSpec::new(DATE, "Date", ColumnWidth::Controls(4.0)).movable(),
        ];
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let shown = sort.borrow().clone();
        let out =
            Table::new("Files", columns).sort(shown).show_items(ui, &source, &mut |key, icx| ListRow::new(format!("File {key}")).cells(icx.cells()));
        for event in out.events {
            if let CollectionEvent::Column(column) = event {
                if column == ColumnEvent::Unsorted {
                    *sort.borrow_mut() = None;
                }
                seen.borrow_mut().push(column);
            }
        }
    });
    fixture.in_room(Room::Dialog).settle();
    (fixture, events)
}

fn headers(fixture: &Fixture) -> Vec<String> {
    fixture.by_role(Role::COLUMN_HEADER).iter().filter_map(|target| fixture.tree().name_of(target.node).map(str::to_owned)).collect()
}

fn secondary_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]).settle();
}

/// The menu row named `label` of `role`.
fn menu_row(fixture: &Fixture, role: Role, label: &str) -> Option<craft_ui::testing::Target> {
    fixture.by_role(role).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label))
}

/// A secondary click on a header opens the header menu; unchecking a hideable column hides it, reports it and, as it
/// was the sorted one, reports the rows unsorted, and the menu stays open; Reset Columns brings it back. A secondary
/// click on the empty header after the last column opens the menu without the column commands.
#[trial]
fn the_header_menu_hides_shows_and_resets_columns() {
    let (mut fixture, events) = sorted_files();
    assert_eq!(headers(&fixture), ["Name", "Size", "Date"]);
    let name = fixture.by_label("Name").expect("the header cell").center();
    secondary_click(&mut fixture, name);
    let size = menu_row(&fixture, Role::MENU_ITEM_CHECK_BOX, "Size").expect("the menu lists the hideable column");
    assert!(menu_row(&fixture, Role::MENU_ITEM_CHECK_BOX, "Name").is_none(), "a column that can't be hidden has no check");
    assert!(menu_row(&fixture, Role::MENU_ITEM, "Move Column Right").is_some(), "the menu of a header lists the column commands");
    fixture.click(&size).settle();
    assert_eq!(headers(&fixture), ["Name", "Date"], "the hidden column leaves the header");
    assert!(events.borrow().contains(&ColumnEvent::Shown { key: SIZE, shown: false }), "the hide is reported");
    assert!(events.borrow().contains(&ColumnEvent::Unsorted), "hiding the sorted column drops the sort");
    let reset = menu_row(&fixture, Role::MENU_ITEM, "Reset Columns").expect("the menu stays open after a check");
    fixture.click(&reset).settle();
    assert_eq!(headers(&fixture), ["Name", "Size", "Date"], "Reset Columns shows every column again");
    assert!(events.borrow().contains(&ColumnEvent::Reset), "the reset is reported");

    let date = fixture.by_label("Date").expect("the header cell").rect;
    let table = fixture.shown();
    let room = Pos2::new((date.right() + table.right()) / 2.0, date.center().y);
    secondary_click(&mut fixture, room);
    assert!(menu_row(&fixture, Role::MENU_ITEM, "Reset Columns").is_some(), "the empty header opens the header menu");
    assert!(menu_row(&fixture, Role::MENU_ITEM, "Move Column Right").is_none(), "with no column there are no column commands");
}

/// The hideable columns of a table whose header menu is taller than the room on either side of the point it opens at.
const EXTRA: [&str; 14] =
    ["Kind", "Owner", "Group", "Created", "Modified", "Opened", "Tags", "Rating", "Label", "Path", "Format", "Pixels", "Profile", "Author"];

/// A header menu opened at a point mid-window, too tall for the room above or below the point but not for the window,
/// covers the point and shows every row.
#[trial]
fn a_header_menu_too_tall_for_either_side_of_its_point_covers_it_and_shows_every_row() {
    let mut fixture = Fixture::new(|ui| {
        ui.add_space(270.0);
        let mut columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::Controls(4.0)).movable()];
        columns.extend(EXTRA.iter().map(|name| ColumnSpec::new(ColumnKey::new(name), *name, ColumnWidth::Controls(2.0)).hideable()));
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        Table::new("Files", columns).show_items(ui, &source, &mut |key, icx| ListRow::new(format!("File {key}")).cells(icx.cells()));
    });
    fixture.settle();
    let at = fixture.by_label("Name").expect("the header cell").center();
    secondary_click(&mut fixture, at);
    let room = fixture.ctx().content_rect();
    let first = menu_row(&fixture, Role::MENU_ITEM_CHECK_BOX, EXTRA[0]).expect("the first column's row").rect;
    let last = menu_row(&fixture, Role::MENU_ITEM, "Reset Columns").expect("the last row").rect;
    let tall = last.bottom() - first.top();
    assert!(tall > at.y - room.top() && tall > room.bottom() - at.y, "the rows ({tall}) fit on neither side of the point {at:?}");
    let menus = fixture.by_role(Role::MENU);
    assert!(!menus.is_empty(), "the header menu is open");
    for menu in menus {
        assert!(room.contains_rect(menu.rect), "the menu {:?} stays inside the window {room:?}", menu.rect);
        assert!(menu.rect.contains_rect(first) && menu.rect.contains_rect(last), "every row shows: {first:?} to {last:?} in {:?}", menu.rect);
    }
}

/// A body that gets shorter around a table scrolls the focused header cell back into view, also where it showed only
/// the top of the table before. Regression: the table took the request and the cell stayed out of view.
#[trial]
fn a_shorter_scrolling_body_reveals_the_focused_header_cell() {
    use craft_ui::contract::{Props as _, Scroll, Show as _, ShowContainer as _, scroll_position};
    use craft_ui::layout_components::Stack;
    use craft_ui::testing::layout::Block;
    use egui::{Id, Vec2};

    for partly in [false, true] {
        let (owner, table) = (Id::unique("scrolling body"), Id::unique("table"));
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().id(owner).fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                Block::new(Vec2::new(100.0, 240.0)).show(ui);
                let columns = vec![
                    ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)).sortable(),
                    ColumnSpec::new(SIZE, "Size", ColumnWidth::fill(1.0)).sortable(),
                ];
                let source = keyed(&[0_usize, 1, 2], |key: &usize| *key);
                Table::new("Files", columns)
                    .id(table)
                    .natural_height(true)
                    .show_items(ui, &source, &mut |key, icx| ListRow::new(format!("File {key}")).cells(icx.cells()));
                Block::new(Vec2::new(100.0, 450.0)).show(ui);
            });
        });
        let tall = 450.0;
        fixture.room(Vec2::new(400.0, tall)).settle();
        // Tab enters the rows; Shift+Tab goes back to the header row.
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::SHIFT).settle();
        let focused = fixture.focused_stop();
        assert!(focused.is_some_and(|(id, part)| id == table && part.is_some()), "a header cell has the focus: {focused:?}");
        let cell = fixture.by_label("Name").expect("the header cell").rect;
        let last = fixture.by_label("File 2").expect("the last row").rect;
        assert!(last.bottom() <= tall, "the table starts wholly in view");
        if partly {
            fixture.room(Vec2::new(400.0, cell.bottom() + 4.0)).settle();
        }
        assert_eq!(scroll_position(fixture.ctx(), owner).y, 0.0, "partly {partly}: the cell is in view");

        let short = cell.top() - 40.0;
        fixture.room(Vec2::new(400.0, short)).settle();
        let (offset, expected) = (scroll_position(fixture.ctx(), owner).y, f64::from(cell.bottom() - short));
        assert!((offset - expected).abs() <= 1.0, "partly {partly}: the body scrolls {offset}, not {expected}");
        assert_eq!(fixture.focused_stop(), focused);
    }
}

/// A body that gets shorter and narrower scrolls to no header cell that the narrower table cannot show: a table as tall
/// as its rows does not scroll its columns sideways.
#[trial]
fn a_narrower_body_scrolls_to_no_header_cell_the_table_cuts_off() {
    use craft_ui::contract::{Props as _, Scroll, Show as _, ShowContainer as _, scroll_position};
    use craft_ui::layout_components::Stack;
    use craft_ui::testing::layout::Block;
    use egui::{Id, Vec2};

    for (width, scrolls) in [(500.0, true), (200.0, false)] {
        let (owner, table) = (Id::unique("scrolling body"), Id::unique("table"));
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().id(owner).fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                Block::new(Vec2::new(100.0, 240.0)).show(ui);
                let column = |key, header| ColumnSpec::new(key, header, ColumnWidth::Fixed(200.0)).sortable();
                let source = keyed(&[0_usize, 1, 2], |key: &usize| *key);
                let files = Table::new("Files", vec![column(NAME, "Name"), column(SIZE, "Size")]).id(table).natural_height(true);
                files.show_items(ui, &source, &mut |key, icx| ListRow::new(format!("File {key}")).cells(icx.cells()));
                Block::new(Vec2::new(100.0, 450.0)).show(ui);
            });
        });
        fixture.room(Vec2::new(500.0, 450.0)).settle();
        // Tab enters the rows; Shift+Tab goes back to the header row, on its first column.
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::SHIFT).key(Key::ArrowRight, Modifiers::NONE).settle();
        let focused = fixture.focused_stop();
        assert!(focused.is_some_and(|(id, part)| id == table && part.is_some()), "a header cell has the focus: {focused:?}");
        let cell = fixture.by_label("Size").expect("the header cell").rect;
        assert_eq!(scroll_position(fixture.ctx(), owner).y, 0.0);

        let short = cell.top() - 40.0;
        fixture.room(Vec2::new(width, short)).settle();
        let offset = scroll_position(fixture.ctx(), owner).y;
        let expected = if scrolls { f64::from(cell.bottom() - short) } else { 0.0 };
        assert!((offset - expected).abs() <= 1.0, "{width} wide: the body scrolls {offset}, not {expected}");
        assert_eq!(fixture.focused_stop(), focused);
    }
}

/// Ctrl or Cmd with Right on a focused movable header moves its column one place on; Right alone moves the focus.
/// macOS makes Cmd+Right a move to the line's end, which the header reads the same.
#[trial]
fn ctrl_or_cmd_with_an_arrow_moves_the_focused_column() {
    for os in [Os::Linux, Os::Mac] {
        let (mut fixture, events) = sorted_files();
        fixture.os(os);
        // Tab enters the rows; Shift+Tab goes back to the header row, on its first column.
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::SHIFT).settle();
        fixture.key(Key::ArrowRight, Modifiers::COMMAND).settle();
        let moves: Vec<ColumnEvent> = events.borrow().iter().filter(|event| matches!(event, ColumnEvent::Moved { .. })).cloned().collect();
        assert_eq!(moves.len(), 1, "{os:?}: one move: {moves:?}");
        assert!(matches!(&moves[0], ColumnEvent::Moved { key, to, .. } if *key == NAME && *to == 1));
        assert_eq!(headers(&fixture), ["Size", "Name", "Date"]);
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        assert_eq!(events.borrow().iter().filter(|event| matches!(event, ColumnEvent::Moved { .. })).count(), 1, "a plain arrow moves no column");
    }
}

/// A header cell hosts a text field that edits, its press does not sort and the header label stays its column's name;
/// a column built with `removable` shows a control that reports its column once when pressed, and none when disabled.
#[trial]
fn a_header_field_edits_and_a_header_remove_reports_its_column() {
    let events = Rc::new(RefCell::new(Vec::<ColumnEvent>::new()));
    let edits = Rc::new(Cell::new(0_u32));
    let text = Rc::new(RefCell::new(String::new()));
    let (seen, counted, held) = (events.clone(), edits.clone(), text.clone());
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::Controls(10.0)).sortable().removable("Remove Name", true),
            ColumnSpec::new(SIZE, "Size", ColumnWidth::Controls(6.0)).removable("Remove Size", false),
        ];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let mut draft = held.borrow().clone();
        let out = Table::new("Files", columns)
            .header_field(NAME, TextField::new("Name title", Bind::bound(&mut draft)), |_| counted.set(counted.get() + 1))
            .show_items(ui, &source, &mut |key, icx| ListRow::new(format!("File {key}")).cells(icx.cells()));
        *held.borrow_mut() = draft;
        for event in out.events {
            if let CollectionEvent::Column(column) = event {
                seen.borrow_mut().push(column);
            }
        }
    });
    fixture.in_room(Room::Dialog).settle();
    assert!(fixture.by_label("Name").is_some(), "the column header keeps its name");

    // Tab enters the rows; Shift+Tab goes back to the header's roving group.
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::SHIFT).settle();
    let first = fixture.focused_stop().expect("Shift+Tab reaches the header's group");
    // The hosted field joins the header's roving group beside the header parts, so arrows reach both kinds of stop.
    let mut stops = vec![first];
    for _ in 0..4 {
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        if let Some(stop) = fixture.focused_stop().filter(|stop| !stops.contains(stop)) {
            stops.push(stop);
        }
    }
    assert!(stops.iter().any(|(_, part)| part.is_some()), "the header's group has a header part: {stops:?}");
    assert!(stops.iter().any(|(_, part)| part.is_none()), "the hosted field is a stop of the header's group: {stops:?}");

    let field = fixture.by_label("Name title").expect("the hosted field's node");
    fixture.click(&field).type_text("x").settle();
    assert_eq!(text.borrow().as_str(), "x", "typing in the header cell edits the field");
    assert!(edits.get() > 0, "the field's output reaches the closure");
    assert!(events.borrow().iter().all(|event| !matches!(event, ColumnEvent::Sort { .. })), "a press on the field does not sort");

    let remove = fixture.by_label("Remove Size").expect("the disabled remove control still shows");
    fixture.click(&remove).settle();
    assert!(events.borrow().iter().all(|event| !matches!(event, ColumnEvent::Removed { .. })), "a disabled control reports nothing");
    let remove = fixture.by_label("Remove Name").expect("the remove control's node");
    fixture.click(&remove).settle();
    let removed: Vec<ColumnEvent> = events.borrow().iter().filter(|event| matches!(event, ColumnEvent::Removed { .. })).cloned().collect();
    assert_eq!(removed, [ColumnEvent::Removed { key: NAME }], "one press reports its column once");
}

/// The heights of a tree's row, a plain list's row and a table's row shown together under the app sizes `sizes`.
fn tree_list_and_table_rows(sizes: &[u8]) -> (f32, f32, f32) {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Stack;
    use craft_ui::list::List;
    use craft_ui::runtime::env::RootEnv;
    let mut fixture = Fixture::new(|ui| {
        Stack::new().show(ui, |ui, _| {
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            List::new("Effects").tree(true).show_items(ui, &source, &mut |_, _| ListRow::new("Tree row").depth(0));
            List::new("Recent").show_items(ui, &source, &mut |_, _| ListRow::new("List row"));
            let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))];
            Table::<usize>::new("Files", columns).show_items(ui, &source, &mut |_, icx| ListRow::new("Table row").cells(icx.cells()));
        });
    });
    let mut root = RootEnv::new();
    root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes).expect("valid app sizes"));
    fixture.root(root).room(egui::Vec2::new(300.0, 400.0)).settle();
    let height = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} shows")).rect.height();
    (height("Tree row"), height("List row"), height("Table row"))
}

/// A tree's rows take `size.row.tree`; a plain list's (recent files, a pick list) and a table's take `size.row.item`:
/// an app that sets both gets each, and one that sets the item rows alone keeps its tree rows as high.
#[trial]
fn a_tree_row_takes_the_tree_row_height_and_a_plain_list_or_table_row_the_item_row_height() {
    let (tree, list, table) = tree_list_and_table_rows(br#"{ "all": { "size.row.item": 36, "size.row.tree": 22 } }"#);
    assert!(tree < table, "the tree row takes the shorter tree height: {tree} against the table's {table}");
    assert!((list - table).abs() < 0.5, "a plain list's row is as high as a table's: {list} against {table}");
    let (tree, _, table) = tree_list_and_table_rows(br#"{ "all": { "size.row.item": 36 } }"#);
    assert!((tree - table).abs() < 0.5, "an app that sets only the item rows keeps its tree rows as high: {tree} against {table}");
}

/// A table wider than its room: a fill name column and four numeric columns.
fn wide_table() -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        let numeric = |key: &'static str, header: &'static str| ColumnSpec::new(ColumnKey::new(key), header, ColumnWidth::Controls(3.0)).numeric();
        let columns = vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)),
            numeric("pages", "Pages"),
            numeric("size", "Size"),
            numeric("age", "Age"),
            numeric("count", "Count"),
        ];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        Table::<usize>::new("Files", columns).show_items(ui, &source, &mut |_, icx| {
            ListRow::new(LONG).cells(icx.cells()).cell(ColumnKey::new("pages"), "12").cell(ColumnKey::new("count"), "7")
        });
    });
    fixture.room(egui::Vec2::new(300.0, 200.0)).settle();
    fixture
}

fn painted(fixture: &Fixture, text: &str) -> Rect {
    fixture.texts().iter().find(|painted| painted.text == text).map(|painted| painted.rect).expect("the text was painted")
}

#[trial]
fn columns_wider_than_the_table_keep_their_least_width_scroll_sideways_with_the_header_and_keep_their_text_in_their_cells() {
    let mut fixture = wide_table();
    let header = |fixture: &Fixture, label: &str| fixture.by_label(label).expect("the header cell's node").rect;
    let table = fixture.by_role(Role::TABLE).first().expect("the table's node").rect;
    let (name, pages, count) = (header(&fixture, "Name"), header(&fixture, "Pages"), header(&fixture, "Count"));
    assert!(name.width() >= pages.width() * 2.0 / 3.0 - 0.5, "the fill column keeps the least column width: {name:?} beside {pages:?}");
    assert!(count.right() > table.right(), "the columns run past the table: {count:?} in {table:?}");
    let label = fixture.texts().iter().find(|painted| painted.text == LONG).cloned().expect("the label was painted");
    assert!(label.elided && label.rect.right() <= name.right() + 0.5, "the label stays in its column: {:?} in {name:?}", label.rect);
    let figure = painted(&fixture, "12");
    assert!(pages.right() - figure.right() < figure.left() - pages.left(), "a numeric cell ends at its column's end: {figure:?} in {pages:?}");
    let heading = painted(&fixture, "Pages");
    assert!(pages.right() - heading.right() < heading.left() - pages.left(), "a numeric header ends at its column's end: {heading:?} in {pages:?}");
    let before = painted(&fixture, "7");
    fixture.frame(vec![pointer::moved(table.center())]);
    fixture.frame(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::Vec2::new(-40.0, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }]);
    fixture.settle();
    let (moved_cell, moved_text) = (count.left() - header(&fixture, "Count").left(), before.left() - painted(&fixture, "7").left());
    assert!(moved_cell > 1.0, "the wheel scrolls the columns sideways: {moved_cell}");
    assert!((moved_cell - moved_text).abs() < 0.5, "the header scrolls with the rows: header {moved_cell}, row {moved_text}");
}

/// Production's header menu lists Reset Columns and no column commands: a table can ask for that menu.
#[trial]
fn a_plain_header_menu_lists_no_column_commands() {
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::Controls(6.0)).movable(),
            ColumnSpec::new(DATE, "Date", ColumnWidth::Controls(4.0)).movable(),
        ];
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        Table::new("Files", columns)
            .plain_header_menu(true)
            .show_items(ui, &source, &mut |key, icx| ListRow::new(format!("File {key}")).cells(icx.cells()));
    });
    fixture.in_room(Room::Dialog).settle();
    let name = fixture.by_label("Name").expect("the header cell").center();
    secondary_click(&mut fixture, name);
    assert!(menu_row(&fixture, Role::MENU_ITEM, "Reset Columns").is_some(), "the menu opens with Reset Columns");
    assert!(menu_row(&fixture, Role::MENU_ITEM, "Move Column Right").is_none(), "no column commands");
    assert!(menu_row(&fixture, Role::MENU_ITEM, "Resize Column…").is_none(), "no Resize Column");
}

/// Host commands precede the built-in rows in either header menu and run when chosen.
#[trial]
fn host_command_rows_lead_the_header_menu_and_run_their_command() {
    use craft_ui::runtime::commands::{AppCatalog, CommandDef, CommandInput, CommandRef, Scope};
    use craft_ui::runtime::frame::take_output;
    const EDIT: &str = "trial.edit_columns";
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::Controls(6.0)).hideable()];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        Table::new("Files", columns)
            .header_commands(vec![CommandRef::new(EDIT)])
            .show_items(ui, &source, &mut |_, icx| ListRow::new("File").cells(icx.cells()));
    });
    let catalog = AppCatalog::new(vec![CommandDef::new(EDIT, "Edit Columns…", Scope::app())], 1).expect("catalog");
    fixture.commands(CommandInput::new().catalog(catalog)).in_room(Room::Dialog).settle();
    for empty in [false, true] {
        let header = fixture.by_label("Name").expect("header").rect;
        let point = if empty { Pos2::new((header.right() + fixture.shown().right()) / 2.0, header.center().y) } else { header.center() };
        secondary_click(&mut fixture, point);
        let command = menu_row(&fixture, Role::MENU_ITEM, "Edit Columns…").expect("host command");
        let reset = menu_row(&fixture, Role::MENU_ITEM, "Reset Columns").expect("reset");
        let column = menu_row(&fixture, Role::MENU_ITEM_CHECK_BOX, "Name").expect("column choice");
        assert!(command.rect.bottom() <= column.rect.top() && command.rect.bottom() <= reset.rect.top());
        take_output(fixture.ctx());
        fixture.click(&command).settle();
        assert!(take_output(fixture.ctx()).fired.iter().any(|fired| fired.command.id == EDIT));
    }
}

/// A story sees an app command once without taking the host's frame output.
#[trial]
fn story_commands_are_delivered_without_consuming_the_host_output() {
    use craft_ui::runtime::commands::{AppCatalog, CommandDef, CommandInput, FireSource, Scope, fire};
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::{Story, StoryData, StoryOutput};
    const EDIT: &str = "trial.story_edit_columns";
    fn story(ui: &mut egui::Ui, data: &mut StoryData) -> StoryOutput {
        let count = data.take_commands(ui).into_iter().filter(|fired| fired.command.id == EDIT).count();
        *data.value("received", 0_usize) += count;
        StoryOutput::default()
    }
    let mut fixture = Fixture::story(&Story::new("host command", story));
    let catalog = AppCatalog::new(vec![CommandDef::new(EDIT, "Edit Columns", Scope::app())], 1).expect("catalog");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    take_output(fixture.ctx());
    assert!(fire(fixture.ctx(), EDIT, FireSource::Menu));
    fixture.frame(vec![]).settle();
    assert_eq!(*fixture.data().present::<usize>("received").expect("story ran"), 1);
    assert_eq!(take_output(fixture.ctx()).fired.iter().filter(|fired| fired.command.id == EDIT).count(), 1);
    fixture.frame(vec![]).settle();
    assert_eq!(*fixture.data().present::<usize>("received").expect("story ran"), 1);
}

/// A narrow sorted header elides its label while keeping room for its sort mark.
#[trial]
fn a_sorted_headers_label_ends_before_its_sort_mark() {
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![ColumnSpec::new(NAME, LONG, ColumnWidth::Controls(4.0)).sortable()];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        Table::new("Files", columns)
            .sort(Some(ColumnSort::ascending(NAME)))
            .show_items(ui, &source, &mut |_, icx| ListRow::new("File").cells(icx.cells()));
    });
    fixture.in_room(Room::Dialog).settle();
    let header = fixture.by_label(LONG).expect("header").rect;
    let shapes = fixture.frame_clipped_shapes();
    let label = fixture.texts().iter().find(|text| text.text == LONG && header.intersects(text.rect)).expect("header label");
    assert!(label.elided, "the long header is elided");
    let label_end = label.rect.right().min(label.clip.right());
    let shown_label = egui::Rect::from_min_max(label.rect.min, egui::pos2(label_end, label.rect.bottom()));
    for (_, shape) in &shapes {
        if matches!(shape, egui::Shape::Mesh(_)) {
            let rect = shape.visual_bounding_rect();
            assert!(!header.contains_rect(rect) || !rect.intersects(shown_label), "mesh {rect:?} overlaps label {shown_label:?}");
        }
    }
}

/// A field the host keys carries that whole key on its own row: the keyed node holds the field's name and value and
/// lies below the other field's row.
#[trial]
fn a_keyed_metadata_field_names_its_own_row() {
    let mut fixture = Fixture::new(|ui| {
        let groups = vec![MetadataGroup::new("Camera", vec![MetadataRow::new("Make", "FUJIFILM"), MetadataRow::new("Model", "X100")])];
        let _ = MetadataTable::new("Metadata", &groups).field_key(craft_ui::table::FieldKey::Field(0, 1), "metadata.camera.model").show(ui);
    });
    fixture.room(egui::Vec2::new(400.0, 300.0)).settle();
    let found = fixture.tree().find_key("metadata.camera.model");
    assert_eq!(found.len(), 1, "the key names one node");
    let row = fixture.tree().bounds_of(found[0]).expect("the keyed row is laid out");
    let model = fixture.by_label("X100").expect("the Model value");
    let make = fixture.by_label("FUJIFILM").expect("the Make value");
    assert!(row.contains(model.rect.center()), "the keyed row holds the Model field");
    assert!(!row.contains(make.rect.center()), "the keyed row is not the Make field");
}

/// In a field picker a plain click on a field's row flips its check, as a check box's label does, again on the row
/// already picked; a click on the check box itself flips it once.
#[trial]
fn a_click_on_a_picker_fields_row_flips_its_check_once() {
    let chosen = Rc::new(RefCell::new(vec!["Make".to_owned(), "Model".to_owned()]));
    let held = chosen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = ["Make", "Model", "Lens"].map(|name| MetadataRow::new(name, "")).to_vec();
        let groups = vec![MetadataGroup::new("", rows)];
        let mut keys = held.borrow_mut();
        let _ = MetadataTable::new("Columns", &groups).choose(Bind::bound(&mut *keys)).show(ui);
    });
    fixture.room(egui::Vec2::new(400.0, 300.0)).settle();
    let model = fixture.by_label("Model").expect("the Model row");
    fixture.click(&model).settle();
    assert!(!chosen.borrow().iter().any(|key| key == "Model"), "a click on the row unchecks it: {:?}", chosen.borrow());
    let model = fixture.by_label("Model").expect("the Model row");
    fixture.click(&model).settle();
    assert!(chosen.borrow().iter().any(|key| key == "Model"), "a second click on the picked row checks it again: {:?}", chosen.borrow());
    let lens = *fixture.by_role(Role::CHECK_BOX).get(2).expect("the Lens check box");
    fixture.click(&lens).settle();
    assert!(chosen.borrow().iter().any(|key| key == "Lens"), "a click on the check box checks it, once: {:?}", chosen.borrow());
}

/// A `Content` column of a table with no rows is as wide as its header label: the label shows whole, not elided.
#[trial]
fn an_empty_tables_content_column_shows_its_whole_header() {
    const HEADER: &str = "Keyboard Shortcut";
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, HEADER, ColumnWidth::Content)];
        let source = keyed(&[] as &[usize], |key: &usize| *key);
        Table::new("Files", columns).empty("No files").show_items(ui, &source, &mut |_, icx| ListRow::new("A").cells(icx.cells()));
    });
    fixture.in_room(Room::Dialog).settle();
    let header = column_rect(&fixture, HEADER);
    let painted = fixture.texts().iter().find(|text| text.text == HEADER).expect("the header label is painted whole");
    assert!(header.width() >= painted.rect.width(), "the column {header:?} holds its label {:?}", painted.rect);
}

/// A table of `Fill` columns in a body sized from its content (a dialog sized from its content) takes its columns at
/// their content's width: the body is as wide as the widest row, so no path is elided, and the columns still fill.
#[trial]
fn a_content_sized_body_holding_a_fill_column_table_is_as_wide_as_its_widest_row() {
    use craft_ui::contract::{Props as _, ShowContainer as _, Sizing};
    use craft_ui::layout_components::Stack;
    const PATH: &str = "/media/projects/wedding/footage/day two/ceremony/camera b/clip_0042.mov";
    let mut fixture = Fixture::new(|ui| {
        Stack::new().sizing(Sizing::Content).show(ui, |ui, _| {
            let columns = vec![ColumnSpec::new(NAME, "File Path", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, "Status", ColumnWidth::fill(1.0))];
            let source = keyed(&[0_usize, 1], |key: &usize| *key);
            Table::new("Files", columns).show_items(ui, &source, &mut |key, icx| {
                ListRow::new(if *key == 0 { PATH } else { "a.mov" }).cells(icx.cells()).cell(SIZE, "Missing")
            });
        });
    });
    fixture.in_room(Room::Dialog).settle();
    let painted = fixture.texts().iter().find(|text| text.text == PATH).map(|text| text.rect);
    let painted = painted.expect("the long path is painted whole, not elided");
    let path = column_rect(&fixture, "File Path");
    assert!(path.width() >= painted.width(), "the path column {path:?} holds the widest path {painted:?}");
    assert!(table_rect(&fixture).right() >= column_rect(&fixture, "Status").right() - 0.5, "the columns stay inside the table");
}

/// Guards a `Fill`-column table's width in a dialog sized from its content (Link Media's): the dialog's other row is
/// narrow and the table's widest row is wider than the dialog's least width, so the dialog takes the table at its rows'
/// width and the widest path shows whole. A table that counted its `Fill` columns at their least width would hold the
/// dialog at its least width and cut the path.
#[trial]
fn a_content_sized_dialog_widens_to_its_fill_column_tables_widest_row() {
    use craft_ui::contract::{LeastWidth, Show as _, ShowContainer as _};
    use craft_ui::display::Text;
    use craft_ui::layout_components::Stack;
    use craft_ui::runtime::env::Env;
    const PATH: &str = "/media/projects/wedding/footage/day two/ceremony/camera b/clip_0042.mov";
    let least = Rc::new(Cell::new(0.0_f32));
    let seen = Rc::clone(&least);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Env::of(ui).tokens.size.dialog.least);
        Stack::new().least_width(LeastWidth::Dialog).show(ui, |ui, _| {
            Text::new("Search in").show(ui);
            let columns = vec![ColumnSpec::new(NAME, "File Path", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, "Status", ColumnWidth::fill(1.0))];
            let source = keyed(&[0_usize, 1], |key: &usize| *key);
            Table::new("Files", columns).show_items(ui, &source, &mut |key, icx| {
                ListRow::new(if *key == 0 { PATH } else { "a.mov" }).cells(icx.cells()).cell(SIZE, "Missing")
            });
        });
    });
    fixture.in_room(Room::Dialog).settle();
    let painted = fixture.texts().iter().find(|text| text.text == PATH).expect("the long path is painted");
    assert!(!painted.elided, "the widest path shows whole: {:?}", painted.rect);
    assert!(table_rect(&fixture).width() > least.get(), "the table widened the dialog past its least width {}", least.get());
}

fn column_rect(fixture: &Fixture, label: &str) -> Rect {
    fixture
        .by_role(Role::COLUMN_HEADER)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some(label))
        .expect("the column header")
        .rect
}

fn table_rect(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::TABLE).first().expect("the table").rect
}

fn scroll_columns(fixture: &mut Fixture, delta: f32) {
    let at = table_rect(fixture).center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture
        .frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::Vec2::new(delta, 0.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        }])
        .settle();
}

/// Content columns keep their measured widths while the fill column absorbs spare room and then reaches its least width.
#[trial]
fn a_fill_column_takes_the_spare_width_and_gives_it_up_first() {
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)),
            ColumnSpec::new(SIZE, "Size", ColumnWidth::Content),
            ColumnSpec::new(DATE, "Date", ColumnWidth::Content),
        ];
        let source = keyed(&[0_usize], |key: &usize| *key);
        Table::new("Files", columns)
            .show_items(ui, &source, &mut |_, icx| ListRow::new("A").cells(icx.cells()).cell(SIZE, "123456789 bytes").cell(DATE, "2026-10-01"));
    });
    let room = egui::Vec2::new(900.0, 240.0);
    fixture.room(room).settle();
    let (wide, size, date) = (column_rect(&fixture, "Name"), column_rect(&fixture, "Size"), column_rect(&fixture, "Date"));
    let table = table_rect(&fixture);
    assert!(wide.width() > painted(&fixture, "A").width(), "the fill column is wider than its content");
    assert!((wide.left() - table.left()).abs() < 0.5 && (date.right() - table.right()).abs() < 0.5, "columns span the table");

    let content = size.width() + date.width();
    let outside = room.x - table.width();
    fixture.room(egui::Vec2::new(outside + content + wide.width() / 2.0, room.y)).settle();
    let narrower = column_rect(&fixture, "Name");
    assert!(narrower.width() < wide.width(), "the fill column yields room first");
    assert!((column_rect(&fixture, "Size").width() - size.width()).abs() < 0.5);
    assert!((column_rect(&fixture, "Date").width() - date.width()).abs() < 0.5);
    assert!((column_rect(&fixture, "Date").right() - table_rect(&fixture).right()).abs() < 0.5);

    fixture.room(egui::Vec2::new(outside + content, room.y)).settle();
    let least = column_rect(&fixture, "Name").width();
    assert!(least < narrower.width(), "the fill column can shrink to its least width");
    fixture.room(egui::Vec2::new(outside + content * 0.8, room.y)).settle();
    assert!((column_rect(&fixture, "Name").width() - least).abs() < 0.5, "the fill column stops shrinking");
    assert!((column_rect(&fixture, "Size").width() - size.width()).abs() < 0.5);
    assert!((column_rect(&fixture, "Date").width() - date.width()).abs() < 0.5);
    assert!(column_rect(&fixture, "Date").right() > table_rect(&fixture).right(), "the least widths overflow the room");
    let start = column_rect(&fixture, "Name").left();
    scroll_columns(&mut fixture, -least);
    assert!(column_rect(&fixture, "Name").left() < start, "the remaining shortfall scrolls");
}

/// A `Fill` column keeps the least width it declares, also one that gives way: while its share is larger it fills like
/// the others, in a narrower table they share what it leaves, and in one too narrow for every least the columns scroll
/// sideways. A table as wide as its content counts the declared least.
#[trial]
fn a_fill_column_keeps_the_least_width_it_declares() {
    use craft_ui::contract::{Props as _, ShowContainer as _, Sizing};
    use craft_ui::layout_components::Stack;
    const LEAST: f32 = 200.0;
    fn show(ui: &mut egui::Ui, name: ColumnWidth) {
        let columns = vec![
            ColumnSpec::new(NAME, "Name", name),
            ColumnSpec::new(SIZE, "Size", ColumnWidth::fill(1.0)),
            ColumnSpec::new(DATE, "Date", ColumnWidth::fill(1.0)),
        ];
        let source = keyed(&[0_usize], |key: &usize| *key);
        Table::new("Files", columns).show_items(ui, &source, &mut |_, icx| ListRow::new("A").cells(icx.cells()).cell(SIZE, "1").cell(DATE, "2"));
    }
    for name in [ColumnWidth::fill_at_least(1.0, LEAST), ColumnWidth::fill_at_least(1.0, LEAST).giving_way()] {
        let mut fixture = Fixture::new(move |ui| show(ui, name));
        let widths = |fixture: &Fixture| ["Name", "Size", "Date"].map(|label| column_rect(fixture, label).width());
        fixture.room(egui::Vec2::new(750.0, 240.0)).settle();
        let [wide, size, date] = widths(&fixture);
        assert!(
            wide > LEAST && (wide - size).abs() < 0.5 && (wide - date).abs() < 0.5,
            "{name:?}: equal shares past the least: {wide} {size} {date}"
        );

        fixture.room(egui::Vec2::new(420.0, 240.0)).settle();
        let [kept, size, date] = widths(&fixture);
        assert!((kept - LEAST).abs() < 0.5, "{name:?}: the column keeps its least, not {kept}");
        assert!(size < kept && (size - date).abs() < 0.5, "{name:?}: the others share the rest: {size} {date}");
        assert!((column_rect(&fixture, "Date").right() - table_rect(&fixture).right()).abs() < 0.5, "{name:?}: the columns span the table");

        fixture.room(egui::Vec2::new(260.0, 240.0)).settle();
        let name_column = column_rect(&fixture, "Name");
        assert!((name_column.width() - LEAST).abs() < 0.5, "{name:?}: the column keeps its least in a table too narrow: {name_column:?}");
        scroll_columns(&mut fixture, -40.0);
        assert!(column_rect(&fixture, "Name").left() < name_column.left(), "{name:?}: the columns scroll sideways");

        let mut fixture = Fixture::new(move |ui| {
            Stack::new().sizing(Sizing::Content).show(ui, |ui, _| show(ui, name));
        });
        fixture.in_room(Room::Dialog).settle();
        let (first, last, table) = (column_rect(&fixture, "Name"), column_rect(&fixture, "Date"), table_rect(&fixture));
        assert!(first.width() >= LEAST - 0.5, "{name:?}: the content-sized table gives the column its least: {first:?}");
        assert!(last.right() <= table.right() + 0.5, "{name:?}: the columns fit the content-sized table {table:?}: {last:?}");
    }
}

/// A resized width belongs to the column even when scrolling changes its position in the viewport.
#[trial]
fn a_dragged_column_width_stays_through_sideways_scrolling() {
    let width = Rc::new(Cell::new(None::<f32>));
    let held = width.clone();
    let mut fixture = Fixture::new(move |ui| {
        let name = held.get().map_or(ColumnWidth::Controls(6.0), ColumnWidth::Fixed);
        let columns = vec![
            ColumnSpec::new(NAME, "Name", name).resizable(),
            ColumnSpec::new(SIZE, "Size", ColumnWidth::Controls(6.0)).resizable(),
            ColumnSpec::new(DATE, "Date", ColumnWidth::Controls(6.0)).resizable(),
        ];
        let source = keyed(&[0_usize], |key: &usize| *key);
        let out = Table::new("Files", columns)
            .show_items(ui, &source, &mut |_, icx| ListRow::new("A").cells(icx.cells()).cell(SIZE, "12").cell(DATE, "2026-10-01"));
        // Each pass consumes only the column events it receives; the rerun has no resize to replay.
        for event in out.events {
            if let CollectionEvent::Column(ColumnEvent::Resized { key, width, .. }) = event
                && key == NAME
            {
                held.set(Some(width));
            }
        }
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns the pass");
        }
    });
    fixture.room(egui::Vec2::new(800.0, 240.0)).settle();
    let column = column_rect(&fixture, "Name").width();
    fixture.room(egui::Vec2::new(column * 1.5, 240.0)).settle();
    let before = column_rect(&fixture, "Name");
    let edge = Pos2::new(before.right() - 1.0, before.center().y);
    fixture.drag_at(edge, egui::Vec2::new(before.width() / 4.0, 0.0)).settle();
    let dragged = column_rect(&fixture, "Name");
    assert!(dragged.width() > before.width(), "the edge drag widens its column");
    assert!(width.get().is_some(), "the real resize path reports the width to the owner");
    let start = dragged.left();
    for delta in [-dragged.width() / 4.0, -dragged.width() / 3.0, -dragged.width() / 5.0] {
        let previous = column_rect(&fixture, "Name").left();
        scroll_columns(&mut fixture, delta);
        let scrolled = column_rect(&fixture, "Name");
        assert!(scrolled.left() < previous, "each wheel input moves to another offset");
        assert!((scrolled.width() - dragged.width()).abs() < 0.5, "scrolling preserves the dragged width");
    }
    let back = table_rect(&fixture).width() * 4.0;
    scroll_columns(&mut fixture, back);
    let returned = column_rect(&fixture, "Name");
    assert!((returned.left() - start).abs() < 0.5, "scrolling back reaches the start");
    assert!((returned.width() - dragged.width()).abs() < 0.5, "returning preserves the dragged width");
}

/// A table keyed by name whose rows each end in a button named after the row's key, as the source in `order` lists
/// them. Returns the fixture and the order, which the trial changes.
fn keyed_buttons() -> (Fixture, Rc<RefCell<Vec<String>>>) {
    use craft_ui::buttons::Button;
    let order = Rc::new(RefCell::new(["alpha", "beta", "gamma", "delta"].map(str::to_owned).to_vec()));
    let held = Rc::clone(&order);
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))];
        let keys = held.borrow().clone();
        let source = keyed(&keys, |key: &String| key.clone());
        Table::new("Files", columns).show_items(ui, &source, &mut |key, icx| {
            ListRow::new(key.clone()).cells(icx.cells()).trailing_field(Button::new(format!("Open {key}")), |_| {})
        });
    });
    fixture.in_room(Room::Dialog).settle();
    (fixture, order)
}

/// A focused row button stays focused with its row's key when the source reorders the rows: the focus does not stay
/// at the place the row left.
#[trial]
fn a_focused_row_button_keeps_the_focus_with_its_key_when_the_rows_reorder() {
    use craft_ui::testing::focus::AccessActionKind;
    let (mut fixture, order) = keyed_buttons();
    let focused = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned);
    let beta = fixture.by_label("Open beta").expect("the second row's button");
    fixture.access(AccessActionKind::Focus, &beta).settle();
    assert_eq!(focused(&fixture).as_deref(), Some("Open beta"), "premise: the second row's button has the focus");
    order.borrow_mut().reverse();
    fixture.settle();
    let moved = fixture.by_label("Open beta").expect("the row's button after the reorder");
    assert!(moved.rect.top() > beta.rect.top(), "premise: the reorder moves the row down");
    assert_eq!(focused(&fixture).as_deref(), Some("Open beta"), "the focus follows the row's key, not its place");
}

/// A table's leading label column: every row's label chip stands at the row's start before the tree indent, a row
/// without a chip keeps the chip's room, the label column's header indents past the chips, and each chip keeps its
/// accessible name.
#[trial]
fn a_leading_label_column_keeps_the_chips_at_the_row_start_and_indents_the_header_past_them() {
    const ROWS: [(&str, usize, Option<&str>); 3] = [("Footage", 0, Some("Violet")), ("Desert.mp4", 1, Some("Iris")), ("Audio", 0, None)];
    let violet = craft_theme::Srgba::rgb(0.5, 0.3, 0.8);
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, "Size", ColumnWidth::Controls(4.0))];
        let keys: Vec<usize> = (0..ROWS.len()).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let _ = Table::new("Files", columns).label_chip_column(NAME).show_items(ui, &source, &mut |key, icx| {
            let (name, depth, label) = ROWS[*key];
            let row = ListRow::new(name).cells(icx.cells()).depth(depth);
            match label {
                Some(label) => row.label_chip(violet, label),
                None => row,
            }
        });
    });
    fixture.in_room(Room::Dialog).settle();
    let chip = |name: &str| fixture.by_label(name).expect("the chip keeps its accessible name").rect;
    let (top, child) = (chip("Violet"), chip("Iris"));
    assert!((top.left() - child.left()).abs() < 0.5, "the chips stand in one column whatever the depth: {top:?} {child:?}");
    let (footage, desert, audio) = (painted(&fixture, "Footage"), painted(&fixture, "Desert.mp4"), painted(&fixture, "Audio"));
    assert!(desert.left() > footage.left(), "the child's name is indented");
    assert!(top.right() <= footage.left(), "the chip leads the name");
    assert!((audio.left() - footage.left()).abs() < 0.5, "a row without a chip keeps its room: {audio:?} {footage:?}");
    assert!(painted(&fixture, "Name").left() >= top.right(), "the header indents past the chips");
}

#[trial]
fn wrapped_lines_fit_past_a_table_column_and_chip_strip() {
    let lines = "Footage ".repeat(23) + "footage";
    let mut fixture = Fixture::new({
        let lines = lines.clone();
        move |ui| {
            with_env(
                ui,
                |scope| {
                    scope.values.set(LabelChips::Strip);
                },
                |ui| {
                    let columns = vec![ColumnSpec::new(NAME, "Kind", ColumnWidth::Fixed(100.0))];
                    let source = keyed(&[0_usize], |key: &usize| *key);
                    Table::new("Files", columns).label_chip_column(NAME).natural_height(true).show_items(ui, &source, &mut |_, icx| {
                        ListRow::new("Clip")
                            .cells(icx.cells())
                            .cell(NAME, "Video")
                            .label_chip(craft_theme::Srgba::rgb(0.5, 0.3, 0.8), "Violet")
                            .lines(lines.clone())
                    });
                },
            );
        }
    });
    for width in [244.0, 256.0, 268.0, 280.0] {
        fixture.room(egui::Vec2::new(width, 500.0)).settle();
        let row = fixture.by_label("Clip").expect("the auto-height row").rect;
        let chip = fixture.by_label("Violet").expect("the chip").rect;
        let wrapped = painted(&fixture, &lines);
        let cell = painted(&fixture, "Video");
        assert!(chip.right() <= cell.left() && cell.right() <= wrapped.left(), "the strip, column and lines follow in order");
        assert!(row.expand(0.5).contains_rect(wrapped), "the wrapped lines {wrapped:?} fit in the row {row:?} at width {width}");
    }
}

/// A table of a long-named row with a label chip over a row without one, settled in a wide room: its label chips stand
/// as `chips` says and `layout` holds its column arrangement.
fn chip_table(chips: LabelChips, layout: Rc<RefCell<ColumnLayout>>) -> Fixture {
    const ROWS: [(&str, Option<&str>); 2] = [("Footage of the desert at dawn.mp4", Some("Violet")), ("Audio", None)];
    let violet = craft_theme::Srgba::rgb(0.5, 0.3, 0.8);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = layout.borrow().clone();
        with_env(
            ui,
            |overrides| {
                overrides.values.set(chips);
            },
            |ui| {
                let columns = vec![
                    ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)).resizable(),
                    ColumnSpec::new(SIZE, "Size", ColumnWidth::Controls(4.0)),
                ];
                let keys: Vec<usize> = (0..ROWS.len()).collect();
                let source = keyed(&keys, |key: &usize| *key);
                let table = Table::new("Files", columns).label_chip_column(NAME).column_layout(Bind::bound(&mut held));
                let _ = table.show_items(ui, &source, &mut |key, icx| {
                    let (name, label) = ROWS[*key];
                    let row = ListRow::new(name).cells(icx.cells());
                    match label {
                        Some(label) => row.label_chip(violet, label),
                        None => row,
                    }
                });
            },
        );
        *layout.borrow_mut() = held;
    });
    fixture.room(egui::Vec2::new(800.0, 240.0)).settle();
    fixture
}

/// A chip strip (`LabelChips::Strip`): the label chips stand before the Name column, outside it, so a long name keeps
/// the column's whole width; in the leading label column (the default) the chips take that room from the name.
#[trial]
fn a_chip_strip_leaves_the_label_column_its_whole_width_for_the_name() {
    let saved = || Rc::new(RefCell::new(ColumnLayout { widths: vec![(NAME, 240.0)], ..ColumnLayout::default() }));
    let strip = chip_table(LabelChips::Strip, saved());
    let (column, chip) = (column_rect(&strip, "Name"), strip.by_label("Violet").expect("the chip keeps its accessible name").rect);
    let (name, plain) = (painted(&strip, "Footage of the desert at dawn.mp4"), painted(&strip, "Audio"));
    assert!(chip.right() <= column.left() + 0.5, "the chip stands before the Name column: {chip:?} {column:?}");
    assert!((name.left() - plain.left()).abs() < 0.5, "a row without a chip keeps the strip's room: {name:?} {plain:?}");
    let in_column = chip_table(LabelChips::InColumn, saved());
    let (inside, inside_name) = (column_rect(&in_column, "Name"), painted(&in_column, "Footage of the desert at dawn.mp4"));
    assert!((column.width() - inside.width()).abs() < 0.5, "the saved width is the Name column's either way");
    let room = |column: Rect, name: Rect| column.right() - name.left();
    assert!(
        room(column, name) > room(inside, inside_name),
        "with the strip the name has more of its column: {column:?} {name:?} {inside:?} {inside_name:?}"
    );
}

/// With a chip strip a saved column width keeps meaning the column's own width: the Name column shows at the width
/// the layout holds, an edge drag saves the width the column then shows, and a table opened with that layout shows it
/// again.
#[trial]
fn a_saved_column_width_round_trips_with_a_chip_strip() {
    let saved = Rc::new(RefCell::new(ColumnLayout { widths: vec![(NAME, 240.0)], ..ColumnLayout::default() }));
    let held = |saved: &Rc<RefCell<ColumnLayout>>| saved.borrow().widths.iter().find(|(key, _)| *key == NAME).map(|(_, width)| *width);
    let mut fixture = chip_table(LabelChips::Strip, saved.clone());
    let opened = column_rect(&fixture, "Name");
    assert!((opened.width() - 240.0).abs() < 0.5, "the column shows the saved width, the strip outside it: {opened:?}");
    let edge = Pos2::new(opened.right() - 1.0, opened.center().y);
    fixture.drag_at(edge, egui::Vec2::new(40.0, 0.0)).settle();
    let dragged = column_rect(&fixture, "Name");
    assert!(dragged.width() > opened.width(), "the edge drag widens the column");
    let width = held(&saved).expect("the drag saves a width");
    assert!((width - dragged.width()).abs() < 0.5, "the saved width is the width the column shows: {width} {dragged:?}");
    let reopened = chip_table(LabelChips::Strip, saved.clone());
    assert!((column_rect(&reopened, "Name").width() - width).abs() < 0.5, "a table opened with the saved layout shows the same width");
}

/// A column header given a tip is hinted with it, as every other tipped control is, so an agent reading the tree
/// finds the header explained (the Plugins window's columns).
#[trial]
fn a_tipped_column_header_is_hinted() {
    const TIP: &str = "The plugin's maker";
    let mut fixture = Fixture::new(|ui| {
        let columns =
            vec![ColumnSpec::new(NAME, "Name", ColumnWidth::Controls(6.0)).tip(TIP), ColumnSpec::new(SIZE, "Size", ColumnWidth::Controls(4.0))];
        let source = keyed(&[0_usize, 1], |key: &usize| *key);
        Table::new("Plugins", columns).show_items(ui, &source, &mut |key, icx| ListRow::new(format!("Plugin {key}")).cells(icx.cells()));
    });
    fixture.in_room(Room::Dialog).settle();
    let tree = fixture.tree();
    let name = fixture.by_role(Role::COLUMN_HEADER).into_iter().find(|cell| tree.name_of(cell.node) == Some("Name")).expect("the Name header").node;
    assert!(tree.hinted(name), "the tipped header is hinted");
    let described = tree.description_of(name).map(str::to_owned);
    assert!(described.as_deref().is_some_and(|text| text.contains(TIP)), "its hint is the column's tip: {described:?}");
}

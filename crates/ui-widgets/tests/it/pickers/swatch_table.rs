//! `SwatchTable`: a honeycomb's touching hexagon cells in rows that follow the count, picked by click and moved through
//! by the arrows; and the preview of the cell under the pointer.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::Preview;
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::choice::{SwatchArrangement, SwatchTable, SwatchTableStyle};
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Label;
use craft_ui::style::Adjust;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{self, moved};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, vec2};

/// Fifteen cells: the hexagon of side 3 (19 cells) cut short, rows of 3, 4, 5 and a short last row of 3 where the full
/// row has 4.
const CELLS: usize = 15;

fn honeycomb(picked: Rc<Cell<Option<usize>>>) -> Fixture {
    let entries: Vec<(Label, Srgba)> =
        (0..CELLS).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(i as f32 / CELLS as f32, 0.4, 0.6))).collect();
    let mut fixture = Fixture::new(move |ui| {
        let out = SwatchTable::new("Colors", &entries).arrangement(SwatchArrangement::Honeycomb).show_all(ui);
        if let Some(at) = out.selected {
            picked.set(Some(at));
        }
    });
    fixture.room(vec2(400.0, 300.0));
    fixture.settle();
    fixture
}

fn rects(fixture: &Fixture) -> Vec<Rect> {
    (0..CELLS).map(|i| fixture.by_label(&format!("Cell {i}")).expect("every entry is a cell").rect).collect()
}

/// The entry Space selects after `key`, from the lead the last move left.
fn after(fixture: &mut Fixture, picked: &Cell<Option<usize>>, key: Key) -> Option<usize> {
    fixture.key(key, Modifiers::NONE);
    fixture.settle();
    picked.set(None);
    fixture.key(Key::Space, Modifiers::NONE);
    fixture.settle();
    picked.get()
}

#[trial]
fn honeycomb_cells_touch_without_overlap_and_arrows_follow_neighbours() {
    let picked = Rc::new(Cell::new(None));
    let mut fixture = honeycomb(Rc::clone(&picked));
    let rects = rects(&fixture);
    let width = rects[0].width();

    let mut rows: Vec<Vec<usize>> = Vec::new();
    for (at, rect) in rects.iter().enumerate() {
        match rows.last_mut() {
            Some(row) if (rects[row[0]].center().y - rect.center().y).abs() < 0.5 => row.push(at),
            _ => rows.push(vec![at]),
        }
    }
    assert_eq!(rows.iter().map(Vec::len).collect::<Vec<_>>(), [3, 4, 5, 3], "the rows follow the count: {rects:?}");
    for row in &rows {
        for pair in row.windows(2) {
            assert!((rects[pair[1]].min.x - rects[pair[0]].max.x).abs() < 0.5, "cells of a row touch: {:?}", rects[pair[0]]);
        }
    }
    let first = |row: usize| rects[rows[row][0]].center().x;
    assert!((first(0) - first(1) - width / 2.0).abs() < 0.5, "a longer row starts half a cell earlier: {} against {}", first(0), first(1));
    assert!((first(1) - first(2) - width / 2.0).abs() < 0.5, "the middle row starts half a cell earlier again");
    assert!((first(3) - first(2) - width / 2.0).abs() < 0.5, "the short last row continues the lattice, half a cell after the row above");
    for (at, rect) in rects.iter().enumerate() {
        let distances: Vec<f32> =
            rects.iter().enumerate().filter(|(other, _)| *other != at).map(|(_, o)| (o.center() - rect.center()).length()).collect();
        let nearest = distances.iter().copied().fold(f32::MAX, f32::min);
        assert!(distances.iter().all(|d| *d >= width - 0.5), "no two cells overlap: cell {at}");
        assert!((nearest - width).abs() < 0.5, "every cell touches a neighbour: cell {at} is {nearest} from the nearest");
    }

    let target = fixture.by_label("Cell 9").expect("a cell");
    fixture.click(&target);
    assert_eq!(picked.get(), Some(9), "a click picks the cell under the pointer");
    assert_eq!(after(&mut fixture, &picked, Key::ArrowRight), Some(10), "Right lands on the cell beside");
    assert_eq!(after(&mut fixture, &picked, Key::ArrowLeft), Some(9), "Left returns");
    assert_eq!(after(&mut fixture, &picked, Key::ArrowDown), Some(13), "Down into a shorter row goes to column c - 1");
    assert_eq!(after(&mut fixture, &picked, Key::ArrowUp), Some(8), "Up into a longer row keeps the column");
    assert_eq!(after(&mut fixture, &picked, Key::ArrowUp), Some(3), "Up into a shorter row goes to column c - 1");
    assert_eq!(after(&mut fixture, &picked, Key::ArrowUp), Some(0), "Up from the first column stays in it");
    assert_eq!(after(&mut fixture, &picked, Key::ArrowDown), Some(3), "Down from the first cell lands on the first cell of the next row");
}

/// A table of a set number of cells to a row keeps that number in a room that holds it, and wraps the cells of a
/// narrower room inside it, also under a row cap. Cells that span the width narrow with it instead.
#[trial]
fn a_set_number_of_cells_to_a_row_wraps_in_a_narrower_room() {
    let entries: Vec<(Label, Srgba)> = (0_u8..32).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(f32::from(i) / 32.0, 0.4, 0.6))).collect();
    let shown = |width: f32, span: bool| {
        let entries = entries.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = SwatchTable::new("Colors", &entries).per_row(16).span(span).show_all(ui);
        });
        fixture.room(vec2(width, 600.0)).settle();
        let cells: Vec<Rect> = (0..32).map(|i| fixture.by_label(&format!("Cell {i}")).expect("every entry shows").rect).collect();
        let on_first = cells.iter().filter(|cell| (cell.top() - cells[0].top()).abs() < 0.5).count();
        (on_first, cells)
    };
    let (on_first, wide) = shown(800.0, false);
    assert_eq!(on_first, 16, "a wide room does not put more cells on a row");
    let narrow = (wide[15].right() - wide[0].left()) * 0.6;
    let (on_first, cells) = shown(narrow, false);
    assert!((2..16).contains(&on_first), "the narrow room takes fewer cells on a row: {on_first}");
    assert!(cells.iter().all(|cell| cell.right() <= narrow + 0.5), "no cell is past the room: {cells:?}");
    assert!((cells[0].size() - wide[0].size()).length() < 0.5, "the cells keep their size");
    assert_eq!(shown(narrow, true).0, 16, "spanning cells divide the narrow room");

    let mut capped = Fixture::new(move |ui| {
        let _ = SwatchTable::new("Colors", &entries).per_row(16).max_rows(2).show_all(ui);
    });
    capped.room(vec2(narrow, 600.0)).settle();
    for i in 0..32 {
        assert_eq!(capped.by_label(&format!("Cell {i}")).is_some(), i < on_first * 2, "cell {i} under the two-row cap");
    }
}

/// Spanning cells keep a width to press when the app's gaps alone are wider than the room.
#[trial]
fn spanning_cells_keep_a_width_beside_gaps_wider_than_the_room() {
    static WIDE_GAP: Adjust<SwatchTableStyle> = Adjust::new("test.wide-gap", |style, _| style.gap = 13.0);
    let entries: Vec<(Label, Srgba)> = (0_u8..10).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(f32::from(i) / 10.0, 0.4, 0.6))).collect();
    let picked = Rc::new(Cell::new(None));
    let out = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        if let Some(at) = SwatchTable::new("Colors", &entries).per_row(10).span(true).adjust(&WIDE_GAP).show_all(ui).selected {
            out.set(Some(at));
        }
    });
    fixture.room(vec2(100.0, 200.0)).settle();
    let cells: Vec<Rect> = (0..10).map(|i| fixture.by_label(&format!("Cell {i}")).expect("every entry shows").rect).collect();
    assert!(cells.iter().all(|cell| cell.width() > 1.0 && cell.right() <= 100.5), "the cells have a width in the room: {cells:?}");
    assert!(cells.windows(2).all(|pair| pair[1].left() - pair[0].right() > 1.0), "the cells stand apart: {cells:?}");
    fixture.click_at(cells[7].center()).settle();
    assert_eq!(picked.get(), Some(7), "a press picks the cell");
}

/// The arrows and End reach only the cells a row cap shows, however many the room fits on a row.
/// Regression: in a narrow room Down from the last shown row went to a cell that is not shown.
#[trial]
fn the_keys_reach_only_the_cells_under_a_row_cap() {
    let entries: Vec<(Label, Srgba)> = (0_u8..32).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(f32::from(i) / 32.0, 0.4, 0.6))).collect();
    for (width, wraps) in [(800.0, false), (120.0, true)] {
        let picked = Rc::new(Cell::new(None));
        let (entries, out) = (entries.clone(), Rc::clone(&picked));
        let mut fixture = Fixture::new(move |ui| {
            if let Some(at) = SwatchTable::new("Colors", &entries).per_row(16).max_rows(2).show_all(ui).selected {
                out.set(Some(at));
            }
        });
        fixture.room(vec2(width, 600.0)).settle();
        let shown: Vec<Rect> = (0..32).map_while(|i| fixture.by_label(&format!("Cell {i}"))).map(|cell| cell.rect).collect();
        let columns = shown.iter().filter(|cell| (cell.top() - shown[0].top()).abs() < 0.5).count();
        assert_eq!((columns < 16, shown.len()), (wraps, columns * 2), "two rows of what a room {width} wide fits");

        let first = fixture.by_label("Cell 0").expect("the first cell");
        fixture.click(&first);
        assert_eq!(picked.get(), Some(0));
        assert_eq!(after(&mut fixture, &picked, Key::ArrowDown), Some(columns), "Down goes to the second row");
        assert_eq!(after(&mut fixture, &picked, Key::ArrowDown), Some(columns), "Down stays on the last shown row");
        assert_eq!(after(&mut fixture, &picked, Key::End), Some(columns * 2 - 1), "End goes to the last shown cell");
        assert_eq!(after(&mut fixture, &picked, Key::ArrowRight), Some(columns * 2 - 1), "Right stays on the last shown cell");
        assert_eq!(after(&mut fixture, &picked, Key::Home), Some(0), "Home goes to the first cell");
        assert_eq!(after(&mut fixture, &picked, Key::PageDown), Some(columns), "Page Down goes to the last shown row");
    }
}

/// A Shift range from a selected cell that the row cap hides after the room got narrower takes only shown cells: with
/// the pointer, added to the selection with the command key, and with the arrows.
#[trial]
fn a_shift_range_leaves_out_the_cells_a_row_cap_hides() {
    type Reach = fn(&mut Fixture);
    fn click_with(fixture: &mut Fixture, modifiers: Modifiers) {
        let cell = fixture.by_label("Cell 1").expect("the second cell").rect.center();
        fixture.hold(modifiers);
        fixture.click_at(cell);
        fixture.hold(Modifiers::NONE);
        fixture.settle();
    }
    let click: Reach = |fixture| click_with(fixture, Modifiers::SHIFT);
    let add: Reach = |fixture| click_with(fixture, Modifiers::COMMAND | Modifiers::SHIFT);
    let keys: Reach = |fixture| {
        fixture.key(Key::Home, Modifiers::NONE).settle();
        fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    };
    let entries: Vec<(Label, Srgba)> = (0_u8..32).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(f32::from(i) / 32.0, 0.4, 0.6))).collect();
    for (what, reach, keeps) in [("Shift+click", click, false), ("Cmd+Shift+click", add, true), ("Shift+Right", keys, false)] {
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let (entries, out) = (entries.clone(), Rc::clone(&chosen));
        let mut fixture = Fixture::new(move |ui| {
            *out.borrow_mut() = SwatchTable::new("Colors", &entries).per_row(16).max_rows(2).multiple(true).show_all(ui).chosen;
        });
        fixture.room(vec2(800.0, 600.0)).settle();
        let last = fixture.by_label("Cell 31").expect("the last cell shows in the wide room");
        fixture.click(&last).settle();
        assert_eq!(*chosen.borrow(), [31], "{what}: the last cell is the anchor");

        fixture.room(vec2(120.0, 600.0)).settle();
        let shown = (0..32).take_while(|i| fixture.by_label(&format!("Cell {i}")).is_some()).count();
        assert!((3..31).contains(&shown), "{what}: the narrow room hides the last cells: {shown}");
        reach(&mut fixture);
        let mut picked = chosen.borrow().clone();
        picked.sort_unstable();
        let expected: Vec<usize> = (1..shown).chain(keeps.then_some(31)).collect();
        assert_eq!(picked, expected, "{what}");
    }
}

/// In a table capped at one row Left and Right move, Up, Down and Page Down have no row to go to, and each cell reports
/// the number of shown cells as the size of the set.
/// Regression: the cells reported the number of all entries, and `suite::…::SwatchTable::containers`, which runs every
/// story only at full count, expected Down to move.
#[trial]
fn a_table_of_one_row_moves_sideways_and_counts_the_cells_it_shows() {
    let entries: Vec<(Label, Srgba)> = (0_u8..64).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(f32::from(i) / 64.0, 0.4, 0.6))).collect();
    let picked = Rc::new(Cell::new(None));
    let out = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        if let Some(at) = SwatchTable::new("Colors", &entries).max_rows(1).show_all(ui).selected {
            out.set(Some(at));
        }
    });
    fixture.room(vec2(120.0, 600.0)).settle();
    let places: Vec<Option<(usize, usize)>> =
        (0..64).map_while(|i| fixture.by_label(&format!("Cell {i}"))).map(|cell| fixture.tree().position_of(cell.node)).collect();
    let count = places.len();
    assert!((3..64).contains(&count), "the cap cuts entries off: {count} cells show");
    assert_eq!(places, (0..count).map(|at| Some((at, count))).collect::<Vec<_>>(), "each cell's place among the shown ones");

    let first = fixture.by_label("Cell 0").expect("the first cell");
    fixture.click(&first);
    assert_eq!(picked.get(), Some(0));
    for (key, at) in
        [(Key::ArrowDown, 0), (Key::PageDown, 0), (Key::ArrowRight, 1), (Key::ArrowUp, 1), (Key::ArrowLeft, 0), (Key::End, count - 1), (Key::Home, 0)]
    {
        assert_eq!(after(&mut fixture, &picked, key), Some(at), "after {key:?}");
    }
}

/// The previews every pass reported since the log was last emptied, the passes that changed nothing left out.
fn reported(log: &RefCell<Vec<Preview<usize>>>) -> Vec<Preview<usize>> {
    log.borrow_mut().drain(..).filter(|preview| *preview != Preview::Unchanged).collect()
}

#[trial]
fn the_cell_under_the_pointer_is_previewed_once_until_the_pointer_leaves() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let entries: Vec<(Label, Srgba)> = (0..8).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(i as f32 / 8.0, 0.4, 0.6))).collect();
    let mut fixture = Fixture::new({
        let log = Rc::clone(&log);
        move |ui| {
            let out = SwatchTable::new("Colors", &entries).per_row(4).show_all(ui);
            log.borrow_mut().push(out.preview);
        }
    });
    fixture.room(vec2(400.0, 300.0));
    fixture.settle();
    log.borrow_mut().clear();

    let cell = fixture.by_label("Cell 2").expect("a cell").rect;
    fixture.frame(vec![moved(cell.center())]);
    fixture.settle();
    assert_eq!(reported(&log), vec![Preview::Shows(2)], "moving onto a cell previews it, in one pass");

    fixture.frame(Vec::new());
    fixture.settle();
    assert!(!log.borrow().is_empty(), "the resting frames ran passes");
    assert_eq!(reported(&log), Vec::new(), "a pointer resting on the cell reports nothing more");

    let last = fixture.by_label("Cell 7").expect("a cell").rect;
    fixture.frame(vec![moved(Pos2::new(cell.center().x, last.max.y + 40.0))]);
    fixture.settle();
    assert_eq!(reported(&log), vec![Preview::Ended], "leaving the cells ends the preview, once");
}

#[trial]
fn a_primary_click_space_or_access_click_on_the_selected_swatch_reports_it_on_release_and_secondary_clicks_do_not() {
    let entries: Vec<(Label, Srgba)> = (0..8).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(i as f32 / 8.0, 0.4, 0.6))).collect();
    let picks = Rc::new(RefCell::new(Vec::new()));
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = Fixture::new({
        let picks = Rc::clone(&picks);
        let chosen = Rc::clone(&chosen);
        move |ui| {
            let out = SwatchTable::new("Colors", &entries).per_row(4).show_all(ui);
            picks.borrow_mut().extend(out.selected);
            *chosen.borrow_mut() = out.chosen;
        }
    });
    fixture.room(vec2(400.0, 300.0));
    fixture.settle();
    picks.borrow_mut().clear();

    let cell2 = fixture.by_label("Cell 2").expect("cell 2");
    fixture.click(&cell2).settle();
    assert_eq!(std::mem::take(&mut *picks.borrow_mut()), vec![2], "primary click selects cell 2");
    assert_eq!(*chosen.borrow(), vec![2]);

    // Dragging off the already-selected cell cancels without re-picking.
    fixture.advance(1.0);
    let c2 = fixture.by_label("Cell 2").expect("cell 2").rect.center();
    let c5 = fixture.by_label("Cell 5").expect("cell 5").rect.center();
    fixture.frame(vec![moved(c2), pointer::press(c2)]);
    assert!(picks.borrow().is_empty(), "press on an already-selected cell waits for release");
    fixture.frame(vec![moved(c5), pointer::release(c5)]).settle();
    assert!(picks.borrow().is_empty(), "dragging off the already-selected cell cancels without picking");

    // Clicking the already-selected cell reports it once on release.
    fixture.advance(1.0);
    fixture.frame(vec![moved(c2), pointer::press(c2)]);
    assert!(picks.borrow().is_empty(), "still silent on press");
    fixture.frame(vec![pointer::release(c2)]).settle();
    assert_eq!(std::mem::take(&mut *picks.borrow_mut()), vec![2], "re-clicking the selected cell reports it on release");

    // Space and AccessKit click on the already-selected cell report it too.
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(std::mem::take(&mut *picks.borrow_mut()), vec![2], "Space on the already-selected cell reports it");
    let cell2 = fixture.by_label("Cell 2").expect("cell 2");
    fixture.access(AccessActionKind::Click, &cell2).settle();
    assert_eq!(std::mem::take(&mut *picks.borrow_mut()), vec![2], "AccessKit click on the already-selected cell reports it");
    let cell5 = fixture.by_label("Cell 5").expect("cell 5");
    fixture.access(AccessActionKind::Click, &cell5).settle();
    assert_eq!(std::mem::take(&mut *picks.borrow_mut()), vec![5], "AccessKit click on a non-selected cell reports it");
    assert_eq!(*chosen.borrow(), vec![5], "AccessKit click selects the addressed cell");

    // Secondary and middle clicks leave selection unchanged and report nothing.
    fixture.frame(vec![moved(c2), pointer::secondary(c2, true)]);
    fixture.frame(vec![pointer::secondary(c2, false)]).settle();
    assert!(picks.borrow().is_empty(), "secondary click must not pick a swatch");
    assert_eq!(*chosen.borrow(), vec![5], "secondary click leaves selection intact");

    let c4 = fixture.by_label("Cell 4").expect("cell 4").rect.center();
    fixture.frame(vec![moved(c4), pointer::middle(c4, true)]);
    fixture.frame(vec![pointer::middle(c4, false)]).settle();
    assert!(picks.borrow().is_empty(), "middle click must not pick a swatch");
    assert_eq!(*chosen.borrow(), vec![5], "middle click leaves selection intact");
}

/// The fills of the rectangles `shapes` paint inside `rect`.
fn fills_in(shapes: &[egui::Shape], rect: Rect) -> Vec<egui::Color32> {
    let mut fills = Vec::new();
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => fills.extend(fills_in(inner, rect)),
            egui::Shape::Rect(painted) if rect.expand(0.5).contains_rect(painted.rect) => fills.push(painted.fill),
            _ => {}
        }
    }
    fills
}

/// A cell the host gives a drawn color paints it and reports its entry's color; a cell without one and the mixed well
/// look as they do without the call. The host is asked for its entries only, never for the trailing cell.
#[trial]
fn a_cell_paints_its_drawn_color_and_reports_its_own() {
    use craft_behavior::{IconId, Mixed};
    use craft_ui::choice::Swatch;

    let (green, muted) = (Srgba::rgb(0.0, 1.0, 0.0), Srgba::rgb(0.2, 0.6, 0.3));
    let entries = [(Label::from("First"), green), (Label::from("Second"), green)];
    let mut fixture = Fixture::new(move |ui| {
        let table = SwatchTable::new("Colors", &entries).trailing("Other", IconId::new("plus"));
        let _ = table.drawn(move |&at| [Some(muted), None][at]).show_all(ui);
        let _ = Swatch::new("Several", Mixed::<Srgba>::Mixed).drawn(muted).show(ui);
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    let shapes = fixture.frame_shapes();
    let cell = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown"));
    let paints = |name: &str, color: Srgba| fills_in(&shapes, cell(name).rect).contains(&egui::Color32::from(color));
    assert!(paints("First", muted) && !paints("First", green), "the first cell paints the drawn color alone");
    assert!(paints("Second", green) && !paints("Second", muted), "the second paints its own");
    assert!(!paints("Several", muted), "a mixed well keeps its mark");
    for name in ["First", "Second"] {
        assert_eq!(fixture.tree().value_of(cell(name).node), Some(green.to_hex().as_str()), "{name} reports its own color");
    }
}

/// In a host sized by its content, a table that follows the width wraps its cells to the width a sibling sets, while
/// one that does not lays every cell in one row past it.
#[trial]
fn a_table_that_follows_the_width_wraps_to_its_siblings_in_a_content_sized_host() {
    let shown = |follow: bool| {
        let entries: Vec<(Label, Srgba)> = (0..40).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(i as f32 / 40.0, 0.4, 0.6))).collect();
        let mut fixture = Fixture::new(move |ui| {
            let _ = Row::new().show(ui, |ui, _| {
                let _ = Stack::new().show(ui, |ui, _| {
                    let _ = Button::new("A button that sets the width").show(ui);
                    let _ = SwatchTable::new("Colors", &entries).follow_width(follow).show_all(ui);
                });
            });
        });
        fixture.room(vec2(1200.0, 400.0)).settle();
        let button = fixture.by_label("A button that sets the width").expect("the button").rect;
        let cells: Vec<Rect> = (0..40).map(|i| fixture.by_label(&format!("Cell {i}")).expect("every entry is a cell").rect).collect();
        (button, cells)
    };
    let (button, cells) = shown(true);
    assert!(cells.iter().all(|cell| cell.right() <= button.right() + 0.5), "the cells wrap inside {button:?}: {cells:?}");
    assert!(cells[39].top() >= cells[0].bottom() - 0.5, "the last cell is on a later row: {cells:?}");
    let (button, cells) = shown(false);
    assert!(cells[39].right() > button.right() + 0.5, "without it the row runs past {button:?}: {:?}", cells[39]);
}

/// A table reads the width it asks for from the style. So a host sized by its content, and a label that asks for the
/// least width of its control, do not build every cell once more to measure it.
#[trial]
fn a_table_that_is_given_no_width_builds_each_cell_once() {
    use craft_ui::form::Field;

    #[derive(Clone, Copy, Debug)]
    enum Host {
        GivesTheWidth,
        SizedByItsContent,
        Label,
    }
    // The most cells that one pass built. Each pass reads the count of the pass before it.
    let most_built = |host: Host| {
        let entries: Vec<(Label, Srgba)> = (0..40).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(i as f32 / 40.0, 0.4, 0.6))).collect();
        let most = Rc::new(Cell::new(0));
        let seen = Rc::clone(&most);
        let mut fixture = Fixture::new(move |ui| {
            let built = craft_ui::testing::row_builds(ui.ctx()).iter().map(|(_, builds)| builds).sum::<u32>();
            seen.set(seen.get().max(built));
            let table = |ui: &mut egui::Ui| {
                let _ = SwatchTable::new("Colors", &entries).show_all(ui);
            };
            match host {
                Host::GivesTheWidth => table(ui),
                Host::SizedByItsContent => {
                    let _ = Row::new().show(ui, |ui, _| {
                        let _ = Stack::new().show(ui, |ui, _| table(ui));
                    });
                }
                Host::Label => {
                    let _ = Field::new("Colors").show(ui, |ui, _| table(ui));
                }
            }
        });
        fixture.room(vec2(1200.0, 400.0)).idle(4);
        most.get()
    };
    let given = most_built(Host::GivesTheWidth);
    assert!(given >= 40, "every cell is shown: {given}");
    for host in [Host::SizedByItsContent, Host::Label] {
        let built = most_built(host);
        assert!(built >= 40, "{host:?}: every cell is shown: {built}");
        assert!(built < 2 * given, "{host:?}: a pass built {built} cells, and {given} where the host gives the width");
    }
}

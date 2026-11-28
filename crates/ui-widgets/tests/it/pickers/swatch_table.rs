//! `SwatchTable`: a honeycomb's touching hexagon cells in rows that follow the count, picked by click and moved through
//! by the arrows; the preview of the cell under the pointer; a cell's menu; and the pinned mark.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::Preview;
use craft_theme::Srgba;
use craft_ui::choice::{CellMarks, SwatchArrangement, SwatchTable};
use craft_ui::runtime::env::Label;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{self, moved, secondary};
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

/// Revealing a moved swatch follows it with keyboard and accessible focus, but does not pick or activate it.
#[trial]
fn reveal_moves_the_keyboard_lead_without_selecting_or_activating() {
    let entries: Vec<(Label, Srgba)> = (0..8).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(i as f32 / 8.0, 0.4, 0.6))).collect();
    let reveal = Rc::new(Cell::new(None));
    let picks = Rc::new(RefCell::new(Vec::new()));
    let opens = Rc::new(RefCell::new(Vec::new()));
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = Fixture::new({
        let (reveal, picks, opens, chosen) = (Rc::clone(&reveal), Rc::clone(&picks), Rc::clone(&opens), Rc::clone(&chosen));
        move |ui| {
            let table = SwatchTable::new("Colors", &entries).per_row(4);
            let table = if let Some(at) = reveal.get() { table.reveal(at) } else { table };
            let out = table.show_all(ui);
            picks.borrow_mut().extend(out.selected);
            opens.borrow_mut().extend(out.open);
            *chosen.borrow_mut() = out.chosen;
        }
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    let original = fixture.by_label("Cell 5").expect("original cell");
    fixture.click(&original).settle();
    assert_eq!(std::mem::take(&mut *picks.borrow_mut()), [5]);
    reveal.set(Some(2));
    fixture.frame(Vec::new()).settle();
    assert_eq!(fixture.tree().focused_key(), fixture.by_label("Cell 2").expect("revealed cell").node);
    assert_eq!(*chosen.borrow(), [5], "reveal leaves the selection unchanged");
    assert!(picks.borrow().is_empty() && opens.borrow().is_empty(), "reveal neither picks nor activates");

    reveal.set(None);
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), fixture.by_label("Cell 3").expect("next cell").node);
    assert!(picks.borrow().is_empty() && opens.borrow().is_empty(), "navigation from the revealed cell applies nothing");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(*picks.borrow(), [3], "Space picks the new keyboard lead");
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

/// A table of eight cells that takes only primary picks, logging what each pass picked and whose menu it reported.
fn menu_table(picked: Rc<Cell<Option<usize>>>, menu: Rc<Cell<Option<usize>>>) -> Fixture {
    let entries: Vec<(Label, Srgba)> = (0..8).map(|i| (Label::from(format!("Cell {i}")), Srgba::rgb(i as f32 / 8.0, 0.4, 0.6))).collect();
    let mut fixture = Fixture::new(move |ui| {
        let out = SwatchTable::new("Colors", &entries).per_row(4).show_all(ui);
        if let Some(at) = out.selected {
            picked.set(Some(at));
        }
        if let Some(request) = out.menu {
            menu.set(Some(request.key));
        }
    });
    fixture.room(vec2(400.0, 300.0));
    fixture.settle();
    fixture
}

/// A secondary click on a cell asks for that cell's menu and picks nothing, so a table whose pick
/// applies a colour can offer a menu for the cell; Shift+F10 asks for the menu of the cell the arrows moved to.
#[trial]
fn a_secondary_click_or_shift_f10_asks_for_a_cells_menu_without_picking_it() {
    let (picked, menu) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
    let mut fixture = menu_table(Rc::clone(&picked), Rc::clone(&menu));
    let at = fixture.by_label("Cell 2").expect("a cell").rect.center();
    fixture.frame(vec![moved(at)]);
    fixture.frame(vec![secondary(at, true)]);
    fixture.frame(vec![secondary(at, false)]);
    fixture.settle();
    assert_eq!(menu.get(), Some(2), "a secondary click asks for the menu of the cell under the pointer");
    assert_eq!(picked.get(), None, "a secondary click picks nothing");

    let cell = fixture.by_label("Cell 5").expect("a cell");
    fixture.click(&cell);
    assert_eq!(picked.get(), Some(5), "a primary click still picks");
    picked.set(None);
    menu.set(None);
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.key(Key::F10, Modifiers::SHIFT);
    fixture.settle();
    assert_eq!(menu.get(), Some(6), "Shift+F10 asks for the menu of the cell the arrows lead to");
    assert_eq!(picked.get(), None, "the keys pick nothing");
}

/// The icons `shapes` paint, as the rect of each textured mesh's vertices and its tint, in painting order: an icon is
/// a texture tinted with its ink, as against fills and strokes, and the font's texture draws text.
fn icon_meshes(shapes: &[egui::Shape], out: &mut Vec<(Rect, egui::Color32)>) {
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => icon_meshes(inner, out),
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                if let Some(first) = mesh.vertices.first() {
                    let rect = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.pos, v.pos)));
                    out.push((rect, first.color));
                }
            }
            _ => {}
        }
    }
}

/// Every pinned cell shows a pin at its end-top, and the pin's ink stands out from the cell's own colour by the theme's
/// non-text contrast, on dark and light colours alike, in the light and dark themes and under high contrast.
#[trial]
fn a_pinned_cell_shows_a_pin_at_its_end_top_in_an_ink_that_stands_out_from_its_colour() {
    use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, non_text_contrast_min};
    let colors =
        [Srgba::rgb(0.12, 0.31, 0.47), Srgba::rgb(0.0, 0.0, 0.0), Srgba::rgb(1.0, 1.0, 1.0), Srgba::rgb(0.47, 0.47, 0.47), Srgba::rgb(1.0, 1.0, 0.0)];
    let entries: Vec<(Label, Srgba)> = colors.iter().enumerate().map(|(i, c)| (Label::from(format!("Cell {i}")), *c)).collect();
    for (mode, contrast) in
        [(Mode::Light, Contrast::Standard), (Mode::Dark, Contrast::Standard), (Mode::Light, Contrast::High), (Mode::Dark, Contrast::High)]
    {
        let shown = entries.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = SwatchTable::new("Colors", &shown).per_row(5).marks(|_: &usize| CellMarks::default().pinned(true)).show_all(ui);
        });
        fixture.room(vec2(400.0, 200.0));
        fixture.theme(mode, contrast).settle();
        let cells: Vec<Rect> = (0..colors.len()).map(|i| fixture.by_label(&format!("Cell {i}")).expect("a cell").rect).collect();
        let mut icons = Vec::new();
        let shapes = fixture.frame_shapes();
        icon_meshes(&shapes, &mut icons);
        for (i, (cell, color)) in cells.iter().zip(colors).enumerate() {
            let (pin, ink) = icons
                .iter()
                .find(|(rect, _)| cell.expand(0.5).contains_rect(*rect))
                .unwrap_or_else(|| panic!("{mode:?}, {contrast:?}: cell {i} shows the pin"));
            // Inside the lines its outline can carry, a pin hangs from the top: in a small cell that can leave it level
            // with the middle, but never nearer the bottom.
            assert!(
                pin.center().x > cell.center().x && pin.top() - cell.top() <= cell.bottom() - pin.bottom(),
                "{mode:?}, {contrast:?}: the pin sits at cell {i}'s end-top: {pin:?} in {cell:?}"
            );
            assert!(pin.width() < cell.width(), "{mode:?}, {contrast:?}: the pin is smaller than cell {i}: {pin:?} in {cell:?}");
            let ratio = contrast_ratio(Rgba([ink.r(), ink.g(), ink.b(), 255]), color.to_rgba());
            assert!(ratio >= non_text_contrast_min(contrast) - 0.01, "{mode:?}, {contrast:?}: the pin on cell {i} stands out by {ratio:.2}");
        }
    }
}

/// Where each icon in `paint` has ink, in points: the part of its texture with any coverage, placed through the mesh's
/// texture coordinates. Text is drawn from the font's texture, which is left out.
fn icon_ink(paint: &egui::FullOutput) -> Vec<Rect> {
    let images: std::collections::HashMap<egui::TextureId, &egui::ColorImage> = paint
        .textures_delta
        .set
        .iter()
        .filter_map(|(id, deltas)| {
            let full = deltas.iter().rev().find(|delta| delta.pos.is_none())?;
            let egui::ImageData::Color(image) = &full.image;
            Some((*id, &**image))
        })
        .collect();
    let mut meshes = Vec::new();
    fn walk<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Mesh>) {
        match shape {
            egui::Shape::Vec(inner) => inner.iter().for_each(|shape| walk(shape, out)),
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => out.push(mesh),
            _ => {}
        }
    }
    paint.shapes.iter().for_each(|clipped| walk(&clipped.shape, &mut meshes));
    let mut inks = Vec::new();
    for mesh in meshes {
        let Some(image) = images.get(&mesh.texture_id) else { continue };
        let at = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.pos, v.pos)));
        let uv = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.uv, v.uv)));
        let [w, h] = image.size;
        let texel = |x: usize, y: usize| Pos2::new(x as f32 / w as f32, y as f32 / h as f32);
        let mut inked = Rect::NOTHING;
        for (i, pixel) in image.pixels.iter().enumerate() {
            let (x, y) = (i % w, i / w);
            if pixel.a() > 0 && uv.contains(texel(x, y)) {
                inked = inked.union(Rect::from_min_max(texel(x, y), texel(x + 1, y + 1)));
            }
        }
        if inked.is_positive() {
            let place = |t: Pos2| at.min + (t - uv.min) / uv.size() * at.size();
            inks.push(Rect::from_min_max(place(inked.min), place(inked.max)));
        }
    }
    inks
}

/// The inside of each visible line stroked round a rect within `cell`, as it is painted at `pixels_per_point`: the room a
/// mark has without touching it. A rect stroked inside or outside its edge has that edge put on the nearest pixel before
/// the stroke is drawn, unless it asks not to be.
fn inside_lines(shapes: &[egui::Shape], cell: Rect, pixels_per_point: f32, out: &mut Vec<Rect>) {
    use egui::emath::GuiRounding as _;
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => inside_lines(inner, cell, pixels_per_point, out),
            egui::Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && cell.expand(0.5).contains_rect(rect.rect) => {
                let width = rect.stroke.width;
                let snapped = if rect.round_to_pixels.unwrap_or(true) { rect.rect.round_to_pixels(pixels_per_point) } else { rect.rect };
                out.push(match rect.stroke_kind {
                    egui::StrokeKind::Inside => snapped.shrink(width),
                    egui::StrokeKind::Middle => rect.rect.shrink(width / 2.0),
                    egui::StrokeKind::Outside => snapped,
                });
            }
            _ => {}
        }
    }
}

/// A pin's ink keeps its cell's colour between itself and the lines on the cell's outline, the colour-in-effect edge and
/// the lead's ring: on a dark colour they can take the pin's own light ink, and a pin that touched them would merge into
/// them. The lines are read as they are painted: a rect stroked inside its edge has that edge put on whole pixels first,
/// so at a fractional scale a line can reach half a pixel further in than its rect. At 1x and 2x the ink keeps a whole
/// pixel clear; at a fractional scale at least half a painted pixel, which keeps every pin in a row one size where the
/// cells are at least as wide as they are tall (a whole pixel there makes the pins of one row differ by a pixel). Checked
/// at both densities, in the light and dark
/// themes at standard and high contrast, in both directions, and with the table on and off the pixel grid, as a host's
/// layout can place it.
#[trial]
fn a_pins_ink_keeps_clear_of_the_lines_on_its_cells_outline() {
    use craft_i18n::Direction;
    use craft_theme::{Contrast, Mode, Size};
    let colors = [Srgba::rgb(0.12, 0.31, 0.47), Srgba::rgb(0.77, 0.35, 0.07), Srgba::rgb(1.0, 1.0, 1.0), Srgba::rgb(0.0, 0.0, 0.0)];
    let entries: Vec<(Label, Srgba)> = colors.iter().enumerate().map(|(i, c)| (Label::from(format!("Cell {i}")), *c)).collect();
    let themes = [(Mode::Light, Contrast::Standard), (Mode::Dark, Contrast::Standard), (Mode::Light, Contrast::High), (Mode::Dark, Contrast::High)];
    let mut failures = Vec::new();
    for density in [Size::Compact, Size::Comfortable] {
        for (mode, contrast) in themes {
            for pixels_per_point in [1.0_f32, 1.1, 1.25, 1.5, 1.75, 2.0] {
                // A whole painted pixel at a whole-number scale, half of one at a fractional scale.
                let clear = if (pixels_per_point - pixels_per_point.round()).abs() < 1e-3 { 1.0 } else { 0.5 };
                for direction in [Direction::Ltr, Direction::Rtl] {
                    for (dx, dy) in [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.25, 0.25)] {
                        let case = format!("{density:?}, {mode:?}, {contrast:?} at {pixels_per_point}x, {direction:?}, origin +({dx}, {dy}) pt");
                        let shown = entries.clone();
                        let mut fixture = Fixture::new(move |ui| {
                            // Off the pixel grid by (dx, dy) points, as a host's layout can place the table.
                            let at = Rect::from_min_size(egui::pos2(10.0 + dx, 10.0 + dy), vec2(380.0, 180.0));
                            let _ = ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                                let marks = |_: &usize| CellMarks::default().edge(true).pinned(true);
                                let _ = SwatchTable::new("Colors", &shown).per_row(4).marks(marks).show_all(ui);
                            });
                        });
                        fixture
                            .room(vec2(400.0, 200.0))
                            .pixels_per_point(pixels_per_point)
                            .theme(mode, contrast)
                            .density(density)
                            .direction(direction)
                            .record_paint()
                            .settle();
                        let first = fixture.by_label("Cell 0").expect("a cell");
                        fixture.click(&first).settle();
                        // On to cell 1, which is to the left in right to left.
                        fixture.key(if direction == Direction::Rtl { Key::ArrowLeft } else { Key::ArrowRight }, Modifiers::NONE).settle();
                        let mut paint = fixture.take_paint().expect("the frames are recorded");
                        let shapes: Vec<egui::Shape> = paint.shapes.iter().map(|clipped| clipped.shape.clone()).collect();
                        let inks = icon_ink(&paint);
                        // The texture changes are read, not rendered.
                        paint.textures_delta.clear();
                        let lines = |i: usize| {
                            let cell = fixture.by_label(&format!("Cell {i}")).expect("a cell").rect;
                            let mut inside = Vec::new();
                            inside_lines(&shapes, cell, pixels_per_point, &mut inside);
                            (cell, inside)
                        };
                        assert!(lines(1).1.len() > lines(2).1.len(), "{case}: the lead, cell 1, carries its ring");
                        for i in 0..colors.len() {
                            let (cell, inside) = lines(i);
                            let ink = inks.iter().find(|ink| cell.contains_rect(**ink)).unwrap_or_else(|| panic!("{case}: cell {i} shows the pin"));
                            assert!(!inside.is_empty(), "{case}: cell {i} has the colour-in-effect edge");
                            for room in inside {
                                // A thousandth of a pixel absorbs float error in the snapped rects.
                                if !room.shrink((clear - 1e-3) / pixels_per_point).contains_rect(*ink) {
                                    failures
                                        .push(format!("{case}: the pin in cell {i} ({ink:?}) comes within {clear} pixel of a line, inside {room:?}"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} cases come too near a line:\n{}", failures.len(), failures.join("\n"));
}

/// Every pin in one row is one size, painted, where the cells are at least as wide as they are tall: a row's cells can
/// fall on the pixel grid differently, one from the next, and pins of two sizes side by side look like a fault. Between
/// the rows of a table, and within a row of narrower tiles, a pin can still differ by a pixel at some fractional scales
/// (`CellMarks::pinned`). Checked with a table of two rows at both densities, in the light and dark themes at standard and
/// high contrast, at whole and fractional scales, in both directions, and with the table on and off the pixel grid.
#[trial]
fn every_pin_in_a_row_is_one_size() {
    use craft_i18n::Direction;
    use craft_theme::{Contrast, Mode, Size};
    let colors: Vec<Srgba> = (0..8).map(|i| Srgba::rgb(0.1 + 0.1 * i as f32, 0.3, 0.6 - 0.05 * i as f32)).collect();
    let entries: Vec<(Label, Srgba)> = colors.iter().enumerate().map(|(i, c)| (Label::from(format!("Cell {i}")), *c)).collect();
    let themes = [(Mode::Light, Contrast::Standard), (Mode::Dark, Contrast::Standard), (Mode::Light, Contrast::High), (Mode::Dark, Contrast::High)];
    let mut failures = Vec::new();
    for density in [Size::Compact, Size::Comfortable] {
        for (mode, contrast) in themes {
            for pixels_per_point in [1.0_f32, 1.1, 1.25, 1.5, 1.75, 2.0] {
                for direction in [Direction::Ltr, Direction::Rtl] {
                    for (dx, dy) in [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.25, 0.25)] {
                        let case = format!("{density:?}, {mode:?}, {contrast:?} at {pixels_per_point}x, {direction:?}, origin +({dx}, {dy}) pt");
                        let shown = entries.clone();
                        let mut fixture = Fixture::new(move |ui| {
                            let at = Rect::from_min_size(egui::pos2(10.0 + dx, 10.0 + dy), vec2(380.0, 180.0));
                            let _ = ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                                let marks = |_: &usize| CellMarks::default().edge(true).pinned(true);
                                let _ = SwatchTable::new("Colors", &shown).per_row(4).marks(marks).show_all(ui);
                            });
                        });
                        fixture
                            .room(vec2(400.0, 200.0))
                            .pixels_per_point(pixels_per_point)
                            .theme(mode, contrast)
                            .density(density)
                            .direction(direction)
                            .record_paint()
                            .settle();
                        let mut paint = fixture.take_paint().expect("the frames are recorded");
                        let inks = icon_ink(&paint);
                        paint.textures_delta.clear();
                        // The cells by row, from their tops; each pin against the first in its row.
                        let mut rows: Vec<(f32, Vec<(usize, egui::Vec2)>)> = Vec::new();
                        for i in 0..colors.len() {
                            let cell = fixture.by_label(&format!("Cell {i}")).expect("a cell").rect;
                            assert!(cell.width() + 1e-3 >= cell.height(), "{case}: cell {i} is at least as wide as it is tall");
                            let ink = inks.iter().find(|ink| cell.contains_rect(**ink)).unwrap_or_else(|| panic!("{case}: cell {i} shows the pin"));
                            match rows.iter_mut().find(|(top, _)| (top - cell.top()).abs() < 1e-3) {
                                Some((_, row)) => row.push((i, ink.size())),
                                None => rows.push((cell.top(), vec![(i, ink.size())])),
                            }
                        }
                        assert_eq!(rows.len(), 2, "{case}: the table has two rows");
                        let px = |v: egui::Vec2| (v * pixels_per_point).round();
                        for (_, row) in &rows {
                            let (first, size) = row[0];
                            for (i, other) in &row[1..] {
                                if (other.x - size.x).abs() > 1e-3 || (other.y - size.y).abs() > 1e-3 {
                                    failures.push(format!(
                                        "{case}: cell {i}'s pin is {:?} px, cell {first}'s, the first in its row, {:?} px",
                                        px(*other),
                                        px(size)
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} pins differ in size from the first in their row:\n{}", failures.len(), failures.join("\n"));
}

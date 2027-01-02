//! The angle grid's bounded keyboard navigation and activation.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_timeline::ui::{AngleCell, AngleGrid};
use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

#[trial]
fn angle_grid_arrows_move_over_cells_and_enter_presses_the_focused_one() {
    let presses = Rc::new(RefCell::new(Vec::new()));
    let seen = presses.clone();
    let mut fixture = Fixture::new(move |ui| {
        let cells: Vec<_> = ["A", "B", "C", "D"].into_iter().map(AngleCell::new).collect();
        let shown = Stack::new().fill().show(ui, |ui, _| {
            let output = AngleGrid::new("Angles", &cells, 2, 2).show(ui);
            Button::new("After grid").show(ui);
            output.pressed
        });
        if let Some(Some(press)) = shown.inner {
            seen.borrow_mut().push(press);
        }
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns the pass");
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    let first = fixture.focused_stop().expect("grid has a focus stop");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    let below = fixture.focused_stop().expect("down keeps focus in the grid");
    assert_eq!(first.0, below.0);
    assert_ne!(first.1, below.1);
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    let right = fixture.focused_stop().expect("right keeps focus in the grid");
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(fixture.focused_stop(), Some(right), "the row has a bounded end");
    fixture.key(Key::ArrowLeft, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::CTRL);
    assert_eq!(presses.borrow().len(), 1, "a rerun does not repeat activation");
    assert_eq!(presses.borrow()[0].0, 2);
    let mods = presses.borrow()[0].1;
    assert!(mods.ctrl || mods.cmd, "Control is represented as the platform command key off macOS");
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_ne!(fixture.focused_stop().map(|stop| stop.0), Some(first.0), "the grid is one tab stop");
    let rect = fixture.node_of(first.0).expect("grid node").rect;
    fixture.click_at(rect.min + rect.size() * 0.75);
    assert_eq!(presses.borrow().last().map(|press| press.0), Some(3));
}

/// A secondary click on a cell (macOS delivers a Control-click as one) and the access tree's secondary action on a
/// cell's node report the cell as a secondary activation, not a press; a primary click stays a press.
#[trial]
fn angle_grid_reports_a_secondary_activation_apart_from_a_press() {
    use craft_ui::testing::focus::AccessActionKind;
    use craft_ui::testing::pointer;
    type Seen = (Vec<usize>, Vec<(usize, bool, bool)>);
    let seen: Rc<RefCell<Seen>> = Rc::default();
    let sink = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let cells: Vec<_> = ["A", "B", "C", "D"].into_iter().map(AngleCell::new).collect();
        let output = AngleGrid::new("Angles", &cells, 2, 2).show(ui);
        let mut seen = sink.borrow_mut();
        seen.0.extend(output.pressed.map(|press| press.0));
        // Off macOS the keymap represents Control as the platform command key.
        seen.1.extend(output.secondary.map(|s| (s.cell, s.pointer, s.mods.ctrl || s.mods.cmd)));
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns the pass");
        }
    });
    fixture.settle();
    let at = fixture.by_label("B").expect("the second cell's node").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.frame(Vec::new());
    assert_eq!(seen.borrow().1, vec![(1, true, false)], "a secondary click on the second cell is its secondary activation, once");
    assert!(seen.borrow().0.is_empty(), "a secondary click presses no cell");
    let third = fixture.by_label("C").expect("the third cell's node");
    fixture.access(AccessActionKind::ShowContextMenu, &third).settle();
    assert_eq!(seen.borrow().1[1], (2, false, false), "the access tree's secondary action on the third cell reports it");
    let first = fixture.by_label("A").expect("the first cell's node").center();
    fixture.hold(Modifiers::CTRL);
    fixture.frame(vec![pointer::moved(first)]);
    // As macOS delivers a Control-click: a secondary press and release with Control held.
    let control = |pressed| egui::Event::PointerButton { pos: first, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::CTRL };
    fixture.frame(vec![control(true)]);
    fixture.frame(vec![control(false)]);
    fixture.hold(Modifiers::NONE);
    fixture.frame(Vec::new());
    assert_eq!(seen.borrow().1.get(2).copied(), Some((0, true, true)), "a Control-click's secondary activation holds Control");
    let third = fixture.by_label("C").expect("the third cell's node");
    fixture.click(&third);
    assert_eq!(seen.borrow().0, vec![2], "a primary click is a press");
    assert_eq!(seen.borrow().1.len(), 3, "and no secondary activation");
}

/// A primary and a secondary click report the modifiers held as the button went down, whatever the user let go of or
/// pressed before it came up. They also do in a zoomed body, where the grid has the place of the press in the body's own
/// coordinates.
#[trial]
fn angle_grid_reports_the_modifiers_of_the_press() {
    use craft_behavior::CanvasTransform;
    use craft_ui::contract::{ContainerProps, Sizing};
    use craft_ui::testing::layout::in_region;
    use craft_ui::testing::pointer;
    use craft_ui_test_kit::body::Slab;
    use egui::PointerButton::{Primary, Secondary};
    use egui::{Pos2, Rect, Vec2};
    // The button, the cell, and whether Control, Alt and Shift are reported.
    type Seen = Vec<(egui::PointerButton, usize, [bool; 3])>;
    // (button, modifiers at the press, modifiers at the release, the modifiers reported). On macOS a primary click with
    // Control is a secondary click, so the primary rows hold Alt.
    let cases = [
        (Secondary, Modifiers::CTRL, Modifiers::NONE, [true, false, false]),
        (Secondary, Modifiers::NONE, Modifiers::SHIFT, [false, false, false]),
        (Secondary, Modifiers::CTRL, Modifiers::SHIFT, [true, false, false]),
        (Secondary, Modifiers::CTRL | Modifiers::SHIFT, Modifiers::CTRL, [true, false, true]),
        (Primary, Modifiers::ALT, Modifiers::NONE, [false, true, false]),
        (Primary, Modifiers::NONE, Modifiers::SHIFT, [false, false, false]),
        (Primary, Modifiers::ALT | Modifiers::SHIFT, Modifiers::ALT, [false, true, true]),
    ];
    for zoomed in [false, true] {
        let seen: Rc<RefCell<Seen>> = Rc::default();
        let second_cell = Rc::new(Cell::new(None::<Pos2>));
        let (sink, place) = (seen.clone(), second_cell.clone());
        let mut fixture = Fixture::new(move |ui| {
            let grid = |ui: &mut egui::Ui| {
                let area = Rect::from_min_size(ui.cursor().min, Vec2::new(200.0, 120.0));
                let center = Pos2::new(area.left() + 150.0, area.top() + 30.0);
                place.set(Some(ui.ctx().layer_transform_to_global(ui.layer_id()).map_or(center, |to_window| to_window * center)));
                let cells: Vec<_> = ["A", "B", "C", "D"].into_iter().map(AngleCell::new).collect();
                let output = in_region(ui, area, |ui| AngleGrid::new("Angles", &cells, 2, 2).show(ui));
                let mut seen = sink.borrow_mut();
                // Off macOS the keymap represents Control as the platform command key.
                seen.extend(output.pressed.map(|(cell, mods)| (Primary, cell, [mods.ctrl || mods.cmd, mods.alt, mods.shift])));
                seen.extend(output.secondary.map(|s| (Secondary, s.cell, [s.mods.ctrl || s.mods.cmd, s.mods.alt, s.mods.shift])));
            };
            if zoomed {
                let transform = CanvasTransform::new(1.5, Vec2::new(90.0, 25.0));
                let props = ContainerProps::new().sizing(Sizing::Fill).arena(true).transform(transform);
                Slab::new(props).show(ui, |ui, _| grid(ui));
            } else {
                grid(ui);
            }
        });
        fixture.settle();
        let at = second_cell.get().expect("the grid was shown");
        fixture.frame(vec![pointer::moved(at)]);
        for (button, pressed_with, released_with, reported) in cases {
            seen.borrow_mut().clear();
            fixture.advance(1.0);
            for (modifiers, pressed) in [(pressed_with, true), (released_with, false)] {
                fixture.hold(modifiers);
                fixture.frame(vec![egui::Event::PointerButton { pos: at, button, pressed, modifiers }]);
            }
            fixture.hold(Modifiers::NONE);
            fixture.frame(Vec::new());
            let case = format!("zoomed: {zoomed}, pressed with {pressed_with:?} and released with {released_with:?}");
            assert_eq!(*seen.borrow(), vec![(button, 1, reported)], "{case}");
        }
    }
}

/// The active cell's caption plate stands inside the active outline, which frames it rather than running across it.
#[trial]
fn the_active_angles_caption_stands_inside_its_outline() {
    let mut fixture = Fixture::new(|ui| {
        let cells: Vec<_> = ["Angle one", "B", "C", "D"].into_iter().map(AngleCell::new).collect();
        let _ = AngleGrid::new("Angles", &cells, 2, 2).active(0).show(ui);
    });
    fixture.room(egui::vec2(400.0, 300.0)).settle();
    let cell = fixture.by_label("Angle one").expect("the active cell").rect;
    let caption = fixture.texts().iter().find(|run| run.text == "Angle one").map(|run| run.rect).expect("the caption");
    let shapes = fixture.frame_shapes();
    let outline = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Rect(r) if r.stroke.width > 1.0 && cell.contains_rect(r.rect) => Some((shape.visual_bounding_rect(), r.stroke.width)),
            _ => None,
        })
        .expect("the active outline");
    let inner = outline.0.shrink(outline.1);
    let plate = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(r) if r.fill.a() > 0 && r.rect.contains_rect(caption) && r.rect.width() < cell.width() / 2.0 => Some(r.rect),
            _ => None,
        })
        .next()
        .expect("the caption's plate");
    assert!(inner.contains_rect(plate), "the caption's plate {plate:?} stands inside the outline's inner edge {inner:?}");
}

/// The Record chip stands in the view's top start corner a regular pad in, as production's did: where the grid
/// letterboxes its picture it stays in that corner, off the picture.
#[trial]
fn the_record_chip_stands_a_pad_in_from_the_views_corner() {
    let mut fixture = Fixture::new(|ui| {
        let cells: Vec<_> = ["A", "B", "C", "D"].into_iter().map(AngleCell::new).collect();
        let mut armed = false;
        let _ = AngleGrid::new("Angles", &cells, 2, 2)
            .picture((egui::TextureId::default(), egui::vec2(1920.0, 1080.0)))
            .record(craft_ui::contract::Bind::bound(&mut armed))
            .show(ui);
    });
    fixture.room(egui::vec2(400.0, 600.0)).settle();
    let grid = fixture.by_label("Angles").expect("the grid").rect;
    let picture_top = grid.center().y - grid.width() * 1080.0 / 1920.0 / 2.0;
    assert!(picture_top > grid.top() + 1.0, "the trial's grid letterboxes its picture");
    let chip = fixture.by_label("Record").expect("the Record chip").rect;
    let (down, across) = (chip.top() - grid.top(), chip.left() - grid.left());
    assert!(down > 4.0 && (down - across).abs() < 0.5, "a pad in from the view's corner, more than a caption's tight gap: {chip:?} in {grid:?}");
    assert!(chip.bottom() <= picture_top, "off the letterboxed picture: {chip:?}, picture from {picture_top}");
}

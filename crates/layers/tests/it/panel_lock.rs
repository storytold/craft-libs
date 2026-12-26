//! `LayersPanel` lock indicator: Lock All shows a filled lock, a partial lock set an outlined one, and the row's
//! description says which (photocraft#20351). The app's lock hint follows "Unlock {row}" in the indicator's name and
//! tooltip (photocraft#6740). With the lock column on, its cell shows all of that and the row has no indicator.

use craft_behavior::IconId;
use craft_keymap::{Chord, Mods};
use craft_layers::ui::mock::{FakeLayers, effects};
use craft_layers::ui::panel::{LayerColumn, LayerRowLook, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerSelection};
use craft_ui::contract::Tracked;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::display::Icon;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::access::Role;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Target, input, trial};
use egui::{Event, Key, Modifiers, Rect, Shape, TextureId, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// "All" with Lock All, "Pixels" with only Lock image pixels, and a Background with its transparency and position
/// locks; with the lock column when `column`.
fn rig(column: bool) -> Fixture {
    let mut tree = FakeLayers::default();
    let mut all = LayerInfo::new("All", LayerKind::Pixel);
    all.locks.all = true;
    tree.add(None, all, false);
    let mut pixels = LayerInfo::new("Pixels", LayerKind::Pixel);
    pixels.locks.pixels = true;
    tree.add(None, pixels, false);
    let mut background = LayerInfo::new("Background", LayerKind::Pixel);
    background.background = true;
    background.locks.transparency = true;
    background.locks.position = true;
    tree.add(None, background, false);
    shown(tree, column)
}

/// The panel over `tree`, settled; with the lock column when `column`.
fn shown(tree: FakeLayers, column: bool) -> Fixture {
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let mut fixture = Fixture::new(move |ui| {
        let tree = tree.borrow();
        let _ = LayersPanel::new(&tree).lock_column(column).show(ui);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    fixture
}

/// The app's lock hint in the trials below: one word, so a tooltip that wraps cannot split it.
const HINT: &str = "paintable";

/// A Background with its partial lock and the app's hint, "Plain" with Lock All and an empty hint, and "Open" with a hint
/// and no lock; with the lock column when `column`.
fn hinted(column: bool) -> Fixture {
    let mut tree = FakeLayers::default();
    let mut background = LayerInfo::new("Background", LayerKind::Pixel);
    background.background = true;
    background.locks.transparency = true;
    background.locks.position = true;
    background.lock_hint = Some(HINT.to_owned());
    tree.add(None, background, false);
    let mut plain = LayerInfo::new("Plain", LayerKind::Pixel);
    plain.locks.all = true;
    plain.lock_hint = Some(String::new());
    tree.add(None, plain, false);
    let mut open = LayerInfo::new("Open", LayerKind::Pixel);
    open.lock_hint = Some(HINT.to_owned());
    tree.add(None, open, false);
    shown(tree, column)
}

/// The buttons whose name starts with `start`, with their names.
fn buttons_named(fixture: &Fixture, start: &str) -> Vec<(Target, String)> {
    named_from(fixture, Role::BUTTON, start)
}

/// The nodes of `role` whose name starts with `start`, with their names.
fn named_from(fixture: &Fixture, role: Role, start: &str) -> Vec<(Target, String)> {
    fixture
        .by_role(role)
        .into_iter()
        .filter_map(|target| {
            let name = fixture.tree().name_of(target.node)?.to_owned();
            name.starts_with(start).then_some((target, name))
        })
        .collect()
}

/// The glyphs the frame paints inside the lock control named `control`: each icon mesh's texture and the bounds of its
/// texture coordinates, which tell one icon's picture from another's.
fn lock_glyph(fixture: &mut Fixture, control: &str) -> Vec<(TextureId, [u32; 4])> {
    fn walk(shape: &Shape, cell: Rect, out: &mut Vec<(TextureId, [u32; 4])>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, cell, out)),
            Shape::Mesh(mesh) if cell.contains_rect(mesh.calc_bounds()) => {
                let uv = mesh.vertices.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.uv, v.uv)));
                out.push((mesh.texture_id, [uv.min.x, uv.min.y, uv.max.x, uv.max.y].map(f32::to_bits)));
            }
            _ => {}
        }
    }
    let cell = fixture.by_label(control).unwrap_or_else(|| panic!("no control named {control}")).rect;
    let mut out = Vec::new();
    for shape in fixture.frame_shapes() {
        walk(&shape, cell, &mut out);
    }
    assert!(!out.is_empty(), "{control} draws a lock");
    out
}

/// The centers of the icons painted after the name of `row`, from left to right: its trailing cells.
fn icons_after_name(fixture: &mut Fixture, row: &str) -> Vec<f32> {
    fn walk(shape: &Shape, area: Rect, out: &mut Vec<f32>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, area, out)),
            Shape::Mesh(mesh) if area.contains(mesh.calc_bounds().center()) => out.push(mesh.calc_bounds().center().x),
            _ => {}
        }
    }
    let rect = fixture.by_label(row).unwrap_or_else(|| panic!("no row {row}")).rect;
    let name = fixture.texts().iter().find(|run| run.text == row).unwrap_or_else(|| panic!("{row} is painted")).rect;
    let area = Rect::from_x_y_ranges(name.right()..=rect.right(), rect.y_range());
    let mut out = Vec::new();
    for shape in fixture.frame_shapes() {
        walk(&shape, area, &mut out);
    }
    out.sort_by(f32::total_cmp);
    out
}

fn description(fixture: &Fixture, row: &str) -> String {
    let node = fixture.by_label(row).unwrap_or_else(|| panic!("no row {row}")).node;
    fixture.tree().description_of(node).unwrap_or_default().to_owned()
}

/// Lock All draws a different picture from the partial locks, which draw the same one, in the row's indicator and in the
/// lock column; the descriptions say fully or partly locked.
#[trial]
fn lock_all_shows_a_different_lock_from_a_partial_lock() {
    for (column, verb) in [(false, "Unlock"), (true, "Lock")] {
        let mut fixture = rig(column);
        let all = lock_glyph(&mut fixture, &format!("{verb} All"));
        let pixels = lock_glyph(&mut fixture, &format!("{verb} Pixels"));
        let background = lock_glyph(&mut fixture, &format!("{verb} Background"));
        assert_ne!(all, pixels, "column {column}: Lock All and a partial lock differ by their picture, not only their colour");
        assert_eq!(pixels, background, "column {column}: every partial lock set shows the same outlined lock");

        assert!(description(&fixture, "All").contains("fully locked"), "{}", description(&fixture, "All"));
        for row in ["Pixels", "Background"] {
            let text = description(&fixture, row);
            assert!(text.contains("partly locked") && !text.contains("fully"), "{row}: {text}");
        }
    }
}

/// With the lock column a locked row shows its lock there alone, so the host's cell after the name stands at the same
/// place in every row; without the column the lock closes the row. A spine has no lock cell and keeps its lock at the end.
#[trial]
fn the_lock_column_takes_the_place_of_the_lock_at_the_rows_end() {
    for column in [false, true] {
        let mut tree = FakeLayers::default();
        for (name, kind, own, inherited) in [
            ("Open", LayerKind::Pixel, false, false),
            ("Own", LayerKind::Pixel, true, false),
            ("Inherited", LayerKind::Pixel, false, true),
            ("Spine", LayerKind::Spine, true, false),
        ] {
            let mut info = LayerInfo::new(name, kind);
            info.locks.all = own;
            info.inherited_lock = inherited;
            tree.add(None, info, false);
        }
        let tree = Tracked::new(tree);
        let mut fixture = Fixture::new(move |ui| {
            let cell = |row: &LayerRowKey<u32>, _: &LayerInfo| row.is_layer().then(|| Icon::new(IconSpec::svg(IconId::new("target"))));
            let _ = LayersPanel::new(&tree).lock_column(column).trailing(cell, |_, _| {}).show(ui);
        });
        fixture.room(Vec2::new(420.0, 560.0));
        fixture.settle();

        let open = icons_after_name(&mut fixture, "Open");
        assert_eq!(open.len(), 1, "an unlocked row ends in the host's cell: {open:?}");
        for row in ["Own", "Inherited"] {
            let icons = icons_after_name(&mut fixture, row);
            if column {
                assert_eq!(icons, open, "{row}: the host's cell alone, where the unlocked row has it");
            } else {
                assert_eq!(icons.len(), 2, "{row}: the host's cell and the lock: {icons:?}");
            }
        }
        assert_eq!(fixture.by_label("Unlock Own").is_some(), !column, "the indicator's button is there without the column only");
        assert_eq!(icons_after_name(&mut fixture, "Spine").len(), 2, "column {column}: the spine keeps its lock at the end");
    }
}

/// The app's lock key unlocks the selected layers that have a lock of their own, as one event. It leaves a layer with only
/// an inherited lock alone, and a spine and an effects row, which have no lock cell. The key holds Alt, which a click on
/// this look's lock cell reports as the host's own.
#[trial]
fn the_lock_key_unlocks_the_selected_layers_from_the_rows() {
    // The rows unlocked with `selected` as the tree's selection, once a click on `lead`, the active row, has focused the
    // rows.
    let pressed = |lead: &str, selected: &[u32], sub_row: Option<LayerRowKey<u32>>| {
        let mut tree = FakeLayers::default();
        for (name, kind, own, inherited) in [
            ("Own", LayerKind::Pixel, true, false),
            ("Partly", LayerKind::Pixel, false, false),
            ("Inherited", LayerKind::Pixel, false, true),
            ("Spine", LayerKind::Spine, true, false),
        ] {
            let mut info = LayerInfo::new(name, kind);
            info.locks.all = own;
            info.locks.pixels = name == "Partly";
            info.inherited_lock = inherited;
            info.has_effects = name == "Own";
            tree.add(None, info, false);
        }
        tree.layer_mut(1).effects = Some(effects(&["Stroke"]));
        tree.layer_mut(1).effects_open = true;
        tree.selection = LayerSelection::new(selected.to_vec(), selected.last().copied(), LayerPart::Pixels);
        tree.selection.sub_row = sub_row;
        let tree = Tracked::new(tree);
        let seen: Rc<RefCell<Vec<LayersEvent<u32>>>> = Rc::default();
        let sink = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let key = Chord::new(Mods::ALT, craft_keymap::Key::L);
            let panel = LayersPanel::new(&tree).row_look(LayerRowLook::ColorBar).lock_column(true).lock_key(key);
            sink.borrow_mut().extend(panel.show(ui).events);
        });
        fixture.room(Vec2::new(420.0, 560.0));
        fixture.settle();
        let row = fixture.by_label(lead).unwrap_or_else(|| panic!("no row {lead}"));
        fixture.click(&row).idle(2);
        seen.borrow_mut().clear();
        fixture.key(Key::L, Modifiers::ALT).idle(2);
        let events = seen.borrow();
        let mut unlocked: Vec<LayerRowKey<u32>> = Vec::new();
        for event in events.iter() {
            if let LayersEvent::Toggle(toggle) = event {
                assert_eq!((toggle.column, toggle.edit.value()), (LayerColumn::Lock, Some(&false)), "{toggle:?}");
                assert!(unlocked.is_empty(), "one event for the key: {events:?}");
                unlocked.extend(toggle.rows.iter().cloned());
            }
        }
        unlocked.sort_by_key(|row| *row.layer());
        unlocked
    };
    let own = [LayerRowKey::Layer(1), LayerRowKey::Layer(2)];
    assert_eq!(pressed("Own", &[2, 3, 1], None), own, "both own locks, not the inherited one");
    assert_eq!(pressed("Inherited", &[2, 1, 3], None), own, "with the inherited lock on the active layer too");
    assert!(pressed("Inherited", &[3], None).is_empty(), "the group owns the inherited lock");
    assert!(pressed("Inherited", &[1], None).is_empty(), "an active row outside the selection stands for itself alone");
    assert!(pressed("Spine", &[4], None).is_empty(), "a spine has no lock cell");
    assert!(pressed("Stroke", &[1], Some(LayerRowKey::Effects(1, Some(0)))).is_empty(), "an effects row has no lock cell");
}

/// The app's lock and eye keys flip their column once however long they are held, so the layer does not flicker and end up
/// as it was, and flip it again at the next press. A desktop window sends the repeats as presses with no release between
/// them and no repeat mark.
#[trial]
fn a_held_lock_or_eye_key_flips_the_layer_once() {
    for (key, column) in [(Key::L, LayerColumn::Lock), (Key::H, LayerColumn::Visibility)] {
        for (how, repeat) in [("marked", input::key_repeat(key, Modifiers::ALT)), ("unmarked", input::key_press(key, Modifiers::ALT))] {
            let mut tree = FakeLayers::default();
            tree.add(None, LayerInfo::new("One", LayerKind::Pixel), false);
            let tree = Tracked::new(tree);
            let seen: Rc<RefCell<Vec<LayersEvent<u32>>>> = Rc::default();
            let sink = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui| {
                let (lock, eye) = (Chord::new(Mods::ALT, craft_keymap::Key::L), Chord::new(Mods::ALT, craft_keymap::Key::H));
                sink.borrow_mut().extend(LayersPanel::new(&tree).lock_column(true).lock_key(lock).visibility_key(eye).show(ui).events);
            });
            fixture.room(Vec2::new(420.0, 560.0));
            fixture.settle();
            let row = fixture.by_label("One").unwrap_or_else(|| panic!("no row One"));
            fixture.click(&row).idle(2);
            seen.borrow_mut().clear();
            let flips = || seen.borrow().iter().filter(|event| matches!(event, LayersEvent::Toggle(toggle) if toggle.column == column)).count();
            fixture.frame(vec![input::key_press(key, Modifiers::ALT)]);
            fixture.frame(vec![repeat.clone()]).frame(vec![repeat.clone(), repeat]).idle(2);
            assert_eq!(flips(), 1, "{key:?} held with {how} repeats flips {column:?} once");
            fixture.frame(vec![key_release(key, Modifiers::ALT)]);
            fixture.key(key, Modifiers::ALT).idle(2);
            assert_eq!(flips(), 2, "the next press of {key:?} flips {column:?} again");
        }
    }
}

/// In the lock column the hint follows "Lock {row}" in the name and the tooltip of the cell. An empty hint, and a hint on
/// a layer with no lock, leave the plain name.
#[trial]
fn a_lock_hint_shows_in_the_lock_columns_name_and_tooltip() {
    let mut fixture = hinted(true);
    // The list reports the cell of a toggle column as a switch.
    let named = named_from(&fixture, Role::SWITCH, "Lock Background");
    let [(cell, name)] = named.as_slice() else { panic!("one lock cell on the Background: {named:?}") };
    assert!(name.contains(HINT), "the name adds the hint: {name}");
    for plain in ["Lock Plain", "Lock Open"] {
        assert!(fixture.by_label(plain).is_some(), "{plain} has no hint in its name");
    }
    let painted = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text.contains(HINT));
    assert!(!painted(&fixture), "the row does not paint the hint");
    fixture.frame(vec![moved(cell.rect.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(painted(&fixture), "the cell's tooltip shows the hint");
}

/// The hint follows "Unlock {row}" in the lock indicator's name, so a screen reader hears what the lock means; an
/// empty hint leaves the plain name.
#[trial]
fn a_lock_hint_follows_unlock_in_the_indicators_name() {
    let fixture = hinted(false);
    let named = buttons_named(&fixture, "Unlock Background");
    assert_eq!(named.len(), 1, "one lock indicator on the Background: {named:?}");
    let name = &named[0].1;
    assert!(name.contains(HINT) && name.len() > "Unlock Background".len() + HINT.len(), "the name keeps Unlock and adds the hint: {name}");
    assert!(fixture.by_label("Unlock Plain").is_some(), "an empty hint names the indicator as before");
    assert!(buttons_named(&fixture, "Unlock Plain").iter().all(|(_, name)| !name.contains(HINT)), "the hint is the Background's own");
}

/// The lock indicator's tooltip shows the hint while the pointer rests on it, and only then.
#[trial]
fn a_lock_hint_shows_in_the_indicators_tooltip() {
    let mut fixture = hinted(false);
    let painted = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text.contains(HINT));
    assert!(!painted(&fixture), "the row does not paint the hint");
    let lock = buttons_named(&fixture, "Unlock Background").first().map(|(target, _)| target.rect).expect("the Background's lock indicator");
    fixture.frame(vec![moved(lock.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(painted(&fixture), "the lock's tooltip shows the hint: {texts:?}");
    fixture.frame(vec![Event::PointerGone]);
    fixture.advance(1.0);
    fixture.settle();
    assert!(!painted(&fixture), "the hint leaves with the pointer");
}

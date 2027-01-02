//! The eye's right-click menu and the row menu's colour submenu: the visibility entries before the colours
//! (photocraft#17359), and each colour as a small filled circle before its name on the menu's own fill (photocraft#18489,
//! photocraft#17201).

use craft_behavior::{EditEvent, Mixed};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayerColumn, LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerSelection};
use craft_theme::LabelColor;
use craft_ui::contract::{Entry, Role, Tracked};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Color32, Pos2, Rect, Shape, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

type Seen = Rc<RefCell<Vec<LayersEvent<u32>>>>;

/// A visible layer (1) over a hidden one (2), with a row menu of one entry, and the events the panel reports.
fn rig() -> (Fixture, Seen) {
    let seen: Seen = Rc::default();
    let sink = Rc::clone(&seen);
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let mut hidden = LayerInfo::new("Hidden", LayerKind::Pixel);
    hidden.visible = false;
    tree.add(None, hidden, false);
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&tree).row_menu(|_| vec![Entry::new(String::from("rename"), "Rename Layer…").into()]).show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    (fixture, seen)
}

fn node(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| panic!("no node named {label:?}"))
}

fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(3);
}

/// Opens the eye's menu of the row named `layer`.
fn open_eye_menu(fixture: &mut Fixture, layer: &str) {
    let eye = node(fixture, &format!("Visibility {layer}")).center();
    right_click(fixture, eye);
}

/// What the next frame fills: every filled rectangle and every filled circle (as its bounding box), with its fill.
#[derive(Default)]
struct Fills {
    rects: Vec<(Rect, Color32)>,
    circles: Vec<(Rect, Color32)>,
}

fn fills(fixture: &mut Fixture) -> Fills {
    fn walk(shape: &Shape, out: &mut Fills) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => out.rects.push((rect.rect, rect.fill)),
            Shape::Circle(circle) if circle.fill != Color32::TRANSPARENT => {
                out.circles.push((Rect::from_center_size(circle.center, Vec2::splat(2.0 * circle.radius)), circle.fill));
            }
            _ => {}
        }
    }
    let mut out = Fills::default();
    for shape in fixture.frame_shapes() {
        walk(&shape, &mut out);
    }
    out
}

fn swatch(color: LabelColor) -> Color32 {
    let [r, g, b] = [color.swatch().0[0], color.swatch().0[1], color.swatch().0[2]];
    Color32::from_rgb(r, g, b)
}

/// The visibility entries come first, then No Color, then the eleven colours in their order; a hidden row offers
/// Show this layer instead of Hide this layer.
#[trial]
fn the_eye_menu_starts_with_the_visibility_entries_then_no_color_and_the_colours() {
    let (mut fixture, _) = rig();
    open_eye_menu(&mut fixture, "Shown");
    assert!(fixture.by_label("Show this layer").is_none(), "a visible row offers Hide, not Show");
    let mut names = vec!["Hide this layer", "Show/Hide all other layers", "No Color"];
    names.extend(["Red", "Orange", "Yellow", "Green", "Seafoam", "Blue", "Indigo", "Magenta", "Fuchsia", "Violet", "Gray"]);
    let tops: Vec<f32> = names.iter().map(|name| node(&fixture, name).rect.top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the entries stand in the reference order: {names:?} at {tops:?}");

    let (mut fixture, _) = rig();
    open_eye_menu(&mut fixture, "Hidden");
    assert!(fixture.by_label("Show this layer").is_some(), "a hidden row offers Show this layer");
    assert!(fixture.by_label("Hide this layer").is_none(), "a hidden row does not offer Hide this layer");
}

/// The eye's menu of a layer that takes no label colour (`LayerTree::label_colors_in_eye_menu`) lists its visibility
/// entries alone, with no rule under them, and is not named Label Color, also when a selected layer beside it takes one.
/// On a layer that takes one, the colour the selected layers that do share is checked, and a colour goes to those. An
/// answer that changes while the menu is open counts at once.
#[trial]
fn the_eye_menu_offers_label_colors_only_to_layers_that_take_them() {
    let rig = |selected: Vec<u32>| {
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let mut tree = FakeLayers::default();
        for (name, label) in [("Top", LabelColor::Blue), ("Middle", LabelColor::Blue), ("Object", LabelColor::Gray)] {
            let mut info = LayerInfo::new(name, LayerKind::Pixel);
            info.label = Some(label);
            tree.add(None, info, false);
        }
        let object = tree.layers.iter().find(|layer| layer.info.name == "Object").expect("the object's row").id;
        tree.uncolored = vec![object];
        tree.selection = LayerSelection::new(selected, None, LayerPart::Pixels);
        let tree = Rc::new(RefCell::new(Tracked::new(tree)));
        let shown = Rc::clone(&tree);
        let mut fixture = Fixture::new(move |ui| sink.borrow_mut().extend(LayersPanel::new(&*shown.borrow()).show(ui).events));
        fixture.room(Vec2::new(420.0, 560.0));
        fixture.settle();
        (fixture, seen, tree)
    };
    let picks = |seen: &Seen| -> Vec<_> {
        let seen = seen.borrow();
        let colored = seen.iter().filter_map(|event| match event {
            LayersEvent::LabelColor { rows, color, .. } => Some((rows.clone(), *color)),
            _ => None,
        });
        colored.collect()
    };
    // The ids follow the order the rows were added in.
    for selected in [vec![], vec![1, 2, 3]] {
        let (mut fixture, _, _) = rig(selected.clone());
        open_eye_menu(&mut fixture, "Object");
        let (hide, others) = (node(&fixture, "Hide this layer").rect, node(&fixture, "Show/Hide all other layers").rect);
        for name in ["No Color", "Red", "Gray"] {
            assert!(fixture.by_label(name).is_none(), "the object's eye menu lists no {name} with {selected:?} selected");
        }
        let menu = *fixture.by_role(Role::MENU).first().expect("the eye's menu");
        let (above, below) = (hide.top() - menu.rect.top(), menu.rect.bottom() - others.bottom());
        assert!((above - below).abs() <= 1.0, "nothing follows the visibility entries: {above} above them, {below} below");
        assert_ne!(fixture.tree().name_of(menu.node), Some("Label Color"), "the menu is not named after the colours it leaves out");
    }

    for (selected, colored) in [(vec![], vec![1]), (vec![1, 2, 3], vec![1, 2])] {
        let (mut fixture, seen, _) = rig(selected.clone());
        open_eye_menu(&mut fixture, "Top");
        for (name, checked) in [("No Color", false), ("Blue", true), ("Gray", false)] {
            let state = fixture.tree().toggled_of(node(&fixture, name).node);
            assert_eq!(state, Some(Mixed::Same(checked)), "{name} with {selected:?} selected");
        }
        let red = node(&fixture, "Red");
        fixture.click(&red).idle(2);
        assert_eq!(picks(&seen), [(colored, Some(LabelColor::Red))], "with {selected:?} selected");
    }

    // The ids that take no colour from now on, while the menu of Top is open, and the entry checked then: No Color while
    // the layers that take one differ.
    let (mut fixture, seen, tree) = rig(vec![1, 2, 3]);
    open_eye_menu(&mut fixture, "Top");
    for (uncolored, checked) in [(vec![], "No Color"), (vec![2, 3], "Blue")] {
        tree.borrow_mut().uncolored = uncolored;
        fixture.idle(2);
        for name in ["No Color", "Blue"] {
            let state = fixture.tree().toggled_of(node(&fixture, name).node);
            assert_eq!(state, Some(Mixed::Same(name == checked)), "{name} where {checked} is the layers' colour");
        }
    }
    let red = node(&fixture, "Red");
    fixture.click(&red).idle(2);
    assert_eq!(picks(&seen), [(vec![1], Some(LabelColor::Red))], "a layer that stopped taking a colour gets none");
    open_eye_menu(&mut fixture, "Top");
    tree.borrow_mut().uncolored = vec![1, 2, 3];
    fixture.idle(2);
    assert!(fixture.by_label("Hide this layer").is_some(), "the menu stays open");
    assert!(fixture.by_label("Red").is_none(), "the open menu lists no colours once its layer takes none");
}

/// Hide this layer flips the row's eye as a click on it does; Show/Hide all other layers is the eye's Alt-click.
#[trial]
fn the_eye_menus_visibility_entries_toggle_the_row_and_the_others() {
    let (mut fixture, seen) = rig();
    open_eye_menu(&mut fixture, "Shown");
    let hide = node(&fixture, "Hide this layer");
    fixture.click(&hide).idle(2);
    let toggles: Vec<_> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Toggle(toggle) => match &toggle.edit {
                EditEvent::Set { after, .. } => Some((toggle.rows.clone(), toggle.column, *after)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(toggles, [(vec![LayerRowKey::Layer(1)], LayerColumn::Visibility, false)]);

    let (mut fixture, seen) = rig();
    open_eye_menu(&mut fixture, "Hidden");
    let show = node(&fixture, "Show this layer");
    fixture.click(&show).idle(2);
    assert!(
        seen.borrow().iter().any(|event| matches!(event, LayersEvent::Toggle(toggle) if matches!(toggle.edit, EditEvent::Set { after: true, .. }))),
        "Show this layer turns the hidden row's eye on"
    );

    let (mut fixture, seen) = rig();
    open_eye_menu(&mut fixture, "Shown");
    let others = node(&fixture, "Show/Hide all other layers");
    fixture.click(&others).idle(2);
    let show_only: Vec<_> = seen.borrow().iter().filter(|event| matches!(event, LayersEvent::ShowOnly(_))).cloned().collect();
    assert_eq!(show_only, [LayersEvent::ShowOnly(LayerRowKey::Layer(1))]);
}

/// A layer hidden while its eye menu is open: the menu then offers Show this layer, and the pick records the
/// visibility the layer has at the pick, so its undo step does not show a layer that was already hidden.
#[trial]
fn the_eye_menu_reads_the_visibility_the_layer_has_at_the_pick() {
    let seen: Seen = Rc::default();
    let sink = Rc::clone(&seen);
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Shown", LayerKind::Pixel), false);
    let tree = Rc::new(RefCell::new(Tracked::new(tree)));
    let shown = Rc::clone(&tree);
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&shown.borrow()).show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(420.0, 560.0));
    fixture.settle();
    open_eye_menu(&mut fixture, "Shown");
    assert!(fixture.by_label("Hide this layer").is_some(), "the visible layer's menu offers Hide this layer");

    tree.borrow_mut().layer_mut(1).info.visible = false;
    fixture.idle(3);
    assert!(fixture.by_label("Hide this layer").is_none(), "the open menu follows the layer the host hid");
    let show = node(&fixture, "Show this layer");
    fixture.click(&show).idle(2);
    let edits: Vec<_> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Toggle(toggle) => match &toggle.edit {
                EditEvent::Set { before, after, .. } => Some((*before, *after)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(edits, [(Mixed::Same(false), true)], "the pick turns the now hidden layer on, from hidden");
}

/// Each colour entry paints a small filled circle of its colour before its name, no square of it, and no fill across
/// the row; a pick still colours the row.
#[trial]
fn the_colour_entries_show_a_circle_before_the_name_on_the_menus_fill() {
    let (mut fixture, seen) = rig();
    open_eye_menu(&mut fixture, "Shown");
    let fills = fills(&mut fixture);
    for color in LabelColor::ALL {
        let name = format!("{color:?}");
        let row = node(&fixture, &name).rect;
        let inside = |(rect, fill): &&(Rect, Color32)| *fill == swatch(color) && row.expand(1.0).contains_rect(*rect);
        let disc = fills.circles.iter().find(inside).map(|(rect, _)| *rect).unwrap_or_else(|| panic!("{name} shows no circle of its colour"));
        assert!(disc.width() < row.height(), "{name}'s mark is a small circle: {disc:?}");
        assert!(disc.center().x < row.center().x, "{name}'s circle stands before the name");
        assert!(!fills.rects.iter().any(|fill| inside(&fill)), "{name}'s mark is round, not a square");
        assert!(
            !fills.rects.iter().any(|(rect, _)| row.contains_rect(*rect) && rect.width() > row.width() / 2.0),
            "{name}'s row keeps the menu's fill, nothing across it"
        );
    }
    let no_color = node(&fixture, "No Color").rect;
    let in_row = |(rect, _): &&(Rect, Color32)| no_color.expand(1.0).contains_rect(*rect) && rect.width() < no_color.height();
    assert!(fills.circles.iter().any(|fill| in_row(&fill)), "No Color shows an empty circle like the colours' circles");
    assert!(!fills.rects.iter().any(|fill| in_row(&fill)), "No Color's mark is round, not a box");
    let red = node(&fixture, "Red");
    fixture.click(&red).idle(2);
    assert!(
        seen.borrow().iter().any(|event| matches!(event, LayersEvent::LabelColor { rows, color: Some(LabelColor::Red), .. } if rows == &[1])),
        "a pick still colours the row"
    );
}

/// The row menu's colour submenu shows the same circles and the No Color entry.
#[trial]
fn the_row_menus_colour_submenu_shows_the_circles_too() {
    let (mut fixture, _) = rig();
    let row = node(&fixture, "Shown").center();
    right_click(&mut fixture, row);
    let submenu = node(&fixture, "Label Color");
    fixture.click(&submenu).idle(3);
    assert!(fixture.by_label("No Color").is_some(), "the submenu names the no-colour entry No Color");
    let fills = fills(&mut fixture);
    let blue = node(&fixture, "Blue").rect;
    let in_blue = |(rect, fill): &&(Rect, Color32)| *fill == swatch(LabelColor::Blue) && blue.expand(1.0).contains_rect(*rect);
    assert!(fills.circles.iter().any(|fill| in_blue(&fill)), "Blue shows its circle");
    assert!(!fills.rects.iter().any(|fill| in_blue(&fill)), "Blue's mark is round, not a square");
}

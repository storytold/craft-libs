//! The focus ring's thickness is a theme role (`stroke.focus`), thicker than the standard line, as production's.

use craft_behavior::{ColumnKey, ColumnWidth, keyed};
use craft_ui::buttons::Button;
use craft_ui::contract::{CollectionEvent, ColumnSpec, Show as _, ShowCollection as _};
use craft_ui::list::{List, ListRow};
use craft_ui::table::Table;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Shape};

#[trial]
fn collection_focus_is_above_its_background() {
    use craft_ui::style::SurfaceKind;

    for populated in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let names = if populated { vec!["A file"] } else { vec![] };
            let source = keyed(&names, |name: &&str| *name);
            List::new("Files").surface(SurfaceKind::Background).show_items(ui, &source, &mut |name, _| ListRow::new(*name));
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let list = fixture.by_label("Files").expect("the list");
        assert_eq!(fixture.tree().focused_key(), list.node);
        let shapes = fixture.frame_shapes();
        let ring = shapes
            .iter()
            .position(|shape| matches!(shape, Shape::Rect(rect) if rect.stroke.width >= 2.0 && rect.rect.expand(1.0).contains_rect(list.rect)))
            .expect("the focus ring");
        let background = shapes
            .iter()
            .rposition(|shape| matches!(shape, Shape::Rect(rect) if rect.fill.a() == 255 && rect.rect.contains_rect(list.rect)))
            .expect("the opaque collection background");
        assert!(ring > background, "the ring must be painted after the background (populated: {populated})");
    }
}

#[trial]
fn event_list_style_default_keeps_the_empty_surface() {
    use craft_ui::list::EventListStyle;
    use craft_ui::style::ComponentStyle as _;

    let style = EventListStyle::default();
    assert!(style.surface().is_none());
    assert!(style.focus().is_none());
}

/// The widest rectangle stroke in the latest frame.
fn widest_stroke(fixture: &mut Fixture) -> f32 {
    fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if !rect.stroke.is_empty() => Some(rect.stroke.width),
            _ => None,
        })
        .fold(0.0, f32::max)
}

/// A button with keyboard focus is ringed with a line of at least two points; unfocused, nothing is that thick.
#[trial]
fn the_focus_ring_is_two_points_thick() {
    let mut fixture = Fixture::new(|ui| {
        let _ = Button::new("Go").show(ui);
    });
    fixture.settle();
    assert!(widest_stroke(&mut fixture) < 2.0, "an unfocused button has no thick line");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.focused().is_some(), "Tab focused the button");
    let width = widest_stroke(&mut fixture);
    assert!((width - 2.0).abs() < 0.01, "the ring is the theme's focus stroke of two points: {width}");
}

/// A disclosure with keyboard focus is ringed as a button is: a focus stroke around its own rect.
#[trial]
fn a_focused_disclosure_shows_the_focus_ring_around_it() {
    use craft_ui::contract::{Bind, Props as _, Role};
    use craft_ui::controls::disclosure::Disclosure;
    let mut fixture = Fixture::new(|ui| {
        let _ = Disclosure::new(Bind::given(false)).label("Details").show(ui);
    });
    fixture.settle();
    assert!(widest_stroke(&mut fixture) < 2.0, "an unfocused disclosure has no thick line");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.focused().is_some(), "Tab focused the disclosure");
    let target = fixture.by_role(Role::BUTTON).into_iter().next().expect("the disclosure shows");
    let ring = fixture.frame_shapes().iter().find_map(|shape| match shape {
        Shape::Rect(rect) if rect.stroke.width >= 2.0 => Some(rect.rect),
        _ => None,
    });
    let ring = ring.expect("the focused disclosure paints a focus ring");
    assert!(ring.expand(1.0).contains_rect(target.rect), "the ring {ring:?} goes around the disclosure {:?}", target.rect);
}

/// Keyboard focus on a list or table rings the whole collection, its column header included, before and after the
/// arrows move the lead; the lead row shows its fill and no ring of its own.
#[trial]
fn keyboard_focus_rings_the_whole_list_or_table() {
    for table in [false, true] {
        let names = ["First file", "Second file"];
        let mut fixture = Fixture::new(move |ui| {
            let source = keyed(&names, |name: &&str| *name);
            if table {
                Table::new("Files", vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::fill(1.0))]).show_items(
                    ui,
                    &source,
                    &mut |name, icx| ListRow::new(*name).cells(icx.cells()),
                );
            } else {
                List::new("Files").show_items(ui, &source, &mut |name, _| ListRow::new(*name));
            }
        });
        fixture.settle();
        let collection = fixture.by_label("Files").expect("the collection");
        let first = fixture.by_label(names[0]).expect("the first row");
        let next = fixture.by_label(names[1]).expect("the second row");

        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(fixture.tree().focused_key(), collection.node, "Tab reaches the collection (table: {table})");
        assert!(whole_is_ringed(&mut fixture, collection.rect), "Tab rings the whole collection (table: {table})");
        if table {
            let header = fixture.by_label("Name").expect("the column header");
            assert!(rings(&mut fixture).iter().any(|ring| ring.contains_rect(header.rect)), "the table ring takes in the column header");
        }

        for (row, name) in [(first, names[0]), (next, names[1])] {
            fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
            assert_eq!(fixture.tree().focused_key(), row.node, "Down moves the lead to {name} (table: {table})");
            assert!(whole_is_ringed(&mut fixture, collection.rect), "the whole collection stays ringed with a lead (table: {table})");
            assert!(has_fill(&mut fixture, row.rect), "the lead row {name} shows its fill (table: {table})");
            let alone = rings(&mut fixture).into_iter().any(|ring| ring.contains(row.center()) && ring.height() < collection.rect.height() / 2.0);
            assert!(!alone, "no ring goes around the lead row {name} alone (table: {table})");
        }
    }
}

/// With a lead row, the keyboard focus stroke on the collection must still stand out from its surface.
#[trial]
fn the_focus_ring_contrasts_with_the_collection_surface_with_a_lead() {
    use craft_theme::{Contrast, Mode, Rgba, ThemeId, contrast_ratio, non_text_contrast_min, over};
    use craft_ui::style::SurfaceKind;

    for (theme, mode, select) in [("craft.classic", Mode::Light, true), ("craft.adwaita", Mode::Dark, false)] {
        let mut fixture = Fixture::new(move |ui| {
            let names = ["First file", "Second file"];
            let source = keyed(&names, |name: &&str| *name);
            List::new("Files").surface(SurfaceKind::Background).arrows_select(select).show_items(ui, &source, &mut |name, _| ListRow::new(*name));
        });
        fixture.theme_id(ThemeId::parse(theme).unwrap()).theme(mode, Contrast::Standard).settle();
        let list = fixture.by_label("Files").expect("the list");
        let row = fixture.by_label("First file").expect("the first row");
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(fixture.tree().focused_key(), row.node, "{theme}: Down reaches the first row");

        // Two rows distinguish the outer stroke and its background from the lead row's fill.
        let shapes = fixture.frame_shapes();
        let mut whole = shapes.iter().rev().filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.rect.expand(1.0).contains_rect(list.rect) => Some(rect),
            _ => None,
        });
        let stroke = whole.find(|rect| rect.stroke.width >= 2.0).expect("the collection focus ring").stroke.color;
        let surface = whole.find(|rect| rect.fill.a() == 255).expect("the opaque surface behind the ring").fill;
        let surface = Rgba::from(surface);
        let ratio = contrast_ratio(over(Rgba::from(stroke), surface), surface);
        assert!(ratio >= non_text_contrast_min(Contrast::Standard), "{theme}: the collection focus ring contrast is {ratio:.2}:1");
    }
}

/// The rects of the focus rings in the latest frame: rectangle strokes at least two points wide.
fn rings(fixture: &mut Fixture) -> Vec<egui::Rect> {
    fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width >= 2.0 => Some(rect.rect),
            _ => None,
        })
        .collect()
}

/// Whether a focus ring goes around all of `whole`.
fn whole_is_ringed(fixture: &mut Fixture, whole: egui::Rect) -> bool {
    rings(fixture).iter().any(|ring| ring.expand(1.0).contains_rect(whole))
}

/// Whether a filled rectangle covers the middle of `row`.
fn has_fill(fixture: &mut Fixture, row: egui::Rect) -> bool {
    fixture.frame_shapes().iter().any(|shape| match shape {
        Shape::Rect(rect) => rect.fill.a() > 0 && rect.rect.contains(row.center()) && rect.rect.height() <= row.height() + 1.0,
        _ => false,
    })
}

#[trial]
fn delete_after_a_click_in_blank_list_space_does_not_choose_a_row() {
    use std::{cell::Cell, rc::Rc};

    for tab_first in [false, true] {
        let deleted = Rc::new(Cell::new(false));
        let seen = deleted.clone();
        let mut fixture = Fixture::new(move |ui| {
            let source = keyed(&[0], |key: &usize| *key);
            let out = List::new("Files").deletable(true).show_items(ui, &source, &mut |_, _| ListRow::new("A file"));
            if out.events.iter().any(|event| matches!(event, CollectionEvent::Delete(_))) {
                seen.set(true);
            }
        });
        fixture.room(egui::vec2(300.0, 180.0)).settle();
        let list = fixture.by_label("Files").expect("list");
        let row = fixture.by_label("A file").expect("row");
        if tab_first {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
            assert_eq!(fixture.tree().focused_key(), list.node);
        }
        let point = egui::pos2(row.rect.center().x, (row.rect.bottom() + list.rect.bottom()) / 2.0);
        assert!(list.rect.contains(point) && !row.rect.contains(point), "the click is below the row");
        fixture.click_at(point).settle();
        assert_eq!(fixture.tree().focused_key(), list.node, "the collection is focused without a row");
        fixture.key(Key::Delete, Modifiers::NONE).settle();
        assert!(!deleted.get(), "Delete must leave the row alone");
    }
}

#[trial]
fn a_focused_list_shows_a_ring_when_rows_arrive() {
    use std::{cell::Cell, rc::Rc};

    let loaded = Rc::new(Cell::new(false));
    let state = loaded.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: &[usize] = if state.get() { &[0] } else { &[] };
        let source = keyed(keys, |key: &usize| *key);
        List::new("Files").rows_stamp(keys.len() as u64).show_items(ui, &source, &mut |_, _| ListRow::new("A file"));
    });
    fixture.room(egui::vec2(300.0, 180.0)).settle();
    let list = fixture.by_label("Files").expect("list");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), list.node, "the empty list holds focus");
    loaded.set(true);
    fixture.settle();
    assert!(fixture.by_label("A file").is_some());
    assert_eq!(fixture.tree().focused_key(), list.node);
    assert!(whole_is_ringed(&mut fixture, list.rect), "the list stays ringed once its rows arrive");
}

/// A focused list whose lead scrolled out of view stays ringed around the whole list.
#[trial]
fn a_list_whose_lead_scrolled_away_stays_ringed() {
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..48).collect();
        let source = keyed(&keys, |key: &usize| *key);
        List::new("Files").show_items(ui, &source, &mut |key, _| ListRow::new(format!("File {key}")));
    });
    fixture.room(egui::vec2(300.0, 180.0)).settle();
    let list = fixture.by_label("Files").expect("list");
    let first = fixture.by_label("File 0").expect("first row");
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), first.node);
    fixture.frame(vec![craft_ui::testing::pointer::moved(list.center())]);
    fixture.frame(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -360.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }]);
    fixture.settle();
    let gone = fixture.by_label("File 0").is_none_or(|row| !list.rect.contains(row.center()));
    assert!(gone, "the lead scrolled out of view");
    assert!(whole_is_ringed(&mut fixture, list.rect), "the whole list stays ringed");
}

static PROFILE: craft_ui::runtime::motion::ControlMotion = {
    use craft_ui::runtime::motion::{ControlMotion, Transition};
    ControlMotion::new(Transition::new(200, [20, 0, 80, 100]), Transition::new(800, [20, 0, 80, 100])).with_expand(Transition::new(0, [0; 4]))
};

fn profiled_frames() -> craft_ui::testing::Frames {
    let mut frames = craft_ui::testing::Frames::new();
    let mut root = craft_ui::runtime::env::RootEnv::default().motion(craft_behavior::MotionMode::Full);
    root.control_motion = Some(&PROFILE);
    frames.root(root);
    frames.still_clock();
    frames
}

#[trial]
fn the_disclosure_triangle_follows_the_profile_expand_and_exit_curves() {
    use craft_ui::contract::{Bind, Props as _};
    use craft_ui::controls::disclosure::Disclosure;
    let mut frames = profiled_frames();
    let mut triangle = |open, elapsed| {
        frames.advance(elapsed);
        frames
            .frame_shapes(|ui| {
                let _ = Disclosure::new(Bind::given(open)).label("Details").show(ui);
            })
            .into_iter()
            .find_map(|shape| match shape {
                Shape::Mesh(mesh) => Some(mesh.calc_bounds().size()),
                _ => None,
            })
            .expect("the disclosure triangle")
    };
    let closed = triangle(false, 0.0);
    let opened = triangle(true, 0.0);
    assert_ne!(closed, opened, "the profile expands immediately");
    assert_eq!(opened, triangle(false, 0.0));
    let closing = triangle(false, 0.4);
    assert_ne!(closing, closed);
    assert_ne!(closing, opened);
    assert_eq!(triangle(false, 0.5), closed);
}

#[trial]
fn keyboard_focus_precedes_the_painted_ring() {
    let mut frames = profiled_frames();
    let show = |ui: &mut egui::Ui| {
        let _ = Button::new("Go").show(ui);
    };
    frames.idle(2, show);
    frames.frame(vec![craft_ui::testing::input::key_press(Key::Tab, Modifiers::NONE)], show);
    let mut opacity = |elapsed| {
        frames.advance(elapsed);
        frames
            .frame_shapes(show)
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) if rect.stroke.width >= 2.0 => Some(rect.stroke.color.a()),
                _ => None,
            })
            .max()
            .unwrap_or_default()
    };
    let initial = opacity(0.0);
    let midway = opacity(0.1);
    let settled = opacity(0.2);
    assert!(initial < midway && midway < settled, "ring alpha {initial}, {midway}, {settled}");
}

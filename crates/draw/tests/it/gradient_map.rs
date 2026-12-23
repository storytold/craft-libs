//! Gradient Map readout and stop editing.

use std::cell::RefCell;
use std::rc::Rc;

use craft_color_ui::ui::gradient::{ColorStop, GradientStops};
use craft_draw::ui::gradient::{GradientGroup, GradientItem, GradientMap, GradientMapEditor, GradientMethod};
use craft_theme::Srgba;
use craft_ui::testing::{Fixture, trial};

#[trial]
fn gradient_map_names_the_current_preset_and_shows_how_to_add_a_stop() {
    let black = Srgba::rgb(0.0, 0.0, 0.0);
    let white = Srgba::rgb(1.0, 1.0, 1.0);
    let blue = Srgba::rgb(0.0, 0.0, 1.0);
    let stops = |first| GradientStops::new(vec![ColorStop::new(0.0, first), ColorStop::new(1.0, white)]);
    let presets =
        [GradientGroup::new("Basics", vec![GradientItem::new("Blue to White Alias", stops(blue)), GradientItem::new("Blue to White", stops(blue))])];
    let value = Rc::new(RefCell::new(GradientMap::new(stops(black), false, true)));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let out = GradientMapEditor::new("Gradient Map", &held.borrow()).presets(&presets).show(ui);
        if let Some(event) = out.event {
            event.apply(&mut held.borrow_mut());
        }
    });
    fixture.room(egui::vec2(380.0, 330.0)).settle();

    let visible = |fixture: &Fixture, text: &str| {
        assert!(
            fixture.texts().iter().any(|run| run.text == text && !run.elided && run.clip.contains_rect(run.rect)),
            "{text:?} is fully visible; painted {:?}",
            fixture.texts().iter().map(|run| run.text.as_str()).collect::<Vec<_>>()
        );
    };
    visible(&fixture, "Preset");
    visible(&fixture, "Custom");

    let picker = fixture.by_label("Preset").expect("a named preset picker");
    fixture.click(&picker).settle();
    let blue_to_white = fixture.by_label("Blue to White").expect("the library preset");
    // Only the open preset popup can paint this blue-to-white ramp while the active map is still black-to-white.
    assert!(
        fixture.frame_shapes().iter().any(|shape| {
            let egui::Shape::Mesh(mesh) = shape else { return false };
            [egui::Color32::BLUE, egui::Color32::WHITE].iter().all(|&color| mesh.vertices.iter().any(|vertex| vertex.color == color))
        }),
        "the open picker paints the preset's ramp before it is selected"
    );
    fixture.click(&blue_to_white).settle();
    visible(&fixture, "Blue to White");
    assert_eq!(value.borrow().stops, stops(blue));

    visible(&fixture, "Click below the ramp to add a stop.");
    let first = fixture.by_label("Color stop 1 of 2").expect("first stop");
    let last = fixture.by_label("Color stop 2 of 2").expect("last stop");
    fixture.click_at(first.center().lerp(last.center(), 0.5)).settle();
    let active = value.borrow();
    assert_eq!(active.stops.color.len(), 3);
    assert!((active.stops.color[1].location - 0.5).abs() < 0.01);
    assert!(active.dither);
    visible(&fixture, "Custom");
}

#[trial]
fn gradient_map_method_lists_the_five_methods_and_never_picks_a_disabled_one() {
    let black = Srgba::rgb(0.0, 0.0, 0.0);
    let white = Srgba::rgb(1.0, 1.0, 1.0);
    let stops = GradientStops::new(vec![ColorStop::new(0.0, black), ColorStop::new(1.0, white)]);
    let value = Rc::new(RefCell::new(GradientMap::new(stops, false, false)));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let out = GradientMapEditor::new("Gradient Map", &held.borrow()).disabled_methods(&[GradientMethod::Stripes]).show(ui);
        if let Some(event) = out.event {
            event.apply(&mut held.borrow_mut());
        }
    });
    fixture.room(egui::vec2(380.0, 420.0)).settle();
    let shows = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text && !run.elided);
    assert!(shows(&fixture, "Smooth"), "a new map shows Smooth; painted {:?}", fixture.texts().iter().map(|r| r.text.as_str()).collect::<Vec<_>>());

    let method = fixture.by_label("Method").expect("a Method list");
    fixture.click(&method).settle();
    let rows: Vec<_> = ["Perceptual", "Linear", "Classic", "Smooth", "Stripes"]
        .iter()
        .map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("the list offers {name}")))
        .collect();
    assert!(rows.windows(2).all(|pair| pair[0].center().y < pair[1].center().y), "the methods are listed in order");
    assert!(fixture.tree().is_disabled_key(rows[4].node), "Stripes is listed but disabled");
    let linear = rows[1];
    fixture.click(&linear).settle();
    assert_eq!(value.borrow().method, GradientMethod::Linear);

    let method = fixture.by_label("Method").expect("a Method list");
    fixture.click(&method).settle();
    let stripes = fixture.by_label("Stripes").expect("the list offers Stripes");
    fixture.click(&stripes).settle();
    assert_eq!(value.borrow().method, GradientMethod::Linear, "a click on the disabled Stripes keeps the method");
}

#[trial]
fn gradient_map_method_keyboard_moves_are_not_edits_until_a_pick() {
    use egui::{Key, Modifiers};
    let black = Srgba::rgb(0.0, 0.0, 0.0);
    let white = Srgba::rgb(1.0, 1.0, 1.0);
    let stops = GradientStops::new(vec![ColorStop::new(0.0, black), ColorStop::new(1.0, white)]);
    let value = Rc::new(RefCell::new(GradientMap::new(stops, false, false)));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (held, log) = (Rc::clone(&value), Rc::clone(&edits));
    let mut fixture = Fixture::new(move |ui| {
        let out = GradientMapEditor::new("Gradient Map", &held.borrow()).show(ui);
        if let Some(event) = out.event {
            event.apply(&mut held.borrow_mut());
            log.borrow_mut().push(held.borrow().method);
        }
    });
    fixture.room(egui::vec2(380.0, 420.0)).settle();

    let method = fixture.by_label("Method").expect("a Method list");
    fixture.click(&method).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*edits.borrow(), Vec::<GradientMethod>::new(), "moving through the list and escaping is no edit");
    assert_eq!(value.borrow().method, GradientMethod::Smooth);

    let method = fixture.by_label("Method").expect("a Method list");
    fixture.click(&method).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*edits.borrow(), vec![GradientMethod::Linear], "Enter picks once");
    assert_eq!(value.borrow().method, GradientMethod::Linear);
}

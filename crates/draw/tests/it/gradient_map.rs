//! Gradient Map readout and stop editing.

use std::cell::RefCell;
use std::rc::Rc;

use craft_color_ui::ui::gradient::{ColorStop, GradientStops};
use craft_draw::ui::gradient::{GradientGroup, GradientItem, GradientMap, GradientMapEditor};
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

struct DialogHost {
    value: GradientMap,
    edit_requests: usize,
    edits: Vec<GradientMap>,
}
fn dialog_editor() -> (Fixture, Rc<RefCell<DialogHost>>) {
    let stops = |color| GradientStops::new(vec![ColorStop::new(0.0, color), ColorStop::new(1.0, Srgba::WHITE)]);
    let presets = [GradientGroup::new(
        "Basics",
        vec![
            GradientItem::new("Blue to White Alias", stops(Srgba::rgb(0.0, 0.0, 1.0))),
            GradientItem::new("Blue to White", stops(Srgba::rgb(0.0, 0.0, 1.0))),
        ],
    )];
    let host = Rc::new(RefCell::new(DialogHost {
        value: GradientMap::new(stops(Srgba::rgb(1.0, 0.0, 0.0)), false, true),
        edit_requests: 0,
        edits: Vec::new(),
    }));
    let held = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        let out = GradientMapEditor::new("Gradient Map", &host.value).presets(&presets).dialog(true).show(ui);
        if out.edit_requested {
            host.edit_requests += 1;
        }
        if let Some(event) = out.event {
            event.apply(&mut host.value);
            let value = host.value.clone();
            host.edits.push(value);
        }
    });
    fixture.room(egui::vec2(500.0, 400.0)).settle();
    (fixture, host)
}

#[trial]
fn dialog_preview_center_and_keyboard_activate_editor_without_exposing_stops() {
    use egui::{Key, Modifiers};
    let (mut fixture, host) = dialog_editor();
    assert!(fixture.by_label("Color stop 1 of 2").is_none());
    assert!(fixture.by_label("Location").is_none());
    let strip = fixture.by_label("Gradient stops").unwrap();
    let arrow = fixture.by_label("Preset").unwrap();
    assert!(strip.rect.width() > arrow.rect.width(), "preview {:?}, picker {:?}", strip.rect, arrow.rect);
    assert!(strip.rect.right() <= arrow.rect.left());
    fixture.click(&strip).settle();
    assert_eq!(host.borrow().edit_requests, 1);
    assert!(craft_ui::runtime::overlay::open_popups(fixture.ctx()).is_empty());

    fixture.room(egui::vec2(640.0, 400.0)).settle();
    let wider = fixture.by_label("Gradient stops").unwrap();
    let picker = fixture.by_label("Preset").unwrap();
    assert!(wider.rect.width() > strip.rect.width(), "the preview takes the additional room");
    assert!((picker.rect.width() - arrow.rect.width()).abs() <= 1.0, "the arrow stays content-sized");
    assert!(wider.rect.right() <= picker.rect.left());

    // Like the existing buttons, a pointer activation need not take keyboard focus.
    // Test keyboard access independently and prove which control owns Enter.
    let (mut keyboard, keyboard_host) = dialog_editor();
    keyboard.key(Key::Tab, Modifiers::NONE).settle();
    let focused = keyboard.focused_stop().map(|(id, _)| id).expect("Tab reaches a focus stop");
    assert_eq!(keyboard.tree().name(focused), Some("Gradient stops"));
    keyboard.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(keyboard_host.borrow().edit_requests, 1, "the focused strip is a keyboard-operable editor button");
}

#[trial]
fn dialog_arrow_picks_live_stays_open_and_enter_or_escape_only_closes_the_picker() {
    use egui::{Key, Modifiers};
    let (mut fixture, host) = dialog_editor();
    let arrow = fixture.by_label("Preset").unwrap();
    fixture.click(&arrow).settle();
    let preset = fixture.by_label("Blue to White").unwrap();
    fixture.click(&preset).settle();
    assert_eq!(host.borrow().value.stops.color[0].color, Srgba::rgb(0.0, 0.0, 1.0));
    assert!(!craft_ui::runtime::overlay::open_popups(fixture.ctx()).is_empty());
    let kept = host.borrow().value.clone();
    let edits_before_enter = host.borrow().edits.len();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(craft_ui::runtime::overlay::open_popups(fixture.ctx()).is_empty());
    assert_eq!(host.borrow().edits.len(), edits_before_enter, "Enter closes the picker without emitting an edit");
    assert_eq!(host.borrow().value, kept);
    fixture.click(&arrow).settle();
    assert!(!craft_ui::runtime::overlay::open_popups(fixture.ctx()).is_empty());
    let edits_before_escape = host.borrow().edits.len();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(craft_ui::runtime::overlay::open_popups(fixture.ctx()).is_empty());
    assert_eq!(host.borrow().edits.len(), edits_before_escape, "Escape closes the picker without emitting an edit");
    assert_eq!(host.borrow().value, kept);
    assert_eq!(host.borrow().edit_requests, 0, "the arrow never opens the editor");
}

fn strip_end_inks(fixture: &mut Fixture) -> (egui::Color32, egui::Color32) {
    let strip = fixture.by_label("Gradient stops").unwrap();
    fixture
        .frame_shapes()
        .iter()
        .find_map(|shape| {
            let egui::Shape::Mesh(mesh) = shape else { return None };
            if !strip.rect.contains_rect(mesh.calc_bounds())
                || !mesh.vertices.iter().any(|v| v.color == egui::Color32::RED)
                || !mesh.vertices.iter().any(|v| v.color == egui::Color32::WHITE)
            {
                return None;
            }
            Some((
                mesh.vertices.iter().min_by(|a, b| a.pos.x.total_cmp(&b.pos.x)).unwrap().color,
                mesh.vertices.iter().max_by(|a, b| a.pos.x.total_cmp(&b.pos.x)).unwrap().color,
            ))
        })
        .expect("the preview paints the sampled ramp")
}

#[trial]
fn dialog_reverse_changes_only_strip_direction_and_keeps_original_stop_order() {
    let (mut fixture, host) = dialog_editor();
    let stops = host.borrow().value.stops.clone();
    let before = strip_end_inks(&mut fixture);
    let reverse = fixture.by_label("Reverse").unwrap();
    fixture.click(&reverse).settle();
    let after = strip_end_inks(&mut fixture);
    assert_ne!(before, after);
    assert_eq!(before, (after.1, after.0));
    assert_eq!(host.borrow().value.stops, stops);
    assert!(host.borrow().value.dither);
}

#[trial]
fn dialog_arrow_only_face_keeps_custom_and_explicit_preset_accessible_values() {
    use egui::{Key, Modifiers};
    let (mut fixture, host) = dialog_editor();
    let arrow = fixture.by_label("Preset").unwrap();
    assert_eq!(fixture.tree().value_of(arrow.node), Some("Custom"));
    assert!(!fixture.texts().iter().any(|run| run.text == "Custom"), "the closed face remains arrow-only");
    fixture.click(&arrow).settle();
    let preset = fixture.by_label("Blue to White").unwrap();
    fixture.click(&preset).settle();
    // An explicit choice of the second of two equal ramps must keep that preset identity.
    assert_eq!(fixture.tree().value_of(arrow.node), Some("Blue to White"));
    assert_eq!(fixture.tree().selected_of(preset.node), Some(true));
    let alias = fixture.by_label("Blue to White Alias").unwrap();
    assert_eq!(fixture.tree().selected_of(alias.node), Some(false));
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().value_of(arrow.node), Some("Blue to White"));
    assert!(!fixture.texts().iter().any(|run| run.text == "Blue to White"), "the selected name is semantic, not painted");
    assert_eq!(host.borrow().edits.len(), 1);
}

#[trial]
fn dialog_same_pass_preset_and_option_clicks_emit_one_combined_edit() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};
    for options in [vec!["Reverse"], vec!["Dither"], vec!["Reverse", "Dither"]] {
        let (mut fixture, host) = dialog_editor();
        let arrow = fixture.by_label("Preset").unwrap();
        fixture.click(&arrow).settle();
        let preset = fixture.by_label("Blue to White").unwrap();
        let mut events = vec![access_request_on(AccessActionKind::Click, &preset)];
        for option in &options {
            let target = fixture.by_label(option).unwrap();
            events.push(access_request_on(AccessActionKind::Click, &target));
        }
        fixture.frame(events).settle();
        let held = host.borrow();
        assert_eq!(held.edits.len(), 1, "{options:?}: the host receives exactly one combined edit");
        assert_eq!(held.value.stops.color[0].color, Srgba::rgb(0.0, 0.0, 1.0), "the actual preset stops survive the option click");
        assert_eq!(held.value.reverse, options.contains(&"Reverse"));
        assert_eq!(held.value.dither, !options.contains(&"Dither"));
        assert_eq!(held.edit_requests, 0);
        assert_eq!(fixture.tree().value_of(arrow.node), Some("Blue to White"), "the explicitly selected preset identity survives");
        assert_eq!(fixture.tree().selected_of(preset.node), Some(true));
    }
}

#[trial]
fn dialog_same_pass_options_only_edit_preserves_stops() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};
    let (mut fixture, host) = dialog_editor();
    let stops = host.borrow().value.stops.clone();
    let reverse = fixture.by_label("Reverse").unwrap();
    let dither = fixture.by_label("Dither").unwrap();
    fixture.frame(vec![access_request_on(AccessActionKind::Click, &reverse), access_request_on(AccessActionKind::Click, &dither)]).settle();
    let held = host.borrow();
    assert_eq!(held.edits.len(), 1);
    assert_eq!(held.value.stops, stops);
    assert!(held.value.reverse);
    assert!(!held.value.dither);
}

#[trial]
fn dialog_access_keys_follow_translated_captions_without_extending_inline_words() {
    use craft_draw::ui::gradient::map::GradientMapWords;
    use craft_ui::runtime::env::{Words, WordsOverride, with_env};
    use std::sync::Arc;

    let words = Arc::new(Words::new(|word| match word.id {
        "gradientMap.mapping" => Some("Mapa".into()),
        "gradientMap.options" => Some("Ajustes".into()),
        "gradientMap.dither" => Some("Suavizar".into()),
        "gradientMap.reverse" => Some("Sentido".into()),
        _ => None,
    }));
    // An existing caller can still destructure every field of the inline word set.
    let GradientMapWords { gradient_map, stops: _, preset: _, custom: _, add_stop_hint: _, import_presets: _, reverse: _, dither: _, __words: _ } =
        GradientMapWords::default();
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |env| env.words = Some(WordsOverride::Replace(Arc::clone(&words))),
            |ui| {
                GradientMapEditor::new(gradient_map.clone(), &GradientMap::default()).dialog(true).show(ui);
            },
        );
    });
    fixture.room(egui::vec2(500.0, 400.0)).settle();
    for caption in ["Mapa", "Ajustes"] {
        assert!(fixture.texts().iter().any(|run| run.text == caption));
    }
    for (caption, expected) in [("Suavizar", 's'), ("Sentido", 'e')] {
        let checkbox = fixture.by_label(caption).unwrap();
        assert_eq!(fixture.tree().access_key_of(checkbox.node).map(|key| key.to_ascii_lowercase()), Some(expected));
    }
}

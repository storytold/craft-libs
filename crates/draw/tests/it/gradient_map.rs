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

/// Original synthetic gradients exercise library identity and native menu gestures; no external fixture or pixel oracle.
#[derive(Debug)]
struct MenuHost {
    value: GradientMap,
    presets: Vec<GradientGroup>,
    actions: Vec<craft_draw::ui::gradient::map::GradientMapPresetAction>,
    imports: usize,
    edits: usize,
}

fn menu_rig(opt_in: bool, matched: bool) -> (Fixture, Rc<RefCell<MenuHost>>) {
    let white = Srgba::rgb(1.0, 1.0, 1.0);
    let blue = Srgba::rgb(0.0, 0.0, 1.0);
    let stops = |color| GradientStops::new(vec![ColorStop::new(0.0, color), ColorStop::new(1.0, white)]);
    let presets = [GradientGroup::new("Library", vec![GradientItem::new("Blue", stops(blue)), GradientItem::new("Blue alias", stops(blue))])];
    let host = Rc::new(RefCell::new(MenuHost {
        value: GradientMap::new(stops(if matched { blue } else { Srgba::rgb(0.0, 0.0, 0.0) }), true, false),
        presets: presets.into(),
        actions: Vec::new(),
        imports: 0,
        edits: 0,
    }));
    let held = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        let out = GradientMapEditor::new("Gradient Map", &host.value).presets(&host.presets).preset_menu(opt_in).show(ui);
        if let Some(event) = out.event {
            host.edits += 1;
            event.apply(&mut host.value);
        }
        host.imports += usize::from(out.import);
        if let Some(action) = out.preset_action {
            host.actions.push(action);
        }
    });
    fixture.room(egui::vec2(580.0, 650.0)).settle();
    (fixture, host)
}

fn open_presets(fixture: &mut Fixture) {
    let field = fixture.by_label("Preset").expect("the closed picker field");
    fixture.click(&field).settle();
}

fn open_preset_menu(fixture: &mut Fixture) {
    let gear = fixture.by_label("Gradient preset options").expect("the actual toolbar gear");
    fixture.click(&gear).settle();
}

fn menu_row(fixture: &Fixture, label: &str) -> craft_ui::testing::Target {
    fixture
        .by_role(craft_ui::contract::Role::MENU_ITEM)
        .into_iter()
        .find(|row| fixture.tree().name_of(row.node) == Some(label))
        .expect("the actual command menu row, not the New toolbar button")
}

#[trial]
fn gradient_map_menu_reports_library_actions_for_the_selected_alias_without_editing_the_map() {
    use craft_draw::ui::gradient::{GradientRef, map::GradientMapPresetAction as Action};
    for label in [
        "New Gradient Preset…",
        "Rename Gradient…",
        "Delete Gradient…",
        "Append Default Gradients…",
        "Import Gradients…",
        "Export Selected Gradients…",
    ] {
        let (mut fixture, host) = menu_rig(true, true);
        open_presets(&mut fixture);
        let alias = fixture.by_label("Blue alias").expect("the second preset has the same colours");
        fixture.click(&alias).settle();
        let before = host.borrow().value.clone();
        let edits = host.borrow().edits;
        open_presets(&mut fixture);
        open_preset_menu(&mut fixture);
        let row = menu_row(&fixture, label);
        fixture.click(&row).settle();
        let host = host.borrow();
        assert_eq!(host.value, before, "a library request changes neither stops nor Reverse/Dither");
        assert_eq!(host.edits, edits, "a library request produces no image edit");
        match label {
            "New Gradient Preset…" => assert_eq!(host.actions, [Action::New]),
            "Rename Gradient…" => assert!(matches!(host.actions.as_slice(), [Action::Rename(GradientRef::Item { group: 0, item: 1, .. })])),
            "Delete Gradient…" => assert!(matches!(host.actions.as_slice(), [Action::Delete(GradientRef::Item { group: 0, item: 1, .. })])),
            "Append Default Gradients…" => assert_eq!(host.actions, [Action::AppendDefaults]),
            "Export Selected Gradients…" => {
                assert!(matches!(host.actions.as_slice(), [Action::Export(GradientRef::Item { group: 0, item: 1, .. })]))
            }
            _ => assert!(host.actions.is_empty() && host.imports == 1, "Import retains the existing host request"),
        }
    }
}

#[trial]
fn gradient_map_menu_is_opt_in_and_custom_maps_cannot_rename_delete_or_export_a_preset() {
    use craft_draw::ui::gradient::map::GradientMapPresetAction;
    let (mut legacy, legacy_host) = menu_rig(false, false);
    open_presets(&mut legacy);
    assert!(legacy.by_label("Gradient preset options").is_none());
    legacy.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    let import = legacy.by_label("Import .GRD").expect("the default host retains its existing Import button");
    legacy.click(&import).settle();
    assert_eq!(legacy_host.borrow().imports, 1);
    assert!(legacy_host.borrow().actions.is_empty());

    let (mut fixture, host) = menu_rig(true, false);
    let before = host.borrow().value.clone();
    open_presets(&mut fixture);
    let add = fixture.by_label("New Gradient Preset…").expect("the New toolbar button");
    fixture.click(&add).settle();
    assert_eq!(host.borrow().actions, [GradientMapPresetAction::New]);
    open_preset_menu(&mut fixture);
    for label in ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"] {
        let row = menu_row(&fixture, label);
        assert!(fixture.tree().is_disabled_key(row.node), "a custom map names no library preset");
    }
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Rename Gradient…").is_none(), "Escape closes the gear menu");
    assert!(fixture.by_label("Gradient preset options").is_some(), "the underlying picker remains available");
    assert_eq!(host.borrow().value, before);
    assert_eq!(host.borrow().edits, 0);
}

#[trial]
fn gradient_map_picker_view_modes_change_the_display_and_keep_one_radio_without_an_edit() {
    use craft_behavior::Mixed;
    let (mut fixture, host) = menu_rig(true, false);
    let before = host.borrow().value.clone();
    open_presets(&mut fixture);
    let labels = ["Text Only", "Small Thumbnail", "Large Thumbnail", "Small List", "Large List"];
    let mut rectangles = Vec::new();
    for label in labels {
        open_preset_menu(&mut fixture);
        let row = fixture.by_label(label).expect("the native view radio row");
        fixture.click(&row).settle();
        for other in labels {
            let row = fixture.by_label(other).expect("the view menu remains open");
            assert_eq!(fixture.tree().toggled_of(row.node), Some(Mixed::Same(other == label)), "one view is checked");
        }
        fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
        let preset = fixture.by_label("Blue").expect("the actual library row or tile");
        rectangles.push(preset.rect);
    }
    assert!(rectangles[2].height() > rectangles[1].height(), "large grid thumbnails grow their cells");
    assert!(rectangles[4].height() > rectangles[3].height(), "large list thumbnails grow their rows");
    assert_eq!(host.borrow().value, before);
    assert_eq!(host.borrow().edits, 0);
    assert!(host.borrow().actions.is_empty() && host.borrow().imports == 0);
}

fn alias_rig(opt_in: bool) -> (Fixture, Rc<RefCell<MenuHost>>) {
    let (mut fixture, host) = menu_rig(opt_in, true);
    {
        let mut state = host.borrow_mut();
        let stops = state.value.stops.clone();
        state.presets = vec![GradientGroup::new("Aliases", ["A", "B", "C"].map(|name| GradientItem::new(name, stops.clone())).into())];
    }
    fixture.settle();
    (fixture, host)
}

fn assert_library_actions_disabled(fixture: &mut Fixture) {
    open_preset_menu(fixture);
    for label in ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"] {
        let row = menu_row(fixture, label);
        assert!(fixture.tree().is_disabled_key(row.node), "{label} requires an unambiguous explicit library pick");
    }
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
}

#[trial]
fn gradient_map_library_actions_follow_a_picked_alias_after_reorder_and_removal_before_it() {
    use craft_draw::ui::gradient::map::GradientMapPresetAction as Action;
    for label in ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"] {
        for reorder in [false, true] {
            let (mut fixture, host) = alias_rig(true);
            open_presets(&mut fixture);
            let picked = fixture.by_label("B").expect("the explicitly picked same-colour alias");
            fixture.click(&picked).settle();
            let before = host.borrow().value.clone();
            let edits = host.borrow().edits;
            open_presets(&mut fixture);
            if reorder {
                host.borrow_mut().presets[0].items.swap(1, 2);
            } else {
                host.borrow_mut().presets[0].items.remove(0);
            }
            fixture.settle();
            open_preset_menu(&mut fixture);
            let row = menu_row(&fixture, label);
            assert!(!fixture.tree().is_disabled_key(row.node));
            fixture.click(&row).settle();
            let state = host.borrow();
            let key = match state.actions.as_slice() {
                [Action::Rename(key) | Action::Delete(key) | Action::Export(key)] => *key,
                other => panic!("expected the requested library action, got {other:?}"),
            };
            let craft_draw::ui::gradient::GradientRef::Item { group, item, .. } = key else { panic!("a library item") };
            assert_eq!(state.presets[group].items[item].name, "B", "never redirect the action to the alias now at the old index");
            assert_eq!(state.value, before);
            assert_eq!(state.edits, edits);
        }
    }
}

#[trial]
fn gradient_map_library_actions_require_a_pick_and_reject_removed_or_ambiguous_aliases_until_reselected() {
    let (mut fixture, host) = alias_rig(true);
    open_presets(&mut fixture);
    assert_library_actions_disabled(&mut fixture);
    let picked = fixture.by_label("B").expect("the chosen alias");
    fixture.click(&picked).settle();
    open_presets(&mut fixture);
    let before = host.borrow().value.clone();
    let edits = host.borrow().edits;
    let removed = host.borrow_mut().presets[0].items.remove(1);
    fixture.settle();
    assert_library_actions_disabled(&mut fixture);
    // The explicit invalid selection persists across passes; colour fallback must not silently re-enable actions.
    fixture.settle();
    assert_library_actions_disabled(&mut fixture);
    host.borrow_mut().presets[0].items.insert(1, removed);
    fixture.settle();
    assert_library_actions_disabled(&mut fixture);
    assert_eq!(host.borrow().value, before);
    assert_eq!(host.borrow().edits, edits, "missing then reinserted library data does not edit the map or restore authority");
    let replacement = fixture.by_label("C").expect("a deliberate new pick");
    fixture.click(&replacement).settle();
    open_presets(&mut fixture);
    open_preset_menu(&mut fixture);
    let row = menu_row(&fixture, "Delete Gradient…");
    assert!(!fixture.tree().is_disabled_key(row.node));
    fixture.click(&row).settle();
    assert!(matches!(host.borrow().actions.as_slice(), [craft_draw::ui::gradient::map::GradientMapPresetAction::Delete(_)]));

    assert!(fixture.by_label("Gradient preset options").is_some(), "a library request closes its menu and keeps the underlying picker open");
    let before = host.borrow().value.clone();
    let edits = host.borrow().edits;
    let actions = host.borrow().actions.len();
    let duplicate = host.borrow().presets[0].items.iter().find(|item| item.name == "C").expect("the selected alias").clone();
    host.borrow_mut().presets[0].items.push(duplicate);
    fixture.settle();
    assert_library_actions_disabled(&mut fixture);
    host.borrow_mut().presets[0].items.pop();
    fixture.settle();
    assert_library_actions_disabled(&mut fixture);
    assert_eq!(host.borrow().value, before);
    assert_eq!(host.borrow().edits, edits);
    assert_eq!(host.borrow().actions.len(), actions, "duplicate removal cannot silently restore library authority");
    let replacement = fixture.by_label("C").expect("a fresh explicit pick after ambiguity is gone");
    fixture.click(&replacement).settle();
    open_presets(&mut fixture);
    open_preset_menu(&mut fixture);
    let row = menu_row(&fixture, "Rename Gradient…");
    assert!(!fixture.tree().is_disabled_key(row.node));
    fixture.click(&row).settle();
    let state = host.borrow();
    let Some(craft_draw::ui::gradient::map::GradientMapPresetAction::Rename(craft_draw::ui::gradient::GradientRef::Item { group, item, .. })) =
        state.actions.last()
    else {
        panic!("a fresh pick authorizes the requested Rename");
    };
    assert_eq!(state.presets[*group].items[*item].name, "C");
}

#[trial]
fn gradient_map_default_picker_keeps_its_display_fallback_after_the_picked_alias_is_removed() {
    let (mut fixture, host) = alias_rig(false);
    open_presets(&mut fixture);
    let alias = fixture.by_label("B").expect("the explicit same-colour alias");
    fixture.click(&alias).settle();
    let (before, edits) = (host.borrow().value.clone(), host.borrow().edits);
    host.borrow_mut().presets[0].items.remove(1);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "A" && !run.elided), "the legacy field still displays a colour-matching preset");
    assert!(!fixture.texts().iter().any(|run| run.text == "Custom"));
    assert_eq!(host.borrow().value, before);
    assert_eq!(host.borrow().edits, edits);
    assert!(host.borrow().actions.is_empty());
    open_presets(&mut fixture);
    assert!(fixture.by_label("Gradient preset options").is_none(), "the default editor still has no library menu");
}

#[trial]
fn gradient_map_original_word_struct_and_scoped_overrides_still_work_with_the_opt_in_menu() {
    use craft_draw::ui::gradient::map::{GradientMapPresetWords, GradientMapWords};
    use craft_ui::runtime::env::{WordSet as _, WordsOverride, with_env};
    // An external host's original exhaustive literal must compile without any of the opt-in menu's fields.
    let legacy = GradientMapWords {
        gradient_map: "Map adjustment".into(),
        stops: "Map ramp".into(),
        preset: "Library choice".into(),
        custom: "User ramp".into(),
        add_stop_hint: "Add a colour below the ramp.".into(),
        import_presets: "Read gradient library".into(),
        reverse: "Reverse map".into(),
        dither: "Dither map".into(),
        __words: 0,
    };
    let rows =
        legacy.rows().row(GradientMapPresetWords::word("gradientMap.presetOptions").expect("the existing keyed toolbar label"), "Library actions");
    let value = GradientMap::new(
        GradientStops::new(vec![ColorStop::new(0.0, Srgba::rgb(0.0, 0.0, 0.0)), ColorStop::new(1.0, Srgba::rgb(1.0, 1.0, 1.0))]),
        false,
        false,
    );
    let presets = [GradientGroup::new("Library", vec![GradientItem::new("Basic", value.stops.clone())])];
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |scope| scope.words = Some(WordsOverride::Overlay(rows.clone())),
            |ui| {
                let _ = GradientMapEditor::new("Gradient Map", &value).presets(&presets).preset_menu(true).show(ui);
            },
        );
    });
    fixture.room(egui::vec2(580.0, 650.0)).settle();
    assert!(fixture.by_label("Reverse map").is_some());
    assert!(fixture.by_label("Dither map").is_some());
    let picker = fixture.by_label("Library choice").expect("the original word set still labels the actual picker");
    fixture.click(&picker).settle();
    let gear = fixture.by_label("Library actions").expect("the new separate word set accepts the same keyed scope override");
    fixture.click(&gear).settle();
    let new = menu_row(&fixture, "New Gradient Preset…");
    assert!(!fixture.tree().is_disabled_key(new.node), "unoverridden new menu labels retain their English fallback");
}

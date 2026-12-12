//! The Gradient Overlay page's gradient row with `gradient_dialog`: a thumbnail that asks for the Gradient Editor, an
//! arrow that opens the presets in folders with a gear menu, and Reverse beside them.

use std::cell::RefCell;
use std::rc::Rc;

use craft_color_ui::gradient::{ColorStop, GradientStops};
use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, StyleValue};
use craft_imaging::ui::layer_style::{GradientAction, GradientKey, GradientPresetGroup, GradientRequest, LayerStyleDialog};
use craft_theme::Srgba;
use craft_ui::contract::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::pointer;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Pos2, Vec2, pos2};

/// The room the dialog is shown in.
const ROOM: Vec2 = Vec2::new(900.0, 1400.0);

fn ramp(from: &str, to: &str) -> GradientStops {
    let color = |hex: &str| Srgba::from_hex(hex).unwrap_or(Srgba::BLACK);
    GradientStops::new(vec![ColorStop::new(0.0, color(from)), ColorStop::new(1.0, color(to))])
}

fn sunset() -> GradientStops {
    ramp("#ff7a18", "#af002d")
}

fn groups() -> Vec<GradientPresetGroup> {
    vec![
        GradientPresetGroup::new("Basics", vec![("Sunset".to_owned(), sunset()), ("Black, White".to_owned(), ramp("#000000", "#ffffff"))]),
        GradientPresetGroup::new("Pastels", vec![("Mint".to_owned(), ramp("#c8f7dc", "#ffffff"))]),
    ]
}

/// A host that applies every edit and records what the dialog asked for.
struct Host {
    draft: LayerStyleDraft,
    channels: Vec<String>,
    edit_gradient: Vec<GradientRequest>,
    actions: Vec<GradientAction>,
}

/// A Gradient Overlay page whose gradient is `stops`, with or without the gradient dialog.
fn rig(stops: GradientStops, dialog: bool) -> (Fixture, Rc<RefCell<Host>>) {
    rig_with(stops, dialog, groups())
}

/// [`rig`] offering the presets of `groups`.
fn rig_with(stops: GradientStops, dialog: bool, groups: Vec<GradientPresetGroup>) -> (Fixture, Rc<RefCell<Host>>) {
    let mut params = EffectSpec::photoshop(EffectKind::GradientOverlay).defaults;
    params.set("stops", StyleValue::Gradient(stops));
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::GradientOverlay, on: true, params }];
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.open_on(EffectKind::GradientOverlay);
    let host =
        Rc::new(RefCell::new(Host { draft, channels: ["R", "G", "B"].map(String::from).to_vec(), edit_gradient: Vec::new(), actions: Vec::new() }));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = shown.borrow_mut();
        let host = &mut *guard;
        let out = LayerStyleDialog::new("Layer Style", &host.draft, &host.channels).gradient_groups(&groups).gradient_dialog(dialog).show(ui);
        out.apply_view(&mut host.draft);
        if let Some(style) = out.edit.value() {
            host.draft.style = style.clone();
        }
        host.edit_gradient.extend(out.edit_gradient);
        host.actions.extend(out.gradient_action);
    });
    fixture.room(ROOM).settle();
    (fixture, host)
}

fn stops_of(host: &Host) -> Option<GradientStops> {
    match host.draft.style.effect(EffectId(1))?.params.get("stops") {
        Some(StyleValue::Gradient(stops)) => Some(stops.clone()),
        _ => None,
    }
}

fn named(fixture: &Fixture, role: Role, label: &str) -> Option<Target> {
    fixture.by_role(role).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label))
}

fn gradient_field(fixture: &Fixture) -> Target {
    named(fixture, Role::COMBO_BOX, "Gradient").expect("the Gradient field")
}

fn open_presets(fixture: &mut Fixture) {
    let rect = gradient_field(fixture).rect;
    fixture.click_at(pos2(rect.right() - rect.height() / 2.0, rect.center().y));
    fixture.settle();
    assert!(fixture.by_label("Sunset").is_some(), "the arrow opens the presets");
}

#[trial]
fn the_row_is_a_thumbnail_with_the_arrow_and_reverse_beside_it() {
    let (fixture, _host) = rig(sunset(), true);
    let field = gradient_field(&fixture).rect;
    let reverse = named(&fixture, Role::CHECK_BOX, "Reverse").expect("Reverse").rect;
    assert!(reverse.left() >= field.right(), "Reverse follows the field: {reverse:?} after {field:?}");
    assert!(reverse.top() < field.bottom() && reverse.bottom() > field.top(), "on the field's line: {reverse:?} beside {field:?}");

    let (fixture, _host) = rig(sunset(), false);
    let reverse = named(&fixture, Role::CHECK_BOX, "Reverse").expect("Reverse").rect;
    let gradient = fixture.by_label("Gradient").expect("the stop bar").rect;
    assert!(reverse.top() >= gradient.bottom(), "without the dialog Reverse keeps its own row under the gradient");
}

#[trial]
fn reverse_beside_the_field_writes_its_own_key() {
    let (mut fixture, host) = rig(sunset(), true);
    let reverse = named(&fixture, Role::CHECK_BOX, "Reverse").expect("Reverse");
    fixture.click(&reverse);
    fixture.settle();
    let host = host.borrow();
    let params = &host.draft.style.effect(EffectId(1)).expect("the overlay").params;
    assert_eq!(params.bool("reverse"), Some(true));
    assert_eq!(stops_of(&host), Some(sunset()), "the gradient stays");
}

#[trial]
fn a_click_on_the_thumbnail_asks_for_the_editor_and_its_answer_sets_the_gradient() {
    let (mut fixture, host) = rig(sunset(), true);
    let rect = gradient_field(&fixture).rect;
    fixture.click_at(pos2(rect.left() + rect.height() / 2.0, rect.center().y));
    fixture.settle();
    assert!(fixture.by_label("Mint").is_none(), "the thumbnail opens no presets");
    let asked = host.borrow().edit_gradient.clone();
    let [request] = asked.as_slice() else { panic!("one editor request: {asked:?}") };
    assert_eq!(request.stops, sunset(), "the editor starts from the overlay's gradient");

    let edited = ramp("#102030", "#405060");
    assert!(LayerStyleDialog::set_gradient(&mut host.borrow_mut().draft, &request.key, edited.clone()));
    assert_eq!(stops_of(&host.borrow()), Some(edited), "OK's answer reaches the overlay");
}

#[trial]
fn a_click_applies_a_preset_and_keeps_the_presets_open_and_escape_keeps_the_pick() {
    let (mut fixture, host) = rig(ramp("#123456", "#654321"), true);
    open_presets(&mut fixture);
    assert!(fixture.by_label("Basics").is_some() && fixture.by_label("Pastels").is_some(), "the presets are in their folders");
    let sunset_row = fixture.by_label("Sunset").expect("Sunset");
    fixture.click(&sunset_row);
    fixture.settle();
    assert_eq!(stops_of(&host.borrow()), Some(sunset()), "one click applies the preset");
    assert!(fixture.by_label("Mint").is_some(), "the presets stay open after a click");

    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.by_label("Mint").is_none(), "Escape closes the presets");
    assert_eq!(stops_of(&host.borrow()), Some(sunset()), "Escape keeps the pick");
}

#[trial]
fn the_gear_menu_lists_its_entries_in_order_and_asks_for_the_preset_actions() {
    let (mut fixture, host) = rig(ramp("#000000", "#ffffff"), true);
    open_presets(&mut fixture);
    let gear = fixture.by_label("Gradient options").expect("the gear button");
    let new = fixture.by_label("New gradient preset").expect("the New button");
    assert!(new.rect.left() >= gear.rect.right(), "the New button follows the gear");
    fixture.click(&gear);
    fixture.settle();
    let entries = [
        "New Gradient Preset…",
        "Rename Gradient…",
        "Delete Gradient…",
        "Text Only",
        "Small Thumbnail",
        "Large Thumbnail",
        "Small List",
        "Large List",
        "Append Default Gradients…",
        "Import Gradients…",
        "Export Selected Gradients…",
    ];
    let tops: Vec<f32> = entries.iter().map(|entry| fixture.by_label(entry).unwrap_or_else(|| panic!("{entry}")).rect.top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the entries are in the menu's order: {tops:?}");

    let delete = fixture.by_label("Delete Gradient…").expect("Delete");
    fixture.click(&delete);
    fixture.settle();
    assert_eq!(host.borrow().actions, [GradientAction::Delete(GradientKey::preset(0, 1))], "Delete names the preset the overlay holds");

    let new = fixture.by_label("New gradient preset").expect("the New button");
    fixture.click(&new);
    fixture.settle();
    assert_eq!(host.borrow().actions.last(), Some(&GradientAction::New(ramp("#000000", "#ffffff"))), "New saves the overlay's gradient");
}

#[trial]
fn rename_delete_and_export_need_a_preset() {
    let (mut fixture, host) = rig(ramp("#123456", "#654321"), true);
    open_presets(&mut fixture);
    let gear = fixture.by_label("Gradient options").expect("the gear button");
    fixture.click(&gear);
    fixture.settle();
    let delete = fixture.by_label("Delete Gradient…").expect("Delete");
    fixture.click(&delete);
    fixture.settle();
    assert!(host.borrow().actions.is_empty(), "a gradient that is no preset has nothing to delete");
}

fn open_gear(fixture: &mut Fixture) {
    let gear = fixture.by_label("Gradient options").expect("the gear button");
    fixture.click(&gear);
    fixture.settle();
}

fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

#[trial]
fn of_two_presets_with_the_same_stops_the_gear_menu_names_the_one_picked() {
    let twins = vec![GradientPresetGroup::new("Basics", vec![("Sunset".to_owned(), sunset()), ("Sunset copy".to_owned(), sunset())])];
    let (mut fixture, host) = rig_with(ramp("#123456", "#654321"), true, twins);
    open_presets(&mut fixture);
    let copy = fixture.by_label("Sunset copy").expect("the second preset");
    fixture.click(&copy);
    fixture.settle();
    assert_eq!(stops_of(&host.borrow()), Some(sunset()), "the click applies the preset");
    open_gear(&mut fixture);
    let delete = fixture.by_label("Delete Gradient…").expect("Delete");
    fixture.click(&delete);
    fixture.settle();
    assert_eq!(host.borrow().actions, [GradientAction::Delete(GradientKey::preset(0, 1))], "Delete names the preset picked, not its twin");
}

#[trial]
fn the_row_menu_offers_only_what_reaches_the_host_and_its_delete_asks_for_the_row() {
    let (mut fixture, host) = rig(sunset(), true);
    open_presets(&mut fixture);
    let mint = fixture.by_label("Mint").expect("Mint").rect.center();
    right_click(&mut fixture, mint);
    assert!(fixture.by_label("Move to").is_none(), "no Move to: the host has no request for it");
    let delete = fixture.by_label("Delete").expect("the row menu's Delete");
    fixture.click(&delete);
    fixture.settle();
    assert_eq!(host.borrow().actions, [GradientAction::Delete(GradientKey::preset(1, 0))], "the row menu's Delete names the row it opened on");
}

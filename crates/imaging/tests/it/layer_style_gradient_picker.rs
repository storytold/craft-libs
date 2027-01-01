//! The Gradient Overlay page's gradient row with `gradient_dialog`: a thumbnail that asks for the Gradient Editor, an
//! arrow that opens the presets in folders with a gear menu, and Reverse beside them.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_color_ui::gradient::{ColorStop, GradientStops};
use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, StyleValue};
use craft_imaging::ui::layer_style::{
    GradientAction, GradientField, GradientKey, GradientPresetGroup, GradientRequest, HostedLayerStyle, LayerStyleAsk, LayerStyleDialog,
};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::StackDialog as _;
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
    edits: usize,
}

/// A Gradient Overlay page whose gradient is `stops`, with or without the gradient dialog.
fn rig(stops: GradientStops, dialog: bool) -> (Fixture, Rc<RefCell<Host>>) {
    rig_with(stops, dialog, groups())
}

/// [`rig`] offering the presets of `groups`.
fn rig_with(stops: GradientStops, dialog: bool, groups: Vec<GradientPresetGroup>) -> (Fixture, Rc<RefCell<Host>>) {
    rig_shared(stops, dialog, Rc::new(RefCell::new(groups)))
}

/// [`rig`] offering the presets of `groups`, which the test may change between passes.
fn rig_shared(stops: GradientStops, dialog: bool, groups: Rc<RefCell<Vec<GradientPresetGroup>>>) -> (Fixture, Rc<RefCell<Host>>) {
    let mut params = EffectSpec::photoshop(EffectKind::GradientOverlay).defaults;
    params.set("stops", StyleValue::Gradient(stops));
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::GradientOverlay, on: true, params }];
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.open_on(EffectKind::GradientOverlay);
    let host = Rc::new(RefCell::new(Host {
        draft,
        channels: ["R", "G", "B"].map(String::from).to_vec(),
        edit_gradient: Vec::new(),
        actions: Vec::new(),
        edits: 0,
    }));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = shown.borrow_mut();
        let host = &mut *guard;
        let groups = groups.borrow();
        let out = LayerStyleDialog::new("Layer Style", &host.draft, &host.channels).gradient_groups(&groups).gradient_dialog(dialog).show(ui);
        out.apply_view(&mut host.draft);
        if let Some(style) = out.edit.value() {
            host.draft.style = style.clone();
        }
        host.edits += out.edit.iter().count();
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
    // The page's Gradient section and the field both carry the name too: the stop bar is the smallest of them.
    let gradient = fixture
        .by_role(Role::GROUP)
        .into_iter()
        .filter(|target| name(fixture.tree(), target.node) == Some("Gradient"))
        .map(|target| target.rect)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the stop bar");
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
    for entry in ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"] {
        let row = fixture.by_label(entry).expect(entry);
        assert!(fixture.tree().is_disabled_key(row.node), "{entry} is disabled while the gradient is no preset");
    }
    for entry in ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"] {
        let row = fixture.by_label(entry).expect(entry);
        fixture.click(&row);
        fixture.settle();
    }
    assert!(host.borrow().actions.is_empty(), "a gradient that is no preset has nothing to rename, delete or export");

    let (mut fixture, _host) = rig(sunset(), true);
    open_presets(&mut fixture);
    open_gear(&mut fixture);
    for entry in ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"] {
        let row = fixture.by_label(entry).expect(entry);
        assert!(!fixture.tree().is_disabled_key(row.node), "{entry} is enabled on a preset");
    }
}

#[trial]
fn the_gear_menu_asks_for_the_editor_without_the_thumbnail() {
    let (mut fixture, host) = rig(sunset(), true);
    open_presets(&mut fixture);
    open_gear(&mut fixture);
    let edit = fixture.by_label("Edit Gradient…").expect("Edit Gradient…");
    fixture.click(&edit);
    fixture.settle();
    let asked = host.borrow().edit_gradient.clone();
    let [request] = asked.as_slice() else { panic!("one editor request: {asked:?}") };
    assert_eq!(request.stops, sunset(), "the editor starts from the overlay's gradient");
}

#[trial]
fn picking_the_applied_preset_again_is_no_edit() {
    let (mut fixture, host) = rig(sunset(), true);
    open_presets(&mut fixture);
    let before = host.borrow().draft.style.clone();
    let row = fixture.by_label("Sunset").expect("Sunset");
    fixture.click(&row);
    fixture.settle();
    assert_eq!(host.borrow().draft.style, before, "the overlay is unchanged");
    assert_eq!(host.borrow().edits, 0, "the style edit is not reported");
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

#[trial]
fn folders_that_share_a_name_keep_their_own_open_state_when_another_folder_goes() {
    let three = vec![
        GradientPresetGroup::new("Mine", vec![("First".to_owned(), sunset())]),
        GradientPresetGroup::new("Mine", vec![("Second".to_owned(), ramp("#000000", "#ffffff"))]),
        GradientPresetGroup::new("Other", vec![("Third".to_owned(), ramp("#c8f7dc", "#ffffff"))]),
    ];
    let groups = Rc::new(RefCell::new(three));
    let shown = groups.clone();
    let mut params = EffectSpec::photoshop(EffectKind::GradientOverlay).defaults;
    params.set("stops", StyleValue::Gradient(sunset()));
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::GradientOverlay, on: true, params }];
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.open_on(EffectKind::GradientOverlay);
    let channels = ["R", "G", "B"].map(String::from).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let groups = shown.borrow();
        let out = LayerStyleDialog::new("Layer Style", &draft, &channels).gradient_groups(&groups).gradient_dialog(true).show(ui);
        out.apply_view(&mut draft);
    });
    fixture.room(ROOM).settle();
    let rect = gradient_field(&fixture).rect;
    fixture.click_at(pos2(rect.right() - rect.height() / 2.0, rect.center().y));
    fixture.settle();
    assert!(fixture.by_label("First").is_some() && fixture.by_label("Second").is_some(), "both folders start open");

    // The second "Mine" folder row: the one just above "Second".
    let second = fixture.by_label("Second").expect("Second").rect;
    let tree = fixture.tree();
    let folder = tree
        .keys()
        .into_iter()
        .filter(|key| name(tree, *key) == Some("Mine"))
        .filter_map(|key| fixture.target(key))
        .filter(|target| target.rect.bottom() <= second.top() + 0.5)
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .expect("the second Mine folder");
    fixture.click(&folder);
    fixture.settle();
    assert!(fixture.by_label("First").is_some() && fixture.by_label("Second").is_none(), "only the second folder closes");

    groups.borrow_mut().pop();
    fixture.settle();
    assert!(fixture.by_label("Third").is_none(), "the folder Other is gone");
    assert!(fixture.by_label("First").is_some(), "the first Mine folder stays open");
    assert!(fixture.by_label("Second").is_none(), "the second Mine folder stays closed");
}

#[trial]
fn the_pick_follows_its_preset_when_a_twin_before_it_goes() {
    let triplets = vec![GradientPresetGroup::new(
        "Basics",
        vec![("Sunset".to_owned(), sunset()), ("Sunset 2".to_owned(), sunset()), ("Sunset 3".to_owned(), sunset())],
    )];
    let groups = Rc::new(RefCell::new(triplets));
    let (mut fixture, host) = rig_shared(ramp("#123456", "#654321"), true, groups.clone());
    open_presets(&mut fixture);
    let second = fixture.by_label("Sunset 2").expect("the second preset");
    fixture.click(&second);
    fixture.settle();
    groups.borrow_mut()[0].presets.remove(0);
    fixture.settle();
    open_gear(&mut fixture);
    let delete = fixture.by_label("Delete Gradient…").expect("Delete");
    fixture.click(&delete);
    fixture.settle();
    assert_eq!(
        host.borrow().actions,
        [GradientAction::Delete(GradientKey::preset(0, 0))],
        "Delete names the preset picked at its new place, not its twin"
    );
}

#[trial]
fn the_pick_stays_named_when_the_host_renames_it_and_a_twin_comes_first() {
    let twins = vec![GradientPresetGroup::new("Basics", vec![("Sunset".to_owned(), sunset()), ("Sunset copy".to_owned(), sunset())])];
    let groups = Rc::new(RefCell::new(twins));
    let (mut fixture, host) = rig_shared(ramp("#123456", "#654321"), true, groups.clone());
    open_presets(&mut fixture);
    let copy = fixture.by_label("Sunset copy").expect("the second preset");
    fixture.click(&copy);
    fixture.settle();
    groups.borrow_mut()[0].presets[1].0 = "Dusk".to_owned();
    fixture.settle();
    assert!(fixture.by_label("Dusk").is_some(), "the popup shows the new name");
    open_gear(&mut fixture);
    let delete = fixture.by_label("Delete Gradient…").expect("Delete");
    fixture.click(&delete);
    fixture.settle();
    assert_eq!(host.borrow().actions, [GradientAction::Delete(GradientKey::preset(0, 1))], "Delete names the renamed pick, not its twin");
}

#[trial]
fn a_mixed_gradient_is_no_preset_to_rename_delete_or_export() {
    let field = |stops: Mixed<GradientStops>| {
        let actions: Rc<RefCell<Vec<GradientAction>>> = Rc::default();
        let seen = actions.clone();
        let presets = groups();
        let mut fixture = Fixture::new(move |ui| {
            let out = GradientField::new("Gradient", Bind::given(stops.clone()), &presets).show(ui);
            seen.borrow_mut().extend(out.action);
        });
        fixture.room(ROOM).settle();
        open_presets(&mut fixture);
        open_gear(&mut fixture);
        (fixture, actions)
    };
    let (mut fixture, actions) = field(Mixed::Mixed);
    for entry in ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"] {
        let row = fixture.by_label(entry).expect(entry);
        assert!(fixture.tree().is_disabled_key(row.node), "{entry} is disabled on a mixed gradient, though it shows black to white");
    }
    let delete = fixture.by_label("Delete Gradient…").expect("Delete");
    fixture.click(&delete);
    fixture.settle();
    assert!(actions.borrow().is_empty(), "a mixed gradient names no preset");

    let (fixture, _) = field(Mixed::Same(ramp("#000000", "#ffffff")));
    for entry in ["Rename Gradient…", "Delete Gradient…", "Export Selected Gradients…"] {
        let row = fixture.by_label(entry).expect(entry);
        assert!(!fixture.tree().is_disabled_key(row.node), "{entry} is enabled on a gradient that is a preset");
    }
}

#[trial]
fn the_row_menu_follows_its_row_when_a_preset_comes_before_it() {
    let groups = Rc::new(RefCell::new(groups()));
    let (mut fixture, host) = rig_shared(sunset(), true, groups.clone());
    open_presets(&mut fixture);
    let mint = fixture.by_label("Mint").expect("Mint").rect.center();
    right_click(&mut fixture, mint);
    groups.borrow_mut()[1].presets.insert(0, ("Peach".to_owned(), ramp("#ffcba4", "#ffffff")));
    fixture.settle();
    let delete = fixture.by_label("Delete").expect("the row menu's Delete");
    fixture.click(&delete);
    fixture.settle();
    assert_eq!(host.borrow().actions, [GradientAction::Delete(GradientKey::preset(1, 1))], "Delete names Mint at its new place, not Peach");
}

#[trial]
fn a_mixed_reverse_shows_its_box_and_a_click_checks_it() {
    let edits: Rc<RefCell<Vec<Option<bool>>>> = Rc::default();
    let seen = edits.clone();
    let presets = groups();
    let mut fixture = Fixture::new(move |ui| {
        let out =
            GradientField::new("Gradient", Bind::given(sunset()), &presets).reverse("Reverse", Bind::given(Mixed::<Option<bool>>::Mixed)).show(ui);
        seen.borrow_mut().extend(out.reverse.iter().filter_map(|event| event.value().copied()));
    });
    fixture.room(ROOM).settle();
    let reverse = named(&fixture, Role::CHECK_BOX, "Reverse").expect("a mixed Reverse keeps its box");
    fixture.click(&reverse);
    fixture.settle();
    assert_eq!(edits.borrow().last(), Some(&Some(true)), "a click on the mixed box checks it");
}

#[trial]
fn automation_asks_for_the_editor_only_on_a_kind_the_dialog_shows() {
    let draft = || {
        let effects = vec![EffectInstance {
            id: EffectId(1),
            kind: EffectKind::GradientOverlay,
            on: true,
            params: EffectSpec::photoshop(EffectKind::GradientOverlay).defaults,
        }];
        LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() })
    };
    let channels = || ["R", "G", "B"].map(String::from).to_vec();
    let ask = serde_json::json!({ "effect": EffectId(1).key(), "key": "stops" });
    let cx = egui::Context::default();

    let mut shown = HostedLayerStyle::new("Layer Style", draft(), channels()).gradient_dialog(true);
    assert!(shown.set_json_field(&cx, "editGradient", ask.clone()).is_ok(), "the built-in specs show the overlay");
    assert!(matches!(shown.take_asks().as_slice(), [LayerStyleAsk::EditGradient(_)]), "the ask is queued");

    let specs = vec![EffectSpec::photoshop(EffectKind::DropShadow)];
    let mut left_out = HostedLayerStyle::new("Layer Style", draft(), channels()).specs(specs).gradient_dialog(true);
    assert!(left_out.set_json_field(&cx, "editGradient", ask).is_err(), "specs without the overlay draw no gradient field to edit");
    assert!(left_out.take_asks().is_empty(), "nothing is asked");
}

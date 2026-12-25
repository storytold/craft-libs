//! Canvas Size extension choices and the host-owned custom picker (photocraft#14545).
use craft_behavior::PixelSize;
use craft_theme::Srgba;
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog as _};
use craft_ui::patterns::form_dialogs::{CanvasExtension, CanvasSize, CanvasSizeValues, HostedCanvasSize, SizingWords};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, Target, trial};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

const LABEL: &str = "Canvas extension color";

fn open(background: bool) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let mut host = DialogHost::new();
    #[allow(clippy::redundant_closure, reason = "the builder is generic over the binding lifetime")]
    host.open(HostedCanvasSize::new(CanvasSizeValues::new(PixelSize::new(400, 300)).has_background(background), |values| CanvasSize::new(values)));
    let host = Rc::new(RefCell::new(host));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1200.0, 900.0)).idle(6);
    (fixture, host)
}

fn swatch(fixture: &Fixture) -> Target {
    fixture.by_role(Role::COLOR_WELL).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(LABEL)).expect("the extension swatch")
}

fn pick(fixture: &mut Fixture, name: &str) {
    let list =
        fixture.by_role(Role::COMBO_BOX).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(LABEL)).expect("the extension menu");
    fixture.click(&list).idle(3);
    let option = fixture.by_label(name).expect("the offered extension");
    fixture.click(&option).idle(3);
}

fn extension(host: &RefCell<DialogHost>) -> serde_json::Value {
    host.borrow().get::<HostedCanvasSize>().unwrap().json_fields().unwrap()["extension"].clone()
}

#[trial]
fn menu_groups_offer_custom_but_never_transparent() {
    let mut fixture = Fixture::new(|ui| {
        let words = Env::of(ui).words::<SizingWords>();
        for background in [true, false] {
            let current = CanvasExtension::Other([1.0, 0.25, 0.0]);
            let entries = CanvasExtension::entries(&words, &current, background);
            assert_eq!(entries.iter().enumerate().filter_map(|(i, e)| e.is_separator().then_some(i)).collect::<Vec<_>>(), [2, 6]);
            assert_eq!(
                entries.iter().filter_map(|e| e.value()).cloned().collect::<Vec<_>>(),
                [
                    CanvasExtension::Foreground,
                    CanvasExtension::Background,
                    CanvasExtension::White,
                    CanvasExtension::Black,
                    CanvasExtension::Gray,
                    current
                ]
            );
            assert_eq!(entries.last().unwrap().label().as_str(), "Other…");
        }
    });
    fixture.settle();
}

#[trial]
fn named_choices_paint_their_swatch_and_preload_the_picker() {
    let (mut fixture, host) = open(true);
    for (name, hex, rgb) in [("Background", "#ffffff", [1.0; 3]), ("Gray", "#808080", [128.0 / 255.0; 3]), ("Black", "#000000", [0.0; 3])] {
        if name != "Background" {
            pick(&mut fixture, name);
        }
        let well = swatch(&fixture);
        assert_eq!(fixture.tree().value_of(well.node).map(str::to_ascii_lowercase).as_deref(), Some(hex));
        let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
        assert!(list.rect.right() <= well.rect.left(), "the swatch follows the menu");
        fixture.click(&well).idle(3);
        let (_, request) = host.borrow_mut().take_color_request().expect("a picker request");
        assert_eq!(request.color, Some(Srgba::from_rgb_array(rgb)));
        assert!(request.title.is_none(), "the host uses its normal Color Picker title");
        assert!(host.borrow_mut().take_color_request().is_none(), "one request per press");
    }
}

#[trial]
fn other_requests_once_and_its_swatch_reopens_the_confirmed_colour() {
    let (mut fixture, host) = open(true);
    pick(&mut fixture, "Other…");
    let (id, request) = host.borrow_mut().take_color_request().expect("Other opens the picker");
    assert_eq!(request.color, Some(Srgba::rgb(1.0, 1.0, 1.0)), "preloaded from Background");
    let orange = Srgba::rgb(1.0, 128.0 / 255.0, 0.0);
    host.borrow_mut().answer_color(id, &request.key, orange);
    fixture.idle(3);
    assert_eq!(extension(&host), json!({"other": [orange.r, orange.g, orange.b]}));
    pick(&mut fixture, "Other…");
    assert!(host.borrow_mut().take_color_request().is_none(), "selecting current Other does not reopen");
    let well = swatch(&fixture);
    fixture.click(&well).idle(3);
    assert_eq!(host.borrow_mut().take_color_request().unwrap().1.color, Some(orange));
    assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id));
    let Some(DialogResult::Ok(result)) = host.borrow_mut().take::<HostedCanvasSize>() else { panic!("the confirmed form") };
    assert_eq!(result.extension, CanvasExtension::Other([orange.r, orange.g, orange.b]));
}

#[trial]
fn current_choice_is_checked_and_an_unanswered_request_keeps_its_colour() {
    let (mut fixture, host) = open(true);
    pick(&mut fixture, "Gray");
    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    fixture.click(&list).idle(3);
    let selected: Vec<_> = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().filter(|t| fixture.tree().selected_of(t.node) == Some(true)).collect();
    assert_eq!(selected.len(), 1);
    assert_eq!(fixture.tree().name_of(selected[0].node), Some("Gray"));
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).idle(3);
    pick(&mut fixture, "Other…");
    assert!(host.borrow_mut().take_color_request().is_some());
    fixture.idle(3); // A cancelled picker supplies no answer.
    assert_eq!(extension(&host), json!("gray"));
}

#[trial]
fn no_background_disables_both_controls_and_preserves_transparent_result() {
    let (mut fixture, host) = open(false);
    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    assert!(fixture.tree().is_disabled_key(list.node));
    assert_eq!(fixture.tree().value_of(list.node), Some("Transparent"));
    assert!(
        fixture.texts().iter().any(|text| text.text == "Transparent" && list.rect.contains_rect(text.rect) && text.clip.contains_rect(text.rect)),
        "the disabled select paints its current value"
    );
    fixture.click(&list).idle(3);
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "a disabled selector opens no list");
    let well = swatch(&fixture);
    assert!(fixture.tree().is_disabled_key(well.node));
    fixture.click(&well).idle(3);
    assert!(host.borrow_mut().take_color_request().is_none());
    let id = host.borrow().get::<HostedCanvasSize>().unwrap().id();
    assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "extension", json!("gray")).is_err());
    assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "extension", json!({"other": [1.0, 0.25, 0.0]})).is_err());
    assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id));
    let Some(DialogResult::Ok(result)) = host.borrow_mut().take::<HostedCanvasSize>() else { panic!("the confirmed form") };
    assert_eq!(result.extension, CanvasExtension::Transparent);
}

#[trial]
fn keyboard_other_proposals_are_cancellable_and_only_commit_requests_the_picker() {
    // Drive the real Select: keyboard lead movement is a proposal, not an activation.
    let (mut fixture, host) = open(true);
    let dialog = host.borrow().get::<HostedCanvasSize>().unwrap().id();
    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    fixture.click(&list).idle(3);
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "the first End is delivered to the open list");
    fixture.key(egui::Key::End, egui::Modifiers::NONE).idle(3);
    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    assert_eq!(fixture.tree().value_of(list.node), Some("Other…"), "End proposes the final entry");
    assert!(host.borrow_mut().take_color_request().is_none(), "previewing Other must not open the picker");
    assert_eq!(extension(&host), json!("background"));
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).idle(3);
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Escape closes the proposal list");
    assert_eq!(host.borrow().get::<HostedCanvasSize>().expect("Escape preserves the outer Canvas Size form").id(), dialog);
    assert!(host.borrow_mut().take_color_request().is_none(), "cancelling the proposal leaves no picker request");
    assert_eq!(extension(&host), json!("background"));

    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    fixture.click(&list).idle(3);
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "the second End is delivered to the reopened list");
    fixture.key(egui::Key::End, egui::Modifiers::NONE).idle(3);
    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    assert_eq!(fixture.tree().value_of(list.node), Some("Other…"), "the second End proposes Other before Enter");
    assert!(host.borrow_mut().take_color_request().is_none());
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).idle(3);
    let (id, request) = host.borrow_mut().take_color_request().expect("committing Other requests the picker");
    assert_eq!(request.color, Some(Srgba::rgb(1.0, 1.0, 1.0)), "the proposal did not replace the Background prefill");
    assert!(host.borrow_mut().take_color_request().is_none(), "the committed pick requests once");
    assert_eq!(extension(&host), json!("background"), "only a picker answer changes the extension");
    let chosen = Srgba::rgb(0.25, 0.5, 0.75);
    host.borrow_mut().answer_color(id, &request.key, chosen);
    fixture.idle(3);
    assert_eq!(extension(&host), json!({"other": [chosen.r, chosen.g, chosen.b]}));
    let well = swatch(&fixture);
    fixture.click(&well).idle(3);
    assert_eq!(host.borrow_mut().take_color_request().unwrap().1.color, Some(chosen), "the swatch independently reopens the confirmed color");
    assert!(host.borrow_mut().take_color_request().is_none());
}

/// Confirm an actual Other picker request, rather than injecting extension state.
fn custom_colour(fixture: &mut Fixture, host: &RefCell<DialogHost>) -> (craft_ui::dialog::DialogId, Srgba) {
    pick(fixture, "Other…");
    let (id, request) = host.borrow_mut().take_color_request().expect("the committed Other choice requests the picker");
    let colour = Srgba::rgb(0.25, 0.5, 0.75);
    host.borrow_mut().answer_color(id, &request.key, colour);
    fixture.idle(3);
    assert_eq!(extension(host), json!({"other": [colour.r, colour.g, colour.b]}));
    (id, colour)
}

fn propose_gray(fixture: &mut Fixture) {
    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    fixture.click(&list).idle(3);
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "ArrowUp is delivered to the open selector list");
    fixture.key(egui::Key::ArrowUp, egui::Modifiers::NONE).idle(3);
    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    assert_eq!(fixture.tree().value_of(list.node), Some("Gray"), "the Select actually previews the named choice");
}

#[trial]
fn cancelling_a_named_proposal_keeps_the_confirmed_custom_colour() {
    let (mut fixture, host) = open(true);
    let (id, colour) = custom_colour(&mut fixture, &host);
    propose_gray(&mut fixture);
    assert_eq!(extension(&host), json!({"other": [colour.r, colour.g, colour.b]}), "a named proposal is not a saved choice");
    assert!(host.borrow_mut().take_color_request().is_none(), "a named preview opens no picker");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).idle(3);
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Escape closes the list");
    assert_eq!(host.borrow().get::<HostedCanvasSize>().expect("the outer form stays open").id(), id);
    let list = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some(LABEL)).unwrap();
    assert_eq!(fixture.tree().value_of(list.node), Some("Other…"), "Escape restores the committed selector label");
    assert_eq!(extension(&host), json!({"other": [colour.r, colour.g, colour.b]}));
    let well = swatch(&fixture);
    fixture.click(&well).idle(3);
    assert_eq!(host.borrow_mut().take_color_request().expect("the swatch still opens independently").1.color, Some(colour));
    assert!(host.borrow_mut().take_color_request().is_none());
    assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id));
    let Some(DialogResult::Ok(result)) = host.borrow_mut().take::<HostedCanvasSize>() else { panic!("the confirmed form") };
    assert_eq!(result.extension, CanvasExtension::Other([colour.r, colour.g, colour.b]), "OK keeps the picker-confirmed custom colour");
}

#[trial]
fn committing_a_named_proposal_replaces_other_without_requesting_a_picker() {
    let (mut fixture, host) = open(true);
    let (id, colour) = custom_colour(&mut fixture, &host);
    propose_gray(&mut fixture);
    assert_eq!(extension(&host), json!({"other": [colour.r, colour.g, colour.b]}));
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).idle(3);
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Enter commits and closes the list");
    assert_eq!(extension(&host), json!("gray"));
    assert!(host.borrow_mut().take_color_request().is_none(), "committing Gray is not the Other command");
    let well = swatch(&fixture);
    fixture.click(&well).idle(3);
    assert_eq!(
        host.borrow_mut().take_color_request().expect("the swatch remains an independent picker command").1.color,
        Some(Srgba::from_rgb_array([128.0 / 255.0; 3]))
    );
    assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id));
    let Some(DialogResult::Ok(result)) = host.borrow_mut().take::<HostedCanvasSize>() else { panic!("the confirmed form") };
    assert_eq!(result.extension, CanvasExtension::Gray);
}

#[trial]
fn a_refused_canvas_size_batch_restores_the_picker_colour() {
    let (mut fixture, host) = open(true);
    let (id, colour) = custom_colour(&mut fixture, &host);
    let batch = [("extension".into(), json!("gray")), ("anchor".into(), json!("invalid"))];
    let error = host.borrow_mut().set_json_fields(fixture.ctx(), id, &batch).unwrap_err();
    assert!(error.contains("anchor"), "{error}");
    fixture.idle(3);
    assert_eq!(extension(&host), json!({"other": [colour.r, colour.g, colour.b]}));
    assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id));
    let Some(DialogResult::Ok(result)) = host.borrow_mut().take::<HostedCanvasSize>() else { panic!("the confirmed form") };
    assert_eq!(result.extension, CanvasExtension::Other([colour.r, colour.g, colour.b]));
}

#[trial]
fn canvas_size_automation_accepts_custom_rgb_independently_of_the_menu_swatch() {
    let (fixture, host) = open(true);
    let id = host.borrow().get::<HostedCanvasSize>().unwrap().id();
    let orange = json!({"other": [1.0, 0.25, 0.0]});
    host.borrow_mut().set_json_field(fixture.ctx(), id, "extension", orange.clone()).unwrap();
    assert_eq!(extension(&host), orange);
    for invalid in [json!({"other": [-0.1, 0, 0]}), json!({"other": [0, 0, 1.1]}), json!({"other": [0, 0]}), json!("transparent")] {
        assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "extension", invalid).is_err());
        assert_eq!(extension(&host), orange);
    }
}

#[trial]
fn a_late_picker_reply_does_not_change_a_reopened_canvas_size() {
    let (mut fixture, host) = open(true);
    let well = swatch(&fixture);
    fixture.click(&well).idle(3);
    let (id, old) = host.borrow_mut().take_color_request().expect("the first opening requested a picker");
    assert!(host.borrow_mut().cancel_by_id(fixture.ctx(), id));
    assert!(matches!(host.borrow_mut().take::<HostedCanvasSize>(), Some(DialogResult::Cancel)));
    #[allow(clippy::redundant_closure, reason = "the builder is generic over the binding lifetime")]
    host.borrow_mut().open(HostedCanvasSize::new(CanvasSizeValues::new(PixelSize::new(800, 600)), |values| CanvasSize::new(values)));
    fixture.idle(6);

    let well = swatch(&fixture);
    fixture.click(&well).idle(3);
    let (replacement, current) = host.borrow_mut().take_color_request().expect("the replacement also requested a picker");
    assert_eq!(id, replacement, "the public dialog ID is the same on reopen");
    host.borrow_mut().answer_color(id, &old.key, Srgba::rgb(1.0, 0.25, 0.0));
    fixture.idle(3);
    assert_eq!(extension(&host), json!("background"), "only a reply for this opening may change its extension");

    let chosen = Srgba::rgb(0.25, 0.5, 0.75);
    host.borrow_mut().answer_color(replacement, &current.key, chosen);
    fixture.idle(3);
    assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), replacement));
    let Some(DialogResult::Ok(result)) = host.borrow_mut().take::<HostedCanvasSize>() else { panic!("the confirmed replacement") };
    assert_eq!(result.extension, CanvasExtension::Other([chosen.r, chosen.g, chosen.b]));
}

#[trial]
fn only_the_latest_reply_for_this_host_changes_its_extension() {
    let (mut other_ui, other_host) = open(true);
    let well = swatch(&other_ui);
    other_ui.click(&well).idle(3);
    let (other_id, other) = other_host.borrow_mut().take_color_request().expect("the independent host requested a picker");

    let (mut fixture, host) = open(true);
    let well = swatch(&fixture);
    fixture.click(&well).idle(3);
    let (id, first) = host.borrow_mut().take_color_request().expect("the first request in this opening");
    assert_eq!(other_id, id, "independent hosts use the same public dialog ID");
    let well = swatch(&fixture);
    fixture.click(&well).idle(3);
    let (_, current) = host.borrow_mut().take_color_request().expect("a later request in the same opening");

    let stale = Srgba::rgb(1.0, 0.25, 0.0);
    host.borrow_mut().answer_color(id, &other.key, stale);
    host.borrow_mut().answer_color(id, &first.key, stale);
    fixture.idle(3);
    assert_eq!(extension(&host), json!("background"), "neither a different host nor a superseded request can change the extension");

    let chosen = Srgba::rgb(0.25, 0.5, 0.75);
    host.borrow_mut().answer_color(id, &current.key, chosen);
    host.borrow_mut().answer_color(id, &current.key, stale);
    fixture.idle(3);
    assert_eq!(extension(&host), json!({"other": [chosen.r, chosen.g, chosen.b]}), "the latest request's legitimate reply lands only once");
}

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
    let well = swatch(&fixture);
    assert!(fixture.tree().is_disabled_key(well.node));
    fixture.click(&well).idle(3);
    assert!(host.borrow_mut().take_color_request().is_none());
    let id = host.borrow().get::<HostedCanvasSize>().unwrap().id();
    assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "extension", json!("gray")).is_err());
    assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id));
    let Some(DialogResult::Ok(result)) = host.borrow_mut().take::<HostedCanvasSize>() else { panic!("the confirmed form") };
    assert_eq!(result.extension, CanvasExtension::Transparent);
}

//! Save for Web's Image Size: the link toggle between Width and Height, Percent greyed while they are unlinked, and the
//! Quality list of plain resample names (storytold/photocraft#26505).

use craft_behavior::{Mixed, PixelSize};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogId};
use craft_ui::patterns::form_dialogs::{HostedSaveForWeb, SaveForWebOptions, WebFormat};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::load::SizedTexture;
use egui::{Key, Modifiers, Vec2};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

const IMAGE: PixelSize = PixelSize::new(200, 100);

/// The accessible name of the link toggle.
const LINK: &str = "Constrain proportions";

/// A PNG-24 Save for Web, which has no JPEG Quality slider, on a host run every pass.
fn open() -> (Rc<RefCell<DialogHost>>, DialogId, Fixture) {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::Png24;
    let texture = SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 100.0));
    let web = HostedSaveForWeb::new("poster.psd", IMAGE, texture).options(options);
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let id = host.borrow_mut().open(web);
    fixture.settle();
    (host, id, fixture)
}

fn current(host: &Rc<RefCell<DialogHost>>) -> SaveForWebOptions {
    host.borrow_mut().get_mut::<HostedSaveForWeb>().map(|web| web.current().clone()).expect("the dialog is open")
}

fn linked(fixture: &Fixture) -> bool {
    let link = fixture.by_label(LINK).expect("the link toggle");
    fixture.tree().toggled_of(link.node) == Some(Mixed::Same(true))
}

fn percent_greyed(fixture: &Fixture) -> bool {
    let percent = fixture.by_label("Percent").expect("the Percent row");
    fixture.tree().is_disabled_key(percent.node)
}

fn percent_text(fixture: &Fixture) -> String {
    let percent = fixture.by_label("Percent").expect("the Percent row");
    fixture.tree().value_of(percent.node).unwrap_or_default().to_owned()
}

/// Focuses the link toggle and presses Space, as a keyboard user does.
fn toggle_by_keyboard(fixture: &mut Fixture) {
    let link = fixture.by_label(LINK).expect("the link toggle");
    fixture.access(AccessActionKind::Focus, &link).idle(2);
    fixture.key(Key::Space, Modifiers::NONE).idle(4);
}

/// The link is a toggle, not a check box, placed between the Width and Height fields, on at opening.
#[trial]
fn the_link_toggle_sits_between_width_and_height_and_starts_on() {
    let (host, _, fixture) = open();
    let link = fixture.by_label(LINK).expect("the link toggle has an accessible name");
    assert_ne!(fixture.tree().role_of(link.node), Some(Role::CHECK_BOX), "the link replaces the Constrain proportions check box");
    assert!(linked(&fixture), "the link exposes its on state at opening");
    assert!(current(&host).constrain_proportions);
    let width = fixture.by_label("Width").expect("the Width field").rect;
    let height = fixture.by_label("Height").expect("the Height field").rect;
    let middle = link.rect.center().y;
    assert!(
        width.center().y < middle && middle < height.center().y,
        "the link at {:?} lies between Width {width:?} and Height {height:?}",
        link.rect
    );
}

/// With the link off by keyboard, Percent is greyed and reads 100 % while the sides keep the typed size; with it on
/// again, Percent takes input.
#[trial]
fn unlinking_greys_percent_at_one_hundred() {
    let (host, _, mut fixture) = open();
    let width = fixture.by_label("Width").expect("the Width field");
    fixture.click(&width).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("50").key(Key::Tab, Modifiers::NONE).idle(4);
    assert_eq!(current(&host).size, Some(PixelSize::new(50, 25)), "the linked edit scales Height");
    assert!(!percent_greyed(&fixture), "Percent takes input while linked");
    assert!(!percent_text(&fixture).starts_with("100"), "Percent follows the linked size: {}", percent_text(&fixture));

    toggle_by_keyboard(&mut fixture);
    assert!(!linked(&fixture), "Space turns the link off and the toggle exposes it");
    assert!(!current(&host).constrain_proportions);
    assert!(percent_greyed(&fixture), "Percent is greyed while unlinked");
    assert!(percent_text(&fixture).starts_with("100.00"), "Percent reads 100.00 % while unlinked: {}", percent_text(&fixture));
    assert_eq!(current(&host).size, Some(PixelSize::new(50, 25)), "greying Percent keeps the size");

    let height = fixture.by_label("Height").expect("the Height field");
    fixture.click(&height).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("70").key(Key::Tab, Modifiers::NONE).idle(4);
    assert_eq!(current(&host).size, Some(PixelSize::new(50, 70)), "unlinked, Height changes alone");

    toggle_by_keyboard(&mut fixture);
    assert!(linked(&fixture), "Space turns the link back on");
    assert!(!percent_greyed(&fixture), "Percent takes input again once linked");
}

/// The automation value `__constrain` drives the toggle and the Percent row.
#[trial]
fn the_constrain_field_drives_the_link_toggle() {
    let (host, id, mut fixture) = open();
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "__constrain", json!(false)).expect("__constrain takes a bool");
    fixture.idle(4);
    assert!(!linked(&fixture), "the toggle shows the unlinked state set by automation");
    assert!(percent_greyed(&fixture));

    host.borrow_mut().set_json_field(&ctx, id, "__constrain", json!(true)).expect("__constrain takes a bool");
    fixture.idle(4);
    assert!(linked(&fixture));
    assert!(!percent_greyed(&fixture));
}

/// The resample list is labelled Quality and lists the five methods by their plain names, in the reference order.
#[trial]
fn the_quality_list_names_the_five_methods_plainly() {
    let (_, _, mut fixture) = open();
    assert!(fixture.by_label("Resample method").is_none(), "Save for Web no longer says Resample method");
    let list = fixture.by_label("Quality").expect("the Quality list");
    fixture.access(AccessActionKind::Focus, &list).idle(2);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    let mut options = fixture.by_role(Role::LIST_BOX_OPTION);
    options.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let names: Vec<String> = options.iter().map(|option| fixture.tree().name_of(option.node).expect("the option has a name").to_owned()).collect();
    assert_eq!(names, ["Nearest Neighbor", "Bilinear", "Bicubic", "Bicubic Smoother", "Bicubic Sharper"]);
}

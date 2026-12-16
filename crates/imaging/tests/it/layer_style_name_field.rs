//! The Layer Style dialog's Name field (storytold/photocraft#14852), driven on a `DialogHost` as an app shows it: the
//! field stands above the effect list on every page while the app gives the dialog the layer's name, OK and Enter answer
//! with the typed name, Cancel and Escape answer Cancel, and `ui.dialog.set` drives it as `name`.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams};
use craft_imaging::ui::layer_style::{HostedLayerStyle, LayerStyleAnswer};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, StackDialog};
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// The layer's name the app gives the dialog.
const LAYER: &str = "Top";

/// What the user types over it.
const RENAMED: &str = "Top 2";

/// A Drop Shadow, so the list has an effect page besides Styles and Blending Options.
fn style() -> LayerStyle {
    let shadow = EffectInstance { id: EffectId(1), kind: EffectKind::DropShadow, on: true, params: StyleParams::default() };
    LayerStyle { effects: vec![shadow], ..LayerStyle::default() }
}

/// The dialog over [`style`] on `page`, with the Name field holding `name` when there is one.
fn dialog(page: LayerStylePage, name: Option<&str>) -> HostedLayerStyle {
    let mut draft = LayerStyleDraft::new(style());
    draft.page = page;
    let dialog = HostedLayerStyle::new("Layer Style", draft, ["R", "G", "B"].map(str::to_owned).to_vec());
    match name {
        Some(name) => dialog.name(name),
        None => dialog,
    }
}

/// A host showing `dialog`, settled, and the dialog's id.
fn open(dialog: HostedLayerStyle) -> (Fixture, Rc<RefCell<DialogHost>>, DialogId) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1400.0)).idle(10);
    (fixture, host, id)
}

/// The text field named by the Name label, when the dialog shows one.
fn name_field(fixture: &Fixture) -> Option<Target> {
    fixture.by_role(Role::TEXT_INPUT).into_iter().find(|target| name(fixture.tree(), target.node).is_some_and(|named| named.starts_with("Name")))
}

/// The effect list.
fn effect_list(fixture: &Fixture) -> Target {
    fixture.by_role(Role::LIST).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Effects")).expect("the effect list")
}

/// Replaces the Name field's text with `text`, leaving focus in the field.
fn retype(fixture: &mut Fixture, text: &str) {
    let field = name_field(fixture).expect("the Name field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).idle(4);
}

/// The answer the dialog left on the host.
fn taken(host: &RefCell<DialogHost>) -> Option<DialogResult<LayerStyleAnswer>> {
    host.borrow_mut().take::<HostedLayerStyle>()
}

/// The dialog's `ui.dialog.set` fields.
fn json_fields(host: &RefCell<DialogHost>) -> serde_json::Value {
    host.borrow().get::<HostedLayerStyle>().and_then(|dialog| dialog.json_fields()).unwrap_or_default()
}

#[trial]
fn the_name_field_holds_the_layers_name_above_the_effect_list_on_every_page() {
    for page in [LayerStylePage::Styles, LayerStylePage::Blending, LayerStylePage::Effect(EffectId(1))] {
        let (fixture, _, _) = open(dialog(page, Some(LAYER)));
        let field = name_field(&fixture).unwrap_or_else(|| panic!("{page:?} shows the Name field"));
        assert_eq!(fixture.tree().value_of(field.node), Some(LAYER), "{page:?}: the field holds the layer's name");
        let list = effect_list(&fixture);
        assert!(field.rect.bottom() <= list.rect.top(), "{page:?}: the field {:?} stands above the effect list {:?}", field.rect, list.rect);
        assert!((list.rect.left()..list.rect.right()).contains(&field.rect.left()), "{page:?}: the field starts over the list's column");
        assert!(
            (list.rect.right() - field.rect.right()).abs() <= 1.0,
            "{page:?}: the effect list {:?} is as wide as the Name field's {:?} column",
            list.rect,
            field.rect
        );
    }

    let (fixture, host, _) = open(dialog(LayerStylePage::Styles, None));
    assert!(name_field(&fixture).is_none(), "without a name from the app there is no Name field");
    assert!(json_fields(&host).get("name").is_none(), "and no `name` field to set");
}

#[trial]
fn a_new_name_and_ok_answers_with_the_name_and_the_style_unchanged() {
    let (mut fixture, host, _) = open(dialog(LayerStylePage::Styles, Some(LAYER)));
    let rendered = host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().render_hash());
    retype(&mut fixture, RENAMED);
    let draft = host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().clone()).expect("the dialog stays open while typing");
    assert_eq!(draft.name.as_deref(), Some(RENAMED), "the typed name goes into the draft");
    assert_eq!(draft.style, style(), "typing a name is no style edit");
    assert_eq!(Some(draft.render_hash()), rendered, "a new name re-renders nothing");

    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).idle(4);
    let Some(DialogResult::Ok(answer)) = taken(&host) else { panic!("OK answers") };
    assert_eq!(answer.name.as_deref(), Some(RENAMED), "OK answers with the typed name");
    assert_eq!(answer.style, style(), "and the style as it was");
}

#[trial]
fn editing_a_name_longer_than_a_thousand_characters_keeps_all_of_it() {
    let long = "a".repeat(1100);
    let (mut fixture, host, _) = open(dialog(LayerStylePage::Styles, Some(&long)));
    let field = name_field(&fixture).expect("the Name field");
    fixture.click(&field).type_text("b").idle(4);
    let name = host.borrow().get::<HostedLayerStyle>().and_then(|dialog| dialog.draft().name.clone()).expect("the draft keeps a name");
    assert_eq!(name.replacen('b', "", 1), long, "the edit adds the typed character and cuts nothing");
    assert!(name.contains('b'), "the typed character goes into the name");
}

#[trial]
fn enter_in_the_name_field_is_ok() {
    let (mut fixture, host, _) = open(dialog(LayerStylePage::Blending, Some(LAYER)));
    retype(&mut fixture, RENAMED);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    let Some(DialogResult::Ok(answer)) = taken(&host) else { panic!("Enter in the Name field answers OK") };
    assert_eq!(answer.name.as_deref(), Some(RENAMED));
}

#[trial]
fn cancel_and_escape_keep_the_old_name() {
    let (mut fixture, host, _) = open(dialog(LayerStylePage::Styles, Some(LAYER)));
    retype(&mut fixture, RENAMED);
    let cancel = fixture.by_label("Cancel").expect("the Cancel button");
    fixture.click(&cancel).idle(4);
    assert_eq!(taken(&host), Some(DialogResult::Cancel), "Cancel drops the typed name");

    let (mut fixture, host, _) = open(dialog(LayerStylePage::Effect(EffectId(1)), Some(LAYER)));
    retype(&mut fixture, RENAMED);
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(taken(&host), Some(DialogResult::Cancel), "one Escape in the Name field cancels the dialog with the typing");
}

#[trial]
fn ui_dialog_set_drives_the_name_field() {
    let (mut fixture, host, id) = open(dialog(LayerStylePage::Styles, Some(LAYER)));
    assert_eq!(json_fields(&host)["name"], serde_json::json!(LAYER), "the field lists the layer's name");
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().set_json_field(&ctx, id, "name", serde_json::json!(7)).is_err(), "a name is text");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "name", serde_json::json!(RENAMED)), Ok(()));
    fixture.idle(4);
    assert_eq!(json_fields(&host)["name"], serde_json::json!(RENAMED));
    let field = name_field(&fixture).expect("the Name field");
    assert_eq!(fixture.tree().value_of(field.node), Some(RENAMED), "the field shows the name set");
    assert!(host.borrow_mut().confirm::<HostedLayerStyle>(&ctx), "the dialog confirms");
    let Some(DialogResult::Ok(answer)) = taken(&host) else { panic!("confirm answers OK") };
    assert_eq!(answer.name.as_deref(), Some(RENAMED), "confirm answers with the name set");

    let (fixture, host, id) = open(dialog(LayerStylePage::Styles, None));
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().set_json_field(&ctx, id, "name", serde_json::json!(RENAMED)).is_err(), "no Name field, no `name`");
    let draft = host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().name.clone());
    assert_eq!(draft, Some(None), "the refused name leaves the draft without one");
}

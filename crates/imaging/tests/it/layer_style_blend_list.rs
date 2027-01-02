//! Separate lists for the Blending Options and effect pages of a hosted Layer Style dialog.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams};
use craft_imaging::ui::layer_style::HostedLayerStyle;
use craft_ui::contract::{Entry, Role};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog};
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Vec2};

fn mode(label: &str) -> Entry<String> {
    Entry::new(label.to_owned(), label.to_owned())
}

fn dialog(page: LayerStylePage, blend: &str) -> HostedLayerStyle {
    let mut style = LayerStyle::default();
    style.blending.blend = blend.to_owned();
    style.effects.push(EffectInstance { id: EffectId(1), kind: EffectKind::ColorOverlay, on: true, params: StyleParams::default() });
    let mut draft = LayerStyleDraft::new(style);
    draft.page = page;
    let channels = ["R", "G", "B"].map(str::to_owned).to_vec();
    HostedLayerStyle::new("Layer Style", draft, channels).blend_modes(vec![mode("Normal"), mode("Multiply")])
}

fn fixture(dialog: HostedLayerStyle) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1200.0, 1000.0)).idle(10);
    (fixture, host)
}

fn open_modes(fixture: &mut Fixture) {
    let field = fixture
        .by_role(Role::COMBO_BOX)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some("Blend Mode"))
        .expect("the Blend Mode field");
    fixture.click(&field).settle();
}

fn option(fixture: &Fixture, label: &str) -> Option<Target> {
    fixture.by_role(Role::LIST_BOX_OPTION).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label))
}

#[trial]
fn blending_options_can_offer_a_mode_excluded_from_effects() {
    let layer_modes = || vec![mode("Pass Through"), Entry::separator(), mode("Normal")];
    let (mut layer, host) = fixture(dialog(LayerStylePage::Blending, "Pass Through").blending_options_modes(layer_modes()));
    open_modes(&mut layer);
    assert!(option(&layer, "Multiply").is_none());
    let pass_through = option(&layer, "Pass Through").expect("the layer list includes Pass Through");
    let normal = option(&layer, "Normal").expect("the layer list includes Normal");
    assert!(pass_through.rect.top() < normal.rect.top());
    layer.click(&normal).settle();
    let changed = host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().style.blending.blend.clone());
    assert_eq!(changed.as_deref(), Some("Normal"));
    open_modes(&mut layer);
    let pass_through = option(&layer, "Pass Through").expect("Pass Through remains available after selecting Normal");
    layer.click(&pass_through).settle();
    let ok = layer.by_label("OK").expect("the OK button");
    layer.click(&ok).idle(4);
    let result = host.borrow_mut().take::<HostedLayerStyle>().and_then(DialogResult::ok).expect("the dialog returns the style");
    assert_eq!(result.style.blending.blend, "Pass Through");

    let (mut effect, _) = fixture(dialog(LayerStylePage::Effect(EffectId(1)), "Normal").blending_options_modes(layer_modes()));
    open_modes(&mut effect);
    assert!(option(&effect, "Multiply").is_some());
    assert!(option(&effect, "Pass Through").is_none());

    let (mut legacy, _) = fixture(dialog(LayerStylePage::Blending, "Normal"));
    open_modes(&mut legacy);
    assert!(option(&legacy, "Multiply").is_some());
    assert!(option(&legacy, "Pass Through").is_none());
}

/// Picking another page in the list leaves the dialog's frame and its buttons where they were: the body is as large as
/// its largest page, an effect not added yet included.
#[trial]
fn switching_pages_keeps_the_dialog_size() {
    let (mut fixture, host) = fixture(dialog(LayerStylePage::Blending, "Normal"));
    let frame = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect).expect("the dialog shows");
    let ok = |fixture: &Fixture| fixture.by_label("OK").expect("the OK button").rect;
    let (dialog_at, ok_at) = (frame(&fixture), ok(&fixture));
    for label in ["Color Overlay", "Drop Shadow", "Bevel & Emboss", "Styles", "Blending Options"] {
        let row = fixture
            .by_role(Role::LIST_ITEM)
            .into_iter()
            .find(|target| name(fixture.tree(), target.node) == Some(label))
            .unwrap_or_else(|| panic!("the {label} row"));
        fixture.click(&row).settle();
        assert_eq!(frame(&fixture), dialog_at, "the dialog keeps its place and size on {label}");
        assert_eq!(ok(&fixture), ok_at, "OK stays put on {label}");
    }
    let page = host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().page);
    assert_eq!(page, Some(LayerStylePage::Blending), "the clicks switched pages");
}

fn draft_blend(host: &Rc<RefCell<DialogHost>>) -> Option<String> {
    host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().style.blending.blend.clone())
}

/// The mode under the pointer in the open Blend Mode list is the draft's while it rests there, so the host previews it;
/// Escape closes the list and puts the draft's mode back, and a click keeps the hovered mode.
#[trial]
fn a_hovered_blend_mode_previews_in_the_draft_until_the_list_closes() {
    let (mut fixture, host) = fixture(dialog(LayerStylePage::Blending, "Normal"));
    open_modes(&mut fixture);
    let multiply = option(&fixture, "Multiply").expect("the Multiply row");
    fixture.frame(vec![pointer::moved(multiply.rect.center())]).idle(4);
    assert_eq!(draft_blend(&host).as_deref(), Some("Multiply"), "the hovered mode previews");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(option(&fixture, "Multiply").is_none(), "Escape closes the list");
    assert_eq!(draft_blend(&host).as_deref(), Some("Normal"), "and puts the mode back");

    open_modes(&mut fixture);
    let multiply = option(&fixture, "Multiply").expect("the Multiply row");
    fixture.frame(vec![pointer::moved(multiply.rect.center())]).idle(4);
    fixture.click(&multiply).settle();
    assert_eq!(draft_blend(&host).as_deref(), Some("Multiply"), "a click keeps the hovered mode");
}

/// A mode the keys reach in the open list previews as a hovered one does, and Escape puts the draft's mode back.
#[trial]
fn escape_puts_back_the_mode_the_keys_previewed() {
    let (mut fixture, host) = fixture(dialog(LayerStylePage::Blending, "Normal"));
    open_modes(&mut fixture);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(draft_blend(&host).as_deref(), Some("Multiply"), "the key's mode previews");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(draft_blend(&host).as_deref(), Some("Normal"), "Escape puts the mode back");
}

/// A host Reset under the open list restores the mode that the dialog opened with, which the list may preview at that
/// moment. Escape then closes the list and leaves the restored mode.
#[trial]
fn escape_leaves_the_mode_a_host_reset_restored_under_the_open_list() {
    let (mut fixture, host) = fixture(dialog(LayerStylePage::Blending, "Normal"));
    let id = host.borrow().get::<HostedLayerStyle>().map(StackDialog::id).expect("the dialog is open");
    open_modes(&mut fixture);
    let multiply = option(&fixture, "Multiply").expect("the Multiply row");
    fixture.click(&multiply).settle();
    assert_eq!(draft_blend(&host).as_deref(), Some("Multiply"), "the click picks the mode");
    open_modes(&mut fixture);
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(draft_blend(&host).as_deref(), Some("Normal"), "the key previews the opening mode");

    assert!(host.borrow_mut().reset_by_id(fixture.ctx(), id), "the dialog has a Reset");
    fixture.settle();
    assert!(option(&fixture, "Multiply").is_some(), "the list is still open");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(option(&fixture, "Multiply").is_none(), "Escape closes the list");
    assert_eq!(draft_blend(&host).as_deref(), Some("Normal"), "and leaves the restored mode");
}

/// The layer's own mode, which the list lacks, stays a row of the open list while another mode previews, so the
/// pointer can still pick it; after a pick of a listed mode and a new list, the row is gone.
#[trial]
fn the_layers_unlisted_mode_stays_in_the_open_list_while_another_previews() {
    let (mut fixture, host) = fixture(dialog(LayerStylePage::Blending, "Pass Through"));
    open_modes(&mut fixture);
    assert!(option(&fixture, "Pass Through").is_some(), "the layer's mode is offered");
    let multiply = option(&fixture, "Multiply").expect("the Multiply row");
    fixture.frame(vec![pointer::moved(multiply.rect.center())]).idle(4);
    assert_eq!(draft_blend(&host).as_deref(), Some("Multiply"), "the hovered mode previews");
    let own = option(&fixture, "Pass Through").expect("the layer's mode stays in the open list");
    fixture.click(&own).settle();
    assert_eq!(draft_blend(&host).as_deref(), Some("Pass Through"), "and a click on it picks it");

    open_modes(&mut fixture);
    let normal = option(&fixture, "Normal").expect("the Normal row");
    fixture.click(&normal).settle();
    assert_eq!(draft_blend(&host).as_deref(), Some("Normal"));
    open_modes(&mut fixture);
    assert!(option(&fixture, "Pass Through").is_none(), "a mode no longer in the draft is not offered");
}

/// After Escape puts the layer's unlisted mode back, a host that sets the field to the mode just previewed (a Reset to
/// Default) does not leave the old mode in the next list.
#[trial]
fn a_cancelled_preview_does_not_keep_the_unlisted_mode_after_the_host_sets_the_previewed_one() {
    let (mut fixture, host) = fixture(dialog(LayerStylePage::Blending, "Pass Through"));
    open_modes(&mut fixture);
    let multiply = option(&fixture, "Multiply").expect("the Multiply row");
    fixture.frame(vec![pointer::moved(multiply.rect.center())]).idle(4);
    assert_eq!(draft_blend(&host).as_deref(), Some("Multiply"), "the hovered mode previews");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(draft_blend(&host).as_deref(), Some("Pass Through"), "Escape puts the layer's mode back");

    host.borrow_mut().get_mut::<HostedLayerStyle>().expect("the dialog").draft_mut().style.blending.blend = "Multiply".to_owned();
    fixture.idle(4);
    open_modes(&mut fixture);
    assert!(option(&fixture, "Multiply").is_some(), "the list shows");
    assert!(option(&fixture, "Pass Through").is_none(), "the old mode is forgotten");
}

/// The layer's own mode that the list lacks does not outlive its dialog: after OK, another layer's dialog in the same
/// host does not offer it.
#[trial]
fn a_closed_dialogs_unlisted_mode_is_not_offered_to_the_next_layer() {
    let (mut fixture, host) = fixture(dialog(LayerStylePage::Blending, "Pass Through"));
    open_modes(&mut fixture);
    assert!(option(&fixture, "Pass Through").is_some(), "the layer's mode is offered");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).idle(4);
    host.borrow_mut().take::<HostedLayerStyle>().and_then(DialogResult::ok).expect("the dialog returns the style");

    host.borrow_mut().open(dialog(LayerStylePage::Blending, "Normal"));
    fixture.idle(10);
    open_modes(&mut fixture);
    assert!(option(&fixture, "Multiply").is_some(), "the new dialog's list shows");
    assert!(option(&fixture, "Pass Through").is_none(), "another layer's mode is not offered");
}

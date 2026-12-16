//! Separate lists for the Blending Options and effect pages of a hosted Layer Style dialog.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue};
use craft_imaging::ui::layer_style::HostedLayerStyle;
use craft_ui::contract::{Entry, Role};
use craft_ui::dialog::{DialogHost, DialogResult};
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
    assert_eq!(result.blending.blend, "Pass Through");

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

/// The blend mode `page` shows in `style`: the Blending Options mode, or the Color Overlay's, whose spec default is
/// Normal.
fn blend_in(style: &LayerStyle, page: LayerStylePage) -> String {
    match page {
        LayerStylePage::Effect(id) => match style.effect(id).and_then(|effect| effect.params.get("blend")) {
            Some(StyleValue::Text(mode)) => mode.clone(),
            _ => "Normal".to_owned(),
        },
        _ => style.blending.blend.clone(),
    }
}

/// The blend mode `page` shows in the open dialog's draft, which the host previews from.
fn drafted(host: &Rc<RefCell<DialogHost>>, page: LayerStylePage) -> String {
    let style = host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().style.clone()).expect("the dialog stays open");
    blend_in(&style, page)
}

const PAGES: [LayerStylePage; 2] = [LayerStylePage::Blending, LayerStylePage::Effect(EffectId(1))];

/// In the Blending Options and an effect's Blend Mode lists, the mode under the pointer goes into the draft the host
/// previews from, before a pick, as the Layers panel's list does. Escape closes the list and puts the mode from before
/// it opened back in the draft; a click keeps the hovered mode, and OK answers with it.
#[trial]
fn the_hovered_blend_mode_previews_escape_puts_it_back_and_a_click_keeps_it() {
    for page in PAGES {
        let (mut fixture, host) = fixture(dialog(page, "Normal"));
        open_modes(&mut fixture);
        let multiply = option(&fixture, "Multiply").expect("the list offers Multiply");
        fixture.frame(vec![pointer::moved(multiply.center())]).settle();
        assert_eq!(drafted(&host, page), "Multiply", "hovering Multiply previews it on {page:?}");
        assert!(option(&fixture, "Normal").is_some(), "the hover leaves the list open on {page:?}");

        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(option(&fixture, "Multiply").is_none(), "Escape closes the list on {page:?}");
        assert_eq!(drafted(&host, page), "Normal", "and puts the mode from before the list back on {page:?}");

        open_modes(&mut fixture);
        let multiply = option(&fixture, "Multiply").expect("the list offers Multiply again");
        fixture.frame(vec![pointer::moved(multiply.center())]).settle();
        fixture.click(&multiply).settle();
        assert!(option(&fixture, "Normal").is_none(), "the click closes the list on {page:?}");
        assert_eq!(drafted(&host, page), "Multiply", "a click keeps the hovered mode on {page:?}");

        let ok = fixture.by_label("OK").expect("the OK button");
        fixture.click(&ok).idle(4);
        let result = host.borrow_mut().take::<HostedLayerStyle>().and_then(DialogResult::ok).expect("the dialog returns the style");
        assert_eq!(blend_in(&result, page), "Multiply", "OK answers with the picked mode on {page:?}");
    }
}

/// The arrow keys in an open Blend Mode list propose the row they reach, and Escape puts the mode from before the list
/// back in the draft: the Cancel that ends the list's gesture carries no new value, only the one it restores.
#[trial]
fn escape_after_the_arrow_keys_puts_the_blend_mode_back() {
    for page in PAGES {
        let (mut fixture, host) = fixture(dialog(page, "Normal"));
        open_modes(&mut fixture);
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(drafted(&host, page), "Multiply", "Down previews the next mode on {page:?}");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(option(&fixture, "Multiply").is_none(), "Escape closes the list on {page:?}");
        assert_eq!(drafted(&host, page), "Normal", "and puts Normal back on {page:?}");
    }
}

/// A layer's own blend mode that the offered list lacks keeps its row while another row is previewed, so it can still
/// be picked.
#[trial]
fn an_unlisted_blend_mode_stays_in_the_list_while_another_is_previewed() {
    for page in PAGES {
        let mut opened = dialog(page, "Imported");
        if let Some(effect) = opened.draft_mut().style.effect_mut(EffectId(1)) {
            effect.params.set("blend", StyleValue::Text("Imported".to_owned()));
        }
        let (mut fixture, host) = fixture(opened);
        open_modes(&mut fixture);
        let multiply = option(&fixture, "Multiply").expect("the list offers Multiply");
        fixture.frame(vec![pointer::moved(multiply.center())]).settle();
        assert_eq!(drafted(&host, page), "Multiply", "hovering Multiply previews it on {page:?}");

        let imported = option(&fixture, "Imported").expect("the layer's own mode is still offered");
        fixture.frame(vec![pointer::moved(imported.center())]).settle();
        fixture.click(&imported).settle();
        assert_eq!(drafted(&host, page), "Imported", "and can be picked again on {page:?}");
    }
}

/// An effect without a `blend` parameter shows Normal; Escape after a preview leaves it without one.
#[trial]
fn escape_after_a_preview_leaves_an_effect_without_a_blend_parameter() {
    let page = LayerStylePage::Effect(EffectId(1));
    let (mut fixture, host) = fixture(dialog(page, "Normal"));
    let style = |host: &Rc<RefCell<DialogHost>>| host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().style.clone());
    let opened = style(&host);
    open_modes(&mut fixture);
    let multiply = option(&fixture, "Multiply").expect("the list offers Multiply");
    fixture.frame(vec![pointer::moved(multiply.center())]).settle();
    assert_ne!(style(&host), opened, "the hover previews Multiply");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(style(&host), opened, "Escape puts back the style as it opened");
}

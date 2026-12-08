//! Separate lists for the Blending Options and effect pages of a hosted Layer Style dialog.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams};
use craft_imaging::ui::layer_style::HostedLayerStyle;
use craft_ui::contract::{Entry, Role};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::Vec2;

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
    let result = host.borrow_mut().take::<HostedLayerStyle>().and_then(DialogResult::ok).expect("the dialog returns the draft");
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

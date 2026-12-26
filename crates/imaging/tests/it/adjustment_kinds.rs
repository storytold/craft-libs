//! `AdjustmentKind::icon`: an id missing from the catalog paints nothing and raises no error, and the ids are built
//! in a match, which the workspace's icon-id sweep does not read.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use craft_imaging::ui::adjust::{AdjustmentKind, AdjustmentsPanel};
use craft_ui::contract::{Role, tooltip::hovered_hint};
use craft_ui::primitives::has_icon;
use craft_ui::style::GlyphRole;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers};

/// Every kind's glyph is in the catalog and is its own, so the Adjustments panel's buttons and the Layers panel's
/// adjustment rows tell the kinds apart.
#[trial]
fn every_adjustment_kind_has_its_own_catalog_glyph() {
    let mut seen = HashSet::new();
    for kind in AdjustmentKind::ALL {
        let icon = kind.icon();
        assert!(has_icon(&icon), "{kind:?}: {} is not in the catalog", icon.name());
        assert!(seen.insert(icon.name().to_owned()), "{kind:?} shares {} with another kind", icon.name());
    }
}

#[trial]
fn adjustment_panel_rail_glyph_is_larger_without_resizing_its_button() {
    fn measure(role: Option<GlyphRole>) -> (f32, egui::Vec2) {
        let mut fixture = Fixture::new(move |ui| {
            let panel = AdjustmentsPanel::new("Adjustments").kinds(&[AdjustmentKind::BrightnessContrast]);
            let panel = match role {
                Some(role) => panel.glyphs(role),
                None => panel,
            };
            let _ = panel.show(ui);
        });
        fixture.settle();
        let buttons = fixture.by_role(Role::BUTTON);
        let [button] = buttons.as_slice() else { panic!("expected one adjustment button") };
        let glyph_width = fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect) if shape.texture_id() != egui::TextureId::default() => Some(rect.rect),
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh.calc_bounds()),
                _ => None,
            })
            .filter(|rect| button.rect.contains_rect(*rect))
            .map(|rect| rect.width())
            .max_by(f32::total_cmp)
            .expect("the adjustment glyph was painted in its button");
        (glyph_width, button.rect.size())
    }

    let (default_glyph, default_button) = measure(None);
    let (rail_glyph, rail_button) = measure(Some(GlyphRole::ToolRail));
    assert!(rail_glyph > default_glyph, "the rail glyph is larger than the control glyph");
    assert_eq!(rail_button, default_button, "the grid keeps the same button size");
}

/// A disabled kind keeps its place, says why, and is not picked by a click or by Enter; the arrow keys go on past it to
/// the next kind, which is.
#[trial]
fn a_disabled_kind_is_not_picked_and_does_not_stop_the_arrow_keys() {
    const KINDS: [AdjustmentKind; 3] = [AdjustmentKind::Levels, AdjustmentKind::ColorBalance, AdjustmentKind::Invert];
    const REASON: &str = "not available in Grayscale mode";
    let picked = Rc::new(RefCell::new(Vec::new()));
    let picks = picked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let disabled = [(AdjustmentKind::ColorBalance, Some(REASON.into()))];
        let shown = AdjustmentsPanel::new("Adjustments").kinds(&KINDS).disabled(&disabled).show(ui);
        picks.borrow_mut().extend(shown.picked);
    });
    fixture.settle();
    let buttons = fixture.by_role(Role::BUTTON);
    let [levels, balance, invert] = buttons.as_slice() else { panic!("every kind keeps its button") };
    assert!(fixture.tree().is_disabled_key(balance.node), "the refused kind's button is disabled");
    assert!(!fixture.tree().is_disabled_key(levels.node) && !fixture.tree().is_disabled_key(invert.node), "the others stay enabled");

    fixture.frame(vec![Event::PointerMoved(balance.center())]).settle();
    let hint = hovered_hint(fixture.ctx()).expect("the disabled button has a tooltip");
    assert!(hint.contains("Color Balance") && hint.contains(REASON), "the tooltip names the kind and says why: {hint}");
    fixture.click(balance).settle();
    assert!(picked.borrow().is_empty(), "a click on the disabled button picks nothing");
    fixture.click(levels).settle();
    assert_eq!(picked.take(), [AdjustmentKind::Levels]);

    fixture.key(Key::Tab, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(picked.take(), [AdjustmentKind::Levels], "Tab enters the group at its first kind");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(picked.borrow().is_empty(), "Enter on the disabled button picks nothing");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(picked.take(), [AdjustmentKind::Invert], "the arrow keys go on past the disabled button");
}

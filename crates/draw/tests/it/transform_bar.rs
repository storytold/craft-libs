//! Host controls follow the transform fields without moving the existing bar members.
use craft_behavior::kurbo::Rect;
use craft_draw::ui::transform::{BarSlot, TransformBar, TransformEdit, TransformGroups, TransformSession, TransformSettings};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::display::Text;
use craft_ui::testing::{Fixture, trial};

fn fixture(warping: bool, added: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let mut session = TransformSession::<()>::new(Rect::new(0.0, 0.0, 200.0, 100.0));
        if warping {
            let _ = session.apply(TransformEdit::Warp(()), 0.0);
        }
        let mut groups = TransformGroups::NONE;
        groups.reference = true;
        groups.angle = true;
        let mut bar = TransformBar::new("Transform", &session, Bind::given(TransformSettings::default()));
        if added {
            bar = bar.groups(groups).after_fields(BarSlot::new(|ui| {
                Checkbox::new(Bind::given(false)).label("After-fields option").enabled(false).show(ui);
            }));
        }
        bar.extra(BarSlot::new(|ui| {
            Text::new("Existing extra").show(ui);
        }))
        .warp_fields(BarSlot::new(|ui| {
            Text::new("Warp fields").show(ui);
        }))
        .show(ui);
    });
    // The default complete bar must be visible so its trailing members can be compared too.
    fixture.window(egui::vec2(2400.0, 900.0)).settle();
    fixture
}

#[trial]
fn transform_bar_host_slot_follows_fields_before_existing_checks_and_warp_switch() {
    let fixture = fixture(false, true);
    let angle = fixture.by_label("Angle").expect("angle field");
    let added = fixture.by_label("After-fields option").expect("host control");
    let reference = fixture.by_label("Show Reference Point").expect("existing check");
    let extra = fixture.by_label("Existing extra").expect("existing extra");
    let warp = fixture.by_label("Switch between free transform and warp modes").expect("warp switch");
    assert!(angle.rect.right() <= added.rect.left());
    assert!(added.rect.right() <= reference.rect.left());
    assert!(reference.rect.right() <= extra.rect.left());
    assert!(added.rect.right() <= warp.rect.left());
}

#[trial]
fn transform_bar_host_slot_does_not_replace_the_warp_phase_fields() {
    let fixture = fixture(true, true);
    assert!(fixture.by_label("After-fields option").is_none());
    assert!(fixture.by_label("Warp fields").is_some());
    assert!(fixture.by_label("Existing extra").is_none());
}

#[trial]
fn transform_bar_without_a_host_slot_keeps_the_default_strip_and_existing_extra() {
    let fixture = fixture(false, false);
    assert!(fixture.by_label("After-fields option").is_none());
    let angle = fixture.by_label("Angle").expect("angle");
    let skew_h = fixture.by_label("Horizontal skew").expect("horizontal skew");
    let skew_v = fixture.by_label("Vertical skew").expect("vertical skew");
    let interpolation = fixture.by_label("Interpolation").expect("interpolation");
    let reference = fixture.by_label("Show Reference Point").expect("reference point");
    let extra = fixture.by_label("Existing extra").expect("existing extra");
    assert!(angle.rect.right() <= skew_h.rect.left());
    assert!(skew_h.rect.right() <= skew_v.rect.left());
    assert!(skew_v.rect.right() <= interpolation.rect.left());
    assert!(interpolation.rect.right() <= reference.rect.left());
    assert!(reference.rect.right() <= extra.rect.left());
}

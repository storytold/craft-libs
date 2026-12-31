//! The popups a component registers are looked up by the component: its share of the registry's work in a pass does not
//! grow with the number of other components that register popups.

use craft_ui::contract::{Common, Component, Cx, MeasureCx, Overlays as _, Props as _, Role, Show as _};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, popup_registry_visits, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::Vec2;

/// A leaf with one popup it reads in `update` and never opens.
#[derive(craft_ui::contract::Component)]
pub(crate) struct Holder {
    #[common]
    pub(crate) common: Common,
}

impl Component for Holder {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: HolderStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(40.0, 10.0)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let _ = cx.popup("menu").is_open(cx);
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// The registry entries looked at in one idle frame of `count` holders, after they settle.
fn visits_in_an_idle_frame(count: usize) -> u64 {
    let mut fixture = Fixture::new(move |ui| {
        for index in 0..count {
            let _ = Holder { common: Common::new() }.id_salt(index).show(ui);
        }
    });
    fixture.settle();
    let before = popup_registry_visits(fixture.ctx());
    fixture.idle(1);
    popup_registry_visits(fixture.ctx()) - before
}

#[trial]
fn a_components_popup_lookups_do_not_grow_with_the_other_components() {
    let few = visits_in_an_idle_frame(4);
    let many = visits_in_an_idle_frame(16);
    assert!(few > 0, "the holders registered their popups");
    assert!(many <= 4 * few, "16 holders looked at {many} registry entries and 4 looked at {few}: each one reads the others' popups too");
}

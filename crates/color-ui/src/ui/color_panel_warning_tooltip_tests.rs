//! The warning icons of the Color panel explain themselves on hover (photocraft#27636).

use std::cell::RefCell;
use std::rc::Rc;

use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

use crate::ui::{ColorPanel, ColorPanelLayout, ColorPanelMode, ColorPanelState};

const GAMUT_HINT: &str = "Out of gamut: this color cannot be printed";
const WEB_HINT: &str = "This color is not web safe";

#[trial]
fn each_warning_icon_has_its_own_tooltip() {
    let hint = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&hint);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState { mode: ColorPanelMode::WebColorSliders, ..Default::default() };
        // A green that is both outside the printing gamut and off the web colors.
        let green = Srgba::rgb(0.07, 0.85, 0.58);
        let _ = ColorPanel::new(Bind::bound(&mut state), [green, green]).layout(ColorPanelLayout::FillStroke).show(ui);
        *seen.borrow_mut() = craft_ui::contract::tooltip::hovered_hint(ui.ctx());
    });
    fixture.room(vec2(320.0, 600.0)).settle();
    for wanted in [GAMUT_HINT, WEB_HINT] {
        let at = fixture.by_label(wanted).expect("the warning icon").rect.center();
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).idle(1);
        assert_eq!(hint.borrow().as_deref(), Some(wanted));
    }
}

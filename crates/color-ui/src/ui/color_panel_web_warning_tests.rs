//! In Web Color Sliders the Color panel shows the web-colour warning in place of the out-of-gamut one (photocraft#27630).

use std::cell::Cell;
use std::rc::Rc;

use craft_theme::Srgba;
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

use crate::ui::{ColorPanel, ColorPanelMode, ColorPanelState, Gamut};

const OUT_OF_GAMUT: &str = "Out of gamut for printing: click for the nearest printable color";
const NOT_WEB: &str = "Not a web color: click for the nearest web color";

#[trial]
fn web_color_sliders_show_only_the_web_warning() {
    let color = Rc::new(Cell::new(Srgba::rgb(1.0, 0.0, 0.0)));
    let mode = Rc::new(Cell::new(ColorPanelMode::WebColorSliders));
    let (shown, shown_mode) = (Rc::clone(&color), Rc::clone(&mode));
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState { mode: shown_mode.get(), ..Default::default() };
        // A gamut that maps every colour to black, so red is out of it.
        let _ = ColorPanel::new(Bind::bound(&mut state), [shown.get(); 2]).gamut(Gamut::new(|_| Srgba::BLACK)).show(ui);
    });
    fixture.room(vec2(500.0, 600.0)).settle();
    assert!(fixture.by_label(OUT_OF_GAMUT).is_none(), "no printing warning in Web Color Sliders");
    assert!(fixture.by_label(NOT_WEB).is_none(), "red is a web colour");

    color.set(Srgba::rgb(1.0, 10.0 / 255.0, 0.0));
    fixture.settle();
    assert!(fixture.by_label(NOT_WEB).is_some());
    assert!(fixture.by_label(OUT_OF_GAMUT).is_none(), "the web warning stands alone");

    mode.set(ColorPanelMode::RgbSliders);
    fixture.settle();
    assert!(fixture.by_label(OUT_OF_GAMUT).is_some(), "the other views keep the printing warning");
    assert!(fixture.by_label(NOT_WEB).is_none());
}

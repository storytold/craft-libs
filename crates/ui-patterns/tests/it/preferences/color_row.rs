//! A colour row on a preferences page shows its swatch and hex field on every frame, and a click on the swatch asks
//! the host for its colour picker.

use craft_theme::Rgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::preferences::{
    PageSpec, PrefValue, PreferencesLayout, PreferencesModel, PreferencesPage, PreferencesState, RowKind, RowSpec,
};
use craft_ui::testing::{Fixture, Target, trial};
use egui::Ui;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// One page with a colour row the host turns on, as a choice of custom reading colours does.
struct Colors {
    on: Rc<Cell<bool>>,
}

impl PreferencesModel for Colors {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let row = RowSpec::new("reading.text", "Text", RowKind::Color(Rgba([0x20, 0x30, 0x40, 0xff]))).enabled(self.on.get());
        vec![PageSpec::new("reading", "Reading", vec![row])]
    }

    fn set(&mut self, _: &str, _: PrefValue) {}

    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

/// The node of `role` named `name` in the latest frame.
fn named(fixture: &Fixture, role: Role, name: &str) -> Option<Target> {
    fixture.by_role(role).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(name))
}

/// Guards the colour row once the host turns it on, in every layout: its swatch and hex field are in the tree on each
/// of several frames in a row, not on every other one, and a click on the swatch asks for the picker. The control of a
/// row ran only in the first run of its line, so a line that measured and then ran for real in one call drew no
/// control.
#[trial]
fn a_color_row_turned_on_shows_its_swatch_every_frame_and_a_click_asks_for_the_picker() {
    for layout in [PreferencesLayout::Paged, PreferencesLayout::Cards, PreferencesLayout::Classic, PreferencesLayout::ClassicFooter] {
        let on = Rc::new(Cell::new(false));
        let asked = Rc::new(RefCell::new(None));
        let (shown, seen) = (Rc::clone(&on), Rc::clone(&asked));
        let mut state = PreferencesState::default();
        let mut fixture = Fixture::new(move |ui| {
            let out = PreferencesPage::new(Bind::bound(&mut state)).layout(layout).show(ui, &mut Colors { on: Rc::clone(&shown) });
            if let Some(request) = out.pick_color {
                *seen.borrow_mut() = Some(request.key);
            }
        });
        fixture.settle();
        on.set(true);
        fixture.settle();

        let frames: Vec<(bool, bool)> = (0..6)
            .map(|_| {
                fixture.frame(Vec::new());
                (named(&fixture, Role::COLOR_WELL, "Text").is_some(), named(&fixture, Role::TEXT_INPUT, "Text").is_some())
            })
            .collect();
        assert!(frames.iter().all(|&(swatch, hex)| swatch && hex), "{layout:?}: the swatch and hex field show on every frame: {frames:?}");

        let swatch = named(&fixture, Role::COLOR_WELL, "Text").expect("the swatch");
        fixture.click(&swatch);
        assert_eq!(asked.borrow().as_deref(), Some("reading.text"), "{layout:?}: a click on the swatch asks for the picker");
    }
}

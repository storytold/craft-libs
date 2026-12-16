//! A greyed (disabled) menu row with a label colour keeps the colour behind its greyed text, as an enabled row does.

use craft_theme::{Contrast, ControlSize, Mode, Rgba, Variant};
use craft_ui::contract::{Component as _, Meta as _};
use craft_ui::menu::MenuItem;
use craft_ui::style::{ComponentStyle as _, Flags, State, StateMix, StateSet};
use craft_ui::testing::style::{tokens, with_cx};
use craft_ui::testing::trial;
use egui::{Color32, Context};

/// The fill a row with `tint` paints at rest and while disabled.
fn fills(tint: Option<Rgba>) -> (Color32, Color32) {
    let tokens = tokens(Mode::Light, Contrast::Standard);
    let ctx = Context::default();
    with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        let row = MenuItem::new("Revert");
        let row = match tint {
            Some(color) => row.tint(color),
            None => row,
        };
        let style = MenuItem::style(cx, row.style_key());
        let surface = style.surface().cloned().expect("a menu row has a surface");
        let at = |state: State| StateSet::new(state, Flags::empty(), StateMix::REST).resolve(&surface.fill).egui();
        (at(State::Rest), at(State::Disabled))
    })
}

#[trial]
fn a_greyed_tinted_row_keeps_its_tint() {
    let (rest, disabled) = fills(Some(Rgba::rgb(255, 0, 255)));
    assert_ne!(rest, Color32::TRANSPARENT, "an enabled tinted row shows its tint");
    assert_eq!(disabled, rest, "a greyed tinted row shows the same tint as when it is enabled");
}

#[trial]
fn a_greyed_row_without_a_tint_stays_plain() {
    let (rest, disabled) = fills(None);
    assert_eq!(disabled, rest, "a greyed row without a tint keeps the plain fill");
}

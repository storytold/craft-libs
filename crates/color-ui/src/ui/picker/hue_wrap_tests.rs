//! Hue 360 reads 0 in the Full picker, as in the reference image editor's Color Picker: typed, clamped from above,
//! or at the hue slider's top end; other hues are unchanged (photocraft#16742).

use std::cell::RefCell;
use std::rc::Rc;

use craft_host::{AppInfo, Host};
use craft_theme::Srgba;
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::{Fixture, trial};
use egui::{pos2, vec2};

use super::test_rig::Rig;
use crate::ui::{ColorPickerDialog, ColorPickerDialogLayout, ColorPickerTab};

#[trial]
fn hue_360_reads_0_and_stays_red() {
    for (typed, shown, colour) in
        [("360", "0", "#ff0000"), ("400", "0", "#ff0000"), ("0", "0", "#ff0000"), ("180", "180", "#00ffff"), ("359", "359", "#ff0004")]
    {
        let mut rig = Rig::open("#00ff00");
        rig.type_tab("Hue", typed);
        assert_eq!(rig.text("Hue"), shown, "H {typed}");
        assert_eq!(rig.color(), colour, "H {typed}");
        assert_eq!((rig.text("Saturation"), rig.text("Brightness")), ("100".to_owned(), "100".to_owned()), "H {typed} keeps S and B");
    }
}

/// The hue slider runs from 360 at its top to 0 at its bottom; a press at its top end reads 0, red.
#[trial]
fn the_hue_sliders_top_end_reads_0() {
    let mut rig = Rig::open("#00ff00");
    let tree = rig.fixture.tree();
    let strip = rig.fixture.by_role(Role::SLIDER).into_iter().find(|t| tree.name_of(t.node) == Some("Hue")).expect("the hue slider beside the field");
    rig.fixture.click_at(pos2(strip.rect.center().x, strip.rect.top()));
    rig.fixture.settle();
    assert_eq!(rig.text("Hue"), "0", "the top end is 0");
    assert_eq!(rig.color(), "#ff0000");
}

/// A drag above the hue slider's top end reads 0 there, and going back down with the button held goes on with the same
/// drag: the wrap to 0 is not a change of the host's under the gesture.
#[trial]
fn a_hue_drag_past_the_top_goes_on_when_it_comes_back() {
    let mut rig = Rig::open("#00ff00");
    let tree = rig.fixture.tree();
    let strip = rig.fixture.by_role(Role::SLIDER).into_iter().find(|t| tree.name_of(t.node) == Some("Hue")).expect("the hue slider beside the field");
    let middle = strip.rect.center();
    rig.fixture.drag_hold_at(middle, egui::vec2(0.0, -strip.rect.height()));
    assert_eq!(rig.text("Hue"), "0", "above the top end is 0");
    rig.fixture.frame(vec![craft_ui::testing::pointer::moved(middle)]);
    rig.fixture.release_at(middle);
    assert_eq!(rig.text("Hue"), "180", "the drag went on to the middle");
    assert_eq!(rig.color(), "#00ffff");
}

/// In Saturation mode the field has hue across it: a drag past its right edge proposes 360, the host writes back 0, and
/// the drag goes on when the pointer comes back to the middle (#6660, #6656).
#[trial]
fn a_field_drag_past_the_right_edge_goes_on_when_it_comes_back() {
    let mut rig = Rig::open("#00ff00");
    let tree = rig.fixture.tree();
    let radio =
        rig.fixture.by_role(Role::RADIO_BUTTON).into_iter().find(|t| tree.name_of(t.node) == Some("Saturation")).expect("the Saturation radio");
    rig.fixture.click_at(radio.rect.center());
    rig.fixture.settle();
    let field = rig.fixture.by_label("Hue and brightness").expect("the field with hue across it").rect;
    let middle = field.center();
    rig.fixture.drag_hold_at(middle, vec2(field.width(), 0.0));
    assert_eq!(rig.text("Hue"), "0", "the right edge is hue 360, shown as 0");
    rig.fixture.frame(vec![craft_ui::testing::pointer::moved(middle)]);
    rig.fixture.release_at(middle);
    assert_eq!(rig.text("Hue"), "180", "the drag went on to the middle");
}

/// The same drag on the Compact picker's hue row, whose slider is a `SliderField`: the slider proposes 360 at its
/// right end, the host writes back 0, and the drag goes on when the pointer comes back.
#[trial]
fn a_compact_hue_row_drag_past_its_end_goes_on_when_it_comes_back() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-test", name: "Picker test", version: "0" }).build()));
    let colour = Srgba::from_hex("#00ff00").expect("a colour");
    dialogs.borrow_mut().open(
        ColorPickerDialog::new("fill", "Fill", colour)
            .layout(ColorPickerDialogLayout::Tabbed)
            .tab(ColorPickerTab::Custom)
            .web_colors_remembered(false),
    );
    fixture.idle(6);
    let current = || dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current()).map(|p| p.color.to_hex()).unwrap_or_default();
    let tree = fixture.tree();
    // The strip beside the area is a "Hue" slider too, and tall; the row's is wide.
    let row = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .find(|t| tree.name_of(t.node) == Some("Hue") && t.rect.width() > t.rect.height())
        .expect("the hue row's slider");
    let middle = row.rect.center();
    fixture.drag_hold_at(middle, vec2(row.rect.width(), 0.0));
    assert_eq!(current(), "#ff0000", "past the right end is hue 0, red");
    fixture.frame(vec![craft_ui::testing::pointer::moved(middle)]);
    fixture.release_at(middle);
    assert_eq!(current(), "#00ffff", "the drag went on to the middle");
}
